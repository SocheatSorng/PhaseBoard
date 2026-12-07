# PhaseBoard

A local, single-user project tracker in the spirit of Odoo Project: projects, milestones
(one per phase), and tasks on a kanban board. It ships as one Windows `.exe` with a web UI
for you and an MCP server for Claude, both working on the same SQLite file.

> Status: foundation only. `serve` and `mcp` are not implemented yet; see `docs/spec.md`.

## Safety

- The web UI binds to `127.0.0.1` only and accepts requests only when the `Host` and
  `Origin` headers name `127.0.0.1` or `localhost` on its own port, so other machines
  and DNS-rebinding web pages cannot reach it.
- Your data lives in `%LOCALAPPDATA%\PhaseBoard`, never in this repository.

## Install

Needs the Rust toolchain (stable, edition 2024).

```powershell
git clone https://github.com/SocheatSorng/PhaseBoard.git
cd PhaseBoard
cargo build --release
```

## Run

| Command                | What it does                                       |
| ---------------------- | -------------------------------------------------- |
| `phaseboard serve`     | Start the web UI on http://127.0.0.1:7878          |
| `phaseboard mcp`       | Run the MCP server over stdio, for Claude          |
| `phaseboard version`   | Print the version                                  |
| `phaseboard help`      | List the commands                                  |

## Test and lint

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo deny check
```

The dependency audit (RustSec advisories, licenses, sources) is configured in `deny.toml`.

Pre-commit hooks in `.pre-commit-config.yaml` (gitleaks, private-key and large-file checks, rustfmt, clippy, zizmor):

```powershell
pip install pre-commit
pre-commit install
```

## Build

```powershell
./build.ps1
```

`build.ps1` runs format check, clippy, tests and the dependency audit, then writes
`dist\phaseboard.exe`.

## License

MIT, see `LICENSE`.
