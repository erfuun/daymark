# 0003. gpui-pre and gpui-component, pinned together

Status: accepted

## Context

The crates.io `gpui` crate (0.2.2) is stale and documented for macOS and Linux.
The live GPUI line is published as `gpui-pre` (0.3.14 when this was decided),
which supports Windows (Win32 and DirectWrite) and provides `#[gpui::test]` and
`TestAppContext`.

`gpui-component` (0.11.0) supplies inputs, lists, tables and theming, and
depends on `gpui-pre =0.3.14`. Both are pre-1.0, `gpui-component` releases
weekly, and breaking changes are expected.

The tray/hotkey spike found that `gpui-pre` ships no platform of its own: it
has only `Application::with_platform`. Opening a window on Windows needs
`gpui-pre-platform` at the same version.

## Decision

Depend on `gpui-pre`, `gpui-pre-platform` and `gpui-component` with exact `=`
versions in `[workspace.dependencies]`:

```toml
gpui = { package = "gpui-pre", version = "=0.3.14" }
gpui-pre-platform = "=0.3.14"
gpui-component = "=0.11.0"
```

The three are upgraded together, only as a deliberate task, never by drift.
The crates.io `gpui` crate is never used.

## Consequences

- Builds are reproducible. Upgrades are explicit and reviewed.
- Each upgrade is a task: bump all three, fix breakage, run the GPUI tests and
  the manual tray checklist.
- We may fall behind upstream fixes between upgrades.
- `gpui-kit` bundles these crates and was inspected but not adopted.
