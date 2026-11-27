# Daymark — design

Date: 2026-11-27
Status: draft, awaiting approval

Naming **[decided]**:
- Product: **Daymark**, tagline "Own your day."
- Windows app: **Daymark Desktop** (window title, Start/Run entry, release zip name); executable `daymark.exe`
- GitHub repository: `daymark`
- Rust crate prefix: `daymark-*`

Markers used below:
- **[decided]** — the user chose this in the design conversation.
- **[call]** — Claude's call, made with a stated reason; the user can overturn it.
- **[builder]** — deliberately left to whoever implements it.

## 1. Intent

A personal Windows desktop app, written in Rust with GPUI, that keeps track of
the many small things in one developer's day so they don't have to hold them in
their head: what to do today and in the next few days, what on GitHub is
waiting on them, whether CI and deploys are green, what state their local repos
are in, and what they did yesterday.

One user, one machine. It sits in the system tray all day and should be the
first thing opened each morning.

## 2. Goals

v1 / v2 staging **[decided]**: Claude proposed it, the user confirmed it.
v1 is the first milestone; v2 items are later milestones.

### v1
1. **Daily tasks [decided].** A list for today plus tasks scheduled for coming
   days. Unfinished tasks roll forward to the next day.
2. **Quick capture [decided].** A global hotkey opens a small capture box from
   anywhere; Enter adds the task without switching to the main window.
3. **GitHub board [decided].** Open PRs and issues waiting on the user (review
   requested, assigned, their own open PRs needing merge), each PR's CI status,
   and deploy status. Deploys are tracked as **GitHub Actions workflow runs
   [decided]**.
4. **Briefing [decided].** A record of what was finished each day (completed
   tasks + merged PRs), shown the next morning together with what carried over
   and what is waiting. Copyable as Markdown for standups.
5. **Tray app [decided: approach A].** Closing the window hides it to the
   tray; the process keeps running. Starts with Windows.

### v2
6. **Local repo health [decided].** Scan project folders for uncommitted
   changes, unpushed branches, and stale worktrees.
7. **Dependabot [decided].** Help turn on Dependabot alerts per repo (each
   change confirmed by the user), then list open alerts.
8. **Reminders [decided].** Attach a time to a task or PR ("tomorrow",
   "15:00") and get a Windows notification.

### Quality bar [decided]
Proper tests and proper documentation are requirements, not extras (§9, §10).

## 3. Non-goals
- Sync across machines, multi-user, accounts, or a server.
- macOS / Linux support in v1. Nothing should deliberately block it, but it
  is not built or tested. **[call]** — the user is on Windows 11.
- Replacing GitHub's UI: the app shows status and links out; it does not
  review code, comment, or merge.
- Project management (Jira/Linear-style boards, estimates, sprints).

## 4. Anti-goals (would make it a failure even if it "works")
**[call]** for all of these, derived from "offload my daily work":
- **Becoming another thing to manage.** Adding a task must take one hotkey and
  one line of text. No mandatory fields.
- **Notification noise.** Never toast for routine changes (a PR updated, a CI
  run started). Toasts only for reminders the user set, and optionally for a
  user's own PR going red.
- **Silent writes to GitHub or repos.** Any action that changes GitHub
  settings (enabling Dependabot) or a local repo requires an explicit
  per-action confirmation. The repo scanner is read-only.
- **Leaking the GitHub token.** The token is held in memory only, never
  written to the database, settings, or logs.
- **Losing tasks.** A crash or forced shutdown must not lose committed data.

