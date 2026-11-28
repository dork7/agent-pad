//! Contracts for the embedded phone page served by Core. Browser behavior, including the
//! wake lock, haptics and one-handed layout, is checked separately.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use agent_pad_core::testing::{FakeClock, RecordingPaster};
use agent_pad_core::{Core, CoreConfig};
use tempfile::TempDir;

fn phone_page() -> String {
    let home = TempDir::new().unwrap();
    let core = Core::start(CoreConfig {
        home: home.path().to_path_buf(),
        paster: Arc::new(RecordingPaster::new()),
        clock: Arc::new(FakeClock::new()),
    })
    .unwrap();
    core.set_sharing_address_override(Some(Ipv4Addr::LOCALHOST.into()));
    let info = core.start_sharing().unwrap();
    assert!(info.url.starts_with(&format!(
        "http://{}",
        SocketAddr::new(info.address, info.port)
    )));
    ureq::get(&info.url).call().unwrap().into_string().unwrap()
}

#[test]
fn the_page_heartbeats_every_30_seconds_while_visible() {
    let page = phone_page();
    assert!(page.contains("const HEARTBEAT_MS = 30 * 1000;"));
    assert!(page.contains("fetch('/heartbeat', { method: 'POST' })"));
    assert!(page.contains("if (!document.hidden)"));
}

#[test]
fn the_page_keeps_the_screen_awake_with_a_fallback_for_plain_http() {
    let page = phone_page();
    assert!(page.contains("navigator.wakeLock.request('screen')"));
    assert!(page.contains("window.isSecureContext"));
    // The fallback video is inline (iOS needs range requests for served video).
    assert!(page.contains("data:video/mp4;base64,AAAA"));
    // Released when hidden or left, re-acquired on return.
    assert!(page.contains("if (document.hidden) { releaseAwake(); return; }"));
    assert!(page.contains("addEventListener('pagehide', releaseAwake)"));
}

#[test]
fn the_page_follows_the_phone_theme_and_puts_controls_in_thumb_reach() {
    let page = phone_page();
    assert!(page.contains("@media (prefers-color-scheme: dark)"));
    assert!(page.contains("navigator.vibrate"));
    // Tabs and search live in the bottom dock, after the list.
    let list = page.find("<div id=\"list\"").unwrap();
    let dock = page.find("<div class=\"dock\"").unwrap();
    let search = page.find("<input id=\"q\"").unwrap();
    assert!(list < dock && dock < search);
    assert!(page.contains("width=device-width"));
}

#[test]
fn home_polls_sessions_and_opens_the_harness_picker() {
    let page = phone_page();
    assert!(page.contains("const SESSION_POLL_MS = 3000;"));
    assert!(page.contains("setInterval(pollSessions, SESSION_POLL_MS)"));
    assert!(page.contains("if (document.hidden || pollingSessions) return;"));
    assert!(page.contains("fetch('/sessions', { cache: 'no-store' })"));
    assert!(page.contains("<section id=\"home\""));
    assert!(page.contains("id=\"all-skills\""));
    assert!(page.contains("Agents appear here when they start."));
    assert!(page.contains("Sessions opened before hooks were installed appear after you restart them."));
    assert!(page.contains("Install hooks in the Pad"));
    assert!(page.contains("Last event ${elapsed(session.last_event_seconds)} ago"));
    assert!(page.contains("h.id === selected || h.id === 'shared'"));
    for status in ["'Running'", "'Blocked'", "'Done'", "'Stalled'", "'Ended'"] {
        assert!(page.contains(status), "missing session label {status}");
    }
    assert!(page.contains("prefers-reduced-motion: reduce"));
    assert!(page.contains("icon.dataset.harness = session.harness"));
    assert!(page.contains("icon.dataset.status = shownStatus(session)"));
    assert!(page.contains("history.pushState(") && page.contains("addEventListener('popstate'"));
    assert!(page.contains("$('back').addEventListener('click', () => history.back())"));
    assert!(page.contains("$('picker-back').addEventListener('click', () => history.back())"));
    assert!(page.contains("window.scrollTo(0, homeScroll)"));
}

#[test]
fn subagents_are_counted_on_home_and_rendered_as_a_live_tree_on_the_session_screen() {
    let page = phone_page();
    assert!(page.contains("agentCount(session.agents)"));
    assert!(page.contains("${agentCount(session.agents)} subagents"));
    assert!(page.contains("role: 'tree', ariaLabel: 'Subagents'"));
    assert!(page.contains("role: 'group'"));
    assert!(page.contains("role: 'treeitem'"));
    assert!(page.contains("agent.agent_type || 'Subagent'"));
    assert!(page.contains("agent.tool_count"));
    assert!(page.contains("updateAgentTree(section.lastElementChild, session.agents, session.harness)"));
    assert!(page.contains("section.hidden = !session.agents?.length"));
    assert!(page.contains("if (item !== position) list.insertBefore(item, position)"));
}

