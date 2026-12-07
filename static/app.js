// PhaseBoard: keeps the board up to date while its tab is visible. Every 5 seconds it fetches
// the board columns (same origin, read-only) and swaps them in when they changed, so tasks
// Claude moves over MCP show up without a reload. No third-party code.
(() => {
  "use strict";
  const INTERVAL_MS = 5000;
  const board = document.getElementById("board");
  if (!board || !board.dataset.refresh) return;
  const url = board.dataset.refresh;
  let last = null;
  let busy = false;

  async function refresh() {
    if (document.hidden || busy) return;
    busy = true;
    try {
      const res = await fetch(url, {
        cache: "no-store",
        credentials: "same-origin",
        headers: { Accept: "text/html" },
      });
      if (!res.ok) return;
      const html = await res.text();
      // The server escapes everything in this fragment (same template as the page).
      if (html !== last) {
        board.innerHTML = html;
        last = html;
      }
    } catch (_) {
      // Server stopped or restarting: try again on the next tick.
    } finally {
      busy = false;
    }
  }

  setInterval(refresh, INTERVAL_MS);
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) refresh();
  });
})();
