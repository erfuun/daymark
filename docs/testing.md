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

Committed `.redb` fixture databases live under `crates/store/tests/fixtures/`,
one per past schema version. The rule: **every schema bump adds a `vN.redb`
fixture and a test that opens it.** Postcard is not self-describing, so a
fixture is the only thing that catches an accidental change to a stored type.

`v1.redb` is produced by the ignored test `generate_fixture_v1`. It holds one
task plus `last_rollover_day` (no briefing yet: that API arrives with Task 8).
The test refuses to overwrite an existing fixture unless
`DAYMARK_REGEN_FIXTURE=1`, so a stray `--ignored` run cannot change a frozen
file:

```powershell
$env:DAYMARK_REGEN_FIXTURE = "1"; cargo test -p daymark-store -- --ignored generate_fixture_v1
```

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
fast and `daymark-github` needs no delay option.

## App shell tests

The shell's pure parts are unit-tested in `crates/app`: settings file load and
save (`settings_file`), paths (`paths`), the log filter (`logging`, which
asserts the HTTP crates stay off at every level), hotkey parsing with its
fallback and the tray tooltip (`shell`), the Run-value decision and the
`--autostart` flag (`autostart`), the tokio bridge including a panicking task
(`runtime`) and the
single-instance mutex and show-window event (`single_instance`, with
test-only object names so a running Daymark is not disturbed). Nothing in the
suite creates a tray icon, registers a hotkey or touches the registry.

The icon generator has its own test: `cargo test -p xtask` checks that the
background of the brand mark becomes transparent and the sun stays opaque.

## Manual tray and hotkey checklist

Tray, hotkey and window behaviour is OS-level and is checked by hand. Run
`cargo run -p daymark-app` (debug) unless an item says release. Only one
Daymark runs at a time, and debug and release builds share the lock, so quit
one before starting the other.

`Ctrl+Alt+Space` is taken by another program on the development machine. If
the main window says "No quick-capture hotkey", set another combo first, for
example `hotkey = "Ctrl+Alt+Shift+F12"` in `%APPDATA%\Daymark\settings.toml`,
and restart.

1. Launch. The tray icon appears (it may be in the ^ overflow), and hovering
   it shows "Daymark". When no hotkey is active, the tooltip has a second line,
   "No hotkey active".
2. Close the main window with X. It disappears from the screen and the
   taskbar, and `daymark.exe` is still running in Task Manager. Tray, right
   click, Open: the window comes back. A left click on the tray icon does the
   same.
3. Launch a second copy. The first window comes to the front and the second
   process exits.
4. With the window hidden, press the hotkey. The log has a line
   `shell event: HotkeyCapture` (the capture window comes later). Tray, Quick
   add logs `shell event: TrayQuickAdd`.
5. Tray, Quit. The process exits and the tray icon disappears without a
   mouse-over.
6. (release build) The value `Daymark Desktop` appears under
   `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, holding the quoted
   path of `daymark.exe` followed by `--autostart`. Debug builds never write
   it. Disable Daymark in Task Manager's Startup apps, quit and relaunch: it
   stays disabled (Daymark never touches `Explorer\StartupApproved\Run`).
   Running `daymark.exe --autostart` starts in the tray with no window; tray
   Open shows it.
7. A log file `daymark.<date>.log` exists under
   `%LOCALAPPDATA%\Daymark\logs` and contains no `gho_` and no
   `authorization`.
8. (release build) No console window appears on launch, at login autostart,
   or when the board refreshes (which runs `gh`). At login the main window
   stays hidden until opened from the tray.
9. Minimize the main window, then tray, Open: it is restored, not left
   minimized.

### Icons

- The tray icon is readable at 100 % and 150 % scaling on both the light and
  the dark taskbar. At 100 %, 125 % and 150 % (16, 20 and 24 px) the tray
  shows the simplified small mark (sun disc and one wave): the sun and the
  wave are distinct and there is no grey halo or speckle around them. At
  200 % and above it shows the full mark.
- `daymark.exe` shows the icon in Explorer.
- The main window (and, once it exists, the capture window) shows the icon
  in the taskbar and the title bar.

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
