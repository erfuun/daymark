# Testing

## Running the tests

```powershell
cargo test --workspace
```

CI also runs these on `windows-latest`:

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace
$env:RUSTDOCFLAGS = "-D warnings"; cargo doc --no-deps
```

No test calls real GitHub.

## Fixtures

Committed `.redb` fixture databases live under `crates/store/tests/fixtures/`.
The rule: **every schema bump adds a `vN.redb` fixture and a test that opens
it.** Postcard is not self-describing, so a fixture is the only thing that
catches an accidental change to a stored type. A version may have more than
one fixture (`vN-<what>.redb`) when a stored type arrives after the first one
is frozen; each is frozen once committed.

| Fixture | Generator (ignored test) | Holds | Checked by |
|---|---|---|---|
| `v1.redb` | `generate_fixture_v1` | an open task with notes and link, a done task, `last_rollover_day` | `opens_v1_fixture` |
| `v1-briefing.redb` | `generate_briefing_fixture_v1` | one `Briefing` with every optional field set (merged PRs, waiting count, failing PRs) and carried-over and today lines, plus the `last_briefing_at` and `briefing_seen` meta keys | `opens_v1_briefing_fixture` (every decoded field) |

Both tests live in `crates/store/tests/open.rs`. A generator refuses to
overwrite an existing fixture unless `DAYMARK_REGEN_FIXTURE=1`, so a stray
`--ignored` run cannot change a frozen file. Regenerate one at a time, by
exact name:

```powershell
$env:DAYMARK_REGEN_FIXTURE = "1"; cargo test -p daymark-store --test open -- --ignored --exact generate_fixture_v1
$env:DAYMARK_REGEN_FIXTURE = "1"; cargo test -p daymark-store --test open -- --ignored --exact generate_briefing_fixture_v1
```

`.gitignore` ignores `*.redb` except `crates/store/tests/fixtures/*.redb`, so
new fixtures there are committed.

GitHub: `crates/github/tests/client.rs` serves hand-written JSON from
`crates/github/tests/fixtures/` (see its README for provenance) through a
wiremock server, with a fake `CommandRunner` standing in for `gh`. The
`fake` feature exposes `FakeGitHub` (settable responses, call counters) to
app tests.

## Engine tests

`crates/app/src/engine` is tested headless. The shared harness (`testutil` in
`engine/mod.rs`) builds an `Engine` over a temp-dir `Store`, a `FakeClock`
starting at 09:00 in `Asia/Tehran` (day start 04:00, so "next day" is
`clock.advance(1.day())`) and a `FakeGitHub`. Tests that need a slow GitHub use
`#[tokio::test(start_paused = true)]`, which auto-advances tokio time, together
with `SlowMerged`, a test-local `GitHubSource` that delays only
`merged_by_me_since` and forwards everything else to the fake. The suite stays
fast and `daymark-github` needs no delay option. The `board` tests include
`no_github_calls_inside_the_backoff`. It checks the fake's call counters:
- after a rate limit, a refresh three minutes later is still inside the
  window: it makes no call and returns the cache marked with the reset time;
- past the reset, the calls resume.
`backoff_without_cache_returns_the_limit_message` covers the same window with
no cache.

`roll_over_needs_no_github_and_the_later_tick_still_briefs` covers startup
order: rollover runs with no GitHub source, and the first tick after
discovery still builds the briefing (with merged PRs) and counts each carried
task once. `move_task_refuses_a_past_day` covers a drop from a list loaded
before rollover. The store's `update_task_with_*` tests (in
`crates/store/tests/tasks.rs`) check that the closure sees the row as
committed after a rollover, that a failing closure writes nothing and that the
index follows a changed day.

## App shell tests

The shell's pure parts are unit-tested in `crates/app`: settings file load and
save (`settings_file`), paths (`paths`, including the `DAYMARK_DATA_DIR`
mapping through the pure `AppPaths::resolve`), the database-open error text
and `.bak-vN` lookup (`main.rs`: `db_open_message`, `db_backups`), the log filter (`logging`, which
asserts the HTTP crates stay off at every level), hotkey parsing with its
fallback and the tray tooltip (`shell`), the Run-value decision, the startup
autostart decision (skipped when the settings file failed to load) and the
`--autostart` flag (`autostart`), the tokio bridge including a panicking task
(`runtime`) and the
single-instance mutex and show-window event (`single_instance`, with
test-only object names so a running Daymark is not disturbed). Nothing in the
suite creates a tray icon, registers a hotkey or touches the registry.

## UI tests

`crates/app/src/ui` is tested with `#[gpui::test]` on GPUI's headless test
platform. `test_support::setup` (in `crates/app/src/ui/test_support.rs`, test builds
only) builds an engine without GitHub over a temp store and `FakeClock`, an
inline `Rt` (`Rt::inline()`, so no tokio runtime or `allow_parking` is needed
and the tests are deterministic) and a `FakeHooks` that records hotkey and
autostart calls. `setup_with_github` adds a `FakeGitHub`. Views open inside
gpui-component's `Root`, as in the app.

- `tasks_view`: adding from the Today field by typing and pressing Enter,
  completing and reopening, Move to tomorrow showing in Upcoming, a rollover
  after a tick showing `↻1`, dropping a row onto another (with a hidden done
  task between them), renaming without losing notes and link, Escape
  cancelling a rename, real mouse drags up and down and a checkbox click (rows
  carry `debug_selector`s, which exist only in test builds), picking a day 30
  days out in the date picker (the task shows under Later; a past day is
  refused), and drawing rows in every state (badge, done, renaming, expanded,
  Upcoming).
- `main_window`: at 05:00 with the store rolled over to that day, saving a day
  start of 6 and adding from the Today field puts the task on that day, and at
  06:30 it is still in Today with no `↻` badge.
- `settings_view`: the first save after a malformed file writes
  `settings.toml.bak` and later saves leave it alone; a new day start moves
  rollover on the next tick; a failed ("busy") hotkey is not saved, the form
  shows the old one, the hint says it is unconfirmed and the next save asks
  again; a hotkey that failed at startup is asked for again on save, unchanged;
  a new poll interval wakes the board loop and a new day start does not; the
  watched-repos line format round-trips.
- `capture`: the quick capture box, built through the real
  `CaptureWindow::open_hidden` (on the test platform there is no HWND, so the
  Win32 placement and foreground calls are skipped) and driven with real key
  events: typing and Enter adds to today, hides the box and emits `TaskAdded`;
  Tab shows "Tomorrow", leaves the focus in the field (typing after it still
  lands there) and Enter adds to tomorrow; Tab twice is back to "Today"; Esc
  adds nothing and hides; Enter on blank text adds nothing and the box stays;
  after Tab and Esc, the next open is empty and on "Today"; losing activation
  drops the text and hides, and the next blind capture is saved as typed
  (Ruling 31); Shift+Tab toggles too; a double Enter adds one task; Esc while
  the add is on its way still adds it; text typed during the round trip is
  kept and the box stays open; a failed add (an engine already rolled over to
  `Date::MAX`, so Tomorrow cannot exist) stays open with the text, the day and
  "Not added: ...", and a failure after a click-away shows the box again.
- `board`: built with `test_support::setup_with_github` (the engine on a
  `FakeGitHub`). The tests cover:
  - Rows. A board with 2 waiting items, 1 PR with failing CI and 1 watched
    workflow draws 2/1/1 rows, and the PR's CI chip is `✗`. Clicking a row
    opens its URL (`cx.opened_url()`), and a `file:` URL is not opened.
  - Section errors. Your PRs failing with `SsoRequired` shows the error in
    place of its rows, while Waiting on you still has rows. With nothing
    watched, Deploys says "Add repos to watch in Settings".
  - Offline. With a cached board and every call failing with `Network`,
    the cached rows show before and during the refresh, Refresh is busy
    while it runs, and the header keeps the cache's age ("Updated 10 min
    ago").
  - Rate limits. A rate limit that resets later shows "Rate limited — next
    refresh 09:10", disables Refresh and makes no GitHub call; the view's
    own GPUI timer re-renders it, and once the clock passes the reset
    Refresh works again. Every Refresh in these tests is a click on the
    drawn button. A reset time already in the past (an all-failed refresh
    keeps it) leaves Refresh enabled. A rate limit hit by a clicked Refresh
    also holds back the poll loop's next refresh, one poll interval later:
    `waiting_on_me_calls` does not change.
  - Connecting. While startup is still connecting, the header says
    "Connecting to GitHub…" and a click on Refresh makes no call. Once it
    ends, Refresh works.
  - Settings save during a refresh. The source is a test-local `Gated` that
    holds `waiting_on_me` until the test opens it. A refresh starts with
    nothing watched and stalls. A save adds a watched repo, and
    `refresh_after_current` is asked for. Once released, the stale refresh
    finishes and a second one runs with the new list, so the new repo's row
    appears.
  - Deploy history. With five runs, the row opens the latest one and shows
    the four before it as `✗ ● ✓ –`. A watched repo that is not
    `owner/name` shows "Invalid repo 'not-a-repo' in Settings", and next to
    a good repo the good one keeps its row.
  - Setup screen. With `Problems::github` set to `NotLoggedIn` it shows
    "gh auth login"; `GhMissing` shows "winget install GitHub.cli".
  - Try again, driven by real clicks on the button, with the tokio context
    entered so octocrab can build. The connector calls `GitHubClient::new`
    with a fake `gh` runner (`test_support::FakeRunner`; the URL is never
    contacted) and hands out the `FakeGitHub`. The first try fails with
    `GhMissing`, which replaces the old error. The second connects: the
    engine has GitHub, the problem clears, the board shows and has
    refreshed.
  - Tooltip and badge. A pure test checks the tray tooltip and badge counts:
    a failed section counts 0; there is no board yet; GitHub is not
    connected ("Daymark — GitHub not connected", not zero counts).
- `main_window`: the Board entry's badge shows the waiting count after a
  refresh and disappears when that section then fails.
- `briefing`: the briefing screen, mostly inside the real `MainWindow`. The
  tests make the same `BriefingInbox` calls as main.rs: `new_briefing` from
  the tick loop, and `set_main_visible(true)` from `show_main`. Closing the
  window goes through `VisualTestContext::simulate_close`, which runs the
  close-to-tray handler. Briefings come from real ticks across `FakeClock`
  days, on an engine without GitHub (`merged` is `None`).
  - **Ruling 34.** A window that was closed to the tray stays hidden when the
    next day's briefing arrives. The briefing waits in the inbox and Today
    stays. The next show opens on Briefings with the completed task drawn.
    With no window yet (a login start), the briefing waits until the first
    open. An open window switches straight to Briefings.
  - **Buttons.** Every one is a click on the drawn button. Dismiss goes to
    Today and leaves nothing waiting. Copy as Markdown puts exactly
    `briefing_markdown(&b)` on the clipboard and shows "Copied".
  - **History.** Three stored days list newest first, top to bottom, and the
    newest opens. Clicking another day shows that day.
  - **Wrap up day.** The test clicks the button in Today's header. The
    wrap-up shows today's completed task, not yesterday's, under "Wrap-up so
    far (not saved)". `briefing_days` is unchanged and today's stored morning
    briefing is still equal to the original.
  - **GitHub unavailable.** "GitHub unavailable" shows for Merged and for
    Waiting on you when the fields are `None`. With `waiting_count` known it
    shows "3 items" instead (Ruling 9).
  - **Bad store rows.** These tests write rows with `redb` into a store file
    before the engine opens it (`store_with`, `harness_no_github_in`). A
    briefing that does not decode shows "Could not load the briefing for
    2026-03-02: ..." in its place, with a Dismiss button that goes to Today;
    the list stays, and the good day still opens. A key that is not a date
    fails `briefing_days`. Its error shows where the list would be, and a new
    day's briefing still shows beside it.
  - **Minimized.** `MainWindow::set_minimized_probe` replaces `IsIconic`
    with a test flag. While "minimized" (and deactivated) a new briefing
    stays in the inbox, Today stays, and it is not marked seen. Restoring is
    an activation alone, with no `show_main`, and it opens the briefing and
    marks it seen. With the activation hook disabled, that step fails. Tray
    Open on a minimized window opens it too. The visibility hook is not
    covered here: the test platform's `simulate_visibility_change` cannot be
    reached from outside gpui. Briefing checklist item 11 covers it.
  - **Restarts (Ruling 35).** `briefed_store` builds day 2's briefing with a
    plain engine, as a run that stayed in the tray would. It closes the
    engine, and a fresh `Setup` opens the same file later that day. The test
    runs that run's first tick (it builds nothing), then `restore_unseen` as
    main.rs does. With no `briefing_seen` recorded, the briefing waits in the
    inbox, the first show opens on Briefings, and opening it records the day
    as seen. With the day already seen, nothing waits and the first show
    stays on Today. Engine and store tests cover `unseen_briefing_today`
    (today only, never an older day) and the `briefing_seen` round trip,
    including the absent key in an existing file.
  - **Parity (model level).** A plain unit test compares the view model, not
    the drawn text: it turns the output of `sections()` back into Markdown
    and checks it against `briefing_markdown`. The cases are a full briefing,
    one with no GitHub, one with each Waiting figure missing, and one that is
    empty. The drawn lines come from the same `sections()` output, and the
    GPUI tests above check a sample of them on screen.
- `runtime`: `wait_or_wake` sleeps the full wait, or ends early (and at once
  for a notification sent before it starts). `run_blocking` returns the
  value, times out, or reports a panic.

The icon generator has its own test: `cargo test -p xtask` checks that the
background of the brand mark becomes transparent and the sun stays opaque.

## Manual tray and hotkey checklist

Tray, hotkey and window behaviour is OS-level and is checked by hand. Run
`cargo run -p daymark-app` (debug) unless an item says release. Only one
Daymark runs at a time, and debug and release builds share the lock, so quit
one before starting the other.

**Point Daymark at a scratch folder first**, so test tasks, briefings and
settings never touch your real data. With `DAYMARK_DATA_DIR` set (and not
empty), the database, `settings.toml` and the `logs` folder all live under
that folder instead of `%APPDATA%\Daymark` and `%LOCALAPPDATA%\Daymark`:

```powershell
$env:DAYMARK_DATA_DIR = "$env:TEMP\daymark-manual-test"
cargo run -p daymark-app
```

The log's first lines name the folder in use (`data folder: ...`). Below,
"the data folder" and "the log folder" mean that folder and its `logs`
subfolder. The Run entry is still the real one: a release build started on a
fresh scratch folder writes it (the default is `autostart = true`), so for
release items that do not test autostart, put `autostart = false` in the
scratch `settings.toml` first. Delete the folder when done.

`Ctrl+Alt+Space` is taken by another program on the development machine. If
Settings says the hotkey is "Not active", set another combo there first, for
example `Ctrl+Alt+Shift+F12`, and save.

1. Launch. The tray icon appears (it may be in the ^ overflow), and hovering
   it shows "Daymark". When no hotkey is active, the tooltip has a second line,
   "No hotkey active".
2. Close the main window with X. It disappears from the screen and the
   taskbar, and `daymark.exe` is still running in Task Manager. Tray, right
   click, Open: the window comes back. A left click on the tray icon does the
   same.
3. Launch a second copy. The first window comes to the front and the second
   process exits.
4. With the window hidden, press the hotkey: the quick capture box opens
   (see the quick capture checklist below) and the log has
   `shell event: HotkeyCapture`. Tray, Quick add opens the same box and logs
   `shell event: TrayQuickAdd`.
5. Tray, Quit. The process exits and the tray icon disappears without a
   mouse-over.
6. (release build) The value `Daymark Desktop` appears under
   `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, holding the quoted
   path of `daymark.exe` followed by `--autostart`. Debug builds never write
   it. Disable Daymark in Task Manager's Startup apps, quit and relaunch: it
   stays disabled (Daymark never touches `Explorer\StartupApproved\Run`).
   Running `daymark.exe --autostart` starts in the tray with no window; tray
   Open shows it. Turn Start with Windows off, quit, break `settings.toml`
   (for example `day_start_hour = = 3`) and launch: the Run value stays
   absent and the log says `Start with Windows left as it is`.
7. A log file `daymark.<date>.log` exists under
   the log folder (`%LOCALAPPDATA%\Daymark\logs` without
   `DAYMARK_DATA_DIR`) and contains no `gho_` and no
   `authorization`.
8. (release build) No console window appears on launch, at login autostart,
   or when the board refreshes (which runs `gh`). At login the main window
   stays hidden until opened from the tray.
9. Minimize the main window, then tray, Open: it is restored, not left
   minimized.

### Main window checklist

Run `cargo run -p daymark-app` with `DAYMARK_DATA_DIR` set to a scratch
folder (see above). Without it these use the real data folder, so delete the
test tasks afterwards (Drop them).

1. The window follows Windows' light/dark setting. Switch it in Settings,
   Personalization, Colors while Daymark is open: the window follows. Primary
   buttons, switches, the focus ring and the active sidebar item are orange
   (`#FE8604`) in both modes.
2. Today: type a task in the field at the top and press Enter. It appears at
   the end of the list and the field clears.
3. Tick a task's checkbox: it moves to Done today. Click "Done today" to fold
   and unfold that section. Un-tick a done task: it goes back to the list.
4. Double-click a title, type, press Enter: renamed. Double-click again and
   press Escape: the title is unchanged.
5. Click ▸ on a row: notes and link fields appear. Type both and click Save,
   then collapse and expand again: they were kept. Click Open link: the default
   browser opens it. A link that is not `http(s)://` is refused with a message.
6. Row menu (⋯): Move to tomorrow moves the task to Upcoming under Tomorrow.
   Pick day... opens the row's details with a "Move to" calendar where past
   days are greyed out; picking a day moves the task there (a day more than a
   week out shows under Later in Upcoming, with its date). Drop removes it
   from every list.
7. Drag a row onto another row: it takes that row's place. In Upcoming, drag a
   row onto another day's header: it moves to the end of that day.
8. Upcoming shows the next 7 days under day headers ("Tomorrow", then for
   example "Mon 30 Nov"), with the same rows, then Later when a task is
   further out.
9. Rollover: with an open task today, set Day starts at to the next hour in
   Settings and save, or leave Daymark running past the day start. Within a
   minute the task shows on the new day with a `↻1` badge, without a restart.
   With the window open, a new day also switches it to the briefing (see the
   Briefing checklist); Today then shows the task.
10. Settings shows "Not active: ..." under the hotkey when it could not be
    registered, and a dot appears beside Settings in the sidebar. Enter a free
    combo (for example `Ctrl+Alt+Shift+F12`) and save: the line says "Active",
    the hotkey works at once and `settings.toml` holds it. Open the tray menu,
    then save another combo within 2 s: the view says the tray was busy and to
    try again, the hint says the old or the new combo may be active, and
    `settings.toml` keeps the old combo. Close the menu and save again: the
    hint says "Active".
11. Quit, put `day_start_hour = = 3` in `settings.toml` and launch: Settings
    shows the error at the top. Save once: `settings.toml.bak` holds the broken
    text and `settings.toml` is valid. Save again: the `.bak` is unchanged.
12. Day start, poll interval and watched repos apply without a restart:
    saving a new poll interval refreshes the board at once and the log's "next
    board refresh in N s" shows the new interval. (release build) Turning Start with Windows off removes the Run
    value; a debug build says it leaves the Run entry alone.
13. Log out of `gh` (`gh auth logout`) and launch: Board shows "Sign in to
    GitHub" with "Run: gh auth login", and Settings shows "GitHub is not
    connected". Log back in, choose Try again: the board appears without a
    restart. See the Board checklist for the rest.

### Board checklist

Run `cargo run -p daymark-app` with a working `gh` login. The board only reads
from GitHub.

1. Board shows Waiting on you, Your PRs and Deploys. Compare the counts with
   `gh search prs --review-requested=@me --state=open --limit 200` and
   `gh search prs --author=@me --state=open --limit 200`. Waiting on you
   counts direct review requests (`user-review-requested:@me`) plus open
   issues and PRs assigned to you, so it can differ from the first command:
   - the `gh` command also counts requests made to your teams;
   - assigned items are in Waiting on you but not in that command.
2. Click a row: the default browser opens that PR, issue or run.
3. The header says "Updated just now" after a refresh, and the age goes up
   while the window stays open. Click Refresh: the button spins, the rows
   stay on screen, and the age resets.
4. The tray tooltip says `Daymark — N waiting · M failing`, matching the
   board. The sidebar's Board entry shows N (nothing when N is 0).
5. Disconnect the network and click Refresh: the rows and their age stay, and
   the tooltip keeps the same counts. Reconnect.
6. Add a watched repo in Settings (`owner/name@main: deploy.yml`, with a real
   repository and workflow file) and save: Deploys shows its latest run with
   ✓ / ✗ / ● running and its branch. Remove it again: Deploys says "Add repos
   to watch in Settings".
7. Rename `gh.exe` out of `PATH` (or run in a shell without it) and launch:
   Board says "Install GitHub CLI: winget install GitHub.cli". The tray
   tooltip says "Daymark — GitHub not connected", and the log does not
   repeat a board warning every poll interval. Put `gh` back and choose Try
   again: the button spins, the board appears, and the tooltip shows counts
   again.
8. Rate limit (hard to cause by hand; the headless tests cover it): the
   header says "Rate limited — next refresh HH:MM", Refresh stays off until
   then, and after that time it works again without a restart.

### Quick capture checklist

Run `cargo run -p daymark-app`. Each item works from the hotkey and from tray,
Quick add; check both. `Ctrl+Alt+Space` is taken on the development machine,
so either set another combo in Settings first (for example
`Ctrl+Alt+Shift+F12`) or use tray, Quick add. These add tasks to the real
data folder, so Drop the test tasks afterwards.

1. Focus another app (Notepad, say) and press the hotkey. The box appears
   within about 150 ms, centred on the monitor of the app you were in (from
   the tray: the monitor under the cursor), on top of every window, with a
   blinking caret. Type without clicking: the text goes into the box. The log
   has `capture shown in N ms: foreground true, focused true, alt tap false`.
2. Press Enter. The box disappears and the task is in Today. If the main
   window is open (or hidden in the tray) it shows the task without a restart.
   From the hotkey, the keyboard is back in Notepad: keep typing there without
   clicking. From tray, Quick add there is no window to go back to (the
   foreground was the tray), so Windows picks one.
3. Open the box, type, press Tab: the label beside the field says "Tomorrow"
   and the text is unchanged. Enter: the task is in Upcoming under Tomorrow.
   Tab twice goes back to "Today".
4. Open the box, type, press Esc. Nothing is added; from the hotkey, the
   keyboard is back in the previous app (from the tray, as in item 2). Open it
   again: the field is empty and the label says "Today".
5. Enter in an empty box (or one holding only spaces) does nothing; the box
   stays open.
6. Open the box, type, press Tab, then click another window. The box hides,
   nothing is added and the keyboard stays where you clicked. Open it again:
   the field is empty and the label says "Today". Type and press Enter: the
   task is saved exactly as typed, with nothing from before.
7. While the box is open it has no taskbar button and is not in Alt+Tab.
8. Alt+F4 in the box hides it like Esc; Daymark keeps running and the hotkey
   opens the box again.
9. With two monitors, open the box from an app on each: it is centred on that
   app's monitor. With monitors at different scaling, it has the same size on
   both, measured in logical pixels.
10. Press the hotkey while the box is open and focused: it stays open and
    keeps its text.
11. Switch Windows between light and dark (Settings, Personalization,
    Colors) and open the box in each: its background, text, the "Today"
    label (muted) and the "Tomorrow" label (orange `#FE8604` with navy text)
    follow the mode and stay readable.
12. Error path: an add that fails is hard to cause by hand (the headless
    `failed_add_*` tests cover it). If one does fail, the box stays open, or
    comes back after a click elsewhere, with the text, the day and a red
    "Not added: ..." line instead of the hint, and nothing appears in Today.

### Briefing checklist

Run `cargo run -p daymark-app` with `DAYMARK_DATA_DIR` set to a scratch
folder (see above; copy your `daymark.redb` into it to test with real tasks).
Without it these steps store a real briefing and roll today's open tasks over
in the real data folder, and Daymark has no way to delete a stored briefing. Restore the day start
in Settings afterwards.

1. Leave Daymark running for at least one day tick (startup is enough on the
   first run: it only records the marker).
2. Ruling 34, hidden window. A briefing is built only for a day that has
   none stored yet. Once today's morning briefing exists, moving the day
   start to a later hour of the same date builds nothing: the tick finds
   today's briefing already stored. That leaves three ways to get one:
   - do this between midnight and the day start, for example at 01:30 with
     the default 04:00;
   - do it on the first day Daymark is used, when no briefing is stored yet;
   - leave Daymark running overnight.
   1. In Settings, set Day starts at to the next hour (2) and save.
   2. Close the main window to the tray and keep Daymark running past that
      hour.
   3. Check that nothing pops up and no window appears. The log has "new
      briefing ready for ...".
   4. Open the window from the tray. The first screen is the briefing, with
      the previous day's completed tasks under Done.
3. Open window. Repeat item 2 on another night, but leave the window open
   on another section (Board, say). Past the hour, the window switches to the briefing on its own. It
   does not take the focus from the app you are in.
4. Dismiss goes to Today. Open the window from the tray again: it stays on
   Today.
5. Copy as Markdown, then paste into Notepad. The text starts with
   `# Briefing — YYYY-MM-DD` and has the same sections as the screen.
   "Copied" shows beside the button for about 2 s. No Windows notification
   appears.
6. Briefings in the sidebar lists the stored days, newest first. Click an
   older one: it shows.
7. Today, Wrap up day: the briefing screen shows "Wrap-up so far (not
   saved)" with what you finished today. Briefings still lists the same days
   as before.
8. `gh auth logout`, then restart Daymark and get a new briefing as in item
   2. Merged and Waiting on you say "GitHub unavailable". Log back in
   afterwards.
9. (release build, autostart) Sign out and back in to Windows after the day
   start. Daymark starts in the tray with no window. Open it from the tray:
   the briefing is the first screen.
10. Ruling 35, restart before the first open. Get a new briefing as in item
    2 with the window in the tray, but quit from the tray before opening it.
    Start Daymark again. Within a minute of startup the window switches to
    the briefing. With `--autostart`, it is instead the first screen of the
    first tray open. Open it once, quit and start again: it now stays on
    Today, and the briefing is under Briefings.
11. Minimized. Get a new briefing as in item 2, but minimize the main window
    to the taskbar instead of closing it to the tray.
    1. Past the hour, the window stays minimized and nothing flashes.
    2. Quit and restart, and the briefing is still offered (it was not marked
       seen). Alternatively, skip the restart and go on.
    3. Restore the window by clicking its taskbar button: it opens on the
       briefing. Try Win+D twice (show desktop, then back) as well: the
       restore that brings it back opens the briefing too. The log has
       "opening the briefing for ..." once per briefing.
    4. Repeat, restoring with tray Open instead: it opens on the briefing
       too.

### Icons

- The tray icon is readable at 100 % and 150 % scaling on both the light and
  the dark taskbar. At 100 %, 125 % and 150 % (16, 20 and 24 px) the tray
  shows the simplified small mark (sun disc and one wave): the sun and the
  wave are distinct and there is no grey halo or speckle around them. At
  200 % and above it shows the full mark.
- `daymark.exe` shows the icon in Explorer.
- The main window shows the icon in the taskbar and the title bar. The quick
  capture box has neither: it has no title bar and no taskbar button.

Icons are generated, not drawn, from two user-supplied sources that are never
edited. `cargo xtask icons` reads `assets/brand/daymark-mark.webp` (the full
mark on navy) and `assets/brand/daymark-mark-small.webp` (the simplified small
mark on a neutral white and grey background), makes each background
transparent, crops each to a padded square and writes
`assets/brand/daymark-mark-transparent.png`,
`assets/brand/daymark-mark-small-transparent.png`,
`crates/app/assets/icons/daymark.ico` (16, 20 and 24 px from the small mark;
32 to 256 px from the full mark), `tray-16.png` (small mark) and
`tray-32.png` (full mark). The outputs are committed; rerun it only when a
source mark changes. `cargo test -p xtask` checks that both backgrounds key
out (`background_becomes_transparent`,
`small_mark_background_becomes_transparent`).
