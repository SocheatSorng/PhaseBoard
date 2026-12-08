# Phase 3 plan: web editing

Spec: `docs/spec.md` (Phase 3). Drafted and approved 2026-12-08. Branch
`claude/phase3-web-editing`. Tracked in PhaseBoard itself: project `PB`, milestone
"Phase 3: web editing".

## Goal

You can do in the browser what Claude does over MCP: create and edit projects, milestones
and tasks (with tags), archive them, and drag cards between stages and within a column. A
malicious website open in another tab still cannot change anything.

Done when every edit goes through the repository layer and writes an activity entry, a drag
on the board saves and the board updates without a full reload, and the safety tests cover
every write route.

## Decisions (asked 2026-12-08)

1. **JavaScript is our own.** `app.js` grows native HTML5 drag-and-drop and `fetch`; no
   htmx or SortableJS (this changes the spec's stack line). No third-party code to vendor or
   license. Drag-and-drop works with a mouse; on touch, or without JavaScript, the stage is
   changed in the task's edit form.
2. **Editing happens on pages, with plain forms.** The task page gets an Edit form, each board
   a New task form, plus project and milestone forms. They work without JavaScript; after a
   save you are redirected back (`303`, POST-redirect-GET).
3. **Conflicts are refused, never overwritten.** An edit form carries the version it was
   opened at (a `version` counter, see below). If the task, milestone or project changed since (Claude
   over MCP, or another tab), the save is refused with `409` and the form is shown again with
   your input, the current values and "This task changed since you opened it."

## Design choices

- **Write guard (in `guard.rs`, for every request that is not `GET`/`HEAD`):**
  - Only `POST` is accepted; `PUT`, `DELETE`, `PATCH` and others stay `405`.
  - `Origin` must be present and be this server (`net::is_allowed_origin`); a missing,
    `null` or foreign `Origin` is `403`. `Sec-Fetch-Site`, when sent, must be `same-origin`.
  - The CSRF token must match: 32 random bytes made at server start (`getrandom`), hex in a
    `<meta>` tag and a hidden `_csrf` field. The guard takes it from the
    `X-PhaseBoard-CSRF` header (`fetch`) or the `_csrf` field of a urlencoded body, which it
    buffers up to 384 KiB (`413` above; 64 KB was the first idea, but the largest valid task
    form can be about 280 KB). Compared in constant time. Wrong or missing: `403`.
  - So no handler can forget the check: it runs before routing, and a safety test sends a
    forged request to every write route.
- **Exclusive port bind:** `socket2` with `SO_EXCLUSIVEADDRUSE` on Windows, so no other
  program can bind 7878 next to PhaseBoard (from the phase 2 review).
- **Repository changes** (MCP keeps working the same):
  - `TaskPatch` gets `stage` (so one edit can change the stage, in one transaction) and an
    `expected_version` check that returns `Error::Changed`. Same check for projects and
    milestones. The version is a new `version` column (migration `0002_versions.sql`),
    bumped by every update: `updated_at` was the first idea, but its millisecond resolution
    let a stale edit through when two writes fell in the same millisecond (found by the
    slice 2 tests).
  - New `place_task(key, stage, before: Option<task key>)`: moves a task into a stage before
    another card (or at the bottom) and renumbers that column's positions in the same
    transaction. Logged as `task.moved` (other stage) or `task.reordered` (same stage).
    Placing relative to a neighbour's key, not an index, stays right when the board in the
    browser is a few seconds stale.
- **Drag-and-drop:** cards are `draggable`; a drop posts `{stage, before}` with the token
  header to `/t/{KEY-N}/place` and gets the new board fragment back, swapped in at once. The
  5 s refresh pauses while a drag is in progress or a card is being dropped. A failed save
  shows a short message and restores the board from the server.
- **Forms:** values are escaped by askama like everything else; dates use
  `<input type="date">`; tags are one comma-separated field; archive is a checkbox. Validation
  errors (`400`) show the form again with the message next to the field. Errors never echo
  long input (existing `validate` rules).
- **Routes** get a method column in `web::ROUTES` and the README table (docs test).

## Routes added

| Method | Route | What it does |
| --- | --- | --- |
| GET, POST | `/new` | New project form / create it |
| GET, POST | `/p/{KEY}/edit` | Edit project: name, description, archived |
| GET, POST | `/p/{KEY}/new` | New task form / create it |
| GET | `/p/{KEY}/milestones` | Milestones with due dates; link to new/edit |
| GET, POST | `/p/{KEY}/milestones/new` | New milestone form / create it |
| GET, POST | `/m/{id}/edit` | Edit milestone: name, description, due date, archived |
| GET, POST | `/t/{KEY-N}/edit` | Edit task: all fields, stage, tags, archived |
| POST | `/t/{KEY-N}/place` | Drag-and-drop: put the task in a stage before a card |

## Slices (each: tests first, then code, then fmt/clippy/test/deny/build)

1. **Write guard + exclusive bind.** Origin, `Sec-Fetch-Site`, CSRF token, body limit; a
   test-only `POST` route proves a good request passes. Tests: missing/foreign/`null`
   Origin, cross-site fetch, missing/wrong token (header and form), oversize body, other
   methods `405`, second bind on the same port fails.
2. **Repository: stage in `TaskPatch`, version checks, `place_task`.** Tests: conflict on a
   stale `updated_at` for task/project/milestone; reorder within and across columns keeps
   positions dense and unique; activity rows; archived project stays read-only; MCP tools
   unchanged.
3. **Task forms.** New task (board) and edit task (task page); stage, milestone, priority, due
   date, tags, archive; conflict and validation pages.
4. **Project and milestone forms.** New/edit project, milestone list, new/edit milestone.
5. **Drag-and-drop.** `app.js` drag between and within columns, `/t/{KEY-N}/place`, refresh
   pause, error restore. Checked by hand on the harness (light/dark, two columns, reorder).
6. **Safety sweep.** Every new page joins the hostile-data XSS sweep (form `value`s and
   `<textarea>` content included); a forged request to every write route is refused;
   a test that every `POST` route in `ROUTES` is covered by that sweep.
7. **UI pass, review, docs.** `phaseboard-ui-designer` agent on the harness; security-auditor
   review of the write path; README (routes, editing), spec stack line; manual test steps.

Checkpoints: after slice 2 (all writes proven in the repository), after slice 5 (the whole
edit flow works on the harness), and after slice 7 (your manual test, then merge when you
say so).

## Not in phase 3

- Purging archived items (phase 4, web only, with confirmation).
- Adding, renaming or reordering stages; stages stay the five defaults.
- Search and keyboard shortcuts (phase 4).
- Touch drag-and-drop (the edit form's stage field covers it).

## Risks

| Risk | Impact | Mitigation |
| --- | --- | --- |
| A write route skips the CSRF check | High | Check lives in the guard before routing; a test forges a request to every `POST` route in `ROUTES` |
| Refresh swaps the board mid-drag and loses the drop | Medium | Refresh pauses during a drag; the drop response replaces the board |
| Your edit overwrites Claude's | Medium | `version` check, `409` with both values shown |
| Reorder races with an MCP move | Low | `BEGIN IMMEDIATE` write lock; positions renumbered inside the transaction; placement by neighbour key |

## Status (2026-12-08)

All seven slices are built and tested; `./build.ps1` green. Decided or changed while building:

- **Exclusive port bind (PB-19) is not done; it needs your decision.** `socket2` 0.6.5 has no
  setter for `SO_EXCLUSIVEADDRUSE`, and calling `setsockopt` directly needs `unsafe`, which
  the project forbids. Options: allow one reviewed `unsafe` call (`windows-sys`), or accept
  the risk (a program running as you can already read the database file).
- **Version counter, not `updated_at`**: the slice 2 tests showed two writes in the same
  millisecond let a stale edit through. Migration `0002_versions.sql` adds `version`.
- **`Referrer-Policy: same-origin`** instead of `no-referrer`: under `no-referrer` browsers
  send `Origin: null` on our own form posts, which the guard must refuse. Other sites still
  get no referrer. Seen working: a real form post in the browser pane on the harness.
- **Body limit 384 KiB**, not 64 KB: the largest valid task form is about 280 KB.
- **Drops answer errors as short plain text** (shown by `app.js` via `textContent`), and
  check the board filter before saving.
- Bugs found and fixed with tests: a bad board filter made a saved drop look refused; a
  refused drop did not restore the board (the swap skipped identical HTML; checked in the
  browser).
- **Drag-and-drop checked on the harness** with `DragEvent`s dispatched in the page (the
  pane's automated mouse cannot start an HTML5 drag): across and within columns, a stale
  drop, the drop marker in light and dark. A real mouse drag is in your manual test.
- **Safety sweep**: every new page and every 400/409 form page in the XSS sweep; seven
  forged requests against every `POST` route in `ROUTES`, all `403`, nothing written; both
  proved to fail on a planted bug.
- **UI pass** (`phaseboard-ui-designer`, light/dark, 375 and 1280 wide): board head
  alignment, form-control borders raised to 3:1 contrast, the milestone select no longer
  cut off, spacing of edit pages and the conflict panel, lone head buttons on phones.
- **Security review** (security-auditor): no must-fix. Fixed with tests: an archived project
  could still be renamed (now refused until unarchived, MCP included); tests for the
  guard's absolute-URI, duplicate-`Host` and declared-length branches; stage options get an
  explicit `value`; a worst-case full-form body test (which led to the 384 KiB limit).

### For phase 4

- Other Windows accounts signed in on the same PC share loopback: they can load a page, read
  the token and post. Fine for a single-user PC; record it in the spec's threat model, and
  decide together with PB-19 (a per-user secret would close it).
- No request or body-read timeout: a local client can hold connections open. Low; a timeout
  layer would bound it.
- Archived projects and milestones are drawn at 75 % opacity, which takes muted text in dark
  mode to about 4:1. Mute only the name instead.
- Error messages are lower-case Rust wording ("project NOPE not found").

## Manual test (you)

Your real data gets migration `0002_versions.sql` the first time the new exe opens it, and an
older exe refuses a database with a migration it does not know. So the exe Claude Code runs
for MCP and the one you `serve` with must be replaced together, and the database is backed up
first.

1. Close everything that runs `phaseboard`: Claude Code sessions that use the PhaseBoard MCP
   server (this one too), and any `phaseboard serve` window. Then back up the database:

   ```powershell
   Copy-Item "$env:LOCALAPPDATA\PhaseBoard\phaseboard.db" "$env:LOCALAPPDATA\PhaseBoard\phaseboard-before-phase3.db"
   ```

2. Build and install (from the phase 3 worktree):

   ```powershell
   powershell -NoProfile -File .\build.ps1
   ```

   ```powershell
   Copy-Item dist\phaseboard.exe "$env:LOCALAPPDATA\Programs\PhaseBoard\phaseboard.exe" -Force
   ```

3. Start the web UI and leave it running:

   ```powershell
   & "$env:LOCALAPPDATA\Programs\PhaseBoard\phaseboard.exe" serve
   ```

   Open http://127.0.0.1:7878/. Expected: your projects, as before, and a New project button.
4. **Create**: New project, key `TRY`, name "Phase 3 try-out". Expected: its empty board. On
   it: Milestones, New milestone "M1" with a due date; back on the board, New task "First"
   in To Do with milestone M1, priority high, tags `a, b`, a due date. Make a second task
   "Second" in To Do. Expected: each save lands on the page it saved, and the task page's
   activity shows `web` entries.
5. **Edit**: Edit on "First": change the title, set Stage to In Progress, remove tag `b`.
   Expected: the task page shows the changes; the activity shows `task.moved` and
   `task.updated`.
6. **Drag**: on the TRY board, drag "Second" to Review, then drag "First" from In Progress to
   Review above "Second". Expected: each card stays where you dropped it, a line above the
   board says "Moved ...", and a reload shows the same order.
7. **Conflict**: open Edit on "Second" and leave the tab. Start a new Claude Code session and
   ask: "Using PhaseBoard, rename TRY-2 to Renamed by Claude". Back in the tab, change the
   title and Save. Expected: `409`, "This task changed since you opened it", with Claude's
   title under Current values and your title still in the form. Save again: yours is saved.
   This also proves the MCP server runs the new exe on the migrated database.
8. **Restart**: open Edit on any TRY task, stop `serve` (Ctrl+C), start it again, then Save
   the open form. Expected: refused, "This form has expired ... Reload the page". After a
   reload it saves.
9. **Clean up**: Edit project on TRY and tick Archived. Expected: it disappears from the
   project list (Show archived shows it, read-only). Nothing is deleted.
