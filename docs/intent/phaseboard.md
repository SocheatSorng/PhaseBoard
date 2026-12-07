# PhaseBoard — statement of intent

Confirmed 2026-12-07.

- **Outcome:** a free, self-hosted replacement for Linear: a local, Odoo-Project-style
  project tracker written in Rust.
- **User:** one person on one PC, plus Claude through an MCP server.
- **Why now:** Linear requires a paid plan; the workflow (one project per repo, one milestone
  per phase, tasks moving through stages) doesn't need a SaaS.
- **Success:** phases are tracked on a kanban board in the browser; Claude can create projects,
  milestones and tasks and move them between stages over MCP without any clicking; every change
  Claude makes shows in the task's activity log.
- **v1 scope:** projects, milestones, tasks (Markdown description, priority, tags, due date),
  kanban drag-and-drop between stages, per-task activity log.
- **Constraints:**
  - One `.exe` with two modes: `serve` (Axum + htmx + Askama, SQLx, SQLite) and `mcp` (stdio).
  - Listens on `127.0.0.1` only; checks Host/Origin and a CSRF token so a malicious website
    cannot change data through the browser.
  - Data lives in `%LOCALAPPDATA%`, never in the repo.
  - No JavaScript build step.
- **Out of scope (v1):** other users and logins, GitHub/PR linking, timesheets, Gantt charts,
  recurring tasks, attachments, email, importing from Linear.
