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

## Icons

The app icons are generated from `assets/brand/daymark-mark.webp` with
`cargo xtask icons`, and the outputs are committed. Rerun it only when the
source mark changes, and never edit the generated PNG or ICO files by hand.

## Adding a migration

To be written when the store lands.

## Adding a data source

To be written when the GitHub source lands.
