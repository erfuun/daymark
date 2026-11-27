# 0001. Single tray process

Status: accepted

## Context

Daymark must be always available: a global hotkey for quick capture, a tray
icon, and a background GitHub poller. Two process models were considered:

- A: one process with a tray icon; the window hides on close.
- B: a background service plus a separate GPUI window, joined by IPC.

B survives UI crashes and would allow a CLI later. It also means two programs
plus IPC, roughly double the setup and debugging.

## Decision

Use A. One process owns the tray icon, the hotkey, the poller and the windows.
Closing the main window hides it; "Quit" in the tray menu exits. The tray and
hotkey run on a dedicated shell thread (see `docs/architecture.md`).

Logic stays in library crates (`core`, `store`, `github`) with no GPUI
dependency, so B stays possible later without a rewrite.

## Consequences

- One program to build, run and debug.
- A UI crash also stops the poller and the hotkey.
- A second launch must focus the running instance and exit (named mutex).
- Nothing in v1 needs B, so the IPC cost is not paid.