## 5. Constraints
- Rust, stable toolchain, `x86_64-pc-windows-msvc` (Rust 1.99 confirmed
  installed on the user's machine).
- UI: GPUI **[decided]**. crates.io `gpui` (0.2.2) is stale and documented as
  macOS/Linux; the live line is published as **`gpui-pre`** (0.3.14,
  2026-11-23), which supports Windows (Win32 + DirectWrite) and provides
  `#[gpui::test]` / `TestAppContext`.
- Widgets: **`gpui-component` [call]** (0.11.0, weekly releases, depends on
  `gpui-pre =0.3.14`). Pin both with `=` versions and upgrade them together as
  a deliberate task, never via drift. GPUI is pre-1.0; breaking changes are
  expected.
- Storage: **redb with a thin typed layer written for this app [decided]**,
  not SQLite (user dislikes it) and not native_db (last release ~16 months
  ago, unstable API, pinned to redb 3.0 while redb is at 5.0).
- GitHub auth: reuse the GitHub CLI login via `gh auth token` **[call]**. If
  `gh` is missing or logged out, the app shows a setup screen explaining the
  one command to run.
- GitHub host: **github.com only, one account** (checked with `gh auth status`
  on the user's machine: one github.com login, token scopes `gist`,
  `read:org`, `repo`, `workflow`). No GitHub Enterprise Server, no multi-account
  switching in v1 **[call]**. If an org enforces SAML SSO and the token is not
  authorised for it, GitHub omits or rejects those results; the app surfaces
  that error per repo/section rather than silently showing an incomplete list.

## 6. Approaches considered

### Process model
| | Approach | Trade-off |
|---|---|---|
| **A (picked)** | One process with a tray icon; the window hides on close | One program; simplest to build and debug. A UI crash takes the poller down with it. |
| B | Background service + separate GPUI window | Survives UI crashes; enables a CLI later. Two programs plus IPC; roughly double the setup and debugging. |

Picked A: nothing in scope needs B, and keeping logic in library crates (§7)
leaves B open later.

### Database
| | Option | Trade-off |
|---|---|---|
| SQLite | — | Rejected by the user. |
| native_db on redb | Typed models, secondary indexes, little code | Stale (~16 months since release), unstable API, old redb; upgrades need old model types kept in separate crate versions — awkward to test. |
| **redb 5 + own layer (picked)** | Typed tables, explicit index tables, numbered migrations | More code up front; all of it ours and unit-tested; current redb. |
| SurrealDB embedded | Query language, relations | Heavy compile and binary for a personal tray app. |

### UI widgets
| | Option | Trade-off |
|---|---|---|
| **gpui-component (picked) [call]** | Inputs, lists, tables, theme, notifications ready-made | Another pre-1.0 dependency to pin. |
| Raw GPUI | Full control | Text input, scrolling lists, focus handling from scratch: weeks of work unrelated to the goal. |

### Local repo scanning (v2)
| | Option | Trade-off |
|---|---|---|
| **`git` CLI, porcelain output (picked) [call]** | `git status --porcelain=v2 --branch`, `git worktree list --porcelain` | No C build; stable machine-readable output; matches exactly what the user sees in a terminal; easy to test with temp repos. Requires `git` on PATH (it is, for this user). |
| git2 | Mature libgit2 bindings | Pulls a C build of libgit2. |
| gix | Pure Rust | Worktree listing and status are incomplete per its own status page. |

## 7. Architecture

Cargo workspace **[call]**. Logic lives in library crates with no GPUI
dependency so it can be tested fast and headless; the GPUI binary is a thin
shell.

```
daymark/
  crates/
    core/      domain types + pure logic (rollover, briefing, reminder due-ness).
               No I/O. Takes a `Clock` trait for time.
    store/     redb-backed typed store, index tables, migrations.
    github/    `GitHubSource` trait + real implementation (octocrab) + token
               discovery via `gh auth token`.
    gitscan/   (v2) local repo scanner over the git CLI.
    app/       GPUI binary: windows, views, tray/hotkey thread, poller,
               notifications, autostart.
  docs/        architecture, decisions, specs
```

Dependency direction: `app → {core, store, github, gitscan}`, `store → core`,
`github → core`, `gitscan → core`. `core` depends on nothing internal.

### 7.1 Threads and event flow
- **Main thread:** GPUI owns it and its Win32 message loop.
- **Shell thread [call]:** a dedicated thread that runs its own Win32 message
  pump and creates the `tray-icon` (0.27) icon/menu and the `global-hotkey`
  (0.10) manager on that thread. Both crates require the creating thread to
  pump messages; `global-hotkey` explicitly allows a non-main thread. Events
  (hotkey pressed, tray click, tray menu: Open / Quick add / Quit) are
  forwarded over an async channel to a GPUI foreground task that acts on them.
- **Background tasks:** GitHub polling and (v2) repo scanning run on GPUI's
  background executor and post results to the foreground.
- **Close-to-tray:** intercept the main window's close and hide it instead of
  destroying it; "Quit" in the tray menu exits. If GPUI cannot hide a window,
  fallback: let the window close and keep the app alive with zero windows,
  reopening the main window from the tray. Which one works is settled by the
  spike (§12).
- **Single instance [call]:** a second launch focuses the running instance
  and exits (named mutex; crate choice **[builder]**).

### 7.2 Files on disk [call]
- Data: `%APPDATA%\Daymark\daymark.redb`.
- Settings: `%APPDATA%\Daymark\settings.toml`, human-editable and also edited
  from a Settings screen. Holds watched repos + deploy workflows, hotkey,
  poll interval, day-start hour, repo scan roots (v2).
- Logs: `%LOCALAPPDATA%\Daymark\logs\`, rolling, via `tracing`. Never log the
  token or full API responses.

## 8. Behaviour

### 8.1 Tasks
Fields: `id` (UUID v7), `title`, optional `notes`, optional `link` (e.g. a PR
URL), `day` (the date it is planned for), `status` (Open / Done / Dropped),
`created_at`, `completed_at`, `carried_over` (count), `position` (manual
order within a day).

Views: **Today**, **Upcoming** (next 7 days, grouped by day), **Done today**.
Tasks can be moved to any day, reordered, completed, dropped, edited.

**Day boundary [call]:** local time, with a configurable day-start hour
(default 04:00) so late-night work counts toward the same day.

**Rollover [call]:** whenever the app sees that the current day differs from
the stored `last_rollover_day` (on startup, and on a timer while running), it
moves every Open task with `day < today` to today, increments
`carried_over`, and records `last_rollover_day = today`, all in one write
transaction. It must be idempotent: running it twice in a day changes
nothing. If the app was off for several days, tasks jump straight to today
(carried_over +1, not +N) **[call]**.

### 8.2 Quick capture
Hotkey default `Ctrl+Alt+Space` **[call]**, configurable. Opens a small,
always-on-top, centred window with one text field.
- Enter → add to today, close.
- Tab toggles target day Today ⇄ Tomorrow (shown in the box).
- Esc → close without saving.
Must appear within ~150 ms of the keypress **[call]**. Pre-create the window
hidden at startup if needed to meet that.

### 8.3 GitHub board
Sections:
1. **Waiting on you** — open PRs with a review requested from you
   (`user-review-requested:@me`), and open issues/PRs assigned to you.
2. **Your PRs** — `author:@me is:open is:pr`, each with CI rollup
   (pass / fail / running / none), review state, draft flag, mergeable.
3. **Deploys** — for each watched repo in settings, the latest runs of the
   configured deploy workflow(s) (by workflow file name, optional branch):
   status, conclusion, when, link.

Each item links to GitHub in the browser. Badge counts appear on the tray
icon tooltip and the main window.

Polling: every 3 minutes by default **[call]**, configurable, plus a manual
refresh. Respect rate limits (search is 30 req/min); back off on 403/429.
REST vs GraphQL (GraphQL can fetch PRs with `statusCheckRollup` in one query)
is **[builder]**; the `GitHubSource` trait hides the choice. octocrab
(0.54.x) is the HTTP client; use its generic request methods where it lacks
typed helpers.

Last successful results are cached in the store so the board shows instantly
on startup and while offline, with a "last updated" time.

### 8.4 Briefing
The app may not be running at the end of the day, so the briefing is built at
**the first rollover of a new day** **[call]** and covers everything since the
previous briefing:
- tasks completed (by `completed_at`) in that period,
- PRs you authored that merged in that period (GitHub search
  `author:@me is:merged merged:>=DATE`),
- tasks carried over into today, and today's planned tasks,
- current "waiting on you" count and any of your PRs with failing CI.

Stored per date so past briefings can be browsed. Shown as the first screen
on the first open of the day; dismissible. A **Wrap up day** action shows the
same summary for today so far. Both have **Copy as Markdown**.

If GitHub is unreachable when the briefing is built, it is built from local
data and marked "GitHub section unavailable"; it is not blocked.

### 8.5 Local repo health (v2)
Settings list scan roots (default `%USERPROFILE%\Documents\Projects`
**[call]**). Find git repos up to a configurable depth. For each:
uncommitted changes (count of modified/untracked), branches ahead of their
upstream or with no upstream, linked worktrees (flag as stale if the
worktree's last commit is older than N days, default 14 **[call]**, or its
directory is missing). Read-only. Rescan on open and every 15 minutes.

### 8.6 Dependabot (v2)
- Listing alerts (`GET /repos/{o}/{r}/dependabot/alerts`) needs the
  `security_events` scope on the gh token; `repo` does not include it. The app
  checks the token's scopes (`X-OAuth-Scopes` header) and, if missing, shows
  the exact command: `gh auth refresh -s security_events`.
- Enabling: `PUT /repos/{o}/{r}/vulnerability-alerts` and, optionally,
  `PUT /repos/{o}/{r}/automated-security-fixes`. Needs admin on the repo.
  Each repo is enabled only after the user confirms that repo.
- Shows open alerts grouped by repo and severity.

### 8.7 Reminders (v2)
A reminder has a due time and points at a task or a GitHub item. The app
checks due reminders every minute and on wake; missed reminders (app was off)
fire once on next start, marked late. Windows toasts via
`tauri-winrt-notification` **[call]**. Clicking a toast opens the item.

## 9. Storage layer

- redb 5. One database file.
- Values serialized with `serde` + `postcard` **[call]** (compact, fast; not
  self-describing, which is acceptable because schema changes go through
  migrations).
- Tables **[call, exact layout builder]**: `tasks` (id → Task),
  `tasks_by_day` ((day, position, id) → ()), `briefings` (date → Briefing),
  `reminders`, `reminders_by_due` ((due, id) → ()), `github_cache`
  (key → blob + fetched_at), `meta` (`schema_version`, `last_rollover_day`).
- Index tables are updated in the same write transaction as the main table;
  the store's public API makes it impossible to update one without the other.
- **Migrations:** `schema_version` in `meta`; an ordered list of plain Rust
  functions, each taking a write transaction and moving the data from
  version N to N+1. Run at open, before anything else, inside one transaction
  per step. A database with a version newer than the app refuses to open with
  a clear message (no silent downgrade).
- Back up the database file before running any migration **[call]**.

## 10. Testing [decided requirement; approach is a call]

- **core:** unit tests for every rule in §8 with a fake clock: rollover
  (including idempotence, multi-day gaps, day-start hour, DST changes),
  briefing composition, reminder due-ness. Property tests (`proptest`) for
  rollover idempotence and task ordering.
- **store:** tests against temp-file databases: round-trips, index
  consistency after every operation, crash safety (uncommitted transaction
  leaves nothing), and **migration tests**: a fixture database committed for
  every past schema version, each opened and migrated to current in CI.
- **github:** the app is tested against a fake `GitHubSource`. The real
  implementation is tested against a local mock HTTP server (e.g. `wiremock`)
  serving recorded JSON fixtures, including rate-limit and error responses.
  No test ever calls real GitHub.
- **gitscan:** tests create real temporary repos with the git CLI (dirty
  tree, ahead branch, no upstream, worktree, missing worktree dir).
- **app:** `#[gpui::test]` tests for the main flows: quick capture adds a
  task, completing a task, rollover reflected in the Today view, briefing
  shown on first open. Tray/hotkey integration is checked by a manual test
  script in `docs/testing.md` (OS-level, not automatable cheaply).
- **CI:** GitHub Actions on `windows-latest`: `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`,
  `cargo doc --no-deps` with `RUSTDOCFLAGS=-D warnings`. The app can watch its
  own repo's CI.

## 11. Documentation [decided requirement; contents are a call]

- `README.md` — what it is, install, first run (gh login), daily use,
  hotkeys, where data lives.
- `docs/architecture.md` — crates, threads, data flow, the diagram in §7.
- `docs/decisions/` — short ADRs: 0001 single tray process, 0002 redb with
  own layer, 0003 gpui-pre + gpui-component pinning, 0004 git CLI for scans,
  0005 gh token reuse.
- `docs/testing.md` — how to run tests, the fixture approach, the manual
  tray/hotkey checklist.
- `CONTRIBUTING.md` — dev setup, workflow, how to add a migration, how to add
  a new data source.
- Rustdoc on every public item; library crates use `#![warn(missing_docs)]`
  and CI fails on doc warnings.
- `CHANGELOG.md`.

## 12. Risks and the first task

1. **Tray + global hotkey + GPUI on Windows [highest].** No published example
   combines them. Quick capture (v1) and close-to-tray (approach A) both rest
   on it. **The first plan task is a throwaway spike** proving: tray icon with
   menu, global hotkey firing into a GPUI task, window hide/show on close,
   app survives with the window closed, quick-capture window appears fast.
   If the dedicated shell thread does not work, fall back to creating both on
   GPUI's main thread and polling their receivers from a GPUI timer.
2. **GPUI / gpui-component churn.** Pinned exact versions; upgrades are their
   own task with the test suite as the safety net.
3. **Toasts from an unpackaged app (v2).** Windows may require a Start Menu
   shortcut carrying an AppUserModelID for toasts to show under the app's
   name. Unverified; check when v2 starts. An installer step may be needed.
4. **gh token scopes (v2).** Default `gh` login lacks `security_events`;
   handled by the scope check in §8.6.

## 13. Left to the builder
- REST vs GraphQL for GitHub queries.
- Exact redb table key encodings.
- Single-instance and autostart crate choice (`auto-launch` 0.6, HKCU Run
  key, is the obvious candidate for autostart).
- Visual design within gpui-component's theme (light/dark follows Windows).
- Installer/packaging (a zip with the exe is fine for v1).
