# Architecture

Daymark is a Windows tray app in Rust and GPUI. Logic lives in library crates
with no GPUI dependency, so it can be tested fast and headless. The GPUI binary
is a thin shell.

## Crates

```
daymark/
  crates/
    core/      domain types + pure logic (rollover, briefing). No I/O.
               Takes a `Clock` trait for time.
    store/     redb-backed typed store, index tables, migrations.
    github/    `GitHubSource` trait + octocrab implementation + token
               discovery via `gh auth token`. Requests use octocrab's raw
               `_post`/`_get` so status and rate-limit headers stay visible;
               a 401 re-discovers the token once. Feature `fake` adds
               `FakeGitHub` for app tests.
    app/       GPUI binary (`daymark.exe`): windows, views, tray/hotkey
               thread, poller, autostart.
  xtask/       `cargo xtask icons`: regenerates the app icons.
  docs/        architecture, decisions, specs, testing
```

Dependency direction: `app -> {core, store, github}`, `store -> core`,
`github -> core`. `core` depends on nothing internal. A `gitscan` crate is
planned for v2 (see ADR 0004).

## Overview

```
 daymark-app (daymark.exe)
 +----------------------------------------------------------------------+
 | shell thread ("shell")              GPUI main thread                 |
 |   tray icon, tray menu,   ShellEvent  windows, views, models         |
 |   global hotkey, own      ----------> (a foreground task receives)   |
 |   message loop            async_channel  MainWindow, CaptureWindow,  |
 |                                          BoardModel, ...             |
 |                                              |  ^                    |
 |                                  Rt::run     |  | oneshot result     |
 |                                              v  |                    |
 |                       tokio runtime thread (2 workers)               |
 |                         Engine                                       |
 |                           |-- daymark-store   (redb, migrations)     |
 |                           |-- daymark-github  (GitHubSource:         |
 |                           |                    octocrab + `gh`)      |
 |                           `-- daymark-core    (types, rollover,      |
 |                                                briefing, Clock)      |
 +----------------------------------------------------------------------+
        |                    |                          |
   %APPDATA%\Daymark   %LOCALAPPDATA%\Daymark      api.github.com
   daymark.redb         logs\                        (read only)
   settings.toml
