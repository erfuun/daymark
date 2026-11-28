![Daymark](assets/brand/daymark-wordmark.webp)

# Daymark

**Own your day.**

Daymark is a Windows tray app for the day's tasks, a morning briefing and a
GitHub board. It runs on Windows 11 and sits in the tray; nothing is ever
written to GitHub.

## Install

1. Download `Daymark-Desktop-<version>-windows-x64.zip` from the project's
   GitHub Releases page (for example `Daymark-Desktop-0.1.0-windows-x64.zip`).
   The `.sha256` file beside it holds its checksum: in PowerShell,
   `(Get-FileHash Daymark-Desktop-0.1.0-windows-x64.zip).Hash` should match
   it (case aside).
2. Unzip it anywhere you like. It holds `daymark.exe`, this README and the
   license. There is no installer.
3. Run `daymark.exe`. A tray icon appears (it may be in the ^ overflow) and
   the main window opens.

Keep `daymark.exe` where it is once you have run it: Start with Windows
(on by default) records its path. If you move the file, run it once from
the new place and it updates the entry.

## First run (gh login)

Daymark reads GitHub through the GitHub CLI's login. It never asks for a
token: it asks `gh auth token` for one at startup and keeps it in memory only.
Nothing is ever written to GitHub.

1. Install the GitHub CLI: `winget install GitHub.cli`.
2. Sign in to GitHub.com: `gh auth login`.
3. Start Daymark and open **Board**.

If `gh` is missing or not signed in, the Board says what to run instead of
showing the board. Run it in a terminal, then choose **Try again**. You do not
need to restart Daymark.

## Daily use

### Tasks

![The Today view](docs/images/today.png)

- **Today** lists today's open tasks. Type in the field at the top and press
  Enter to add one. Tick the checkbox to finish a task; it moves to **Done
  today** below, and un-ticking it brings it back.
- Double-click a title to rename it (Enter saves, Escape cancels). The ▸ arrow
  opens notes and a link; **Open link** opens it in the browser.
- The ⋯ menu moves a task to tomorrow, opens a calendar to pick any day from
  today on (**Pick day...**), or drops it. Drag a row onto another to reorder.
- Open tasks left at the end of a day move to the next day at the day start
  (04:00 by default) and get a `↻N` badge, N being how many times they moved.
- **Upcoming** shows the next 7 days, then **Later** with every open task
  further out, each with its date. Drag a task onto a day's header to move it
  there.
- **Settings** changes the hotkey, the day start, the GitHub poll interval,
  the watched repositories and Start with Windows, without a restart. A new
  poll interval or watched repo refreshes the board straight away, unless
  GitHub has asked Daymark to wait.

### Quick capture

Press `Ctrl+Alt+Space` anywhere, or pick **Quick add** in the tray menu. A
small box opens on top of everything, ready for typing.

- **Enter** adds the task to the chosen day (Today, or Tomorrow after Tab)
  and closes the box. The keyboard goes back to the app you were in.
- **Tab** switches between **Today** and **Tomorrow**; the label beside the
  field shows which.
- **Esc** closes the box without adding anything.
- Clicking somewhere else closes the box without adding anything, like Esc.
  The next open always starts empty, on Today.

To change the hotkey, open Settings, type a new combo in **Quick-capture hotkey** (for
example `Ctrl+Alt+Shift+F12`) and save. It works at once.

### Morning briefing & wrap-up

From the second day you use it, Daymark builds a briefing when a new day
starts: at the day start (04:00 by default) if it is running, or when it next
starts. The briefing covers everything since the previous one:

- **Done**: tasks you finished.
- **Merged**: your pull requests that merged.
- **Carried over**: open tasks moved onto today, with how many times each
  has moved (`×N`).
- **Today**: today's open tasks.
- **Waiting on you**: how many items wait on you, and how many of your PRs
  are failing CI.

Daymark never pops up for it. If the window is open, it switches to the
briefing. If the window is in the tray or minimized, the briefing is the
first thing you see the next time you open or restore it, even if Daymark
restarted in between.

- **Dismiss** goes to Today.
- **Copy as Markdown** puts the briefing on the clipboard as Markdown and
  says "Copied".
- **Briefings** in the sidebar lists past briefings, newest first. Click
  one to read it.
- **Wrap up day**, at the top of Today, shows the same summary for today so
  far. It is labelled "Wrap-up so far (not saved)" and is not kept; Copy as
  Markdown works on it too.

If GitHub cannot be reached when the briefing is built, the briefing still
appears, built from your tasks. Merged, and Waiting on you when nothing
about it is known, say "GitHub unavailable". A past briefing that cannot be
read shows an error in its place, and the list stays.

### GitHub board

