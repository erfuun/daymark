//! Client tests against a wiremock server. No test calls real GitHub.

use std::io;
use std::process::Output;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use daymark_core::github::{
    CiState, ItemKind, RepoRef, ReviewState, RunConclusion, RunStatus, WaitReason,
};
use daymark_github::{discover_token, CommandRunner, GhError, GitHubClient, GitHubSource};
use jiff::Timestamp;
use wiremock::matchers::{body_string_contains, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Runner that replays a sequence of outcomes (the last one repeats) and counts calls.
struct FakeRunner {
    outcomes: Vec<Result<(i32, String), io::ErrorKind>>,
    calls: AtomicUsize,
}

impl FakeRunner {
    fn seq(outcomes: Vec<Result<(i32, String), io::ErrorKind>>) -> Arc<FakeRunner> {
        Arc::new(FakeRunner {
            outcomes,
            calls: AtomicUsize::new(0),
        })
    }
    fn ok(token: &str) -> Arc<FakeRunner> {
        Self::seq(vec![Ok((0, format!("{token}\n")))])
    }
    fn tokens(tokens: &[&str]) -> Arc<FakeRunner> {
        Self::seq(tokens.iter().map(|t| Ok((0, format!("{t}\n")))).collect())
    }
    fn not_found() -> Arc<FakeRunner> {
        Self::seq(vec![Err(io::ErrorKind::NotFound)])
    }
    fn exit(code: i32, stdout: &str) -> Arc<FakeRunner> {
        Self::seq(vec![Ok((code, stdout.to_string()))])
    }
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

fn exit_status(code: i32) -> std::process::ExitStatus {
    #[cfg(windows)]
    {
        use std::os::windows::process::ExitStatusExt;
        std::process::ExitStatus::from_raw(code as u32)
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        std::process::ExitStatus::from_raw(code << 8)
    }
}

impl CommandRunner for FakeRunner {
    fn run(&self, _program: &str, _args: &[&str]) -> io::Result<Output> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        let idx = n.min(self.outcomes.len() - 1);
        match &self.outcomes[idx] {
            Err(kind) => Err(io::Error::from(*kind)),
            Ok((code, out)) => Ok(Output {
                status: exit_status(*code),
                stdout: out.clone().into_bytes(),
                stderr: Vec::new(),
            }),
        }
    }
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn json(body: String) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body, "application/json")
}

fn client(server: &MockServer, runner: Arc<FakeRunner>) -> GitHubClient {
    GitHubClient::new(runner, Some(server.uri())).unwrap()
}

async fn graphql_mock(server: &MockServer, needle: &str, response: ResponseTemplate) {
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_string_contains(needle))
        .respond_with(response)
        .mount(server)
        .await;
}

#[test]
fn token_debug_is_redacted() {
    let t = discover_token(&*FakeRunner::ok("gho_secret")).unwrap();
    let dbg = format!("{t:?}");
    assert!(!dbg.contains("gho_secret"));
    assert_eq!(dbg, "Token(***)");
}

#[test]
fn gh_missing() {
    assert!(matches!(
        discover_token(&*FakeRunner::not_found()),
        Err(GhError::GhMissing)
    ));
}

#[test]
fn gh_logged_out() {
    assert!(matches!(
        discover_token(&*FakeRunner::exit(1, "")),
        Err(GhError::NotLoggedIn)
    ));
}

#[test]
fn empty_stdout_is_logged_out() {
    assert!(matches!(
        discover_token(&*FakeRunner::exit(0, "  \n")),
        Err(GhError::NotLoggedIn)
    ));
}

