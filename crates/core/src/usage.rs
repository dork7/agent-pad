//! Ticket 21: usage limits and context-window use, read locally from the transcript file each
//! harness writes and names in every hook event (`transcript_path`). Nothing is sent anywhere.
//!
//! Sources (see docs/research/usage-limit-sources.md):
//! - Codex rollout files (`~/.codex/sessions/**/rollout-*.jsonl`): `event_msg` lines with
//!   `payload.type == "token_count"` carry `rate_limits.{primary,secondary}` (`used_percent`,
//!   `window_minutes`, `resets_at` in Unix seconds) and `info.last_token_usage.total_tokens`
//!   against `info.model_context_window`. Checked against codex-rs `protocol.rs` at
//!   rust-v0.172.0 (`TokenCountEvent`, `RateLimitSnapshot`, `RateLimitWindow`).
//! - Claude Code transcripts (`~/.claude/projects/<cwd>/<session>.jsonl`): `assistant` lines
//!   carry the Messages API `message.usage`. Tokens in context are
//!   `input_tokens + cache_creation_input_tokens + cache_read_input_tokens`. The transcript has
//!   no window size and no rate limits (those are only in status line input), so Claude cards
//!   show context tokens and never a guessed limit.
//!
//! Both formats are undocumented internals, so every field is optional and a missing one shows
//! nothing.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Only the end of a transcript is read; the newest figures are there.
const TAIL_BYTES: u64 = 1024 * 1024;

/// Limits and context use for one Session, as its harness reported them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Every limit the harness reports that has not reset yet. Limits are per account, so all
    /// Sessions of one harness show the newest reading.
    pub limits: Vec<UsageLimit>,
    pub context: Option<ContextUse>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageLimit {
    /// `5-hour`, `Weekly`, or the window length, such as `2-day`.
    pub label: String,
    pub window_minutes: Option<u64>,
    /// Percent of the allowance used. Codex can report more than 100.
    pub used_percent: u32,
    /// Unix seconds.
    pub resets_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextUse {
    pub used_tokens: u64,
    /// The model's context window, when the harness records it (Codex only).
    pub window_tokens: Option<u64>,
    pub used_percent: Option<u32>,
}

/// What one transcript says, with the time of the newest limit reading.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Reading {
    /// ISO 8601 timestamp of the line the limits came from, to pick the newest across Sessions.
    pub limits_at: Option<String>,
    pub limits: Vec<UsageLimit>,
    pub context: Option<ContextUse>,
}

#[derive(Clone, Copy)]
enum Format {
    Claude,
    Codex,
}

/// Caches readings by file size and modification time so polling does not re-read files.
#[derive(Default)]
pub(crate) struct UsageCache {
    files: HashMap<PathBuf, (u64, SystemTime, Reading)>,
}

impl UsageCache {
    pub(crate) fn read(&mut self, harness: &str, path: &Path) -> Reading {
        let format = match harness {
            "claude" => Format::Claude,
            "codex" => Format::Codex,
            _ => return Reading::default(),
        };
        let Ok(meta) = std::fs::metadata(path) else {
            return Reading::default();
        };
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        if let Some((len, at, reading)) = self.files.get(path) {
            if *len == meta.len() && *at == modified {
                return reading.clone();
            }
        }
        let reading = tail(path).map(|text| parse(format, &text)).unwrap_or_default();
        if self.files.len() > 256 {
            self.files.clear();
        }
        self.files.insert(path.to_path_buf(), (meta.len(), modified, reading.clone()));
        reading
    }
}

/// Hook events name the file; only absolute `.jsonl` paths are accepted.
pub(crate) fn transcript_path(raw: Option<&Path>) -> Option<PathBuf> {
    let path = raw?;
    (path.is_absolute() && path.extension().is_some_and(|ext| ext == "jsonl"))
        .then(|| path.to_path_buf())
}

fn tail(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(TAIL_BYTES).read_to_end(&mut bytes).ok()?;
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if start > 0 {
        // Drop the partial first line.
        let cut = text.find('\n').map_or(text.len(), |i| i + 1);
        text.drain(..cut);
    }
    Some(text)
}

