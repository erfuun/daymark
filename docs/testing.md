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

## Manual tray and hotkey checklist

Later tasks fill this section. Tray and hotkey behaviour is OS-level and is
checked by hand.