#[tokio::test]
async fn waiting_merges_and_dedups() {
    let server = MockServer::start().await;
    graphql_mock(
        &server,
        "user-review-requested",
        json(fixture("search_waiting.json")),
    )
    .await;
    graphql_mock(
        &server,
        "assignee:@me",
        json(fixture("search_assigned.json")),
    )
    .await;
    let c = client(&server, FakeRunner::ok("tok"));

    let items = c.waiting_on_me().await.unwrap();
    assert_eq!(items.len(), 3);
    let five = items.iter().find(|i| i.number == 5).unwrap();
    assert_eq!(five.reason, WaitReason::ReviewRequested);
    assert_eq!(five.kind, ItemKind::PullRequest);
    assert_eq!(five.repo, RepoRef::parse("acme/api").unwrap());
    assert_eq!(five.author, "alice");
    assert_eq!(five.url, "https://github.com/acme/api/pull/5");
    assert_eq!(
        five.updated_at,
        "2026-11-26T09:30:00Z".parse::<Timestamp>().unwrap()
    );
    let issue = items.iter().find(|i| i.number == 12).unwrap();
    assert_eq!(issue.kind, ItemKind::Issue);
    assert_eq!(issue.reason, WaitReason::Assigned);
    let ghost = items.iter().find(|i| i.number == 9).unwrap();
    assert_eq!(ghost.author, "ghost");
}

#[tokio::test]
async fn my_prs_maps_ci_and_review() {
    let server = MockServer::start().await;
    graphql_mock(&server, "author:@me", json(fixture("search_my_prs.json"))).await;
    let c = client(&server, FakeRunner::ok("tok"));

    let prs = c.my_open_prs().await.unwrap();
    assert_eq!(prs.len(), 4);
    let p = |n| prs.iter().find(|p| p.number == n).unwrap();
    assert_eq!(p(21).ci, CiState::Failing);
    assert_eq!(p(21).review, ReviewState::ChangesRequested);
    assert_eq!(p(21).mergeable, Some(false));
    assert_eq!(p(22).ci, CiState::None);
    assert_eq!(p(22).review, ReviewState::None);
    assert!(p(22).draft);
    assert_eq!(p(23).ci, CiState::Passing);
    assert_eq!(p(23).review, ReviewState::Approved);
    assert_eq!(p(23).mergeable, Some(true));
    assert_eq!(p(24).ci, CiState::Running);
    assert_eq!(p(24).review, ReviewState::Pending);
}

#[tokio::test]
async fn mergeable_unknown_is_none() {
    let server = MockServer::start().await;
    graphql_mock(&server, "author:@me", json(fixture("search_my_prs.json"))).await;
    let c = client(&server, FakeRunner::ok("tok"));
    let prs = c.my_open_prs().await.unwrap();
    assert_eq!(prs.iter().find(|p| p.number == 22).unwrap().mergeable, None);
}

#[tokio::test]
async fn merged_since_filters_client_side() {
    let server = MockServer::start().await;
    graphql_mock(&server, "is:merged", json(fixture("search_merged.json"))).await;
    let c = client(&server, FakeRunner::ok("tok"));

    let since = "2026-11-20T12:00:00Z".parse::<Timestamp>().unwrap();
    let merged = c.merged_by_me_since(since).await.unwrap();
    let numbers: Vec<u64> = merged.iter().map(|m| m.number).collect();
    assert_eq!(numbers, vec![31, 32]);
    assert_eq!(merged[0].title, "Ship the thing");
    assert_eq!(
        merged[0].merged_at,
        "2026-11-21T10:00:00Z".parse::<Timestamp>().unwrap()
    );

    // The query carries the ISO date of `since`.
    let reqs = server.received_requests().await.unwrap();
    let body = String::from_utf8_lossy(&reqs[0].body).to_string();
    assert!(body.contains("merged:>=2026-11-20"), "{body}");
}

