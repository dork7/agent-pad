//! Ticket 21: usage limits and context use on Session cards, read from the transcript each
//! hook event names. Fixture lines follow docs/research/usage-limit-sources.md.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use agent_pad_core::testing::{FakeClock, RecordingPaster, FAKE_UNIX_START};
use agent_pad_core::{hud_summaries, ContextUse, Core, CoreConfig, HudRing, Session, UsageLimit};
use serde_json::{json, Value};
use tempfile::TempDir;

const HOUR: i64 = 3600;

fn start(home: &Path, clock: Arc<FakeClock>) -> Core {
    Core::start(CoreConfig { home: home.into(), paster: Arc::new(RecordingPaster::new()), clock })
        .unwrap()
}

fn hook(core: &Core, harness: &str, session: &str, event: &str, transcript: Option<&Path>) {
    let body = json!({
        "session_id": session,
        "cwd": "/work/project",
        "hook_event_name": event,
        "transcript_path": transcript,
        "source": "startup",
    });
    let status = ureq::post(&core.url(&format!("/hooks/{harness}")))
        .timeout(Duration::from_secs(2))
        .send_json(body)
        .unwrap()
        .status();
    assert_eq!(status, 204);
}

fn session(core: &Core, id: &str) -> Session {
    core.list_sessions().into_iter().find(|s| s.session_id == id).unwrap()
}

fn token_count(at: &str, rate_limits: Value, info: Value) -> String {
    json!({"timestamp": at, "type": "event_msg",
           "payload": {"type": "token_count", "info": info, "rate_limits": rate_limits}})
    .to_string()
}

fn codex_limits(primary: f64, secondary: f64) -> Value {
    json!({
        "limit_id": "codex", "limit_name": null,
        "primary": {"used_percent": primary, "window_minutes": 300, "resets_at": FAKE_UNIX_START + 2 * HOUR},
        "secondary": {"used_percent": secondary, "window_minutes": 10080, "resets_at": FAKE_UNIX_START + 72 * HOUR},
        "credits": null, "plan_type": "plus", "rate_limit_reached_type": null
    })
}

fn codex_info(used: u64, window: u64) -> Value {
    json!({"total_token_usage": {"total_tokens": 99_999},
           "last_token_usage": {"input_tokens": used, "total_tokens": used},
           "model_context_window": window})
}

fn write(dir: &Path, name: &str, lines: &[String]) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, lines.join("\n") + "\n").unwrap();
    path
}

#[test]
fn codex_cards_show_both_limits_with_resets_and_context_percent() {
    let home = TempDir::new().unwrap();
    let core = start(home.path(), Arc::new(FakeClock::new()));
    let rollout = write(home.path(), "rollout-a.jsonl", &[
        json!({"timestamp": "2026-11-28T06:00:00Z", "type": "session_meta", "payload": {}}).to_string(),
        token_count("2026-11-28T06:01:00Z", codex_limits(10.0, 5.0), codex_info(1000, 100_000)),
        token_count("2026-11-28T06:02:00Z", codex_limits(31.4, 24.0), codex_info(25_840, 258_400)),
        "{not json".into(),
    ]);
    hook(&core, "codex", "s1", "SessionStart", Some(&rollout));

    let usage = session(&core, "s1").usage.unwrap();
    assert_eq!(usage.limits, [
        UsageLimit { label: "5-hour".into(), window_minutes: Some(300), used_percent: 31,
                     resets_at: FAKE_UNIX_START + 2 * HOUR },
        UsageLimit { label: "Weekly".into(), window_minutes: Some(10080), used_percent: 24,
                     resets_at: FAKE_UNIX_START + 72 * HOUR },
    ]);
    assert_eq!(usage.context,
               Some(ContextUse { used_tokens: 25_840, window_tokens: Some(258_400), used_percent: Some(10) }));
}

#[test]
fn limits_are_per_account_so_every_codex_card_shows_the_newest_reading() {
    let home = TempDir::new().unwrap();
    let core = start(home.path(), Arc::new(FakeClock::new()));
    let old = write(home.path(), "rollout-old.jsonl",
        &[token_count("2026-11-28T05:00:00Z", codex_limits(10.0, 5.0), codex_info(500, 1000))]);
    let new = write(home.path(), "rollout-new.jsonl",
        &[token_count("2026-11-28T06:00:00Z", codex_limits(85.0, 40.0), codex_info(700, 1000))]);
    hook(&core, "codex", "old", "SessionStart", Some(&old));
    hook(&core, "codex", "new", "SessionStart", Some(&new));

    let old = session(&core, "old").usage.unwrap();
    assert_eq!(old.limits[0].used_percent, 85, "the newer session's reading wins");
    assert_eq!(old.context.unwrap().used_tokens, 500, "context stays per session");

    let rings = hud_summaries(&core.list_sessions());
    assert_eq!(rings[0].ring, HudRing::Yellow, "the HUD ring follows the most used limit");
}

