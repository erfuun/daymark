//! The morning briefing and its Markdown rendering.

use jiff::{civil::Date, Timestamp};
use serde::{Deserialize, Serialize};

use crate::github::{BoardSnapshot, CiState, MergedPr, PullRequest};
use crate::task::{Task, TaskStatus};

const UNAVAILABLE: &str = "_GitHub unavailable_";

/// A task as shown in the briefing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskLine {
    /// Task title.
    pub title: String,
    /// Times the task was carried over.
    pub carried_over: u32,
}

/// The morning summary. `None` fields mean GitHub was unavailable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Briefing {
    /// The app day this briefing is for.
    pub day: Date,
    /// Start of the covered window.
    pub since: Timestamp,
    /// End of the covered window.
    pub until: Timestamp,
    /// Tasks completed in the window.
    pub completed: Vec<TaskLine>,
    /// PRs merged in the window, if GitHub was available.
    pub merged: Option<Vec<MergedPr>>,
    /// Today's open tasks that were carried over.
    pub carried_over: Vec<TaskLine>,
    /// Today's open tasks.
    pub today: Vec<TaskLine>,
    /// Number of items waiting on the user, if known.
    pub waiting_count: Option<usize>,
    /// The user's PRs failing CI, if known.
    pub failing_prs: Option<Vec<PullRequest>>,
}

/// Inputs for [`build_briefing`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BriefingInput<'a> {
    /// The app day.
    pub day: Date,
    /// Start of the covered window.
    pub since: Timestamp,
    /// End of the covered window.
    pub until: Timestamp,
    /// Tasks completed in the window.
    pub completed: &'a [Task],
    /// Today's tasks.
    pub today: &'a [Task],
    /// Merged PRs, if GitHub was available.
    pub merged: Option<Vec<MergedPr>>,
    /// Latest board snapshot, if any.
    pub board: Option<&'a BoardSnapshot>,
}

/// Builds the briefing from its inputs.
pub fn build_briefing(input: BriefingInput<'_>) -> Briefing {
    let mut open: Vec<&Task> = input
        .today
        .iter()
        .filter(|t| t.status == TaskStatus::Open)
        .collect();
    open.sort_by_key(|t| t.position);

    let to_line = |t: &&Task| TaskLine {
        title: t.title.clone(),
        carried_over: t.carried_over,
    };
    let carried_over = open
        .iter()
        .filter(|t| t.carried_over > 0)
        .map(to_line)
        .collect();
    let today = open.iter().map(to_line).collect();
    let completed = input
        .completed
        .iter()
        .map(|t| TaskLine {
            title: t.title.clone(),
            carried_over: t.carried_over,
        })
        .collect();

    let waiting_count = input
        .board
        .and_then(|b| b.waiting.as_ref().ok())
        .map(Vec::len);
    let failing_prs = input.board.and_then(|b| b.my_prs.as_ref().ok()).map(|prs| {
        prs.iter()
            .filter(|p| p.ci == CiState::Failing)
            .cloned()
            .collect()
    });

    Briefing {
        day: input.day,
        since: input.since,
        until: input.until,
        completed,
        merged: input.merged,
        carried_over,
        today,
        waiting_count,
        failing_prs,
    }
}

