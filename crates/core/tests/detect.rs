//! Agents that were already running are found by scanning processes.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_pad_core::testing::{FakeClock, RecordingPaster};
use agent_pad_core::{
    Core, CoreConfig, DetectedAgent, ProcessScanner, Session, SessionStatus, SessionWindow,
    WindowTarget,
};
use serde_json::json;
use tempfile::TempDir;

struct FakeScanner {
    agents: Mutex<Vec<DetectedAgent>>,
    scans: AtomicUsize,
}

impl FakeScanner {
    fn new(agents: Vec<DetectedAgent>) -> Arc<Self> {
        Arc::new(Self { agents: Mutex::new(agents), scans: AtomicUsize::new(0) })
    }
}

impl ProcessScanner for FakeScanner {
    fn scan(&self) -> Vec<DetectedAgent> {
        self.scans.fetch_add(1, Ordering::SeqCst);
        self.agents.lock().unwrap().clone()
    }
}

fn agent(pid: u32, harness: &'static str, folder: &Path) -> DetectedAgent {
    DetectedAgent {
        process_id: pid,
        harness,
        project_folder: folder.to_path_buf(),
        running_seconds: 90,
    }
}

struct World {
    _home: TempDir,
    core: Core,
    clock: Arc<FakeClock>,
}

fn world() -> World {
    let home = TempDir::new().unwrap();
    let clock = Arc::new(FakeClock::new());
    let core = Core::start(CoreConfig {
        home: home.path().to_path_buf(),
        paster: Arc::new(RecordingPaster::new()),
        clock: clock.clone(),
    })
    .unwrap();
    World { _home: home, core, clock }
}

fn sessions(core: &Core) -> Vec<Session> {
    ureq::get(&core.url("/sessions"))
        .timeout(Duration::from_secs(1))
        .call()
        .unwrap()
        .into_json()
        .unwrap()
}

fn hook(core: &Core, folder: &Path, pid: Option<u32>) {
    let mut request = ureq::post(&core.url("/hooks/claude")).timeout(Duration::from_secs(1));
    if let Some(pid) = pid {
        request = request.set("X-Agent-Pad-Process-Id", &pid.to_string());
    }
    request
        .send_json(json!({
            "session_id": "hooked", "cwd": folder, "hook_event_name": "SessionStart",
            "source": "startup",
        }))
        .unwrap();
}

#[test]
fn nothing_is_scanned_until_a_scanner_is_turned_on() {
    let w = world();
    assert!(sessions(&w.core).is_empty());
}

#[test]
fn a_running_agent_is_listed_as_detected_with_an_unknown_status() {
    let w = world();
    w.core.set_process_scanner(FakeScanner::new(vec![
        agent(4242, "claude", Path::new("/work/a")),
        agent(4243, "codex", Path::new("/work/b")),
    ]));

    let listed = sessions(&w.core);

    assert_eq!(listed.len(), 2);
    let claude = listed.iter().find(|s| s.harness == "claude").unwrap();
    assert_eq!(claude.session_id, "detected-claude-4242");
    assert_eq!(claude.project_folder, PathBuf::from("/work/a"));
    assert!(claude.detected);
    assert_eq!(claude.status, SessionStatus::Done);
    assert_eq!(claude.elapsed_seconds, 90);
    assert!(claude.agents.is_empty());
}

#[test]
fn an_agent_that_reports_through_hooks_is_not_listed_twice() {
    let w = world();
    let folder = TempDir::new().unwrap();
    hook(&w.core, folder.path(), Some(4242));
    w.core.set_process_scanner(FakeScanner::new(vec![
        agent(4242, "claude", folder.path()),
        agent(4243, "claude", Path::new("/work/other")),
    ]));

    let listed = sessions(&w.core);

    assert_eq!(listed.len(), 2);
    assert!(!listed.iter().find(|s| s.session_id == "hooked").unwrap().detected);
    assert_eq!(listed.iter().filter(|s| s.detected).count(), 1);
    assert_eq!(listed.iter().find(|s| s.detected).unwrap().session_id, "detected-claude-4243");
}

#[test]
fn a_hook_session_without_a_process_id_hides_a_detected_agent_in_the_same_folder() {
    let w = world();
    hook(&w.core, Path::new("/work/same"), None);
    w.core.set_process_scanner(FakeScanner::new(vec![agent(7, "claude", Path::new("/work/same"))]));

    assert_eq!(sessions(&w.core).len(), 1);
}

#[test]
fn scans_are_cached_for_a_few_seconds() {
    let w = world();
    let scanner = FakeScanner::new(vec![agent(1, "claude", Path::new("/work/a"))]);
    w.core.set_process_scanner(scanner.clone());

    sessions(&w.core);
    sessions(&w.core);
    assert_eq!(scanner.scans.load(Ordering::SeqCst), 1);

    scanner.agents.lock().unwrap().clear();
    w.clock.advance(Duration::from_secs(6));
    assert!(sessions(&w.core).is_empty());
    assert_eq!(scanner.scans.load(Ordering::SeqCst), 2);
}

struct RecordingWindow(Mutex<Vec<WindowTarget>>);

impl SessionWindow for RecordingWindow {
    fn raise(&self, target: &WindowTarget) -> bool {
        self.0.lock().unwrap().push(target.clone());
        true
    }
}

#[test]
fn implementing_a_ticket_in_a_detected_session_raises_that_processs_window() {
    let w = world();
    let project = TempDir::new().unwrap();
    let id = ".scratch/app/issues/02-ready.md";
    fs::create_dir_all(project.path().join(".scratch/app/issues")).unwrap();
    fs::write(project.path().join(id), "# 02: Ready\n\n**Status:** ready-for-agent\n").unwrap();
    let window = Arc::new(RecordingWindow(Mutex::new(Vec::new())));
    w.core.set_session_window(window.clone());
    w.core.set_process_scanner(FakeScanner::new(vec![agent(4242, "claude", project.path())]));

    let url = w.core.url(
        "/sessions/detected-claude-4242/tickets/.scratch%2Fapp%2Fissues%2F02-ready.md/implement",
    );
    let response = ureq::post(&url).timeout(Duration::from_secs(5)).call().unwrap();

    assert_eq!(response.status(), 200);
    let targets = window.0.lock().unwrap();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].process_id, 4242);
}