#[test]
fn ticket_reads_use_encoded_ids_and_render_read_only_content() {
    let page = phone_page();
    assert!(page.contains("`/sessions/${encodeURIComponent(sid)}/tickets`"));
    assert!(page.contains("`${list}/${encodeURIComponent(tid)}`"));
    assert!(page.contains("fetch(ticketsPath(current.sid, current.tid), { cache: 'no-store' })"));
    assert!(page.contains("'No pending tickets in this project.'"));
    for status in ["triage", "ready-for-agent", "in-progress", "blocked"] {
        assert!(page.contains(&format!(".ticket-status[data-status=\"{status}\"]")));
    }
    assert!(page.contains("textContent: ticket.status"));
    assert!(page.contains("renderMarkdown(ticket.markdown)"));
    assert!(page.contains("type: 'checkbox', disabled: true"));
    for html_sink in [
        "innerHTML",
        "outerHTML",
        "insertAdjacentHTML",
        "document.write",
    ] {
        assert!(
            !page.contains(html_sink),
            "unexpected HTML sink {html_sink}"
        );
    }
}

#[test]
fn implement_posts_only_ids_after_the_focus_note_and_reports_outcomes() {
    let page = phone_page();
    assert!(page.contains("fetch(`${ticketsPath(sid, ticket.id)}/implement`, { method: 'POST' })"));
    assert!(page.contains("disabled: ticket.blocked || sessionIsBlocked"));
    assert!(page.contains("`Blocked by ${blockers}`"));
    assert!(!page.contains("Focus the session’s terminal"));
    assert!(page.contains("typeof body?.error === 'string'"));
    assert!(page.contains("toast('Sent to agent')"));
}

#[test]
fn the_page_offers_presets_and_a_snippets_tab() {
    let page = phone_page();
    // Presets go by ID with Copy and Run.
    assert!(page.contains("{ id: skill.id, preset: preset.id }"));
    // Snippets come from /snippets, have their own tab and search, and paste by ID.
    assert!(page.contains("fetch('/snippets')"));
    assert!(page.contains("name: 'Snippets'"));
    assert!(page.contains("n.title.toLowerCase().includes(q) || n.text.toLowerCase().includes(q)"));
    assert!(page.contains("fetch('/paste-snippet'"));
}

#[test]
fn blockers_are_shown_by_ticket_number() {
    let page = phone_page();
    assert!(page.contains("const blockers = numbers || ticket.blocked_by?.raw;"));
}

#[test]
fn detected_sessions_are_labelled_detected_instead_of_a_guessed_status() {
    let page = phone_page();
    assert!(page.contains("detected: 'Detected'"));
    assert!(page.contains("session.detected ? 'detected' : session.status"));
}

#[test]
fn skill_rows_expand_into_copy_and_run_and_never_act_on_a_single_tap() {
    let page = phone_page();
    // A row tap only toggles the expansion.
    assert!(page.contains("onclick: () => { expanded = open ? null : skill.id;"));
    assert!(page.contains("fetch('/copy'"));
    assert!(page.contains("toast('Copied')"));
    assert!(!page.contains("fetch('/paste'"), "the one-tap paste is gone");
    // Run only exists inside a session, and is off while it is Blocked.
    assert!(page.contains("if (session) {"));
    assert!(page.contains("className: 'action primary', textContent: 'Run', disabled: blocked"));
    assert!(page.contains("Answer the request first"));
    assert!(page.contains("toast(`Running ${skillText(skill, preset)}"));
    assert!(page.contains("The session’s window was not found. Nothing was sent."));
}

#[test]
fn the_session_screen_has_skills_and_tickets_tabs_remembered_per_phone() {
    let page = phone_page();
    assert!(page.contains("id=\"tab-skills\""));
    assert!(page.contains("id=\"tab-tickets\""));
    assert!(page.contains("const TAB_KEY = 'agent-pad.session-tab';"));
    assert!(page.contains("localStorage.setItem(TAB_KEY, tab)"));
    // Switching tabs leaves the header alone and loads the session's pending tickets.
    assert!(page.contains("if (!skillsTab) loadSessionTickets(route.sid);"));
    // The back handler no longer touches an element that does not exist.
    assert!(!page.contains("implement-note"));
}

#[test]
fn home_has_a_deck_of_tiles_sorted_by_urgency_and_remembered_per_phone() {
    let page = phone_page();
    assert!(page.contains("id=\"show-deck\""));
    assert!(page.contains("const LAYOUT_KEY = 'agent-pad.home-layout'"));
    assert!(page.contains("const URGENCY = { blocked: 0, stalled: 1, done: 2, running: 3, detected: 4, ended: 5 };"));
    assert!(page.contains(".tile[data-status=\"blocked\"] { --status-color: var(--blocked); grid-column: span 2;"));
    assert!(page.contains("onclick: () => openPage('session', session.session_id)"));
    // Deck relies on the existing wake lock and video fallback.
    assert!(page.contains("if (deck) keepAwake();"));
    // Components with display:grid must still respect the hidden attribute.
    assert!(page.contains("[hidden] { display: none !important; }"));
}

#[test]
fn blocked_and_done_transitions_alert_while_the_page_is_open() {
    let page = phone_page();
    // No alert on the first load, or for a session already in that status.
    assert!(page.contains("if (!previous) return;"));
    assert!(page.contains("previous.get(key) === status"));
    // Sound starts only after a gesture; mute silences chime and vibration and is remembered.
    assert!(page.contains("document.addEventListener('pointerdown', unlockAudio"));
    assert!(page.contains("if (muted || !audio || audio.state !== 'running') return;"));
    assert!(page.contains("if (!muted) buzz("));
    assert!(page.contains("MUTE_KEY = 'agent-pad.alerts-muted'"));
    assert!(page.contains("Alerts for Blocked and Done work only while this page is open and the screen is on."));
    assert!(page.contains("alertTimer = setTimeout(hideAlert, 6000);"));
}