/// Renders the briefing as Markdown.
pub fn briefing_markdown(b: &Briefing) -> String {
    fn list(lines: impl Iterator<Item = String>) -> String {
        let body: Vec<String> = lines.map(|l| format!("- {l}")).collect();
        if body.is_empty() {
            "_None_".to_string()
        } else {
            body.join("\n")
        }
    }

    let done = list(b.completed.iter().map(|t| t.title.clone()));
    let merged = match &b.merged {
        None => UNAVAILABLE.to_string(),
        Some(m) => list(
            m.iter()
                .map(|p| format!("{}#{} {}", p.repo, p.number, p.title)),
        ),
    };
    let carried = list(b.carried_over.iter().map(|t| {
        if t.carried_over > 0 {
            format!("{} (×{})", t.title, t.carried_over)
        } else {
            t.title.clone()
        }
    }));
    let today = list(b.today.iter().map(|t| t.title.clone()));

    let mut parts = Vec::new();
    if let Some(n) = b.waiting_count {
        parts.push(format!("{n} items"));
    }
    if let Some(prs) = &b.failing_prs {
        parts.push(format!("{} of your PRs failing CI", prs.len()));
    }
    let waiting = if parts.is_empty() {
        UNAVAILABLE.to_string()
    } else {
        parts.join(" · ")
    };

    format!(
        "# Briefing — {}\n\n## Done\n{done}\n\n## Merged\n{merged}\n\n## Carried over\n{carried}\n\n## Today\n{today}\n\n## Waiting on you\n{waiting}\n",
        b.day
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::{CiState, ItemKind, RepoRef, ReviewState, WaitReason, WorkItem};
    use crate::task::TaskStatus;
    use jiff::civil::date;

    fn ts(s: i64) -> Timestamp {
        Timestamp::from_second(s).unwrap()
    }

    fn task(title: &str, carried: u32, pos: u32) -> Task {
        let mut t = Task::new(title, date(2026, 11, 27), pos, ts(0)).unwrap();
        t.carried_over = carried;
        t
    }

    fn pr(n: u64, ci: CiState) -> PullRequest {
        PullRequest {
            repo: RepoRef::parse("acme/api").unwrap(),
            number: n,
            title: format!("PR {n}"),
            url: String::new(),
            draft: false,
            ci,
            review: ReviewState::None,
            mergeable: None,
            updated_at: ts(0),
        }
    }

    fn work_item(n: u64) -> WorkItem {
        WorkItem {
            kind: ItemKind::PullRequest,
            reason: WaitReason::ReviewRequested,
            repo: RepoRef::parse("acme/api").unwrap(),
            number: n,
            title: String::new(),
            url: String::new(),
            author: "x".into(),
            updated_at: ts(0),
        }
    }

    fn board(waiting: usize, prs: Vec<PullRequest>) -> BoardSnapshot {
        BoardSnapshot {
            waiting: Ok((0..waiting as u64).map(work_item).collect()),
            my_prs: Ok(prs),
            deploys: vec![],
            fetched_at: ts(0),
            rate_limited_until: None,
        }
    }

    fn line(title: &str, carried_over: u32) -> TaskLine {
        TaskLine {
            title: title.into(),
            carried_over,
        }
    }

    fn merged_pr() -> MergedPr {
        MergedPr {
            repo: RepoRef::parse("acme/api").unwrap(),
            number: 12,
            title: "Add health check".into(),
            url: String::new(),
            merged_at: ts(0),
        }
    }

    fn sample_briefing() -> Briefing {
        Briefing {
            day: date(2026, 11, 27),
            since: ts(0),
            until: ts(1),
            completed: vec![line("Write ADRs", 0)],
            merged: Some(vec![merged_pr()]),
            carried_over: vec![line("Fix flaky test", 2)],
            today: vec![line("Fix flaky test", 2), line("Review PR", 0)],
            waiting_count: Some(3),
            failing_prs: Some(vec![pr(1, CiState::Failing)]),
        }
    }

    fn input<'a>(today: &'a [Task], board: Option<&'a BoardSnapshot>) -> BriefingInput<'a> {
        BriefingInput {
            day: date(2026, 11, 27),
            since: ts(0),
            until: ts(1),
            completed: &[],
            today,
            merged: None,
            board,
        }
    }

    #[test]
    fn briefing_picks_carried_and_failing() {
        let today = [task("Fix flaky test", 2, 0), task("Review PR", 0, 1)];
        let b = board(3, vec![pr(1, CiState::Failing), pr(2, CiState::Passing)]);
        let out = build_briefing(input(&today, Some(&b)));
        assert_eq!(out.carried_over, vec![line("Fix flaky test", 2)]);
        assert_eq!(out.today.len(), 2);
        assert_eq!(out.failing_prs.as_ref().unwrap().len(), 1);
        assert_eq!(out.failing_prs.unwrap()[0].number, 1);
        assert_eq!(out.waiting_count, Some(3));
    }

    #[test]
    fn today_excludes_non_open_and_sorts_by_position() {
        let mut done = task("Done one", 0, 0);
        done.status = TaskStatus::Done;
        let today = [task("B", 0, 2), done, task("A", 0, 1)];
        let out = build_briefing(input(&today, None));
        let titles: Vec<_> = out.today.iter().map(|l| l.title.as_str()).collect();
        assert_eq!(titles, ["A", "B"]);
    }

    #[test]
    fn briefing_without_github_marks_unavailable() {
        let out = build_briefing(input(&[], None));
        assert!(out.merged.is_none());
        assert!(out.waiting_count.is_none());
        assert!(out.failing_prs.is_none());
    }

    #[test]
    fn board_section_errors_become_none() {
        let mut b = board(3, vec![]);
        b.waiting = Err("SSO".into());
        let out = build_briefing(input(&[], Some(&b)));
        assert!(out.waiting_count.is_none());
        assert_eq!(out.failing_prs, Some(vec![]));
    }

    #[test]
    fn markdown_exact() {
        let md = briefing_markdown(&sample_briefing());
        assert_eq!(
            md,
            "\
# Briefing — 2026-11-27

## Done
- Write ADRs

## Merged
- acme/api#12 Add health check

## Carried over
- Fix flaky test (×2)

## Today
- Fix flaky test
- Review PR

## Waiting on you
3 items · 1 of your PRs failing CI
"
        );
    }

    #[test]
    fn markdown_github_unavailable() {
        let mut b = sample_briefing();
        b.merged = None;
        b.waiting_count = None;
        b.failing_prs = None;
        let md = briefing_markdown(&b);
        assert!(md.contains("## Merged\n_GitHub unavailable_\n"));
        assert!(md.ends_with("## Waiting on you\n_GitHub unavailable_\n"));
    }

    #[test]
    fn markdown_partial_waiting_shows_what_is_known() {
        let mut b = sample_briefing();
        b.failing_prs = None;
        assert!(briefing_markdown(&b).ends_with("## Waiting on you\n3 items\n"));
        b.failing_prs = Some(vec![]);
        b.waiting_count = None;
        assert!(briefing_markdown(&b).ends_with("## Waiting on you\n0 of your PRs failing CI\n"));
    }

    #[test]
    fn markdown_empty_sections_say_none() {
        let mut b = sample_briefing();
        b.completed = vec![];
        b.merged = Some(vec![]);
        b.carried_over = vec![];
        b.today = vec![];
        let md = briefing_markdown(&b);
        assert!(md.contains(
            "## Done\n_None_\n\n## Merged\n_None_\n\n## Carried over\n_None_\n\n## Today\n_None_\n\n## Waiting on you\n"
        ));
    }
}
