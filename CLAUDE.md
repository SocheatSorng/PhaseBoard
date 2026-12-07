# PhaseBoard: project rules for Claude

Local, single-user project tracker (Rust). Intent: `docs/intent/phaseboard.md`.
Spec and phases: `docs/spec.md`. One plan per phase: `docs/phaseN-plan.md`.

## Commands

- Format: `cargo fmt` (CI runs `cargo fmt --check`)
- Lint: `cargo clippy --all-targets -- -D warnings`
- Test: `cargo test`
- Dependency audit: `cargo deny check`
- Full build: `./build.ps1` (all of the above + release exe in `dist\`)
- Hooks: `pre-commit run --all-files`

## Rules

- After every change: run fmt, clippy, tests and the build, and report the result.
- Safety rules live in `tests/safety.rs`; docs drift in `tests/docs.rs`. Never weaken a test
  to make it pass. Add a test for every bug fixed.
- Server binds to `127.0.0.1` only. Every request goes through the Host/Origin guard; every
  state change needs the CSRF token.
- Real data is in `%LOCALAPPDATA%\PhaseBoard`. Tests and the UI harness use temp databases
  with fake data only.
- Every write goes through the repository layer and records an `activity` row in the same
  transaction.
- Schema changes are new migrations, never edits to old ones.
- No absolute personal paths or personal details in tracked files.
- No `unsafe`. No `unwrap`/`expect` outside tests.
- Pin GitHub Actions to full commit SHAs with a version comment.
- Branch per phase; merge only when the user says so (`--ff-only`).
- This project replaces Linear: track PhaseBoard's own phases in `docs/`, not in Linear.
