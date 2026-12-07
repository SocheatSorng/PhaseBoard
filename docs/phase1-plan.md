# Phase 1 plan: shared database core + MCP

Spec: `docs/spec.md` (Phase 1). Branch: `claude/phase1-db-mcp-9029d3`.

## Goal

Prove the riskiest assumption: the web server and an MCP process can write the same SQLite
file at the same time without `database is locked` errors or lost writes, and Claude can
drive the data over MCP.

## Decisions (asked 2026-12-07)

- Port stays `7878`.
- MCP `move_task` may move a task into a done stage. It is logged with actor `mcp` like every
  other change, so it shows in the task's activity and can be moved back.

## Design choices

- `sqlx` (SQLite, tokio runtime) with runtime-checked queries (`sqlx::query`, not `query!`),
  so building never needs a live database or `DATABASE_URL`.
- Migrations embedded with `sqlx::migrate!` from `migrations/`; schema changes are new files.
- Every connection: WAL journal, `busy_timeout = 5000 ms`, `foreign_keys = ON`,
  `synchronous = NORMAL`.
- Every write transaction starts with `BEGIN IMMEDIATE`. A deferred transaction that reads
  then writes can fail with `SQLITE_BUSY` straight away in WAL mode (the busy timeout does not
  apply to a read-to-write upgrade); taking the write lock first makes writers queue instead.
- Per-project task numbers come from `project.next_task_number`, read and bumped inside the
  same immediate transaction, so two processes can never hand out the same `KEY-N`.
- `activity` has `project_id` plus optional `milestone_id` / `task_id`, so project and
  milestone changes are logged too (the spec only named `task_id`).
- No hard deletes anywhere in phase 1: `archived` flag on project, milestone and task.
- DB path: `%LOCALAPPDATA%\PhaseBoard\phaseboard.db`, or the `PHASEBOARD_DB` environment
  variable when set (tests always set it to a temp file).
- Timestamps are UTC ISO-8601 text written by SQLite; due dates are `YYYY-MM-DD`, validated.

## Slices (each: tests first, then code, then fmt/clippy/test/deny/build)

1. **DB open + schema.** `db::open(path)` creates the folder, applies pragmas and migrations.
   Tables: project, stage, milestone, task, tag, task_tag, activity.
   *Done:* tests show migrations apply to a temp DB, pragmas are on (WAL, FK, busy timeout),
   reopening is idempotent, default path ends in `PhaseBoard\phaseboard.db`.
2. **Projects.** Create (with default stages Backlog, To Do, In Progress, Review, Done(done)),
   list, get, update, archive. Key `^[A-Z][A-Z0-9]{1,9}$`, unique; names 1..=200 chars.
   *Done:* tests for validation errors, defaults, and an activity row per write.
3. **Milestones.** Create, list, update (name, description, due date, archived).
   *Done:* tests incl. wrong-project and bad-date errors; activity rows.
4. **Tasks.** Create (`KEY-N` numbering, stage defaults to the first stage, priority, due date,
   milestone, tags), list (filter by milestone / stage / include archived), get by key,
   update, move (by stage name, case-insensitive), archive. Tags are per project.
   *Done:* tests for numbering, cross-project milestone/stage refused, tags, activity rows
   with `web`/`mcp` actor and a JSON detail of what changed.
5. **Concurrency proof (the riskiest assumption).**
   - Two independent pools on one temp file, each creating many tasks at once.
   - Two real `phaseboard mcp` processes on one temp file, driven over stdio in parallel.
   *Done:* no `database is locked`, every write present, task numbers unique and gap-free.
6. **`phaseboard mcp`.** `rmcp` stdio server with tools: `list_projects`, `create_project`,
   `update_project`, `list_stages`, `list_milestones`, `create_milestone`, `update_milestone`,
   `list_tasks`, `get_task`, `create_task`, `update_task`, `move_task`. Archiving is
   `archived: true` on the update tools. Errors come back as clear tool errors, never panics.
   Logs go to stderr only (stdout is the protocol).
   *Done:* an integration test runs the binary, does the MCP handshake, lists the tools and
   creates a project, milestone and task.
7. **Docs, safety, audit.** README (commands, `PHASEBOARD_DB`, registering with Claude Code),
   docs-drift and safety tests extended (no hard-delete SQL outside migrations, every write
   path records activity), security-auditor review with must-fix items fixed under tests.
   *Done:* `./build.ps1` green, user test steps written.

## Not in phase 1

Web server (`serve` stays "not implemented"), purge, Markdown rendering, CSRF.

## Status (2026-12-07)

All seven slices are built and tested: 54 tests, `./build.ps1` green.

- Riskiest assumption proven twice. `tests/concurrency.rs` runs two pools with 720 writes. `tests/mcp.rs` runs two
  `phaseboard mcp` processes on a new file. Both fail with a plain `BEGIN` (`database is
  locked`, codes 5/517) and pass with `BEGIN IMMEDIATE`.
- Found while building: two processes opening a *new* file raced on the WAL switch and on
  migrations (sqlx's SQLite migrator takes no lock). Fixed with a cross-process open lock.
- Security review: no must-fix items. The should-fix and nice-to-have items are fixed with
  tests (invisible/bidi characters, tag-list DoS, bounded activity and list output, lock
  timeout, absolute `PHASEBOARD_DB`, generic system errors).
- Decided 2026-12-07: an archived project is read-only. Its tasks and milestones cannot be
  created, updated or moved until `update_project` sets `archived: false`.

## Manual test (you)

1. Copy the exe to a stable place (the worktree folder may be cleaned up):

   ```powershell
   New-Item -ItemType Directory -Force "$env:LOCALAPPDATA\Programs\PhaseBoard" | Out-Null
   Copy-Item dist\phaseboard.exe "$env:LOCALAPPDATA\Programs\PhaseBoard\phaseboard.exe" -Force
   ```

2. Register it for your user and check it connects:

   ```powershell
   claude mcp add --scope user phaseboard -- "$env:LOCALAPPDATA\Programs\PhaseBoard\phaseboard.exe" mcp
   claude mcp list
   ```

3. In a new Claude Code session, ask: "Using PhaseBoard, create a project PLUG named
   PlugPass, a milestone Phase 1 due 2026-12-31, and three tasks in it: Schema, Repository,
   MCP server (tag phase1). Then move PLUG-1 to Done and show me PLUG-1 with its activity."
4. Expected: tasks PLUG-1 to PLUG-3; PLUG-1 in Done with `done: true`; its activity shows
   `task.created` and `task.moved`, both with actor `mcp`. Asking Claude to delete something
   should end in archiving, as there is no delete tool.
