# PhaseBoard

A local, single-user project tracker in the spirit of Odoo Project: projects, milestones
(one per phase), and tasks on a kanban board. It ships as one Windows `.exe` with a web UI
for you and an MCP server for Claude, both working on the same SQLite file.

> Status: phase 3: the MCP server for Claude and the web UI work, including editing and
> drag-and-drop from the browser. Phase 4 (activity, polish, release) is next; see
> `docs/spec.md`.

## Safety

- The web UI binds to `127.0.0.1` only and answers only when the `Host` header names
  `127.0.0.1` or `localhost` on its own port, so other machines and DNS-rebinding web pages
  cannot reach it.
- A change (`POST`; other methods are refused) is accepted only from PhaseBoard's own pages:
  it must carry this server's `Origin` and a secret token made when the server starts, which
  another website cannot read. So a page open in another tab cannot change anything. After
  a restart, forms that were already open are refused: reload the page.
- An edit never overwrites a change made meanwhile (by Claude, or in another tab): the form
  remembers the version it was opened at, and a save based on an old version is refused
  with both versions shown.
- Every page has a strict Content-Security-Policy (only PhaseBoard's own script and
  stylesheet, nothing inline, no framing). Task descriptions are Markdown with raw HTML
  shown as text, and the result is sanitised (no images, links only to `http`, `https` and
  `mailto`).
- Your data lives in `%LOCALAPPDATA%\PhaseBoard`, never in this repository.
- Slow or stuck requests are cut off (a body after 10 s, any request after 30 s). What
  PhaseBoard does not defend against (port squatting, other Windows accounts on the same
  PC, programs running as you) is in the threat model in `docs/spec.md`.
- Claude (over MCP) can create, change, move and archive, but never delete: there is no
  purge tool. Only you can purge an archived item, in the web UI. Every change Claude
  makes is logged as `mcp` in the activity log, next to your own changes (`web`).

## Install

Needs the Rust toolchain (stable, edition 2024). Build the exe, then copy it to a folder of
its own; these steps use `%LOCALAPPDATA%\Programs\PhaseBoard`:

```powershell
git clone https://github.com/SocheatSorng/PhaseBoard.git
cd PhaseBoard
powershell -NoProfile -File .\build.ps1
```

```powershell
New-Item -ItemType Directory -Force "$env:LOCALAPPDATA\Programs\PhaseBoard"
```

```powershell
Copy-Item dist\phaseboard.exe "$env:LOCALAPPDATA\Programs\PhaseBoard\phaseboard.exe"
```

Then register it with Claude Code (see Use with Claude Code below) and start the web UI with
`phaseboard serve`. `phaseboard version` prints the version you have.

### Upgrade

The same `phaseboard.exe` serves the web UI and runs Claude's MCP server, and a newer version
may update the database so an older one can no longer open it. So both must change at once:

1. Close everything that runs it: the `phaseboard serve` window, and every Claude Code
   session (Claude starts the MCP server when a session starts and keeps it running).
2. Back up the database:

   ```powershell
   Copy-Item "$env:LOCALAPPDATA\PhaseBoard\phaseboard.db" "$env:LOCALAPPDATA\PhaseBoard\phaseboard-before-upgrade.db"
   ```

3. Build the new version (`build.ps1`), then keep the old exe next to the new one, in case
   you need to go back:

   ```powershell
   Move-Item -Force "$env:LOCALAPPDATA\Programs\PhaseBoard\phaseboard.exe" "$env:LOCALAPPDATA\Programs\PhaseBoard\phaseboard.old.exe"
   ```

   ```powershell
   Copy-Item dist\phaseboard.exe "$env:LOCALAPPDATA\Programs\PhaseBoard\phaseboard.exe"
   ```

4. Start a new Claude Code session first (its MCP server should show as connected in
   `/mcp`), then `phaseboard serve`. If the MCP server fails with "migration ... was
   previously applied but is missing", an old exe is still in use: check step 3.

### Start with Windows

PhaseBoard never touches your Startup folder itself. To start `serve` when you sign in, run
this once; it puts a shortcut in your Startup folder that runs it in a minimised window
(close that window to stop it):

```powershell
$s = (New-Object -ComObject WScript.Shell).CreateShortcut("$([Environment]::GetFolderPath('Startup'))\PhaseBoard.lnk"); $s.TargetPath = "$env:LOCALAPPDATA\Programs\PhaseBoard\phaseboard.exe"; $s.Arguments = 'serve'; $s.WindowStyle = 7; $s.Save()
```

To stop starting it with Windows, remove the shortcut:

```powershell
Remove-Item "$([Environment]::GetFolderPath('Startup'))\PhaseBoard.lnk"
```

## Run

| Command                | What it does                                       |
| ---------------------- | -------------------------------------------------- |
| `phaseboard serve`     | Start the web UI on http://127.0.0.1:7878           |
| `phaseboard mcp`       | Run the MCP server over stdio, for Claude          |
| `phaseboard version`   | Print the version                                  |
| `phaseboard help`      | List the commands                                  |

## Web UI

`phaseboard serve` prints its address and keeps running until Ctrl+C; open
http://127.0.0.1:7878/ in your browser. If the port is taken (PhaseBoard is already
running), it says so and exits. The board refreshes itself every 5 seconds while its tab is
visible, so what Claude changes over MCP shows up without reloading.

