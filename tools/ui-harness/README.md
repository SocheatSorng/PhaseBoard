# UI harness

Serves the real web UI on fake data, for screenshots and design passes. It never opens your
real database.

```powershell
cargo run --example ui_harness
```

- Database: a new temp file filled with made-up projects (`examples/ui_harness.rs`). The path
  is printed at start; it is deleted when the harness stops with Ctrl+C. If the process is
  killed instead, delete the leftover `phaseboard-ui-harness-*` folders in `%TEMP%`.
- Address: http://127.0.0.1:7879/ (the real server uses 7878, so both can run at once).
- To see auto-refresh, change the harness database over MCP: run `phaseboard mcp` with
  `PHASEBOARD_DB` set to the printed path and call `move_task`. The board shows the move
  within 5 seconds.

Pages to check: `/`, `/?archived=1`, `/p/PLUG`, `/p/PLUG?milestone=2`, `/t/PLUG-6` (long
Markdown), `/t/PLUG-4` (web and mcp activity), `/p/NOPE` (404 page), and the forms: `/new`,
`/p/PLUG/new`, `/t/PLUG-6/edit`, `/p/PLUG/edit`, `/p/PLUG/milestones`,
`/p/PLUG/milestones/new`, `/m/1/edit`. Saving a form changes the harness database only.

The `.claude/launch.json` entry `ui-harness` starts it from Claude Code's browser pane.
Automated mouse drags do not start an HTML5 drag there; dispatch `DragEvent`s with a
`DataTransfer` from the console instead (`dragstart` on a card, `dragover` and `drop` on the
target, `dragend`).

Screenshots go in `tools/ui-harness/out/` (ignored by git).
