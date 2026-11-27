# 35: Scan for agents that were already running

**What to build:** Agents started before the hooks were installed never send events, so they were invisible. The Core now scans the process list for Claude Code and Codex terminal agents and lists each as a **Session** marked Detected: the harness, project folder and how long it has run. The status is unknown (shown as "Detected", not a guessed Running or Done), and there are no tool counts or subagents. A Detected session is hidden once the same agent reports through hooks (matched by process ID, or by harness and folder when the hook sent no process ID). Run and Implement raise the detected process's window like any other session. Desktop apps and helper processes (`.app` bundles, `exec-server`, `app-server`, `mcp`, `--chrome-native-host`) are not listed.

**Blocked by:** #14, #24

**Status:** done (manual checks pending)

**GitHub:** —

- [x] A running `claude` or `codex` terminal process appears as a Detected session with its folder and running time
- [x] Desktop apps and helper processes are not listed
- [x] An agent that also reports through hooks is listed once, from its hook events
- [x] Scans are cached for 5 seconds, and scanning is off unless the app turns it on, so tests never see real agents
- [x] Run and Implement target a detected session's process
- [x] The phone and the Console label the session "Detected", not a status
- [ ] Windows: not supported yet, the scan returns nothing
- [ ] Optional follow-up: read recent Claude and Codex transcript files to guess Running or Done for detected sessions
