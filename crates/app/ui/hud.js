const { invoke } = window.__TAURI__.core;
const hudWindow = window.__TAURI__.window.getCurrentWindow();
const hud = document.getElementById("hud");
const panel = document.getElementById("hud-sessions");
const title = document.getElementById("hud-sessions-title");
const list = document.getElementById("hud-session-list");
const error = document.getElementById("hud-error");
const names = { claude: "Claude Code", codex: "Codex" };
const statuses = { blocked: "Blocked", stalled: "Stalled", running: "Running", done: "Done" };
const logos = new Map();
const rows = new Map();
let groups = new Map();
let selected = null;
let expanded = false;
let height = 0;
let resizing = Promise.resolve();
const harnessName = harness => names[harness] || harness;

function icon(harness) {
  const element = document.createElement("span");
  element.className = "harness-icon";
  element.dataset.harness = harness;
  element.setAttribute("aria-hidden", "true");
  const glyph = document.createElement("span");
  glyph.className = "glyph";
  glyph.textContent = harness === "claude" ? "✳" : harness === "codex" ? "▌" : "◆";
  element.append(glyph);
  return element;
}

function updatePanel() {
  const group = groups.get(selected);
  title.textContent = group ? harnessName(group.harness) : "";
  const sessions = group?.sessions || [];
  const ids = new Set(sessions.map(session => session.session_id));
  for (const [id, item] of rows) {
    if (!ids.has(id)) {
      item.remove();
      rows.delete(id);
    }
  }
  let position = list.firstElementChild;
  for (const session of sessions) {
    let item = rows.get(session.session_id);
    if (!item) {
      item = document.createElement("li");
      const button = document.createElement("button");
      button.className = "hud-session";
      button.type = "button";
      const text = document.createElement("span");
      text.append(document.createElement("strong"), document.createElement("small"));
      button.append(icon(group.harness), text);
      button.addEventListener("click", async () => {
        error.textContent = "";
        const harness = selected;
        try {
          await invoke("hud_raise_session", { sessionId: session.session_id });
          if (selected === harness) select(null);
        } catch (reason) {
          if (selected === harness) error.textContent = String(reason);
        }
      });
      item.append(button);
      rows.set(session.session_id, item);
    }
    const [glyph, text] = item.firstElementChild.children;
    glyph.dataset.status = session.status;
    const project = session.project_folder.split(/[\\/]/).filter(Boolean).pop() || session.project_folder;
    text.firstElementChild.textContent = project;
    const total = session.elapsed_seconds;
    const elapsed = total < 60 ? total + "s" : Math.floor(total / 60) + "m " + (total % 60) + "s";
    text.lastElementChild.textContent = statuses[session.status] + " · " + elapsed;
    if (item !== position) {
      const button = item.firstElementChild;
      const focused = document.activeElement === button;
      list.insertBefore(item, position);
      if (focused) button.focus({ preventScroll: true });
    }
    position = item.nextElementSibling;
  }
}

function select(harness) {
  if (selected === harness) return;
  selected = harness;
  error.textContent = "";
  for (const [id, logo] of logos) logo.setAttribute("aria-expanded", String(id === selected));
  updatePanel();
  resizing = resizing.catch(console.error).then(async () => {
    const shouldOpen = selected !== null;
    if (shouldOpen === expanded) return;
    const layout = await invoke("hud_session_panel", { open: shouldOpen });
    expanded = shouldOpen;
    panel.hidden = !expanded;
    document.body.classList.toggle("panel-open", expanded);
    document.body.classList.toggle("rail-right", Boolean(layout?.rail_on_right));
    if (layout) {
      for (const dimension of ["top", "width", "height"]) {
        document.body.style.setProperty("--rail-" + dimension, layout["rail_" + dimension] + "px");
      }
    } else {
      await resizeRail();
    }
  }).catch(console.error);
}

async function resizeRail() {
  const next = Math.max(72, logos.size * 56 + 16);
  if (expanded || next === height) return;
  await hudWindow.setSize(new window.__TAURI__.dpi.LogicalSize(66, next));
  height = next;
}

function render(summaries) {
  groups = new Map(summaries.map(summary => [summary.harness, summary]));
  for (const [id, logo] of logos) {
    if (!groups.has(id)) {
      logo.remove();
      logos.delete(id);
    }
  }
  if (!groups.has(selected)) select(null);
  hud.querySelector(".hud-empty")?.remove();
  if (!summaries.length) {
    const empty = document.createElement("span");
    empty.className = "hud-empty";
    empty.textContent = "No sessions";
    hud.append(empty);
  }
  for (const summary of summaries) {
    let ring = logos.get(summary.harness);
    if (!ring) {
      ring = document.createElement("button");
      ring.type = "button";
      ring.className = "hud-logo";
      ring.setAttribute("aria-controls", "hud-sessions");
      ring.setAttribute("aria-expanded", "false");
      ring.append(icon(summary.harness));
      ring.addEventListener("pointerenter", () => select(summary.harness));
      ring.addEventListener("focus", () => select(summary.harness));
      ring.addEventListener("click", () => {
        select(summary.harness);
        resizing.then(() => list.querySelector("button")?.focus());
      });
      logos.set(summary.harness, ring);
      hud.append(ring);
    }
    ring.dataset.ring = summary.ring;
    ring.setAttribute("aria-label", harnessName(summary.harness) + ", " + statuses[summary.status]);
    ring.firstElementChild.dataset.status = summary.status;
  }
  if (selected) updatePanel();
  resizeRail().catch(console.error);
}

let refreshing = false;
async function refresh() {
  if (refreshing) return;
  refreshing = true;
  try { render(await invoke("hud_summaries_command")); }
  catch (reason) { console.error("Could not refresh HUD", reason); }
  finally { refreshing = false; }
}

hud.addEventListener("mousedown", event => {
  if (event.button === 0 && !event.target.closest("button") && !expanded) {
    hudWindow.startDragging().catch(console.error);
  }
});
document.body.addEventListener("pointerleave", () => {
  if (!document.activeElement?.matches(":focus-visible")) select(null);
});
document.body.addEventListener("focusout", event => {
  if (!event.relatedTarget && !document.body.matches(":hover")) select(null);
});
document.addEventListener("keydown", event => {
  if (event.key !== "Escape" || !selected) return;
  logos.get(selected)?.focus();
  select(null);
});
document.addEventListener("visibilitychange", () => {
  if (document.hidden) select(null);
});
refresh();
setInterval(refresh, 2000);