```

The GPUI main thread never blocks on I/O: views call the engine through
`Rt::run`, and the engine reaches the store and GitHub on the tokio runtime.
The shell thread only forwards events. `xtask` is a separate workspace member
for `cargo xtask icons` and is not part of the app.

## Threads and event flow

- **Main thread:** GPUI owns it and its Win32 message loop.
- **Shell thread:** a dedicated thread that creates the tray icon and the
  global hotkey manager and pumps its own message loop. Details below.
- **tokio runtime thread:** a 2-worker runtime on its own thread
  (`runtime.rs`). GPUI tasks hand work to it with `Rt::run`, which returns a
  future GPUI can await (a oneshot bridge). The engine, octocrab and the `gh`
  token lookup (`spawn_blocking`) all run there, never on the UI thread. A
  task that panics resolves to `Err(TaskFailed)` instead of panicking the UI
  thread; the tick and refresh loops log it and carry on.
- **Background tasks:** GitHub polling runs off the UI thread and posts results
  to the foreground.
- **Close-to-tray:** closing the main window hides it; tray "Quit" exits.

## Shell thread

Findings from the tray/hotkey spike (`spikes/tray-hotkey/FINDINGS.md`).

The tray icon (`tray-icon` 0.27), its menu and the global hotkey
(`global-hotkey` 0.10) are all created on one `std::thread` named "shell",
which runs a `GetMessageW` loop. Both crates need the creating thread to pump
messages. Handlers run inside `DispatchMessageW` on that thread, so they only
forward an event with `try_send` on an unbounded `async_channel`. A GPUI
foreground task receives the events and acts on them. Keypress to GPUI handler
took about 3 to 5 ms in a debug build.

- `TrayIcon` is `!Send`: keep it on the shell thread. Create the
  `GlobalHotKeyManager` on that thread too.
- Quit: the tray "Quit" event reaches the GPUI task, which posts `WM_QUIT` to
  the shell thread id. The loop exits, drops the tray icon (removing it),
  sends `Exited`, and GPUI then calls `cx.quit()`.
- The app must use `QuitMode::Explicit`: the Windows default quits when the
  last window closes.

### Close to tray

GPUI has no hide-window API on Windows. Intercept the close with
`Window::on_window_should_close`, return `false`, and hide with Win32
`ShowWindow(hwnd, SW_HIDE)` using the HWND from `raw_window_handle`. To show,
call `ShowWindow(hwnd, SW_SHOW)`, then `window.activate_window()` and
`window.refresh()`. Hide and show worked 5 of 5 times. Keep the HWND helper in
one place. `activate_window()` sends a synthetic Alt tap to get past the
foreground lock. The fallback (close the window, run with zero windows, reopen
from the tray) also works but costs about 265 ms per reopen in debug.

### Quick capture window

Pre-create it hidden at startup (about 260 ms, paid once) as a
`WindowKind::PopUp` with no titlebar, then show it on each hotkey press.
Pre-created, it was visible about 16 ms after the keypress at most; creating it
on demand took about 250 to 265 ms, which misses the 150 ms budget.

What the app does (`ui/capture.rs`, `window.rs`):

- `CaptureWindow::open_hidden` runs at startup. On Windows a `PopUp` window is
  `WS_EX_TOOLWINDOW | WS_EX_TOPMOST` with no caption: always on top, with no
  taskbar button and no Alt+Tab entry. `on_window_should_close` (Alt+F4)
  hides the box like Esc and returns `false`, so the window is never
  destroyed. If it is gone anyway, the next show creates it again.
- The hotkey (`ShellEvent::HotkeyCapture`) and tray Quick add
  (`ShellEvent::TrayQuickAdd`) both call `CaptureWindow::show`. Showing an open
  box only takes the focus back; the text stays.
- **Placement and foreground are Win32, not GPUI.** The first
  `activate_window()` on a window created hidden applies the placement stored
  at creation, which centres it on the primary monitor. So `show_popup` does
  it itself: it moves the hidden window to the work area of the monitor
  holding the previous foreground window (from the tray, the cursor's
  monitor), sized for that monitor's DPI, shows it topmost, then calls
  `SetForegroundWindow` and `SetFocus`. Windows lets a process take the
  foreground when it received the last input event. The hotkey (received by
  this process' shell thread) and a click in the tray menu both count, so
  this works from the GPUI thread. Only if it is refused does it fall back to
  GPUI's own trick: a synthetic Alt tap through `SendInput`, then ask again.
  No `AttachThreadInput`.
- **The Win32 calls run in a spawned task, outside any GPUI update.** They
  send size, DPI and activation messages synchronously, and GPUI handles
  those by updating the app, which is borrowed during an update (a resize
  there would be dropped with an error).
- **Focus goes back.** On show the box records the foreground window, unless
  it is invisible (after tray, Quick add it is the tray's hidden window), the
  box itself, the taskbar or tray overflow, or the desktop (`Progman`,
  `WorkerW`, which span the whole virtual screen and would say nothing about
  the monitor; the box then goes on the cursor's monitor). Enter and Esc hide
  the box and,
  if that window still exists, is visible and Windows did not already
  activate it, call `SetForegroundWindow` on it.
- **Clicking elsewhere works like Esc** (Ruling 31): the text is dropped, the
  day goes back to Today and the box hides; the focus stays where the user
  clicked. Without hiding, a topmost box would stay on screen. A kept draft
  is not an option: focusing the field neither selects the old text nor
  moves the caret, so a blind capture typed into it would be saved merged
  with the draft. Only a deactivation after the box has been active since it
  was shown counts.
- Enter adds through `Rt::run`, with `today()` (or `today() + 1` for Tomorrow)
  read inside the engine call. While the add is on its way, a second Enter
  and Esc are ignored, and a click elsewhere hides the box but leaves the
  text for the result. On success the box emits `TaskAdded` (`main.rs`
  reloads the main window's lists, hidden or not), then clears and hides,
  unless the field changed during the round trip: that text is a new task,
  so the box stays open with it. On an error the box keeps the text and the
  day, shows the reason, and comes back if a click had hidden it, so a failed
  add never looks saved.
- The Alt-tap fallback checks what `SendInput` returns and logs a warning if
  the input was blocked. The tap reaches the current foreground app, which
  may flash its menu bar before the box takes the foreground.
- Measured on the development machine (debug build, 150 % scaling, hotkey
  `Ctrl+Alt+Shift+F12` sent with `SendInput`): foreground 7.5 to 9 ms after
  the keypress (about 20 to 29 ms on the first show), the log reporting
  `foreground true, focused true, alt tap false` every time, and the keyboard
  back in the previous window after Esc.

### Hotkey registration can fail

On the spike machine, registering `Ctrl+Alt+Space` failed with
`HotKey already registered` because another program owns it. The app must keep
running when registration fails, show the failure (tray tooltip or Settings),
and let the user choose another combo.

### tokio and tests

- A GPUI task can await a `tokio::sync::oneshot` filled by a runtime on its
  own thread, and the UI stays responsive.
- `#[gpui::test]` works on Windows. Awaiting a real tokio runtime inside a test
  panics with `Parking forbidden` unless `cx.executor().allow_parking()` is
  called. Make the runtime handle (`Rt`) swappable: tokio in production, an
  inline or GPUI-executor implementation in tests.

