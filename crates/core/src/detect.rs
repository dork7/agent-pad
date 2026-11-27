//! Finds Claude Code and Codex terminal agents that are already running, by looking at the
//! process list. They never sent hook events, so what is known is limited: the process, its
//! folder and how long it has run.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// An agent process found by a scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedAgent {
    pub process_id: u32,
    /// `claude` or `codex`.
    pub harness: &'static str,
    pub project_folder: PathBuf,
    /// Seconds since the process started.
    pub running_seconds: u64,
}

/// Where running agents come from. Replaced with a fake in tests.
pub trait ProcessScanner: Send + Sync {
    fn scan(&self) -> Vec<DetectedAgent>;
}

/// Scanning is off unless the app turns it on, so tests and tools never see real agents.
pub(crate) struct NoScanner;

impl ProcessScanner for NoScanner {
    fn scan(&self) -> Vec<DetectedAgent> {
        Vec::new()
    }
}

/// Reads `ps`, then each match's working directory.
pub struct SystemProcessScanner;

impl ProcessScanner for SystemProcessScanner {
    fn scan(&self) -> Vec<DetectedAgent> {
        if cfg!(windows) {
            return Vec::new();
        }
        let Ok(output) = Command::new("ps")
            .args(["-axo", "pid=,etime=,command="])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            return Vec::new();
        };
        parse_ps(&String::from_utf8_lossy(&output.stdout))
            .into_iter()
            .filter_map(|(process_id, harness, running_seconds)| {
                Some(DetectedAgent {
                    process_id,
                    harness,
                    project_folder: working_directory(process_id)?,
                    running_seconds,
                })
            })
            .collect()
    }
}

/// Subcommands and flags of background services that are not an agent session someone is using.
const SERVICE_MARKERS: &[&str] = &["exec-server", "app-server", "mcp-server", "mcp", "--chrome-native-host", "--listen", "--help", "--version"];

/// `(pid, harness, seconds running)` for each terminal agent in `ps -axo pid=,etime=,command=`.
pub(crate) fn parse_ps(text: &str) -> Vec<(u32, &'static str, u64)> {
    text.lines()
        .filter_map(|line| {
            let (pid, rest) = line.trim_start().split_once(char::is_whitespace)?;
            let (etime, command) = rest.trim_start().split_once(char::is_whitespace)?;
            let pid: u32 = pid.parse().ok()?;
            let seconds = parse_etime(etime)?;
            let command = command.trim_start();
            let program = command.split_whitespace().next()?;
            let harness = match Path::new(program).file_name()?.to_str()? {
                "claude" => "claude",
                "codex" => "codex",
                _ => return None,
            };
            // Desktop apps bundle these programs as helpers; they are not terminal sessions.
            if program.contains(".app/") || command.split_whitespace().any(|arg| SERVICE_MARKERS.contains(&arg)) {
                return None;
            }
            Some((pid, harness, seconds))
        })
        .collect()
}

/// `ps` elapsed time: `[[dd-]hh:]mm:ss`.
fn parse_etime(text: &str) -> Option<u64> {
    let (days, rest) = match text.split_once('-') {
        Some((days, rest)) => (days.parse::<u64>().ok()?, rest),
        None => (0, text),
    };
    let fields: Vec<u64> = rest.split(':').map(|f| f.parse().ok()).collect::<Option<_>>()?;
    let seconds = match fields[..] {
        [m, s] => m * 60 + s,
        [h, m, s] => (h * 60 + m) * 60 + s,
        _ => return None,
    };
    Some(days * 86_400 + seconds)
}

fn working_directory(pid: u32) -> Option<PathBuf> {
    if let Ok(path) = std::fs::read_link(format!("/proc/{pid}/cwd")) {
        return Some(path);
    }
    let output = Command::new("lsof")
        .args(["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.strip_prefix('n'))
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_agents_are_found_and_helpers_and_desktop_apps_are_not() {
        let ps = "\
  101     05:07 claude
  102  1-02:03:04 /Users/me/.local/bin/codex --model gpt-5
  103       00:09 /Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex exec-server
  104       00:09 /Applications/Claude.app/Contents/MacOS/Claude
  105       00:09 codex app-server --listen stdio
  106       00:30 vim claude.md
  107       12:00 /opt/homebrew/bin/claude --resume
  108       12:00 /Users/me/.local/bin/claude --chrome-native-host
  109       12:00 claude mcp serve
";
        assert_eq!(
            parse_ps(ps),
            [
                (101, "claude", 307),
                (102, "codex", 93_784),
                (107, "claude", 720),
            ]
        );
    }

    #[test]
    fn elapsed_times_parse_in_every_ps_format() {
        assert_eq!(parse_etime("00:09"), Some(9));
        assert_eq!(parse_etime("12:34"), Some(754));
        assert_eq!(parse_etime("01:02:03"), Some(3723));
        assert_eq!(parse_etime("2-00:00:01"), Some(172_801));
        assert_eq!(parse_etime("nope"), None);
    }
}