fn parse(format: Format, text: &str) -> Reading {
    let mut reading = Reading::default();
    let mut found_limits = false;
    for line in text.lines().rev() {
        if found_limits && reading.context.is_some() {
            break;
        }
        let Ok(line) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match format {
            Format::Codex => {
                let payload = &line["payload"];
                if line["type"] != "event_msg" || payload["type"] != "token_count" {
                    continue;
                }
                if reading.context.is_none() {
                    reading.context = codex_context(&payload["info"]);
                }
                if !found_limits {
                    if let Some(limits) = codex_limits(&payload["rate_limits"]) {
                        found_limits = true;
                        reading.limits = limits;
                        reading.limits_at = line["timestamp"].as_str().map(String::from);
                    }
                }
            }
            Format::Claude => {
                found_limits = true; // transcripts never carry limits
                if line["type"] != "assistant" || line["isSidechain"] == true {
                    continue;
                }
                let usage = &line["message"]["usage"];
                let tokens = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"]
                    .iter()
                    .map(|key| usage[*key].as_u64())
                    .collect::<Option<Vec<_>>>();
                if let Some(tokens) = tokens {
                    reading.context = Some(ContextUse {
                        used_tokens: tokens.iter().sum(),
                        window_tokens: None,
                        used_percent: None,
                    });
                }
            }
        }
    }
    reading
}

fn codex_context(info: &Value) -> Option<ContextUse> {
    let used = info["last_token_usage"]["total_tokens"].as_u64()?;
    let window = info["model_context_window"].as_u64().filter(|w| *w > 0);
    Some(ContextUse {
        used_tokens: used,
        window_tokens: window,
        used_percent: window.map(|w| percent(used as f64 * 100.0 / w as f64)),
    })
}

/// `None` when the snapshot is absent or belongs to another limit (such as `premium`, which
/// reports no windows), so an older Codex snapshot is used instead.
fn codex_limits(snapshot: &Value) -> Option<Vec<UsageLimit>> {
    if !snapshot.is_object() {
        return None;
    }
    if !(snapshot["limit_id"].is_null() || snapshot["limit_id"] == "codex") {
        return None;
    }
    let limits: Vec<_> = ["primary", "secondary"]
        .iter()
        .filter_map(|key| {
            let window = &snapshot[*key];
            let minutes = window["window_minutes"].as_u64();
            Some(UsageLimit {
                label: window_label(minutes),
                window_minutes: minutes,
                used_percent: percent(window["used_percent"].as_f64()?),
                resets_at: window["resets_at"].as_i64()?,
            })
        })
        .collect();
    (!limits.is_empty()).then_some(limits)
}

fn percent(value: f64) -> u32 {
    if value.is_finite() { value.round().clamp(0.0, 10_000.0) as u32 } else { 0 }
}

fn window_label(minutes: Option<u64>) -> String {
    match minutes {
        Some(10_080) => "Weekly".into(),
        Some(m) if m > 0 && m % 1440 == 0 => format!("{}-day", m / 1440),
        Some(m) if m > 0 && m % 60 == 0 => format!("{}-hour", m / 60),
        Some(m) if m > 0 => format!("{m}-minute"),
        _ => "Limit".into(),
    }
}

/// Fills each Session's usage: its own context, and its harness's newest limits that have not
/// reset by `unix_now`.
pub(crate) fn attach(
    sessions: &mut [crate::Session],
    readings: &HashMap<String, Reading>,
    unix_now: i64,
) {
    let mut newest: HashMap<&str, &Reading> = HashMap::new();
    for session in sessions.iter() {
        let Some(reading) = readings.get(&session.session_id) else { continue };
        if reading.limits_at.is_none() {
            continue;
        }
        let entry = newest.entry(session.harness.as_str()).or_insert(reading);
        if reading.limits_at > entry.limits_at {
            *entry = reading;
        }
    }
    let newest: HashMap<String, Vec<UsageLimit>> = newest
        .into_iter()
        .map(|(harness, reading)| {
            let live = reading.limits.iter().filter(|l| l.resets_at > unix_now).cloned().collect();
            (harness.to_string(), live)
        })
        .collect();
    for session in sessions.iter_mut() {
        let limits = newest.get(&session.harness).cloned().unwrap_or_default();
        let context = readings.get(&session.session_id).and_then(|r| r.context.clone());
        if !limits.is_empty() || context.is_some() {
            session.usage = Some(Usage { limits, context });
        }
    }
}