#[test]
fn limits_that_have_reset_are_hidden_and_other_limit_ids_are_skipped() {
    let home = TempDir::new().unwrap();
    let clock = Arc::new(FakeClock::new());
    let core = start(home.path(), clock.clone());
    let premium = json!({"limit_id": "premium", "primary": null, "secondary": null,
                         "rate_limit_reached_type": "workspace_member_credits_depleted"});
    let rollout = write(home.path(), "rollout.jsonl", &[
        token_count("2026-11-28T06:00:00Z", codex_limits(100.0, 50.0), codex_info(1, 10)),
        token_count("2026-11-28T06:01:00Z", premium, Value::Null),
    ]);
    hook(&core, "codex", "s1", "SessionStart", Some(&rollout));
    let limits = session(&core, "s1").usage.unwrap().limits;
    assert_eq!(limits.iter().map(|l| l.used_percent).collect::<Vec<_>>(), [100, 50]);

    clock.advance(Duration::from_secs(3 * HOUR as u64));
    let labels: Vec<_> = session(&core, "s1").usage.unwrap().limits.into_iter().map(|l| l.label).collect();
    assert_eq!(labels, ["Weekly"], "the 5-hour reading is older than its reset");
}

#[test]
fn claude_cards_show_context_tokens_and_never_a_guessed_limit() {
    let home = TempDir::new().unwrap();
    let core = start(home.path(), Arc::new(FakeClock::new()));
    let assistant = |input: u64, sidechain: bool| {
        json!({"type": "assistant", "timestamp": "2026-11-28T07:00:00Z", "isSidechain": sidechain,
               "message": {"id": "msg_1", "usage": {"input_tokens": input,
                   "cache_creation_input_tokens": 5000, "cache_read_input_tokens": 2000,
                   "output_tokens": 300}}})
        .to_string()
    };
    let transcript = write(home.path(), "one.jsonl", &[
        assistant(8500, false),
        assistant(1, true),
        json!({"type": "user", "message": {"content": "hi"}}).to_string(),
    ]);
    hook(&core, "claude", "one", "SessionStart", Some(&transcript));

    let usage = session(&core, "one").usage.unwrap();
    assert!(usage.limits.is_empty());
    assert_eq!(usage.context,
               Some(ContextUse { used_tokens: 15_500, window_tokens: None, used_percent: None }));
}

#[test]
fn missing_fields_and_unusable_paths_show_nothing() {
    let home = TempDir::new().unwrap();
    let core = start(home.path(), Arc::new(FakeClock::new()));
    let empty = write(home.path(), "rollout-empty.jsonl", &[
        token_count("2026-11-28T06:00:00Z", Value::Null, Value::Null),
        json!({"type": "event_msg", "payload": {"type": "token_count",
               "rate_limits": {"primary": {"window_minutes": 300}}}}).to_string(),
    ]);
    let not_jsonl = write(home.path(), "notes.txt", &[token_count("t", codex_limits(1.0, 1.0), Value::Null)]);
    hook(&core, "codex", "empty", "SessionStart", Some(&empty));
    hook(&core, "codex", "txt", "SessionStart", Some(&not_jsonl));
    hook(&core, "codex", "relative", "SessionStart", Some(Path::new("rollout.jsonl")));
    hook(&core, "codex", "none", "SessionStart", None);

    for id in ["empty", "txt", "relative", "none"] {
        assert_eq!(session(&core, id).usage, None, "{id}");
    }
}

#[test]
fn new_lines_are_picked_up_live() {
    let home = TempDir::new().unwrap();
    let core = start(home.path(), Arc::new(FakeClock::new()));
    let first = token_count("2026-11-28T06:00:00Z", codex_limits(10.0, 5.0), codex_info(1, 10));
    let rollout = write(home.path(), "rollout.jsonl", std::slice::from_ref(&first));
    hook(&core, "codex", "s1", "SessionStart", Some(&rollout));
    assert_eq!(session(&core, "s1").usage.unwrap().limits[0].used_percent, 10);

    let second = token_count("2026-11-28T06:05:00Z", codex_limits(12.0, 6.0), codex_info(2, 10));
    write(home.path(), "rollout.jsonl", &[first, second]);
    assert_eq!(session(&core, "s1").usage.unwrap().limits[0].used_percent, 12);
}
