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

To be written.

## Hotkeys

To be written. Default quick capture: `Ctrl+Alt+Space`. If another program
already owns that combo, Daymark runs without a hotkey, says so in the main
window and the tray tooltip, and you can set another one in `settings.toml`
(for example `hotkey = "Ctrl+Alt+Shift+F12"`).

## Where data lives

- Data: `%APPDATA%\Daymark\daymark.redb`
- Settings: `%APPDATA%\Daymark\settings.toml`
- Logs: `%LOCALAPPDATA%\Daymark\logs\`

If `settings.toml` has a mistake, Daymark leaves the file as it is, runs on
the defaults and shows the error. Release builds start with Windows, in the
tray with no window (the `Daymark Desktop` entry under
`HKCU\...\CurrentVersion\Run`); set `autostart = false` to turn that off. If
you disable Daymark in Task Manager's Startup apps instead, it stays disabled.

## Development

See [CONTRIBUTING.md](CONTRIBUTING.md), [docs/architecture.md](docs/architecture.md)
and [docs/testing.md](docs/testing.md).
