![Daymark](assets/brand/daymark-wordmark.webp)

# Daymark

**Own your day.**

Daymark is a Windows tray app for the day's tasks, a morning briefing and a
GitHub board. This README is a skeleton; later tasks fill in each section.

## Install

To be written.

## First run

To be written. Daymark reuses the GitHub CLI login (`gh auth login`).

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

- **Enter** adds the task to today and closes the box. The keyboard goes back
  to the app you were in.
- **Tab** switches between **Today** and **Tomorrow**; the label beside the
  field shows which.
- **Esc** closes the box without adding anything.
- Clicking somewhere else closes the box without adding anything, like Esc.
  The next open always starts empty, on Today.

To change the hotkey, open Settings, type a new combo in **Quick-capture hotkey** (for
example `Ctrl+Alt+Shift+F12`) and save. It works at once.

## Hotkeys

Default quick capture: `Ctrl+Alt+Space`. If another program already owns that
combo, Daymark runs without a hotkey and says so in Settings and the tray
tooltip. Pick another one in Settings (for example `Ctrl+Alt+Shift+F12`); it
works at once. Tray → Quick add opens the box even without a hotkey.

## Where data lives

- Data: `%APPDATA%\Daymark\daymark.redb`
- Settings: `%APPDATA%\Daymark\settings.toml`
- Logs: `%LOCALAPPDATA%\Daymark\logs\`

If `settings.toml` has a mistake, Daymark leaves the file as it is, runs on
the defaults and shows the error in Settings. The first save from Settings
copies the broken file to `settings.toml.bak` first. Release builds start with
Windows, in the tray with no window (the `Daymark Desktop` entry under
`HKCU\...\CurrentVersion\Run`); turn off Start with Windows in Settings (or
set `autostart = false`) to stop that. If
you disable Daymark in Task Manager's Startup apps instead, it stays disabled.

## Development

See [CONTRIBUTING.md](CONTRIBUTING.md), [docs/architecture.md](docs/architecture.md)
and [docs/testing.md](docs/testing.md).
