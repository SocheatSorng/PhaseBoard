# Phase 2 plan: web read views

Spec: `docs/spec.md` (Phase 2). Approved 2026-12-07. Built on branch
`claude/phase-2-start-718202` (the plan was drafted on `claude/phase2-web-read`).

## Goal

`phaseboard serve` shows the data Claude writes over MCP: a project list, a kanban board per
project (filterable by milestone), and a read-only task page. It is safe to have open in
the browser while other websites run in other tabs. Nothing can be changed from the web yet;
that comes in phase 3.

## Decisions (asked 2026-12-07)

1. The board refreshes itself every 5 s while its tab is visible, so changes Claude makes show
   up without reloading.
2. The refresh uses our own small script, not third-party code. htmx and SortableJS arrive
   in phase 3, when editing needs them.
3. Phase 2 includes a read-only task page: the Markdown description (sanitised) and the
   activity log showing `web`/`mcp`.
4. Styling is one hand-written stylesheet embedded in the exe. It uses the system font and CSS
   variables, and follows the Windows light/dark setting (`prefers-color-scheme`).
5. `serve` prints the URL and does not open a browser.

## Design choices

- **Server:** `axum` 0.8 on `net::bind_addr(7878)`, so it is loopback only with no flag to
  change that. If the port is taken, `serve` exits with a clear message. Ctrl+C shuts it down
  cleanly.
- **Guard (every request, including 404s and static files):**
  - `Host` must pass `net::is_allowed_host`, otherwise `421`.
  - Only `GET`/`HEAD` are accepted in phase 2; anything else gets `405`.
  - The `Origin` check and CSRF tokens come in phase 3 with the first state change. The guard
    is built so they slot in there.
- **Security headers on every response:**
  - `Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self';
    img-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'self';
    frame-ancestors 'none'`. No inline script or style anywhere.
  - `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`.
  - `Cache-Control: no-store` on pages.
- **Templates:** `askama` 0.16 (compile-time checked, auto-escaping). Static files (`app.css`,
  `app.js`) are embedded with `include_str!` and served from `/static/` with the right
  content type.
- **Markdown:** `pulldown-cmark` renders it, then `ammonia` sanitises the result.
  - Raw HTML, scripts, event attributes, `javascript:`/`data:` links and images are removed.
  - Links get `rel="noopener noreferrer"`.
- **Activity details** (JSON written by the client) are shown as escaped text only.
- **Reads** go through the existing `Repo` (opened with `Actor::Web`) and the same `db::open`.
  Two new read queries are needed: project task counts, and a board query.
- **Errors:** unknown project or task gets a `404` page; a malformed key gets `400`; anything
  else gets `500` with a generic page and the details on stderr.

## Routes

| Route | Page |
| --- | --- |
| `/` | Projects with open/done task counts; `?archived=1` shows archived ones |
| `/p/{KEY}` | Board: a column per stage, cards in position order; `?milestone={id}` filters |
| `/p/{KEY}/board` | The board columns alone (what the refresh script fetches) |
| `/t/{KEY-N}` | Task page: fields, Markdown description, activity log |
| `/static/app.css`, `/static/app.js` | Embedded assets |

Each card shows the key, title, priority, tags, due date (marked when overdue unless done)
and milestone, and links to the task page. The milestone filter is a plain GET form, so it
works without JavaScript. Archived tasks are hidden.

## Slices (each: tests first, then code, then fmt/clippy/test/deny/build)

1. **`serve` skeleton + guard + headers.** Router, bind to loopback, port-in-use message,
   shutdown.
   *Done:* safety tests drive the real router in-process (`tower::ServiceExt::oneshot`) and
   show:
   - a bad, missing or look-alike `Host` gets `421` on every route;
   - `POST`/`PUT`/`DELETE` get `405`;
   - the CSP and the other headers are on every response, including 404 and static files.
2. **Layout, static assets, project list.** `askama` base layout, `app.css`, `/`.
   *Done:* tests for the counts and the archived toggle, and that the asset content types are
   right.
3. **Board.** Columns, cards, milestone filter, `/p/{KEY}/board` fragment.
   *Done:* tests for column/card order, the filter, overdue marking, archived tasks hidden,
   404 for an unknown project and 400 for a bad key.
4. **Auto-refresh script.** `app.js` fetches the fragment every 5 s while the tab is visible,
   swaps it in only when it changed, and pauses when the tab is hidden.
   *Done:* a test checks the fragment matches the full page's board. The behaviour itself is
   checked in the browser in slice 7.
5. **Task page.** Fields, Markdown description, activity log with `web`/`mcp` badges.
   *Done:* tests for the activity display and the Markdown features we keep (headings, lists,
   code, links).
