//! Ticket 33: Copy and Run on the Session screen (ADR 0002).
//!
//! Copy only sets the clipboard. Run raises the session's window, pastes and presses Enter,
//! and is refused while the session is Blocked or outside the phone's View.
#![allow(clippy::result_large_err)] // ureq::Error is large; fine in tests

use std::fs;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_pad_core::settings::config_dir;
use agent_pad_core::testing::{FakeClock, Recorded, RecordingPaster};
use agent_pad_core::{Core, CoreConfig, ImplementError, RunError, SessionWindow, WindowTarget};
use serde_json::{json, Value};
use tempfile::TempDir;

#[derive(Default)]
struct RecordingWindow {
    raised: Mutex<usize>,
}

impl SessionWindow for RecordingWindow {
    fn raise(&self, _target: &WindowTarget) -> bool {
        *self.raised.lock().unwrap() += 1;
        true
    }
}

struct WindowWithPermissionRequest {
    hook_url: String,
}

impl SessionWindow for WindowWithPermissionRequest {
    fn raise(&self, target: &WindowTarget) -> bool {
        let response = ureq::post(&self.hook_url)
            .set("X-Agent-Pad-Process-Id", &target.process_id.to_string())
            .timeout(Duration::from_secs(2))
            .send_json(json!({
                "session_id": "one",
                "cwd": target.project_folder,
                "hook_event_name": "PermissionRequest",
                "tool_name": "Bash",
                "tool_input": {},
            }))
            .unwrap();
        assert_eq!(response.status(), 204);
        true
    }
}

fn write_skill(dir: &Path, name: &str) {
    let dir = dir.join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("SKILL.md"), format!("---\nname: {name}\n---\n")).unwrap();
}

struct Phone {
    base: String,
    cookie: String,
    id: String,
}

impl Phone {
    fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let result = ureq::post(&format!("{}{path}", self.base))
            .set("Cookie", &self.cookie)
            .send_json(body);
        let response = match result {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(e) => panic!("{e}"),
        };
        (response.status(), response.into_json().unwrap_or(Value::Null))
    }
}

struct World {
    _home: TempDir,
    _project: TempDir,
    core: Core,
    paster: Arc<RecordingPaster>,
    window: Arc<RecordingWindow>,
    phone: Phone,
}

/// Claude `review` and Codex `plan`, one Claude session ("one") with a known process, and a
/// paired phone.
fn world() -> World {
    let home = TempDir::new().unwrap();
    let project = TempDir::new().unwrap();
    write_skill(&home.path().join(".claude/skills"), "review");
    write_skill(&home.path().join(".codex/skills"), "plan");
    write_skill(&home.path().join(".agents/skills"), "notes");
    let paster = Arc::new(RecordingPaster::new());
    let core = Core::start(CoreConfig {
        home: home.path().into(),
        paster: paster.clone(),
        clock: Arc::new(FakeClock::new()),
    })
    .unwrap();
    let window = Arc::new(RecordingWindow::default());
    core.set_session_window(window.clone());
    hook(&core, project.path(), "SessionStart", json!({"source": "startup"}));

    core.set_sharing_address_override(Some(Ipv4Addr::LOCALHOST.into()));
    let info = core.start_sharing().unwrap();
    let response = ureq::get(&info.url).call().unwrap();
    let cookies: Vec<String> = response
        .all("Set-Cookie")
        .iter()
        .map(|c| c.split(';').next().unwrap().to_string())
        .collect();
    let id = cookies
        .iter()
        .find_map(|c| c.strip_prefix("skills_pad_device="))
        .unwrap()
        .to_string();
    let phone = Phone {
        base: format!("http://{}", SocketAddr::new(info.address, info.port)),
        cookie: cookies.join("; "),
        id,
    };
    World { _home: home, _project: project, core, paster, window, phone }
}

fn hook(core: &Core, project: &Path, event: &str, fields: Value) {
    let mut body = json!({"session_id": "one", "cwd": project, "hook_event_name": event});
    body.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
    let status = ureq::post(&core.url("/hooks/claude"))
        .set("X-Agent-Pad-Process-Id", "4242")
        .send_json(body)
        .unwrap()
        .status();
    assert_eq!(status, 204);
}

#[test]
fn copy_sets_the_clipboard_with_the_trailing_space_and_nothing_else() {
    let w = world();
    let high = w.core.add_preset("claude:review", "high").unwrap();

    let (status, body) = w.phone.post("/copy", json!({"id": "claude:review"}));
    assert_eq!((status, body["copied"].as_str()), (200, Some("/review ")));
    let (status, body) = w.phone.post("/copy", json!({"id": "claude:review", "preset": high}));
    assert_eq!((status, body["copied"].as_str()), (200, Some("/review high ")));

    assert_eq!(
        w.paster.events(),
        [Recorded::Copy("/review ".into()), Recorded::Copy("/review high ".into())]
    );
    assert_eq!(*w.window.raised.lock().unwrap(), 0, "Copy never raises a window");
}

