const { invoke } = window.__TAURI__.core;
const hudWindow = window.__TAURI__.window.getCurrentWindow();
const hud = document.getElementById("hud");
let last = "";

function render(summaries) {
  const key = JSON.stringify(summaries);
  if (key === last) return;
  last = key;
  hud.replaceChildren();
  if (!summaries.length) {
    const empty = document.createElement("span");
    empty.className = "hud-empty";
    empty.textContent = "No sessions";
    hud.append(empty);
  }
  for (const summary of summaries) {
    const ring = document.createElement("div");
    ring.className = "hud-logo";
    ring.dataset.ring = summary.ring;
    ring.title = `${summary.harness}: ${summary.session_count} session${summary.session_count === 1 ? "" : "s"}, ${summary.status}`;
    ring.setAttribute("aria-label", `${ring.title}. Open details`);
    ring.tabIndex = 0;
    ring.setAttribute("role", "button");
    const icon = document.createElement("span");
    icon.className = "harness-icon";
    icon.dataset.harness = summary.harness;
    icon.dataset.status = summary.status;
    const glyph = document.createElement("span");
    glyph.className = "glyph";
    glyph.textContent = summary.harness === "claude" ? "✳" : summary.harness === "codex" ? "▌" : "◆";
    icon.append(glyph);
    ring.append(icon);
    hud.append(ring);
  }
  hudWindow.setSize(new window.__TAURI__.dpi.LogicalSize(66, Math.max(72, summaries.length * 56 + 16))).catch(console.error);
}

async function refresh() {
  try { render(await invoke("hud_summaries_command")); }
  catch (error) { console.error("Could not refresh HUD", error); }
}

// A press that moves a few pixels drags the HUD; a press that does not is a click, which opens
// the Console on its agents list.
const DRAG_THRESHOLD = 4;
let press = null;

hud.addEventListener("mousedown", (event) => {
  if (event.button === 0) press = { x: event.screenX, y: event.screenY };
});
window.addEventListener("mousemove", (event) => {
  if (!press) return;
  if (Math.hypot(event.screenX - press.x, event.screenY - press.y) < DRAG_THRESHOLD) return;
  press = null;
  hudWindow.startDragging().catch(console.error);
});
window.addEventListener("mouseup", () => {
  if (!press) return;
  press = null;
  invoke("open_console_agents").catch(console.error);
});
hud.addEventListener("keydown", (event) => {
  if (event.key === "Enter" || event.key === " ") {
    event.preventDefault();
    invoke("open_console_agents").catch(console.error);
  }
});
refresh();
setInterval(refresh, 2000);
