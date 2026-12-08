# Phase 4 plan: activity, polish, release

Spec: `docs/spec.md` (Phase 4). Drafted 2026-12-08, **awaiting your decisions and approval**.
Branch `claude/phase4-activity-polish`, built on phase 3 (merge phase 3 first). Tracked in
PhaseBoard itself: project `PB`, milestone "Phase 4: activity, polish, release" (made once
this plan is approved).

## Goal

PhaseBoard is ready to use every day: you can see what changed and who changed it (you or
Claude), find any task fast, work from the keyboard, clear out archived clutter for good, and
start the server with Windows. The release is version 1.0.0.

Done when the security review has no open must-fix, the UI designer signs off, and your real
end-to-end run passes; then merge and tag `v1.0.0` on `main` when you say so.

## What is already there

- The task page already lists its activity with `web`/`mcp` badges, but shows each change as
  raw JSON (`{"from":"To Do","to":"Done"}`), and there is no project-wide activity page
  (`Repo::project_activity` exists, unused by the web).
- `build.ps1` already makes the release exe in `dist\`; what is missing is the version,
  install/upgrade steps and the "start with Windows" part.

## Decisions (to ask, recommended option first)

1. **Exclusive port bind (PB-19) and other Windows accounts on loopback.**
   - **a. Accept both risks and write them into the spec's threat model; close PB-19.**
     (Recommended.) Exclusive bind only helps while PhaseBoard runs: a program that starts
     first can take port 7878 anyway, and such a program already runs as you and can read the
     database file. Other accounts on loopback only matter on a PC other people sign in to.
   - b. Allow one reviewed `unsafe` call (`windows-sys` `setsockopt`) for `SO_EXCLUSIVEADDRUSE`.
   - c. b, plus a per-user secret: `phaseboard serve` writes a random secret to a file only
     your account can read and opens the browser with it, which sets a cookie every request
     must carry. Note: browsers do not keep cookies apart by port, so this closes the
     other-accounts risk but not a program squatting the port.
2. **Search.**
   - **a. Plain `LIKE` search** over key, title, description and tags, across all projects
     (archived excluded unless ticked), newest first, 50 results. (Recommended: no schema
     change, nothing to keep in sync, fast enough for one person's thousands of tasks.)
   - b. SQLite FTS5 index (ranking, word prefixes), kept in sync by triggers in a new
     migration.
3. **Purge (the only hard delete, web only, spec safety rule 6).**
   - **a. Archived tasks, archived milestones and archived projects can be purged.** A
     confirmation page shows what will go (for a project: how many milestones, tasks and
     activity rows) and needs you to type the key (`PLUG-12`, `PLUG`, or the milestone name).
     Before each purge the database is copied to `%LOCALAPPDATA%\PhaseBoard\backups\`
     (`VACUUM INTO`, never deleted by PhaseBoard). Purging a task or milestone leaves one
     `task.purged` / `milestone.purged` row in the project's activity (key and title only).
     (Recommended.)
   - b. The same, without the automatic backup.
   - c. Tasks only.
4. **Start with Windows.**
   - **a. Documented one-line PowerShell command you run yourself** that puts a shortcut in
     your Startup folder running `phaseboard serve` in a minimised window (close the window to
     stop it), plus the command to remove it. PhaseBoard itself never touches Startup.
     (Recommended: matches "created by the user"; no new code that changes your system.)
   - b. `phaseboard startup on|off` subcommand that writes or removes a `.cmd` file in your
     Startup folder.
   - c. A scheduled task (Task Scheduler) running at sign-in, hidden.

Not a decision, stated so you can object: the version becomes `1.0.0`; publishing to GitHub
is not part of phase 4 (a separate step when you ask, with the history check from your
procedure).

## Design choices

- **Purge** goes through the repository (`Repo::purge_task`, `purge_milestone`,
  `purge_project`), one `BEGIN IMMEDIATE` transaction each, deleting child rows in foreign-key
  order (`task_tag`, `activity`, `task`, then milestone, tag, stage, project). Refused unless
  the item is archived (and, for a milestone or task, its project is not purged in the same
  go). No MCP tool: a test asserts the MCP tool list has no purge, and a docs test that the
  README says so. Routes `GET` shows the confirmation, `POST` needs the CSRF token like every
  write, plus the typed key.
- **Readable activity:** each `kind` gets a sentence: "moved from To Do to Done", "renamed
  from A to B", "tags: +ui −old", "description changed" (the text itself is not repeated).
  Unknown kinds fall back to the JSON. Times are local-looking `2026-12-08 14:03` with the
  full time in `<time datetime>`. New page `/p/{KEY}/activity`: the project's latest 200
  changes, each linking to its task or milestone, with a `web`/`mcp` filter.
- **Search:** `GET /search?q=…` with a search box in the header on every page. The query is
  escaped for `LIKE` (`%`, `_`, `\`), length-capped (200 chars), and shown back escaped.
  Results show key, title, project, stage and a short plain-text excerpt (no Markdown HTML).
- **Keyboard shortcuts** in our own `app.js` (it already loads on every page): `/` focuses
  search, `n` new task on a board, `e` edit on a task page, `g` then `p` goes to projects,
  `?` opens a list of shortcuts (a native `<dialog>`). Ignored while typing in a field and
  when Ctrl/Alt/Meta is held. Every shortcut is also a visible link or button, so nothing
  needs the keyboard.
- **Timeouts:** reading a request body is capped at 10 s in the guard (`408`), and every
  request at 30 s; check what `axum::serve` already does for slow headers and test it.
- **Polish from phase 3:** archived items muted on the name only (contrast stays 4.5:1 in
  dark mode); error messages in sentence case ("Project NOPE not found"); MCP sees the same
  text.

## Routes added

| Method | Route | What it does |
| --- | --- | --- |
| GET | `/search` | Search all projects (`?q=`, `?archived=1`) |
| GET | `/p/{KEY}/activity` | Project activity, newest first (`?actor=web\|mcp`) |
| GET, POST | `/t/{KEY-N}/purge` | Confirm / purge an archived task |
| GET, POST | `/m/{id}/purge` | Confirm / purge an archived milestone |
| GET, POST | `/p/{KEY}/purge` | Confirm / purge an archived project |

## Slices (each: tests first, then code, then fmt/clippy/test/deny/build)

1. **Purge in the repository** (riskiest: the only hard delete). Tests: refused unless
   archived; every child row gone, other projects untouched (row counts before/after);
   foreign keys still valid (`PRAGMA foreign_key_check`); the purge record row; backup file
   written and opens as a valid database; no MCP tool can purge.
2. **Purge in the web.** Confirmation pages with counts, typed key, `303` back to the list.
   Tests: wrong or missing typed key saves nothing; not archived is refused; forged requests
   (no token, foreign Origin) refused by the existing sweep; pages join the hostile-data XSS
   sweep.
3. **Readable activity.** Sentences per kind on the task page, the project activity page and
   its filter. Tests: each kind renders a sentence; hostile titles/tags in activity detail
   stay escaped (XSS sweep); unknown kind falls back.
4. **Search.** Header box, `/search`. Tests: matches in key, title, description, tags; `%`
   and `_` match literally; archived excluded by default; long query refused politely;
   hostile data in results escaped.
5. **Keyboard shortcuts.** `app.js` + `<dialog>`; no-JS pages unchanged. Checked on the
   harness by dispatching key events (and not while typing in a field); a test that
   `app.js` still has a single `innerHTML` (the board swap).
6. **Hardening and polish.** Decision 1 applied (threat model in the spec, PB-19 closed or
   built), timeouts, archived contrast, error wording. Tests for the timeouts and the new
   messages.
7. **Release.** Version `1.0.0`; README install and upgrade (backup, replace both exes, the
   Claude restart lesson from phase 3), start-with-Windows per decision 4; UI designer pass
   (search, activity, purge, shortcut dialog; light/dark, 375/1280); security-auditor review
   of purge, search and timeouts; manual end-to-end test steps.

Checkpoints: after slice 2 (purge proven safe end to end), after slice 5 (all features on the
harness), after slice 7 (your end-to-end run, then merge and tag when you say so).

## Not in phase 4

- Adding, renaming or reordering stages (still the five defaults).
- Touch drag-and-drop.
- Undo of a purge other than restoring a backup file by hand.
- Publishing to GitHub, an installer, auto-update.

## Risks

| Risk | Impact | Mitigation |
| --- | --- | --- |
| Purge deletes the wrong rows or leaves orphans | High | Archived-only, typed key, row-count and `foreign_key_check` tests, backup before each purge |
| Purge reachable from MCP or a forged request | High | No MCP tool (tested); guard + CSRF + forged-request sweep over every `POST` route |
| Search query breaks `LIKE` or reflects markup | Medium | Escape `%`/`_`/`\`, `&'static str` SQL with bound values, XSS sweep |
| Shortcuts fire while typing | Low | Ignored in inputs/textareas/selects and with modifier keys; checked on the harness |
| Upgrade leaves an old MCP exe running | Medium | README upgrade steps: rename the old exe, copy, restart Claude before `serve` |