`Rt` does this: `Rt::run` returns a boxed future, and the test-only
`Rt::inline()` runs the work on whichever executor awaits it. The UI tests use
it with an engine that has no GitHub source, because the merged-PR lookup's
`tokio::time::timeout` needs a real runtime.

## Startup

`main.rs` runs, in order: single instance, paths, logging, settings, store,
tokio runtime, engine (without GitHub), shell thread, then the GPUI app with
the main window. Problems found on the way (the settings file not used, the
hotkey not registered, the log file not opened, and later GitHub not
connected) go into a shared `Problems` entity that the main window shows. A failure to find the folders, open the store (for example
`Locked` or `NewerSchema`) or create the tray shows a small error window and
exits. For the store, `db_open_message` says what to do: for a damaged file
(`Corrupt`, `Codec`, `Db`), quit, move or rename the named file aside (or
restore a `daymark.redb.bak-vN` found next to it) and start again; for
`NewerSchema`, keep the file and install the newer build; for `Locked`, quit
the other Daymark. Once the UI is up, a GPUI task first runs `Engine::roll_over` (the
rollover part of the tick, which needs no GitHub) and reloads the task lists,
so Today shows yesterday's open tasks at once. It then builds `GitHubClient`
on the runtime's blocking pool (giving up after 20 s); on failure the `GhError` is kept for
the setup screen and the app runs without GitHub. Only then do the timers start: `Engine::tick` at once
and every 60 s, and the board refresh (`BoardModel::refresh`, which calls
`refresh_board`) at once and then again after `next_refresh_in(&snapshot)`.
While GitHub is not connected the board loop waits for "Try again" instead.
Starting the tick after discovery means a
briefing built at startup can include merged PRs; rollover having already
run does not hold it back, since the briefing trigger looks at the
`last_briefing_at` marker, not at what rollover moved.

In release builds, startup also calls `set_autostart(settings.autostart)`,
unless `settings.toml` could not be used: the defaults then in effect say
`autostart = true`, which is not the user's choice, so the Run value is left
as it is (`autostart::startup_autostart` makes that call). It
manages only the `Daymark Desktop` value under
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (through
`windows-registry`): enabled, it writes `"<exe>" --autostart` when the value is
missing or different; disabled, it deletes the value. It never touches
`Explorer\StartupApproved\Run`, where Task Manager records "Disabled", so a
Task Manager disable is respected. A launch with `--autostart` skips opening
the main window and starts in the tray; tray Open and a second launch still
show it. Debug builds never touch the registry.

### Single instance

