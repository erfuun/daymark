# Contributing

## Dev setup

- Windows 11, Rust stable (`rust-toolchain.toml` selects it and adds
  `x86_64-pc-windows-msvc`, `rustfmt` and `clippy`).
- `cargo build --workspace`

## Workflow

- Conventional Commits (`feat:`, `fix:`, `docs:`, `chore:`, ...).
- Before pushing, run what CI runs: `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`, and
  `cargo doc --no-deps` with `RUSTDOCFLAGS=-D warnings`.
- Library crates use `#![warn(missing_docs)]`.
- Update the docs your change touches (README, `docs/architecture.md`,
  `docs/testing.md`, ADRs) in the same change.
- `gpui-pre`, `gpui-pre-platform` and `gpui-component` are pinned with `=`
  versions and upgraded together (ADR 0003).

## Releases

Pushing a tag `vX.Y.Z` runs `.github/workflows/release.yml`: it checks the
tag against the workspace version, runs the whole test suite
(`cargo test --workspace --all-features --locked`), builds `daymark.exe` in
release mode and publishes `Daymark-Desktop-<version>-windows-x64.zip` (the
exe, `README.md` and `LICENSE`; `<version>` is the tag without the `v`) on a
GitHub release, next to
`Daymark-Desktop-<version>-windows-x64.zip.sha256` (its SHA-256 in
`sha256sum` format). Before tagging, set the version once in the root
`Cargo.toml` (`[workspace.package]`) and add the entry to `CHANGELOG.md`.

## Icons

The app icons are generated with `cargo xtask icons` from two sources:
`assets/brand/daymark-mark.webp` (the full mark, for 32 px and up) and
`assets/brand/daymark-mark-small.webp` (the simplified mark, for 16 to 24 px
and the 16 px tray icon). Both are the user's files: never edit them. The
outputs are committed. Rerun the xtask only when a source changes, and never
edit the generated PNG or ICO files by hand.

## Changing stored types

Postcard is not self-describing, so changing any serialized core type (`Task`,
`Briefing`, `BoardSnapshot` and the like) requires a schema bump and a
migration. A cached value that fails to decode is treated as a cache miss,
never an error.

## Adding a migration

1. Bump `SCHEMA_VERSION` in `crates/store/src/lib.rs`.
2. Append a step to `MIGRATIONS` in `crates/store/src/migrate.rs`.
   `MIGRATIONS[i]` takes version `i` to `i + 1`.
3. Add a `vN.redb` fixture for the new version under
   `crates/store/tests/fixtures/`, plus a test in
   `crates/store/tests/open.rs` that opens it. Keep older fixtures frozen:
   `v1.redb` (tasks and `last_rollover_day`) and `v1-briefing.redb` (a
   briefing with every optional field set, plus the `last_briefing_at` and
   `briefing_seen` meta keys). A new table or meta key that arrives within a
   schema version (as briefings did in v1) gets its own `vN-<what>.redb`
   fixture the same way. Each generator refuses to
   overwrite an existing fixture unless `DAYMARK_REGEN_FIXTURE=1` is set; see
   "Fixtures" in `docs/testing.md`.

## Adding a data source

1. Core types: put the data's types in `daymark-core`.
2. Trait: define it in its own crate, as `GitHubSource` is in
   `daymark-github`.
3. Fake: give that crate a `fake` feature with a settable in-memory
   implementation for app tests. No test calls a real service.
4. Engine method: add the call to the engine in `crates/app/src/engine`,
   with a headless test against the fake.
5. View: show it in a view under `crates/app/src/ui`, with a
   `#[gpui::test]` using `test_support`.

Update README, `docs/architecture.md` and `docs/testing.md` as you go.