#[test]
fn run_with_a_preset_raises_pastes_and_presses_enter() {
    let w = world();
    let high = w.core.add_preset("claude:review", "high").unwrap();

    let (status, body) = w
        .phone
        .post("/sessions/one/run", json!({"id": "claude:review", "preset": high}));
    assert_eq!((status, body["running"].as_str()), (200, Some("/review high ")));
    assert_eq!(
        w.paster.events(),
        [Recorded::Paste("/review high ".into()), Recorded::Enter]
    );
    assert_eq!(*w.window.raised.lock().unwrap(), 1);
    assert_eq!(
        w.core.run_preset_in_session("one", "claude:review", "missing"),
        Err(RunError::UnknownPreset)
    );
}

#[test]
fn shared_skills_run_in_the_opened_session() {
    let w = world();
    let (status, _) = w.phone.post("/sessions/one/run", json!({"id": "shared:notes"}));
    assert_eq!(status, 200);
    assert_eq!(w.paster.events(), [Recorded::Paste("Use the notes skill ".into()), Recorded::Enter]);
}

#[test]
fn run_only_accepts_ids_and_rejects_unknown_presets() {
    let w = world();
    let (status, _) = w.phone.post(
        "/sessions/one/run",
        json!({"id": "claude:review", "preset": "nope", "text": "rm -rf ~"}),
    );
    assert_eq!(status, 404);
    let (status, _) = w.phone.post("/sessions/one/run", json!({"text": "rm -rf ~"}));
    assert_eq!(status, 400);
    assert!(w.paster.events().is_empty());
}

#[test]
fn run_is_refused_while_the_session_is_blocked() {
    let w = world();
    hook(
        &w.core,
        w._project.path(),
        "PermissionRequest",
        json!({"tool_name": "Bash", "tool_input": {}}),
    );

    let (status, body) = w.phone.post("/sessions/one/run", json!({"id": "claude:review"}));
    assert_eq!(status, 409);
    assert_eq!(body["error"], "answer the session request first");
    assert_eq!(
        w.core.run_skill_in_session("one", "claude:review").unwrap_err(),
        RunError::Blocked
    );
    assert!(w.paster.events().is_empty());
    assert_eq!(*w.window.raised.lock().unwrap(), 0);
}

#[test]
fn run_and_implement_send_nothing_if_the_session_blocks_during_window_raise() {
    let w = world();
    w.core.set_session_window(Arc::new(WindowWithPermissionRequest {
        hook_url: w.core.url("/hooks/claude"),
    }));

    let (status, body) = w.phone.post("/sessions/one/run", json!({"id": "claude:review"}));
    assert_eq!(status, 409);
    assert_eq!(body["error"], "answer the session request first");
    assert!(w.paster.events().is_empty());

    hook(&w.core, w._project.path(), "UserPromptSubmit", json!({"prompt": "continue"}));
    let ticket = ".scratch/app/issues/01-ready.md";
    let ticket_path = w._project.path().join(ticket);
    fs::create_dir_all(ticket_path.parent().unwrap()).unwrap();
    fs::write(ticket_path, "# 01: Ready\n\n**Status:** ready-for-agent\n").unwrap();
    assert!(matches!(
        w.core.implement_ticket("one", ticket),
        Err(ImplementError::SessionBlocked)
    ));
    assert!(w.paster.events().is_empty());
}

#[test]
fn run_is_refused_for_a_session_outside_the_phones_view() {
    let w = world();
    w.core
        .set_phone_view(&w.phone.id, Some(vec!["h:codex".into()]))
        .unwrap();

    let (status, _) = w.phone.post("/sessions/one/run", json!({"id": "claude:review"}));
    assert_eq!(status, 403);
    let (status, _) = w.phone.post("/copy", json!({"id": "claude:review"}));
    assert_eq!(status, 403);
    assert!(w.paster.events().is_empty());
}

#[test]
fn the_one_tap_paste_route_is_gone() {
    let w = world();
    let (status, _) = w.phone.post("/paste", json!({"id": "claude:review"}));
    assert_eq!(status, 404);
    assert!(w.paster.events().is_empty());
}

#[test]
fn a_saved_send_enter_value_is_ignored_and_pastes_never_press_enter() {
    let home = TempDir::new().unwrap();
    write_skill(&home.path().join(".claude/skills"), "review");
    let file = config_dir(home.path()).join("settings.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, r#"{"send_enter": true, "hotkey": "Cmd+Option+S"}"#).unwrap();

    let paster = Arc::new(RecordingPaster::new());
    let core = Core::start(CoreConfig {
        home: home.path().into(),
        paster: paster.clone(),
        clock: Arc::new(FakeClock::new()),
    })
    .unwrap();
    core.paste_skill("claude:review").unwrap();

    assert_eq!(paster.events(), [Recorded::Paste("/review ".into())]);
}