The first instance creates the named mutex `Local\Daymark.SingleInstance`
and the auto-reset event `Local\Daymark.ShowWindow`. A second launch finds the
mutex taken, calls `AllowSetForegroundWindow(ASFW_ANY)`, opens or creates the
event with `CreateEventW`, sets it and exits. A small watcher thread in the
first instance waits on the event and sends `ShellEvent::TrayOpen`, so a
second launch shows the main window the same way the tray does. An auto-reset
event stays set until someone waits, and a second launch that had to create
the event keeps it open for 3 s, so a launch during the first instance's
startup is not lost.

### Shell thread interface

`spawn_shell(hotkey, tx)` starts the thread and waits until the tray exists.
Only a tray failure is an error. An unparseable hotkey falls back to
`Ctrl+Alt+Space`; a registration failure (including the fallback's) leaves the
app without a hotkey. Either way the reason is kept in app state for the
Settings view, and the tray tooltip gets a second line, "No hotkey active".
The shell thread composes the tooltip from the text the UI sets and the hotkey
state, so later `set_tooltip` calls cannot drop that note.
`set_tooltip` and `request_hotkey` queue a command and post a `WM_APP` thread
message to wake the loop. The loop drains the queue after every message, since
the tray menu's modal loop drops thread messages. `request_hotkey` returns a
`HotkeyReply` at once; `HotkeyReply::wait` blocks for at most 2 s (otherwise
`Err("shell thread busy")`, though the change may still land later), and the
app only calls it on the runtime's blocking pool, never on the UI thread. The
shell thread registers the new combo before unregistering the old one, so a
failure keeps the old hotkey. On Quit the UI
calls `ShellHandle::shutdown`, which posts `WM_QUIT` and joins the thread, so
the tray icon is gone before `cx.quit()`.

### Settings file

`settings_file.rs` loads `settings.toml`. A missing file is created with the
defaults. A file that fails to parse or validate is left untouched: the app
runs on defaults and keeps the `SettingsError` for the Settings view. Saving
writes `settings.toml.tmp`, syncs it and renames it over the old file.

### Logging

A daily rolling file `daymark.<date>.log` under `%LOCALAPPDATA%\Daymark\logs`
(14 files kept), written through a non-blocking writer. The filter is fixed:
Daymark's crates at `info`, other crates at `warn`, and `hyper`, `h2`,
`http`, `reqwest`, `octocrab`, `rustls` and `tower` off at every level, since
their debug output can include request headers and the `Authorization`
header carries the token. A panic hook writes panics to the log, as release
builds have no console.

### Icons

`cargo xtask icons` (the `xtask` workspace member) turns the two brand marks
into the committed icon files. For the full mark,
`assets/brand/daymark-mark.webp`, it maps each pixel's colour distance from
the navy `#010614` to alpha (so the glow fades out) and un-blends the colour
from the navy. The simplified small mark, `assets/brand/daymark-mark-small.webp`,
sits on neutral white and grey noise, so its alpha comes from chroma
(max - min channel, a smooth ramp from 40 to 140): the saturated sun and wave
stay and the neutral background goes. Edge pixels have the grey removed and
are rescaled to the fill's chroma, so no grey halo remains. Both are cropped to
a padded square and resized with premultiplied alpha. Icons of 24 px and
below (16, 20 and 24 px in the `.ico`, and `tray-16.png`) come from the small
mark, where the full mark's rays and check mark would vanish; 32 px and up
come from the full mark. `crates/app/build.rs` embeds
`daymark.ico` as resource 1, which gpui-pre-windows loads for its windows,
plus the "Daymark Desktop" version info. The tray loads that same icon
resource at the `SM_CXSMICON` size, so Windows picks the DPI-matched entry
(the small mark at 16 to 24 px, the full mark from 32 px). The process is per-
monitor DPI aware through gpui's manifest, so the metric is real. If the
resource cannot be loaded (some test builds), it falls back to `tray-16.png`
up to 24 px and `tray-32.png` above.

## Main window

`crates/app/src/ui/` holds the views. `MainWindow` is the window's root view
(inside gpui-component's `Root`): a sidebar with Today, Upcoming, Board,
Briefings and Settings, and the chosen section beside it
(`MainWindow::show_section(Section)`). Closing the window hides it to the
tray; `MainWindow::new` installs that close handler.

- **No engine calls on the UI thread.** Every read and write goes through
  `Rt::run`. `TasksView` runs each change as "mutate, then read a fresh
  snapshot" in one round trip, under a `tokio::sync::Mutex` that also numbers
  the round trips. The snapshot from a later round trip reflects every earlier
  change, and an older snapshot never replaces a newer one on screen. An
  `Err(TaskFailed)` or engine error is logged and shown as a line above the
  list; the app carries on.
- **Re-reads.** The lists re-read after each change, after each day tick (the
  tick loop in `main.rs` calls `MainWindow::reload_tasks`), after a Settings
  save (the day start can move today) and after a quick capture add
  (`TaskAdded`, even while the window is hidden).
- **Which day is today.** `Engine::today()` is
  `max(app_day(now, day_start), last_rollover_day)`. Moving the day start
  later can put `app_day` back a day, but the store already rolled over to the
  later day and ignores a rollover that goes backwards, so without the `max`
  new tasks would land on a day that never rolls over again. The add field
  reads `today()` inside the engine call, not from the last snapshot.
- **Today** lists today's `Open` tasks in store position order, with an add
  field on top and a collapsible Done today (`Done` tasks) below. `Dropped`
  tasks are hidden everywhere. **Upcoming** lists the next 7 days under day
  headers, with `Open` and `Done` tasks, then a **Later** group with every
  `Open` task after that (`Engine::later`), in date order, each row showing
  its date.
- **Rows** (`task_row.rs`) are rebuilt every frame and hold no state. The
  rename, notes and link editors live in `TasksView`, keyed by task id.
  Renaming calls `Engine::rename_task` and saving notes and link calls
  `Engine::set_details`; each changes the stored task through
  `Store::update_task_with`, which reads and writes it in one write
  transaction and sets only its own fields, so an edit never brings back a
  value from an old snapshot, even when the day tick's rollover commits
  between the view's read and the save. Only `http` and `https` links are handed to the shell.
- **Reorder** uses GPUI's own drag and drop (`on_drag`, `drag_over`,
  `on_drop`). Dropping a row on another row calls
  `move_task(id, target.day, target.position)` with the target's store
  position (which counts hidden done and dropped tasks), so the row lands
  beside its target. Dropping on an Upcoming day header moves the task to the
  end of that day. The row menu (gpui-component `DropdownMenu`) has Move to
  tomorrow, Pick day... and Drop. Pick day opens the row's details, which hold
  a gpui-component `DatePicker` ("Move to") with past days disabled; picking a
  date moves the task to the end of that day. `move_to_day` refuses a past
  day with a message.
- **Settings** (`settings_view.rs`) edits every `Settings` field. Watched
  repos are one per line as `owner/name[@branch][: workflow, workflow]`, which
  round-trips all three fields. Saving validates the form the same way loading
  does, then: a changed hotkey goes to the shell thread first, and on any error
  (including "busy") the old hotkey stays in the file and the form and the
  reason is shown; on the first save after a malformed `settings.toml`, that
  file is copied to `settings.toml.bak` (a failed copy aborts the save); the
  file is written atomically; the shared `RwLock<Settings>` is updated, so the
  day start applies from the next tick; a changed poll interval or watched
  list wakes the board loop (`UiDeps::wake_board`, a `tokio::sync::Notify`)
  so it refreshes now, but still waits out a GitHub rate limit
  (`Engine::backoff_left`); a changed autostart flag goes to `set_autostart`
  (debug builds skip it and say so). The hotkey is also sent again, unchanged,
  when it is not known to be registered (it failed at startup, or the last
  change came back "busy"). After "busy" the hint under the field says the
  hotkey is unconfirmed (the old or the new one may be active) until a later
  save or a restart settles it. Hotkey and autostart go through a
  `SystemHooks` trait, so tests use a fake.
- **Board** (`board.rs`). `BoardModel` is a GPUI entity, created at startup
  and held in `AppState` and `UiDeps`. It holds the snapshot on screen,
  starting with the cache (`Engine::cached_board`) so the board shows before
  the first refresh.
  - **Refresh.** Every refresh goes through `BoardModel::refresh`: the poll
    loop's, the Refresh button's and "Try again"'s. It runs
    `Engine::refresh_board` on the runtime, and the oneshot it returns gets
    the snapshot now on screen. A refresh asked for while one runs joins it
    instead of calling GitHub again. The exception is the poll loop after a
    settings save, which calls `BoardModel::refresh_after_current`: the
    running refresh may have read the old watched list, so a new refresh
    queues behind it, and every request made meanwhile shares that one. A store failure leaves the old snapshot
    up with an error line. GitHub failures come back per section, and an
    all-failed refresh returns the cache.
  - **The view.** `BoardView` draws Waiting on you, Your PRs and Deploys. A
    section that failed shows its message instead of rows. The header shows
    "Updated N min ago" from `fetched_at`.
  - **Deploys.** There is one row per watched workflow. The row shows the
    latest run. Up to 4 earlier runs show as dots (✓ / ✗ / ● / –), from the
    5 runs the engine fetches. Notes take the place of rows in these cases:
    - nothing is watched: "Add repos to watch in Settings";
    - a watched repo fails `RepoRef::parse`: "Invalid repo 'x' in
      Settings", one note per bad repo (the engine skips it, so it would
      never get runs);
    - no repo has workflow files;
    - no runs are loaded yet.
  - **Rate limits.** "Rate limited — next refresh HH:MM" shows only while
    `rate_limited_until` is still in the future. An all-failed refresh can
    hand back a reset time already past, and that does not count. Refresh is
    off while a refresh runs, while a limit is in force, or while startup is
    still asking `gh` for a token (`BoardModel::set_connecting`, set by
    `start_engine` around discovery). In that last case the header says
    "Connecting to GitHub…". A 30 s GPUI timer
    re-renders the view, so the age moves on and Refresh comes back when the
    limit ends. HH:MM is in the engine clock's time zone.
  - **Opening rows.** Rows open their URL with `cx.open_url`, but only
    `http`/`https` URLs (`ui::is_web_link`, shared with Today's links).
  - **Tooltip and badge.** The tray tooltip (`Daymark — N waiting · M
    failing`, set through `ShellHandle::set_tooltip` by an observer in
    `main.rs`) and the sidebar badge (N) are pure functions of the model's
    snapshot, so they always match the board on screen. N counts Waiting on
    you and M counts own PRs with failing CI. A failed section counts 0.
    While GitHub is not connected, the setup screen shows no section, so the
    counts are unknown: the tooltip reads `Daymark — GitHub not connected`
    and there is no badge.
- **GitHub setup** (`gh_setup.rs`). While `Problems::github` (a `GhError`)
  is set, Board shows the setup screen instead of the board.
  - **What it says.** For `GhMissing`: "Install GitHub CLI: winget install
    GitHub.cli". For `NotLoggedIn`: "Run: gh auth login". For any other
    error: the error itself.
  - **Try again.** It runs `connect_github`, the function startup uses too:
    the `UiDeps::connect_gh` connector on the blocking pool
    (`Rt::run_blocking`, 20 s limit). While it runs the button is disabled
    and shows a spinner.
  - **On success.** `Engine::set_github` runs on the runtime, the problem
    clears, the board refreshes, and `wake_board` resumes the poll loop.
  - **On failure.** The new error replaces the old one.
- **Briefings** (`briefing.rs`). `BriefingView` shows one briefing beside
  the stored days (`Engine::briefing_days`, newest first). Picking a day
  loads it with `Engine::briefing`. Loads and the wrap-up are numbered, so a
  slow earlier load never replaces a later choice.
  - **Sections.** `sections(&Briefing)` mirrors `briefing_markdown` section
    by section: Done, Merged, Carried over (`title (×N)`), Today, and Waiting
    on you. "GitHub unavailable" shows for Merged when `merged` is `None`. It
    shows for Waiting on you only when both `waiting_count` and `failing_prs`
    are `None` (Ruling 9); otherwise the known figures show. A unit test turns
    the sections back into Markdown and compares that with
    `briefing_markdown` for full, no-GitHub, half-known and empty briefings.
  - **Copy as Markdown.** It writes exactly `briefing_markdown(&b)` with
    `cx.write_to_clipboard`, then shows "Copied" for 2 s. There is no
    notification. **Dismiss** emits `BriefingDismissed`, and the main window
    clears the inbox and goes to Today.
  - **Wrap up day.** The button in Today's header emits `WrapUpRequested`.
    The main window runs `Engine::wrap_up` through `Rt::run` and shows the
    result as "Wrap-up so far (not saved)". The wrap-up is never stored.
  - **Errors.** A stored briefing that does not decode (`StoreError::Codec`)
    shows its error in place of the briefing, and the list stays. The
    store's `briefing_days` fails the whole list on one key that is not a
    date. That error shows where the list would be; the store is unchanged.
  - **A new day's briefing (Ruling 34).** The day tick never shows or raises
    the window: no notification noise, and no synthetic Alt tap from
    `activate_window`. `Some(briefing)` from `Engine::tick` goes into
    `BriefingInbox`, a GPUI entity held in `AppState` and `UiDeps`. The inbox
    also records whether the main window is on screen: `show_main` (tray
    Open, a second launch, a normal startup) marks it visible, and the
    close-to-tray handler marks it hidden. `MainWindow` observes the inbox.
    Once the window is visible with a briefing waiting, it takes the briefing
    and switches to Briefings. An open window switches at once. A hidden one
    switches the next time it is shown. After a login start, the window is
    created on the first open and switches then.
  - **Minimized counts as hidden.** `MainWindow::take_briefing` also checks
    Win32 `IsIconic` (`window::is_minimized`) and leaves the briefing waiting,
    unseen, while the window is minimized. Restoring from the taskbar does not
    go through `show_main`. Two hooks call `take_briefing` again instead:
    `observe_window_activation`, and `observe_window_visibility`. GPUI on
    Windows reports visibility as `IsWindowVisible && !IsIconic`, deferred
    until after `WM_SIZE`. Windows can send `WM_ACTIVATE` while the window is
    still iconic, and the visibility report then catches the end of the
    restore. Tray Open on a minimized window restores it
    (`show_window` uses `SW_RESTORE`) and takes the briefing through the
    inbox as usual.
  - **Across restarts (Ruling 35).** Opening a briefing from the inbox
    (`MainWindow::take_briefing`) records its day as seen, through
    `Engine::mark_briefing_seen` on the runtime. The record is the store's
    `briefing_seen` meta key, a postcard `Date` stored like
    `last_briefing_at`. It is absent in older files, which reads as never
    seen, so there is no schema change. After a run's first tick, if that
    tick built nothing, main.rs calls `BriefingInbox::restore_unseen`. That
    reads `Engine::unseen_briefing_today` (today's stored briefing, unless
    today is the seen day) and puts it in the inbox if nothing is waiting
    there. Older days are never offered. A briefing built while in the tray
    therefore stays the first screen even if Daymark restarts before the
    window is opened. Dismiss needs no record of its own, because every inbox
    briefing goes through `take_briefing`.
- **Poll loop while disconnected.** While the engine has no GitHub source,
  the poll loop in `main.rs` does not call `refresh_board` and logs nothing.
  It waits on `wake_board`. A settings save also wakes it; it finds GitHub
  still missing and waits again.
- **Theme.** `apply_theme` follows the Windows light/dark setting
  (`Theme::sync_system_appearance`) and re-runs on every appearance change.
  The brand accent `#FE8604` is the primary colour (buttons, switches, focus
  ring, active sidebar item) in both modes, with navy `#010614` text on it;
  the dark mode background uses `#0A0E1C` and the sidebar navy. Switching mode
  reloads the stock theme, so the overrides are applied again afterwards.

## Files on disk

- Data: `%APPDATA%\Daymark\daymark.redb`
- Settings: `%APPDATA%\Daymark\settings.toml`
- Logs: `%LOCALAPPDATA%\Daymark\logs\`

`AppPaths::from_env` picks these. When `DAYMARK_DATA_DIR` is set and not
empty, all three move under that one folder (`<dir>\daymark.redb`,
`<dir>\settings.toml`, `<dir>\logs\`) for manual testing; the mapping is a
pure function (`AppPaths::resolve`) tested without touching the real
environment. The single-instance lock and the Run entry are per user either
way.

## Decisions

See `docs/decisions/` for the ADRs.

## Store

`daymark-store` keeps everything in one redb file with postcard-encoded values.
The schema version lives in the `meta` table (`schema_version`). On open, a
file with an older version is copied to `daymark.redb.bak-v<old>` beside it,
then numbered migrations run, each in its own transaction that also records the
new version. A newer-than-supported file is refused untouched
(`StoreError::NewerSchema`). A second open of a live file returns
`StoreError::Locked`. The `tasks_by_day` index key is
`(yyyymmdd: i32, position: u32, task id bytes)`, so it iterates in
(day, position, id) order.

Every task write updates the `tasks` row and its `tasks_by_day` entry in one
transaction. `move_task` renumbers both affected days so positions stay
contiguous. `update_task_with(id, f)` is the read-modify-write form: it loads
the row, runs `f` on it and writes it back with its index entry inside one
write transaction, so `f` always sees the committed row (rollover cannot slip
in between); if `f` fails nothing is written. The engine's complete, reopen,
drop, edit, rename and set-details operations all go through it.
`Engine::move_task` refuses a day before `Engine::today()`
(`EngineError::PastDay`), so a drop from a list loaded before rollover cannot
put a task on yesterday. `apply_rollover(today)` runs in a single write transaction: it
reads `last_rollover_day` from `meta`, returns `AlreadyDone` if that is
`>= today` (also covers a clock that moved backwards), otherwise carries open
tasks from earlier days onto `today` (via `daymark_core::rollover`) and records
`today`, all or nothing.

## Engine

`daymark-app`'s `engine` module is the orchestration layer. It has no GPUI
code and takes its store, GitHub source, clock and settings as arguments, so it
is tested headless with a temp store, `FakeClock` and `FakeGitHub`.

`Engine::tick` is what the app's timer calls (once GitHub discovery has
answered at startup, then every 60 s; there is no wake hook, so after sleep
the next 60 s tick catches up). It holds a mutex for its whole body, so
overlapping ticks run one at a time. Each tick runs `apply_rollover(today)`,
which is a no-op after the first call of an app day. `Engine::roll_over` runs
just that step under the same mutex; startup calls it before discovery. Then:

- No `last_briefing_at` marker yet (very first run): record it, return `None`.
- Marker on an earlier app day than today and no briefing stored for today:
  build the briefing (window `[marker, now)`), store it, move the marker, return
  `Some`. The trigger does not depend on how many tasks rollover moved, and a
  crash between rollover and `put_briefing` is repaired by the next tick.
- Otherwise `None` (same app day, before the day start, or a clock that moved
  backwards).

The merged-PR lookup has a 15 s timeout; on timeout, error or no GitHub client
the briefing's `merged` is `None`. The board comes from the cache, not a fresh
fetch. `wrap_up` builds the same briefing for `Engine::today()` (the day Today
shows) without storing it. Its window runs from that day's start hour to now;
if the day start was moved past the current hour, it runs instead from when
that day's morning briefing was built, or from midnight if there is none.

`refresh_board` fetches waiting items, own PRs and one `workflow_runs` call per
watched repo and workflow, with the three sections running concurrently and
failing independently. If every section fails, the cache is kept and returned.
A rate-limit error sets `rate_limited_until` (the latest `reset_at`, or now plus
60 s without one); `next_refresh_in` returns the poll interval or the time left
until then, whichever is longer, and the app's poll timer uses it. Until that
time has passed, `refresh_board` makes no GitHub call at all, whoever calls it
(the poll timer, a settings-save wake, the Refresh button). It returns the
cache, or with no cache a snapshot carrying the rate-limit message, with
`rate_limited_until` set to the reset. The poll loop therefore keeps no backoff
of its own.
