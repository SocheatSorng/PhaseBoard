// PhaseBoard's own script (no third-party code). On a board page it:
// - refreshes the columns every 5 seconds while the tab is visible, so tasks Claude moves over
//   MCP show up without a reload (paused during a drag and while a drop is being saved);
// - lets you drag a card to another column or to another place in its column. The drop is
//   shown at once, saved with POST /t/{KEY-N}/place (CSRF token in a header), and the board
//   the server answers with replaces it. A refused drop shows the server's message and
//   reloads the board, so the page never shows something that was not saved.
// Without JavaScript the board is read-only and the task's edit form changes its stage.
//
// On every page it shows activity times (<time datetime>, stored in UTC) in local time;
// without JavaScript they stay as "2026-12-08 14:03 UTC".
(() => {
  "use strict";
  const pad = (n) => String(n).padStart(2, "0");
  for (const t of document.querySelectorAll("time[datetime]")) {
    const d = new Date(t.dateTime);
    if (Number.isNaN(d.getTime())) continue;
    t.title = t.textContent;
    t.textContent =
      `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ` +
      `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  }
})();

// Keyboard shortcuts, on every page. Each one only does what a visible link, box or button
// on the page already does: "/" focuses the search box, "n" follows the link marked
// data-shortcut="n" (New task on a board), "e" the one marked "e" (Edit on a task page),
// "g" then "p" goes to the projects, "?" opens the list of shortcuts (a <dialog> in the
// page; its button is hidden without JavaScript). Keys are ignored while typing in a field
// and when Ctrl, Alt or the Windows/Cmd key is held.
(() => {
  "use strict";
  const help = document.getElementById("shortcuts");
  const helpButton = document.getElementById("shortcuts-button");
  if (help && helpButton && typeof help.showModal === "function") {
    helpButton.hidden = false;
    helpButton.addEventListener("click", () => help.showModal());
  }
  let pendingG = false;
  let gTimer = null;

  function typing(target) {
    if (!(target instanceof Element)) return false;
    return (
      target.isContentEditable ||
      target.closest("input, textarea, select, [contenteditable]") !== null
    );
  }

  function follow(key) {
    const link = document.querySelector(`a[data-shortcut="${key}"]`);
    if (link) link.click();
  }

  document.addEventListener("keydown", (e) => {
    if (e.defaultPrevented || e.ctrlKey || e.altKey || e.metaKey) return;
    if (typing(e.target)) return;
    if (help && help.open) return; // Esc closes it (the browser does that)
    const key = e.key;
    if (pendingG) {
      pendingG = false;
      clearTimeout(gTimer);
      if (key === "p") {
        e.preventDefault();
        window.location.assign("/");
      }
      return;
    }
    switch (key) {
      case "/": {
        const search = document.getElementById("site-q");
        if (search) {
          e.preventDefault();
          search.focus();
        }
        break;
      }
      case "n":
      case "e":
        follow(key);
        break;
      case "g":
        pendingG = true;
        gTimer = setTimeout(() => {
          pendingG = false;
        }, 1500);
        break;
      case "?":
        if (help && typeof help.showModal === "function") {
          e.preventDefault();
          help.showModal();
        }
        break;
      default:
    }
  });
})();

(() => {
  "use strict";
  const INTERVAL_MS = 5000;
  const board = document.getElementById("board");
  if (!board || !board.dataset.refresh) return;
  const url = board.dataset.refresh;
  const query = url.includes("?") ? url.slice(url.indexOf("?")) : "";
  const meta = document.querySelector('meta[name="csrf-token"]');
  const token = meta ? meta.content : "";
  const status = document.getElementById("board-status");
  let last = null;
  let fetching = false;
  let dragging = null;
  let saving = false;

  // The server escapes everything in the fragment (same template as the page).
  function swap(html) {
    if (html !== last) {
      board.innerHTML = html;
      last = html;
    }
  }

  function say(text) {
    if (status) status.textContent = text;
  }

  async function refresh(force) {
    if (fetching || (!force && (document.hidden || dragging || saving))) return;
    fetching = true;
    try {
      const res = await fetch(url, {
        cache: "no-store",
        credentials: "same-origin",
        headers: { Accept: "text/html" },
      });
      if (res.ok && !dragging && (force || !saving)) swap(await res.text());
    } catch (_) {
      // Server stopped or restarting: try again on the next tick.
    } finally {
      fetching = false;
    }
  }

  // ---- Drag and drop ----

  function columnOf(node) {
    return node instanceof Element ? node.closest("section.column[data-stage]") : null;
  }

  // The card the pointer is above (the drop goes before it), or null for the bottom.
  function cardBelow(column, y) {
    const cards = [...column.querySelectorAll("li.card[data-key]")].filter(
      (c) => c !== dragging,
    );
    return (
      cards.find((c) => {
        const r = c.getBoundingClientRect();
        return y < r.top + r.height / 2;
      }) || null
    );
  }

  function clearMarks() {
    for (const el of board.querySelectorAll(".is-drop-target, .drop-before, .drop-at-end")) {
      el.classList.remove("is-drop-target", "drop-before", "drop-at-end");
    }
  }

  function mark(column, before) {
    clearMarks();
    column.classList.add("is-drop-target");
    if (before) before.classList.add("drop-before");
    else column.classList.add("drop-at-end");
  }

  function endDrag() {
    clearMarks();
    if (dragging) dragging.classList.remove("is-dragging");
    dragging = null;
  }

  board.addEventListener("dragstart", (e) => {
    const card =
      e.target instanceof Element ? e.target.closest('li.card[draggable="true"]') : null;
    if (!card || saving) {
      e.preventDefault();
      return;
    }
    dragging = card;
    card.classList.add("is-dragging");
    e.dataTransfer.effectAllowed = "move";
    e.dataTransfer.setData("text/plain", card.dataset.key);
    say("");
  });

  board.addEventListener("dragover", (e) => {
    const column = dragging && columnOf(e.target);
    if (!column) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "move";
    mark(column, cardBelow(column, e.clientY));
  });

  board.addEventListener("dragleave", (e) => {
    if (dragging && !board.contains(e.relatedTarget)) clearMarks();
  });

  board.addEventListener("drop", (e) => {
    const column = dragging && columnOf(e.target);
    if (!column) return;
    e.preventDefault();
    const card = dragging;
    const before = cardBelow(column, e.clientY);
    endDrag();
    const list = column.querySelector("ol.cards");
    const from = card.parentElement;
    const next = card.nextElementSibling;
    if (list === from && before === next) return; // dropped where it was
    list.insertBefore(card, before); // show it at once
    last = null; // the page no longer matches the last board: the next one must replace it
    place(card.dataset.key, column.dataset.stage, before ? before.dataset.key : "");
  });

  board.addEventListener("dragend", endDrag);

  async function place(key, stage, before) {
    saving = true;
    const body = new URLSearchParams({ stage });
    if (before) body.set("before", before);
    try {
      const res = await fetch(`/t/${encodeURIComponent(key)}/place${query}`, {
        method: "POST",
        cache: "no-store",
        credentials: "same-origin",
        headers: {
          "Content-Type": "application/x-www-form-urlencoded",
          "X-PhaseBoard-CSRF": token,
        },
        body,
      });
      const text = await res.text();
      if (res.ok) {
        swap(text);
        say(`Moved ${key} to ${stage}.`);
      } else {
        say(`${key} was not moved: ${text} The board shows what is saved.`);
        await refresh(true);
      }
    } catch (_) {
      say(`${key} was not moved: PhaseBoard is not answering. Is it still running?`);
      last = null;
      await refresh(true);
    } finally {
      saving = false;
    }
  }

  setInterval(refresh, INTERVAL_MS);
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) refresh();
  });
})();
