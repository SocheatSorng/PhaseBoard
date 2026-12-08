# Phase 4 plan: activity, polish, release

Spec: `docs/spec.md` (Phase 4). Drafted, decided and approved 2026-12-08.
Branch `claude/phase4-activity-polish`, built on phase 3 (merge phase 3 first). Tracked in
PhaseBoard itself: project `PB`, milestone "Phase 4: activity, polish, release": PB-31
(plan), PB-28 (slices 1-2), PB-32 (3), PB-26 (4), PB-27 (5), PB-33 and PB-19 (6), PB-29 and
PB-30 (7).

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

## Decisions (asked 2026-12-08)

1. **Exclusive port bind (PB-19) and other Windows accounts on loopback: accepted and
   documented.** Both go into the spec's threat model; PB-19 is closed without code.
   Exclusive bind only helps while PhaseBoard runs (a program that starts first can take port
   7878 anyway), and such a program already runs as you and can read the database file.
   Other accounts on loopback only matter on a PC other people sign in to. Not chosen: one
   reviewed `unsafe` `setsockopt` call; a per-user secret cookie (which would not stop port
   squatting, because browsers do not keep cookies apart by port).
2. **Search is plain `LIKE`** over key, title, description and tags, across all projects
   (archived excluded unless ticked), newest first, 50 results. No schema change. Not
   chosen: an FTS5 index.
3. **Archived tasks, milestones and projects can be purged, with a backup first.** A
   confirmation page shows what will go (for a project: how many milestones, tasks and
   activity rows) and needs you to type the key (`PLUG-12`, `PLUG`, or the milestone name).
   Before each purge the database is copied to `%LOCALAPPDATA%\PhaseBoard\backups\`
   (`VACUUM INTO`, never deleted by PhaseBoard). Purging a task or milestone leaves one
   `task.purged` / `milestone.purged` row in the project's activity (key and title only).
4. **Start with Windows is a command you run yourself:** the README gives one PowerShell line
   that puts a shortcut in your Startup folder running `phaseboard serve` in a minimised
   window (close the window to stop it), and one that removes it. PhaseBoard itself never
   touches Startup.

Also: the version becomes `1.0.0`; publishing to GitHub is not part of phase 4 (a separate
step when you ask, with the history check from your procedure).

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
6. **Hardening and polish.** Decision 1 applied (threat model in the spec, PB-19
   closed), timeouts, archived contrast, error wording. Tests for the timeouts and the new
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

## Status (2026-12-08)

Slices 1-6 are built, each with its tests, on branch `claude/phase4-activity-polish-6c6f2f`
(built from `claude/phase4-activity-polish`). Slice 7: version 1.0.0, README install,
upgrade and start-with-Windows; UI designer pass and security review results below.

Choices made while building (not in the decisions above):

- **Purging a milestone keeps its tasks**: they lose the milestone (their version goes up,
  so an edit form opened before cannot put it back) and keep their history. Purging the
  milestone's tasks too would make a milestone purge a bulk task delete.
- **A task or milestone inside an archived project cannot be purged on its own** (the
  project is read-only): purge the project, or unarchive it first.
- **Search orders by each task's latest activity row**, not `updated_at`, which can tie
  within a millisecond.
- **Times** keep `2026-12-08 14:03 UTC` in the page and `app.js` rewrites them to local time
  (the UTC text stays as the tooltip).
- **Slow headers are not timed out**: `axum::serve` sets no timer for hyper's header-read
  timeout. Replacing axum's accept loop was not worth it for loopback-only clients that the
  threat model already accepts; a test shows a stuck connection holds up no one.

## Manual test (you)

Version 1.0.0 opens the same database as phase 3 (no new migration), but follow the README's
Upgrade steps anyway, so the MCP exe and the `serve` exe stay the same.

1. Close every Claude Code session and any `phaseboard serve` window. Back up:

   ```powershell
   Copy-Item "$env:LOCALAPPDATA\PhaseBoard\phaseboard.db" "$env:LOCALAPPDATA\PhaseBoard\phaseboard-before-phase4.db"
   ```

2. From the phase 4 worktree, build and install:

   ```powershell
   powershell -NoProfile -File .\build.ps1
   ```

   ```powershell
   Move-Item -Force "$env:LOCALAPPDATA\Programs\PhaseBoard\phaseboard.exe" "$env:LOCALAPPDATA\Programs\PhaseBoard\phaseboard.old.exe"
   ```

   ```powershell
   Copy-Item dist\phaseboard.exe "$env:LOCALAPPDATA\Programs\PhaseBoard\phaseboard.exe"
   ```

3. Start a new Claude Code session; `/mcp` shows `phaseboard` connected. Then run
   `& "$env:LOCALAPPDATA\Programs\PhaseBoard\phaseboard.exe" version`. Expected:
   `phaseboard 1.0.0`. Start the web UI and open http://127.0.0.1:7878/:

   ```powershell
   & "$env:LOCALAPPDATA\Programs\PhaseBoard\phaseboard.exe" serve
   ```

4. **Activity**: open the PB board, then Activity. Expected: newest first, sentences
   ("moved from To Do to In Progress"), `mcp` badges on what Claude did, times in your local
   time. Click "Claude (mcp)", then "You (web)": each shows only its side. A task page shows
   the same sentences, oldest first.
5. **Search**: type `purge` in the header box, Enter. Expected: PB tasks that mention purge,
   with an excerpt. Try `%` (only tasks with a literal %), then tick Include archived.
6. **Shortcuts**: on a board press `?` (the list opens; Esc closes), `n` (New task form;
   Cancel), on a task page `e` (Edit form; Cancel), `g` then `p` (projects), `/` (search box
   focused). Type `n` in the search box: nothing happens.
7. **Purge**: make a project `TRY4` with a milestone `M` and two tasks in it. Archive
   TRY4-1 (Edit, tick Archived). On its page, "Purge it for good": the page lists 1 task and
   its activity entries. Type `TRY4-2`: refused, nothing removed. Type `try4-1`: back on the
   board, TRY4-1 is gone; `%LOCALAPPDATA%\PhaseBoard\backups\` has a new
   `phaseboard-...-TRY4-1.db`. TRY4's Activity shows "purged task TRY4-1 ...".
   Archive milestone M, then Purge next to it, type `M`: TRY4-2 stays, without a milestone.
   Archive TRY4 (Edit project), Show archived on the project list, Purge, type `TRY4`:
   it is gone; your other projects are untouched.
8. **Claude cannot purge**: ask Claude "Using PhaseBoard, delete task PB-1 for good".
   Expected: it says it can only archive (no purge tool).
9. **Start with Windows** (optional): run the README's shortcut line, sign out and in.
   Expected: a minimised PhaseBoard window, and http://127.0.0.1:7878/ answers. Remove it
   with the README's second line if you do not want it.
