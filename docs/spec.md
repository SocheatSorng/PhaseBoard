# PhaseBoard spec (draft, awaiting approval)

Intent: `docs/intent/phaseboard.md`.

## Objective

One `phaseboard.exe` that gives one person a browser kanban for projects, milestones and tasks,
and gives Claude the same data over MCP (stdio). Both modes open the same SQLite file in
`%LOCALAPPDATA%\PhaseBoard\phaseboard.db`.

## Stack

| Concern    | Choice                                                                |
| ---------- | --------------------------------------------------------------------- |
| HTTP       | `axum` + `tokio`, bound to `127.0.0.1:7878` only                      |
| Templates  | `askama` (compile-time checked HTML)                                  |
| Interaction | Own `app.js` (native drag-and-drop + `fetch`), embedded; no third-party JS (decided 2026-12-08) |
| Database   | `sqlx` with SQLite, WAL mode, `busy_timeout`, embedded migrations     |
| MCP        | `rmcp` (official Rust MCP SDK), stdio transport                       |
| Markdown   | `pulldown-cmark` + `ammonia` (sanitised HTML)                         |

## Data model (v1)

- **project**: id, key (e.g. `PLUG`), name, description, created/updated.
- **stage**: id, project_id, name, position, is_done (defaults: Backlog, To Do, In Progress,
  Review, Done).
- **milestone**: id, project_id, name, description, due_date, position.
- **task**: id, project_id, number (per project, so `PLUG-12`), title, description (Markdown),
  stage_id, milestone_id?, priority (none/low/medium/high/urgent), due_date?, position,
  created/updated.
- **tag** + **task_tag**: per-project tags.
- **activity**: id, task_id, actor (`web` | `mcp`), kind, detail (JSON), at. Written in the
  same transaction as every change.

## Safety rules (tested)

1. Binds to loopback only; no flag can change it.
2. Rejects any request whose `Host` is not `127.0.0.1:<port>`/`localhost:<port>`.
3. Rejects state-changing requests without a matching `Origin` and a per-session CSRF token.
4. Markdown is sanitised; no user text reaches the page unescaped.
5. The database lives outside the repo; tests use temp databases only.
6. MCP tools never hard-delete: delete goes to an archive flag; only the web UI can purge,
   with a confirmation.

## Threat model

PhaseBoard runs as you, on your PC, for you. What it defends against:

- **Other machines**: it listens on `127.0.0.1` only.
- **Web pages you visit** (DNS rebinding, cross-site form posts, framing, injected markup):
  the `Host` guard, `Origin` + `Sec-Fetch-Site` + per-run CSRF token on every `POST`, a
  strict Content-Security-Policy, escaping everywhere, sanitised Markdown.
- **Mistakes, yours or Claude's**: nothing is deleted over MCP; a purge needs an archived
  item, the key typed back, and backs the database up first; stale edits are refused.
- **Slow or stuck clients**: request bodies are capped in size (384 KB) and time (10 s),
  and every request in time (30 s).

Accepted and not defended (decided 2026-12-08, phase 4, PB-19):

- **Port squatting.** Another program can take port 7878 before PhaseBoard starts, and the
  browser would then talk to it. An exclusive bind (`SO_EXCLUSIVEADDRUSE`, which needs an
  `unsafe` call) only helps while PhaseBoard is running, and a program that can do this
  already runs as you and can read the database file directly.
- **Other Windows accounts on the same PC.** Loopback is shared between accounts, so
  another signed-in user could load a page, read its CSRF token and post. This only matters
  on a PC that other people sign in to; there, do not leave `serve` running. A per-user
  secret cookie would not close port squatting (browsers do not keep cookies apart by port),
  so it was not added.
- **Programs running as you.** They can read and write `%LOCALAPPDATA%\PhaseBoard` anyway.

## Phases (riskiest first)

**Phase 1: shared database core + MCP.** Prove the risky assumption: the web server and an MCP
process can write the same SQLite file at the same time without `database is locked` errors
or lost updates, and Claude can drive it. Done when the schema, migrations and repository layer
are in place; `phaseboard mcp` exposes list/create/update/move tools for projects, milestones
and tasks; a test runs two processes writing concurrently with no errors or lost writes; and
Claude, registered in Claude Code, creates a project with a milestone and tasks.

**Phase 2: web read views.** `phaseboard serve` with the Host/Origin guard, a project list, and
a kanban board per project (columns = stages, cards show key, title, priority, tags, due date,
milestone), filtered by milestone. Done when the safety tests pass against the real router and
the UI designer agent signs off in light and dark mode.

**Phase 3: web editing.** Create/edit tasks, milestones and projects; drag-and-drop between
stages and reorder within a column (own script); tags; CSRF tokens. Done when every edit
writes an activity entry and refreshes the board without a full reload.

**Phase 4: activity, polish, release.** Task detail with the activity log (`web`/`mcp` shown),
search, keyboard shortcuts, `build.ps1` release exe, optional "start with Windows" shortcut
created by the user. Done after the security review and a real end-to-end run by you.

## Out of scope (v1)

Other users and logins, GitHub/PR linking, timesheets, Gantt, recurring tasks, attachments,
email, Linear import.

## Decisions (taken 2026-12-07, before phase 1)

1. Port stays `7878`.
2. MCP's `move_task` may move a task into a done stage; it is logged with actor `mcp`.
