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

Later tasks fill this section: committed `.redb` fixture databases under
`crates/store/tests/fixtures/`, one per past schema version, and recorded
GitHub JSON served by a local mock server.

## Manual tray and hotkey checklist

Later tasks fill this section. Tray and hotkey behaviour is OS-level and is
checked by hand.
