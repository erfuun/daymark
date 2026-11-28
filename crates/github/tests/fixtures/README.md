# Fixtures

Hand-written JSON, trimmed to the fields `daymark-github` reads. They mirror the shape of
`gh api graphql -f query=@src/graphql/search.graphql -f q='...'` output (data wrapper included) and of
`gh api repos/{owner}/{repo}/actions/workflows/{file}/runs`. JSON cannot hold comments, so the
provenance note lives here. No fixture contains a real token or a real private repository.

| File | Used for |
| --- | --- |
| `search_waiting.json` | `is:open user-review-requested:@me` (acme/api#5 and acme/web#9) |
| `search_assigned.json` | `is:open assignee:@me` (acme/api#5 again, plus issue acme/api#12) |
| `search_my_prs.json` | `is:open is:pr author:@me`: CI failing + changes requested; no checks + UNKNOWN mergeable; passing + approved |
| `search_merged.json` | `is:pr is:merged author:@me merged:>=...`: one merge before and two after 2026-11-20 |
| `workflow_runs.json` | `GET /repos/acme/api/actions/workflows/deploy.yml/runs` |
| `graphql_sso_error.json` | HTTP 200 body with a `FORBIDDEN` error mentioning SAML enforcement |
| `graphql_rate_limited.json` | HTTP 200 body with a `RATE_LIMITED` error |
| `rate_limited_headers.txt` | Headers of a primary rate limit 403 (`x-ratelimit-remaining: 0`) |