6. **XSS safety sweep.** A fixture database fills every text field with hostile strings: a
   project name, milestone name, task title, tag, description and activity detail each get
   `<script>`, `"><img onerror=…>`, `javascript:` links, `data:` URIs, raw HTML and bidi text.
   *Done:* a test in `tests/safety.rs` renders every page and fragment and asserts:
   - no `<script` except our own `src="/static/app.js"` tag;
   - no `on…=` attribute;
   - no `javascript:` or `data:` URL.
7. **UI harness + UI designer agent.**
   - `tools/ui-harness/` seeds a temp database with fake data through an example binary (a
     test-only build) and runs `serve` with `PHASEBOARD_DB` pointing at it. It never touches
     your real data.
   - `.claude/agents/phaseboard-ui-designer.md` renders the pages in the built-in browser,
     takes screenshots in light and dark mode at small and large window sizes, and fixes only
     CSS and markup. It never changes behaviour and never commits.
   *Done:* the designer agent signs off in light and dark mode, and auto-refresh is seen
   working in the browser (a change made over MCP to the harness database shows within 5 s).
8. **Docs, review.**
   - README: `serve`, the pages, and the harness.
   - The docs-drift test covers the routes table.
   - `CLAUDE.md` gets the web rules.
   - The security-auditor agent reviews the web layer, since networking is new; must-fix items
     are fixed with tests.
   *Done:* `./build.ps1` is green, and you have exact steps for your real test.

## Not in phase 2

Any change from the web (forms, drag-and-drop, CSRF), htmx/SortableJS, search, keyboard
shortcuts, purge, the "start with Windows" shortcut.

## Status (2026-12-07)

All eight slices are built and tested; `./build.ps1` green.

- Decided while building (2026-12-07): `ammonia` always depends on two MPL-2.0 crates
  (`cssparser`, `dtoa-short`). `deny.toml` allows MPL-2.0 for those two only, pinned to their
  versions, and `THIRD-PARTY-NOTICES.md` (shipped next to the exe) says where their source is.
- Raw HTML in Markdown is shown as text (not passed to the sanitiser), so `<b>` shows as
  `<b>`. `ammonia` is the second layer.
- XSS sweep (`tests/safety.rs`): hostile text in every stored field, written with raw SQL so
  values the input rules refuse are covered; every page, fragment and error page is checked
  tag by tag. A planted `|safe` on the card title made it fail, as it should.
- Design pass (light/dark, 1280x800 and 375x812): five columns did not fit at 1280 and the
  milestone filter overflowed on phones; both fixed. No console or CSP errors.
- Auto-refresh seen working: a `move_task` from a separate `phaseboard mcp` process on the
  harness database showed on the open board within 6 s, without a reload.
- Security review (security-auditor agent): no must-fix items. Fixed with tests:
  `Cross-Origin-Resource-Policy` and `Cross-Origin-Opener-Policy` (plus `Permissions-Policy`)
  on every response; axum's own 400s for bad query/path covered by the header test; more
  hostile Markdown (code-block info string, entity-encoded `javascript:`, quoted link title,
  reference link, relative link, `id` clobbering of `#board`); the MPL source notice.
  Left as known: hyper's own 400/431 for malformed requests have no CSP (empty bodies);
  invisible characters written into the database by hand are shown as they are.

### For phase 3 (from the review)

- Put the state-change check in the guard, not per route: any non-`GET`/`HEAD` request needs
  an `Origin` that passes `net::is_allowed_origin` (missing `Origin` refused) and the CSRF
  token; a sweep like `only_reads_are_accepted` proves it on every path.
- Bind with exclusive address use on Windows (`socket2`, `SO_EXCLUSIVEADDRUSE`), so another
  local process cannot share or squat port 7878 once forms post data.

## Manual test (you)

1. Build: `./build.ps1`, then copy the exe where Claude Code already runs it from (close any
   running `phaseboard` first):

   ```powershell
   Copy-Item dist\phaseboard.exe "$env:LOCALAPPDATA\Programs\PhaseBoard\phaseboard.exe" -Force
   ```

2. Start the web UI in a terminal and leave it running:

   ```powershell
   & "$env:LOCALAPPDATA\Programs\PhaseBoard\phaseboard.exe" serve
   ```

   Expected: it prints `PhaseBoard is running at http://127.0.0.1:7878/`.
3. Open http://127.0.0.1:7878/ in your browser. Expected: your projects with open/done counts.
   Click one: its board, a column per stage. Pick a milestone and press Show: only its tasks.
   Click a card: the task page with its description and activity (`MCP` badges).
4. Keep the board open and ask Claude in Claude Code: "Using PhaseBoard, move <a task key on
   that board> to Review". Expected: the card moves within about 5 seconds, without reloading.
5. Open http://localhost:7878/ (works) and http://127.0.0.2:7878/ (refused: the server only
   listens on 127.0.0.1).
6. Run `serve` a second time in another terminal. Expected: it says port 7878 is already in use
   and exits. Stop the first one with Ctrl+C: it prints `PhaseBoard stopped.`