- **Waiting on you**: open pull requests that ask for your review, and open
  issues and pull requests assigned to you.
- **Your PRs**: your open pull requests. Each row shows its CI state (✓
  passing, ✗ failing, ● running, – no checks), its review state, and Draft
  or Conflicts when they apply.
- **Deploys**: one row per watched workflow (see below). The row shows the
  latest run's status, branch and time. Up to four small marks after it
  show the runs before that, newest first: ✓ succeeded, ✗ failed,
  ● running, – anything else.

Click a row to open it on GitHub. The header says when the board was last
updated. **Refresh** updates it now, and the board also refreshes on its own
every poll interval (3 minutes by default, set in Settings).

- **Offline:** the last board stays on screen with its age.
- **A section fails** (for example, an organisation needs SSO): its error
  shows in place of its rows, and the other sections still show.
- **Rate limited:** the header says `Rate limited — next refresh HH:MM`.
  Refresh stays off until then, and Daymark makes no GitHub calls before
  that time, whatever asks for a refresh.
- **Starting up:** until Daymark has asked `gh` for the login, the header
  says "Connecting to GitHub…" and Refresh waits. The cached board shows
  meanwhile.

The tray tooltip reads `Daymark — N waiting · M failing`:
- N is the count in Waiting on you.
- M is the number of your PRs whose CI is failing.
- A section that failed counts as 0.
- While GitHub is not connected it reads `Daymark — GitHub not connected`.

The sidebar's Board entry shows N.

### Watching deploy workflows

List each repository and the workflow files to watch. In Settings, put one
per line, as `owner/name@main: deploy.yml`. In `settings.toml`, it looks like
this:

```toml
[[watched]]
repo = "owner/name"
workflows = ["deploy.yml"]
branch = "main"
```

`workflows` are workflow file names from `.github/workflows/`; a repository
with none listed shows no rows. `branch` is optional; leave it out to see runs
on every branch. Spaces around `owner` and `name` are ignored. With nothing watched,
Deploys says "Add repos to watch in Settings". A repository that is not
written as `owner/name` is named there ("Invalid repo 'x' in Settings"). Saving the list in Settings
refreshes the board straight away.

### Settings

Open **Settings** in the sidebar. Changes apply when you save, without a
restart.

- **Quick-capture hotkey**: default `Ctrl+Alt+Space` (see Hotkeys below).
- **Day start**: the hour a new day begins, 0 to 23. Default 4, which is
  04:00 local time. Rollover and the briefing follow it.
- **GitHub poll interval**: seconds between board refreshes. Default 180,
  minimum 60.
- **Watched repositories**: the deploy workflows to show (see above).
- **Start with Windows**: on by default in release builds.

The same values live in `settings.toml` (see Where data lives).

## Hotkeys

Default quick capture: `Ctrl+Alt+Space`. If another program already owns that
combo, Daymark runs without a hotkey and says so in Settings and the tray
tooltip. Pick another one in Settings (for example `Ctrl+Alt+Shift+F12`); it
works at once. Tray → Quick add opens the box even without a hotkey.

## Where data lives

- Data: `%APPDATA%\Daymark\daymark.redb`
- Settings: `%APPDATA%\Daymark\settings.toml`
- Logs: `%LOCALAPPDATA%\Daymark\logs\`

Set the environment variable `DAYMARK_DATA_DIR` to a folder to keep
everything there instead: the database and `settings.toml` in that folder and
the logs in its `logs` subfolder. It is meant for trying things out without
touching your real tasks. Empty or unset means the folders above.

If `settings.toml` has a mistake, Daymark leaves the file as it is, runs on
the defaults and shows the error in Settings. It leaves Start with Windows as
it was until the file is fixed or saved from Settings. The first save from
Settings copies the broken file to `settings.toml.bak` first. Release builds start with
Windows, in the tray with no window (the `Daymark Desktop` entry under
`HKCU\...\CurrentVersion\Run`); turn off Start with Windows in Settings (or
set `autostart = false`) to stop that. If
you disable Daymark in Task Manager's Startup apps instead, it stays disabled.

## Uninstall

1. In Settings, turn off **Start with Windows**.
2. Right-click the tray icon and choose **Quit**.
3. Delete the folders Daymark made:
   - `%APPDATA%\Daymark` (your tasks, briefings and `settings.toml`)
   - `%LOCALAPPDATA%\Daymark` (the logs)
4. Delete `daymark.exe`.

Deleting `%APPDATA%\Daymark` removes your tasks for good.

## Development

See [CONTRIBUTING.md](CONTRIBUTING.md), [docs/architecture.md](docs/architecture.md)
and [docs/testing.md](docs/testing.md).

## License

Daymark is released under the [MIT License](LICENSE).
