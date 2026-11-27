//! Prints the Claude Code and Codex terminal agents running right now.

use agent_pad_core::{ProcessScanner, SystemProcessScanner};

fn main() {
    for agent in SystemProcessScanner.scan() {
        println!(
            "{} pid {} running {}s in {}",
            agent.harness,
            agent.process_id,
            agent.running_seconds,
            agent.project_folder.display()
        );
    }
}