#[tokio::test]
async fn workflow_runs_parsed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/acme/api/actions/workflows/deploy.yml/runs"))
        .and(query_param("per_page", "5"))
        .and(query_param("branch", "main"))
        .respond_with(json(fixture("workflow_runs.json")))
        .mount(&server)
        .await;
    let c = client(&server, FakeRunner::ok("tok"));

    let repo = RepoRef::parse("acme/api").unwrap();
    let runs = c
        .workflow_runs(&repo, "deploy.yml", Some("main"), 5)
        .await
        .unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].id, 1001);
    assert_eq!(runs[0].workflow, "Deploy");
    assert_eq!(runs[0].branch, "main");
    assert_eq!(runs[0].status, RunStatus::Completed);
    assert_eq!(runs[0].conclusion, Some(RunConclusion::Success));
    assert_eq!(runs[0].url, "https://github.com/acme/api/actions/runs/1001");
    assert_eq!(runs[1].status, RunStatus::InProgress);
    assert_eq!(runs[1].conclusion, None);
}

#[tokio::test]
async fn rate_limited_403() {
    let server = MockServer::start().await;
    // Headers come from the recorded fixture (status line skipped).
    let mut resp =
        ResponseTemplate::new(403).set_body_raw(r#"{"message":"Forbidden"}"#, "application/json");
    for line in fixture("rate_limited_headers.txt").lines().skip(1) {
        let (k, v) = line.split_once(": ").unwrap();
        resp = resp.insert_header(k, v);
    }
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(resp)
        .mount(&server)
        .await;
    let c = client(&server, FakeRunner::ok("tok"));
    let err = c.my_open_prs().await.unwrap_err();
    assert_eq!(
        err,
        GhError::RateLimited {
            reset_at: Some(Timestamp::from_second(1_795_000_000).unwrap())
        }
    );
}

async fn forbidden_with(resp: ResponseTemplate) -> GhError {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(resp)
        .mount(&server)
        .await;
    client(&server, FakeRunner::ok("tok"))
        .my_open_prs()
        .await
        .unwrap_err()
}

fn forbidden(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(403)
        .insert_header("x-ratelimit-remaining", "42")
        .set_body_raw(body.to_string(), "application/json")
}

#[tokio::test]
async fn forbidden_403_is_api_error() {
    let err = forbidden_with(forbidden(r#"{"message":"Forbidden"}"#)).await;
    assert!(matches!(err, GhError::Api { status: 403, .. }), "{err:?}");
}

#[tokio::test]
async fn secondary_rate_limit_403_retry_after() {
    let before = Timestamp::now();
    let err = forbidden_with(
        forbidden(r#"{"message":"Forbidden"}"#)
            .insert_header("retry-after", "60")
            // A stale primary reset must not override retry-after.
            .insert_header("x-ratelimit-reset", "1795000000"),
    )
    .await;
    let after = Timestamp::now();
    let GhError::RateLimited {
        reset_at: Some(reset),
    } = err
    else {
        panic!("expected RateLimited with reset, got {err:?}");
    };
    assert!(
        reset
            >= before
                .checked_add(jiff::SignedDuration::from_secs(60))
                .unwrap()
    );
    assert!(
        reset
            <= after
                .checked_add(jiff::SignedDuration::from_secs(60))
                .unwrap()
    );
}

#[tokio::test]
async fn secondary_rate_limit_403_body_text() {
    let err = forbidden_with(forbidden(
        r#"{"message":"You have exceeded a secondary rate limit. Please wait."}"#,
    ))
    .await;
    assert!(matches!(err, GhError::RateLimited { .. }), "{err:?}");
}

#[tokio::test]
async fn rate_limited_429() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429).set_body_raw("{}", "application/json"))
        .mount(&server)
        .await;
    let c = client(&server, FakeRunner::ok("tok"));
    let repo = RepoRef::parse("acme/api").unwrap();
    let err = c
        .workflow_runs(&repo, "deploy.yml", None, 3)
        .await
        .unwrap_err();
    assert!(matches!(err, GhError::RateLimited { .. }), "{err:?}");
}

#[tokio::test]
async fn graphql_rate_limited_in_200_body() {
    let server = MockServer::start().await;
    graphql_mock(
        &server,
        "author:@me",
        json(fixture("graphql_rate_limited.json")),
    )
    .await;
    let c = client(&server, FakeRunner::ok("tok"));
    let err = c.my_open_prs().await.unwrap_err();
    assert!(matches!(err, GhError::RateLimited { .. }), "{err:?}");
}

#[tokio::test]
async fn sso_error_mapped() {
    let server = MockServer::start().await;
    graphql_mock(
        &server,
        "author:@me",
        json(fixture("graphql_sso_error.json")),
    )
    .await;
    let c = client(&server, FakeRunner::ok("tok"));
    let err = c.my_open_prs().await.unwrap_err();
    assert!(matches!(err, GhError::SsoRequired { .. }), "{err:?}");
}

#[tokio::test]
async fn other_graphql_error_is_api_200() {
    let server = MockServer::start().await;
    graphql_mock(
        &server,
        "author:@me",
        json(r#"{"data":null,"errors":[{"type":"NOT_FOUND","message":"nope"}]}"#.into()),
    )
    .await;
    let c = client(&server, FakeRunner::ok("tok"));
    let err = c.my_open_prs().await.unwrap_err();
    assert_eq!(
        err,
        GhError::Api {
            status: 200,
            message: "nope".into()
        }
    );
}

fn bad_credentials() -> ResponseTemplate {
    ResponseTemplate::new(401).set_body_raw(r#"{"message":"Bad credentials"}"#, "application/json")
}

#[tokio::test]
async fn unauthorized_rediscover_token_once() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(header("authorization", "Bearer old"))
        .respond_with(bad_credentials())
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(header("authorization", "Bearer new"))
        .respond_with(json(fixture("search_my_prs.json")))
        .mount(&server)
        .await;
    let runner = FakeRunner::tokens(&["old", "new"]);
    let c = client(&server, runner.clone());
    assert_eq!(runner.calls(), 1);

    let prs = c.my_open_prs().await.unwrap();
    assert_eq!(prs.len(), 4);
    assert_eq!(runner.calls(), 2);
    let reqs = server.received_requests().await.unwrap();
    assert_eq!(reqs.len(), 2);
    assert_eq!(
        reqs[1]
            .headers
            .get("authorization")
            .unwrap()
            .to_str()
            .unwrap(),
        "Bearer new"
    );
}

#[tokio::test]
async fn unauthorized_twice_is_not_logged_in() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(bad_credentials())
        .mount(&server)
        .await;
    let runner = FakeRunner::tokens(&["old", "new"]);
    let c = client(&server, runner.clone());
    let err = c.my_open_prs().await.unwrap_err();
    assert_eq!(err, GhError::NotLoggedIn);
    assert_eq!(runner.calls(), 2);
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn token_never_in_error_messages() {
    let secret = "gho_supersecret123";
    let mut messages: Vec<String> = Vec::new();
    let mut collect = |e: &GhError| {
        messages.push(e.to_string());
        messages.push(format!("{e:?}"));
    };

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("is:open is:pr author:@me"))
        .respond_with(bad_credentials())
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("is:merged"))
        .respond_with(
            ResponseTemplate::new(500).set_body_raw(r#"{"message":"boom"}"#, "application/json"),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("assignee:@me"))
        .respond_with(json(fixture("graphql_sso_error.json")))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_string_contains("user-review-requested"))
        .respond_with(json(fixture("graphql_rate_limited.json")))
        .mount(&server)
        .await;
    let c = client(&server, FakeRunner::ok(secret));
    collect(&c.my_open_prs().await.unwrap_err());
    collect(
        &c.merged_by_me_since(Timestamp::UNIX_EPOCH)
            .await
            .unwrap_err(),
    );
    collect(&c.waiting_on_me().await.unwrap_err());
    collect(&discover_token(&*FakeRunner::exit(1, secret)).unwrap_err());
    collect(&discover_token(&*FakeRunner::not_found()).unwrap_err());
    // Connection failure.
    let dead =
        GitHubClient::new(FakeRunner::ok(secret), Some("http://127.0.0.1:1".into())).unwrap();
    collect(&dead.my_open_prs().await.unwrap_err());

    for m in messages {
        assert!(!m.contains(secret), "leaked token in {m}");
    }
}
