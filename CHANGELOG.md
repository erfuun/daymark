# Changelog

All notable changes are recorded here, newest first.

## 0.1.0 — 2026-11-29

First release of Daymark Desktop, a Windows tray app. Own your day.

- **Tasks.** Today, Upcoming and Later views. Add, rename, add notes and a
  link, finish, move to tomorrow or any later day, drop and drag to reorder.
  Open tasks left at the end of a day roll over to the next one and show how
  many times they moved.
- **Quick capture.** A global hotkey (`Ctrl+Alt+Space` by default) or the
  tray menu opens a small box that adds a task to Today or Tomorrow and
  gives the keyboard back to the app you were in.
- **GitHub board.** Pull requests waiting on you, your own pull requests with
  CI and review state, and the latest runs of the deploy workflows you watch.
  It uses your `gh` login, refreshes on its own, keeps the last board while
  offline and honours GitHub rate limits. The tray tooltip and sidebar show
  how many items wait on you and how many of your PRs are failing.
- **Briefing and wrap-up.** A briefing of what you finished, what merged,
  what carried over and what waits on you, built when a new day starts. It is
  waiting for you the next time you open the window, and past briefings are
  kept. **Wrap up day** shows today so far. Both copy as Markdown.
- **Tray, autostart and settings.** Closing the window keeps Daymark in the
  tray; a second launch brings the window back. Starts with Windows
  (respecting Task Manager's Startup apps). Settings cover the hotkey, day
  start, poll interval, watched repositories and autostart.

### Known limitations

- The board's rate-limit wait is kept in memory only. Restarting Daymark
  forgets it, so the first refresh after a restart may run into the limit
  again.
- The tray icon size is chosen at startup. Moving the app to a display with
  different scaling keeps the old size until the next start.
- Search results are limited to one page of 50: Waiting on you and Your PRs
  each show at most 50 items.
