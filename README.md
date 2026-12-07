# PhaseBoard

A local, single-user project tracker in the spirit of Odoo Project: projects, milestones
(one per phase), and tasks on a kanban board. It ships as one Windows `.exe` with a web UI
for you and an MCP server for Claude, both working on the same SQLite file.

> Status: phase 1 done: the shared database and the MCP server for Claude work.
> The web UI (`serve`) comes in phase 2; see `docs/spec.md`.

## Safety

- The web UI binds to `127.0.0.1` only and accepts requests only when the `Host` and
  `Origin` headers name `127.0.0.1` or `localhost` on its own port, so other machines
  and DNS-rebinding web pages cannot reach it.
- Your data lives in `%LOCALAPPDATA%\PhaseBoard`, never in this repository.
- Claude (over MCP) can create, change, move and archive, but never delete. Every change it
  makes is logged as `mcp` in the activity log, next to your own changes (`web`).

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
| `phaseboard serve`     | Start the web UI on http://127.0.0.1:7878 (phase 2) |
| `phaseboard mcp`       | Run the MCP server over stdio, for Claude          |
| `phaseboard version`   | Print the version                                  |
| `phaseboard help`      | List the commands                                  |

## Data

Everything is in one SQLite file, `%LOCALAPPDATA%\PhaseBoard\phaseboard.db`. The web UI
and the MCP server can both have it open at once (WAL mode; every write takes the write
lock up front, so writers queue instead of failing).

To use another file (tests do this with a temp file), set `PHASEBOARD_DB` to its path.

## Use with Claude Code

Build the exe (see Build below), then register it once for your user, giving the full path
to `phaseboard.exe` (quote it if it has spaces):

```powershell
claude mcp add --scope user phaseboard -- "C:\Tools\PhaseBoard\phaseboard.exe" mcp
```

`claude mcp list` should then show `phaseboard` as connected. Claude gets these tools:

| Tool               | What it does                                                   |
| ------------------ | -------------------------------------------------------------- |
| `list_projects`    | List projects                                                  |
| `create_project`   | Create a project (key like `PLUG`) with the default stages     |
| `update_project`   | Rename, describe or archive a project                          |
| `list_stages`      | List a project's stages (Backlog, To Do, In Progress, Review, Done) |
| `list_milestones`  | List a project's milestones with their ids                     |
| `create_milestone` | Add a milestone, optionally with a due date                    |
| `update_milestone` | Change or archive a milestone                                  |
| `list_tasks`       | List tasks in board order, by milestone or stage               |
| `get_task`         | One task (key like `PLUG-12`) with its activity log            |
| `create_task`      | Create a task: title, description, stage, milestone, priority, due date, tags |
| `update_task`      | Change a task's fields, or archive it                          |
| `move_task`        | Move a task to another stage, including Done                   |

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