Editing works like it does for Claude, and every change is logged as `web`:

- **Projects**: New project on the project list; Edit project on a board (name,
  description, archive or unarchive). An archived project is read-only until unarchived.
- **Milestones**: Milestones on a board lists them with their due dates, with New milestone
  and Edit (name, description, due date, archive).
- **Tasks**: New task on a board; Edit on a task page changes every field, including the
  stage, the tags (one field, separated by commas) and archived.
- **Search**: the box at the top of every page finds tasks in all projects whose key,
  title, description or tags contain what you type (any case; `%` and `_` are plain
  characters). Most recently changed first, up to 50; archived tasks and projects only
  with Include archived.
- **Activity**: a task page lists its changes, and Activity on a board lists the project's
  latest 200, newest first, each as a sentence ("moved from To Do to Done", "tags: +ui
  −old") with who made it: `web` (you) or `mcp` (Claude). Filter by either. Times show in
  your local time (in UTC without JavaScript).
- **Purge**: archiving hides; purging removes for good. Only an archived task, milestone or
  project can be purged: Purge on an archived task's page, next to an archived milestone,
  or next to an archived project (Show archived). The page shows what will go and asks you
  to type the key (`PLUG-12`, `PLUG`) or the milestone's name. First the whole database is
  copied to `%LOCALAPPDATA%\PhaseBoard\backups\` (PhaseBoard never deletes those copies;
  to undo, close `serve` and Claude, delete `phaseboard.db-wal` and `phaseboard.db-shm`,
  and copy a backup over `phaseboard.db`). A purged milestone's tasks stay, without a
  milestone. A task or milestone inside an archived project goes only with the whole
  project. Task numbers are never reused.
- **Drag and drop**: drag a card to another column, or up and down its column; it is saved
  at once. The edit form's Stage field does the same without a mouse (or without
  JavaScript). If the board changed meanwhile, the drop is refused and the board shows what
  is saved.

| Page | Methods | What it does |
| ---- | ------- | ------------ |
| `/` | GET | Projects with open/done task counts; `?archived=1` shows archived ones |
| `/new` | GET, POST | New project form / create it |
| `/search` | GET | Search tasks in all projects (`?q=`; `?archived=1` includes archived) |
| `/p/{KEY}` | GET | Board: a column per stage; `?milestone={id}` filters |
| `/p/{KEY}/board` | GET | The board columns alone (auto-refresh) |
| `/p/{KEY}/edit` | GET, POST | Edit project: name, description, archived |
| `/p/{KEY}/new` | GET, POST | New task form / create it |
| `/p/{KEY}/activity` | GET | Project activity, newest first; `?actor=web` or `?actor=mcp` filters |
| `/p/{KEY}/milestones` | GET | Milestones with due dates; links to new/edit |
| `/p/{KEY}/milestones/new` | GET, POST | New milestone form / create it |
| `/m/{id}/edit` | GET, POST | Edit milestone: name, description, due date, archived |
| `/t/{KEY-N}` | GET | Task: fields, Markdown description, activity |
| `/t/{KEY-N}/edit` | GET, POST | Edit task: all fields, stage, tags, archived |
| `/t/{KEY-N}/purge` | GET, POST | Purge an archived task for good (typed key, backup first) |
| `/m/{id}/purge` | GET, POST | Purge an archived milestone for good; its tasks stay |
| `/p/{KEY}/purge` | GET, POST | Purge an archived project and everything in it |
| `/t/{KEY-N}/place` | POST | Drag-and-drop: put the task in a stage before a card |
| `/static/app.css` | GET | Stylesheet |
| `/static/app.js` | GET | Auto-refresh, drag-and-drop, local times and keyboard shortcuts |

### Keyboard shortcuts

The Shortcuts button in the header (or the `?` key) lists them. They never fire while you
type in a field or hold Ctrl, Alt or the Windows key, and each one only does what a link or
box on the page already does:

| Key | What it does |
| --- | --- |
| <kbd>/</kbd> | Search |
| <kbd>n</kbd> | New task (on a board) |
| <kbd>e</kbd> | Edit (on a task page) |
| <kbd>g</kbd> then <kbd>p</kbd> | Go to the projects |
| <kbd>?</kbd> | This list |

To look at the pages on fake data (for design work, or to try it without your own data),
run the UI harness, described in `tools/ui-harness/README.md`.

## Data

Everything is in one SQLite file, `%LOCALAPPDATA%\PhaseBoard\phaseboard.db`. The web UI
and the MCP server can both have it open at once (WAL mode; every write takes the write
lock up front, so writers queue instead of failing).

To use another file (tests do this with a temp file), set `PHASEBOARD_DB` to its path.

## Use with Claude Code

Install the exe (see Install above), then register it once for your user, giving the full
path to `phaseboard.exe`:

```powershell
claude mcp add --scope user phaseboard -- "$env:LOCALAPPDATA\Programs\PhaseBoard\phaseboard.exe" mcp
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
`dist\phaseboard.exe` with `LICENSE` and `THIRD-PARTY-NOTICES.md` next to it (two
dependencies are MPL-2.0; the notice says where their source is).

## License

MIT, see `LICENSE`.
