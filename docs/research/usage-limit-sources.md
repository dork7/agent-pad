# Where usage-limit and token data can be read locally

Checked on 2026-11-28 for tickets 21 (usage limits on Session cards) and 30 (quotas, burn rates, 24-hour token stats). Versions on this machine: Claude Code **2.1.332** (`claude --version`), Codex CLI **0.172.0** (`codex --version`). Local rollout files also come from Codex 0.167.x and 0.169.0, and their field names are the same.

"Verified" means read in the official docs, in the harness source at a release tag, or in local files on this machine. For local files only field names and shapes were inspected. No prompt or conversation content was copied. The numbers in the examples are illustrative. "Unconfirmed" means I could not check it in a primary source.

Codex source is cited at tag `rust-v0.172.0` unless marked `main` (commit `065e18b`, 2026-11-28). Claude Code docs are cited from `code.claude.com` (`docs.claude.com/en/docs/claude-code/*` redirects there).

## 1. Bottom line

| Figure | Claude Code | Codex |
|---|---|---|
| 5-hour limit, % used and reset time | **Only from the status line stdin JSON** (`rate_limits.five_hour`). Needs a `statusLine` command installed in settings. Not in hook input, transcripts or any other file found. | Rollout files: `event_msg` / `token_count` → `rate_limits.primary` (`window_minutes: 300`). No install needed. |
| Weekly limit | Status line only: `rate_limits.seven_day` | Rollout files: `rate_limits.secondary` (`window_minutes: 10080`) |
| Context-window use | Status line: `context_window.used_percentage` and `context_window_size`. Without the status line, the token count in context can be computed from the transcript's last `usage`, but the window size is not in the transcript (unconfirmed how to get it otherwise). | Rollout files: `info.last_token_usage.total_tokens` / `info.model_context_window` |
| Per-response tokens (ticket 30) | Transcript JSONL: `message.usage` on `type: "assistant"` lines, with `timestamp`. No install needed. | Rollout files: `token_usage_record` lines (`usage`, per response) and `token_count` lines (`last_token_usage`), with `timestamp` |

**What has to be installed:** for Codex, nothing beyond today's hooks. The data is in `~/.codex/sessions/**/rollout-*.jsonl`, and every Codex hook payload already carries the file's path as `transcript_path`. For Claude Code, token stats need nothing new: hook payloads already carry `transcript_path`. **Rate limits and the context-window size need a `statusLine` command.** This machine's `~/.claude/settings.json` already has a user `statusLine` (`type`, `command`), so Agent Pad would have to wrap it rather than replace it.

## 2. What Agent Pad already receives

- Claude Code hooks POST to `/hooks/claude`, and Codex hooks POST to `/hooks/codex` (`crates/core/src/server.rs:62-67`). Registered events: `crates/core/src/hooks.rs:31-43` (Claude) and `crates/core/src/hooks/codex.rs:13-24` (Codex).
- The parsed payload `HookEvent` (`crates/core/src/hooks.rs:67-78`) keeps `session_id`, `cwd`, `hook_event_name`, `source`, `notification_type`, `is_interrupt`, `agent_id`, `agent_type` and `tool_name`. **It drops `transcript_path`**, which both harnesses send. This one field is enough to locate the files described below.
- Neither harness puts rate limits in its regular hook input (see §3.2 and §4.3).

## 3. Claude Code

### 3.1 Status line stdin JSON (the only local source of rate limits)

Source: [Customize your status line](https://code.claude.com/docs/en/statusline), "Available data" and "Full JSON schema". Verified.

Fields relevant to tickets 21 and 30:

```json
{
  "session_id": "abc123...",
  "transcript_path": "/path/to/transcript.jsonl",
  "version": "2.1.90",
  "model": { "id": "claude-opus-5-5", "display_name": "Opus" },
  "cost": { "total_cost_usd": 0.01234, "total_duration_ms": 45000, "total_api_duration_ms": 2300 },
  "context_window": {
    "total_input_tokens": 15500,
    "total_output_tokens": 1200,
    "context_window_size": 200000,
    "used_percentage": 8,
    "remaining_percentage": 92,
    "current_usage": {
      "input_tokens": 8500, "output_tokens": 1200,
      "cache_creation_input_tokens": 5000, "cache_read_input_tokens": 2000
    }
  },
  "exceeds_200k_tokens": false,
  "rate_limits": {
    "five_hour": { "used_percentage": 23.5, "resets_at": 1738425600 },
    "seven_day": { "used_percentage": 41.2, "resets_at": 1738857600 },
    "spend_limit": { "used_percentage": 62.8, "resets_at": 1740787200,
                     "used_usd": 314.12, "limit_usd": 500, "period": "monthly" }
  }
}
```

- `rate_limits.five_hour.used_percentage` and `rate_limits.seven_day.used_percentage` run from 0 to 100. `resets_at` is in Unix epoch seconds.
- When fields are missing (quoted from the docs): "`rate_limits`: appears only for claude.ai Pro, Max, and Ultra subscribers, or behind a Claude apps gateway that sets a spend limit for you. Even then, it appears only after the first API response in the session. Each window (`five_hour`, `seven_day`, `spend_limit`) may be independently absent, and Claude Code drops a window once its `resets_at` time passes." API-key users get no `rate_limits`.
- `spend_limit` requires v2.1.251+. `used_usd`, `limit_usd` and `period` require v2.1.284+ and can arrive after the percentage.
- `context_window.used_percentage` and `remaining_percentage` "may be `null` early in the session". `current_usage` is `null` before the first response and `null` or all zeros after `/compact`. `used_percentage` is computed from input tokens only: `input_tokens + cache_creation_input_tokens + cache_read_input_tokens`.
- When it runs (docs, "When the status line updates"): once at session start or resume, then on each new assistant message, when `/compact` finishes, on permission-mode or vim changes, on a `refreshInterval` tick, and when a rate-limit window reaches `resets_at`. Updates are debounced at 300 ms, and an in-flight script is cancelled when a new update fires. Each session runs its own command with its own `session_id`, so the data can be attributed to a session.
- Conditions for it to run (docs, "Troubleshooting"): the workspace must be trusted. If `disableAllHooks` is true outside managed settings, the status line is disabled. Under `allowManagedHooksOnly`, only a managed `statusLine` runs. Showing a status line only in interactive sessions (not `claude -p`) is **unconfirmed**: the docs don't say.

### 3.2 Hook input

Source: [Hooks reference](https://code.claude.com/docs/en/hooks). Verified by reading the whole page in three parts.

- Common input fields: `session_id`, `prompt_id`, `transcript_path`, `cwd`, `scratchpad_dir`, `permission_mode`, `effort`, `hook_event_name`, plus `agent_id` and `agent_type` for subagents. **None carries rate limits, cost or context-window figures.**
- Partial token data in specific events:
  - `PreModelSwitch` / `PostModelSwitch`: `context_tokens` (input, cache read, cache creation and output of the last main-conversation response, combined), `prompt_cache_warm`, `cache_ttl`, `estimated_cache_write_usd`, `pricing`.
  - `SessionStart` with `source` `resume` or `fork`: `context_tokens` and `estimated_cache_write_usd` (v2.1.251+).
  - `PostToolUse` for a completed Agent call: `tool_response.totalTokens` and `tool_response.usage` (`input_tokens`, `output_tokens`, `cache_creation_input_tokens`, `cache_read_input_tokens`), covering only the subagent's final request.
- Limit events with no figures:
  - `StopFailure` has `error: "rate_limit"`, with `error_details` such as `"429 Too Many Requests"`.
  - `Notification` has the `notification_type` values `quota_auto_resume_fired`, `quota_auto_resume_stale` and `quota_auto_resume_disabled`.

  These say *that* a limit was hit, not how much is used or when it resets. Agent Pad registers neither `StopFailure` nor these notification types today (`crates/core/src/hooks.rs:31-43`).

### 3.3 Installing a status line, and coexisting with the user's

- Shape (docs, "Manually configure a status line"): one object, not an array, in user settings (`~/.claude/settings.json`) or project settings:

  ```json
  { "statusLine": { "type": "command", "command": "~/.claude/statusline.sh", "padding": 2, "refreshInterval": 5 } }
  ```

  `padding` is optional and defaults to 0. `refreshInterval` is optional, in seconds, with a minimum of 1. The command receives the JSON on stdin and prints the line to stdout. `COLUMNS` and `LINES` are set.
- **It is the only documented way to get rate limits locally.** Checked and found empty: the hook inputs (§3.2), the transcript JSONL (no rate-limit fields among assistant or system line keys), `~/.claude/sessions/<pid>.json` (keys: pid, sessionId, cwd, status, version, …; no limits), and `~/.claude/stats-cache.json` (§5.1).
- **Coexisting:** since there is only one `statusLine`, the documented options are replace or wrap. A wrapper is a command that reads stdin, forwards a copy to Agent Pad's loopback listener, then pipes the same bytes to the user's original command and passes its stdout through unchanged. That gives the user the same line. This is a design inference: the docs neither describe chaining nor forbid it. The wrapper must:
  - keep the user's `padding` and `refreshInterval`;
  - finish fast, because a slow script gets cancelled by the next update;
  - use the same receipt and restore logic as `hooks.rs` (original bytes restored if untouched).
- A `statusLine` in a project's `.claude/settings.json` presumably overrides the user-level one under the general settings precedence, which would hide Agent Pad's wrapper in that project. This is **unconfirmed for `statusLine` specifically**.
- This machine already has a user `statusLine` (keys `type`, `command`), so the "replace" option would break the user's own setup.

### 3.4 Transcript JSONL (per-response tokens)

Location: `~/.claude/projects/<encoded-cwd>/<session-id>.jsonl`. Subagent transcripts are in `~/.claude/projects/<encoded-cwd>/<session-id>/subagents/*.jsonl`, with `isSidechain: true` and `agentId`. The path arrives as `transcript_path` in every hook payload. Verified locally (v2.1.332). The file format is **not documented** by Anthropic. The `usage` object inside mirrors the Messages API usage object.

Shape of a `type: "assistant"` line (only the relevant keys):

```json
{
  "type": "assistant",
  "timestamp": "2026-11-28T07:13:48.820Z",
  "sessionId": "…", "requestId": "…", "isSidechain": false, "version": "2.1.332",
  "message": {
    "id": "msg_…", "model": "claude-sonnet-5-5",
    "usage": {
      "input_tokens": 2,
      "cache_creation_input_tokens": 23456,
      "cache_read_input_tokens": 31689,
      "output_tokens": 338,
      "output_tokens_details": { "thinking_tokens": 115 },
      "cache_creation": { "ephemeral_1h_input_tokens": 23456, "ephemeral_5m_input_tokens": 0 },
      "server_tool_use": { "web_search_requests": 0, "web_fetch_requests": 0 },
      "service_tier": "standard", "speed": "standard",
      "iterations": [ { "input_tokens": 2, "output_tokens": 338, "…": "…" } ]
    }
  }
}
```

**Duplication trap:** one API response is written as several `assistant` lines, one per content block, sharing the same `message.id`. The `usage` is identical on each (local check: 71 lines for 43 distinct ids, with matching usage on all 43). Count each `message.id` (or `requestId`) once.

## 4. Codex CLI

### 4.1 Rollout files (rate limits, context, tokens, all in one place)

Location: `~/.codex/sessions/YYYY/MM/DD/rollout-<timestamp>-<thread-id>.jsonl`. Files older than 7 days get compressed to `.jsonl.zst` in the background (`codex-rs/rollout/src/compression.rs:371`, `MIN_ROLLOUT_AGE = 7 days`, `main`). This machine has 6 `.zst` and 70 `.jsonl` files. Each line is `{ "timestamp", "ordinal", "type", "payload" }`. The persistence policy keeps `EventMsg::TokenCount` and `RolloutItem::TokenUsageRecord` (`codex-rs/rollout/src/policy.rs:49,139`, `main`). Non-interactive `codex exec` runs write rollouts too (seen locally with `originator: "codex_exec"`).

**`event_msg` / `token_count`.** Struct `TokenCountEvent { info: Option<TokenUsageInfo>, rate_limits: Option<RateLimitSnapshot> }` (`codex-rs/protocol/src/protocol.rs:2700`). Local example (v0.172.0):

```json
{"timestamp":"2026-11-28T06:49:58.542Z","type":"event_msg","payload":{
  "type":"token_count",
  "info":{
    "total_token_usage":{"input_tokens":17735,"cached_input_tokens":7040,"cache_write_input_tokens":0,
                         "output_tokens":182,"reasoning_output_tokens":27,"total_tokens":17917},
    "last_token_usage":{ "…same keys…" },
    "last_usage_includes_reasoning":true,
    "model_context_window":258400},
  "rate_limits":{
    "limit_id":"codex","limit_name":null,
    "primary":{"used_percent":31.0,"window_minutes":300,"resets_at":1795853277},
    "secondary":{"used_percent":24.0,"window_minutes":10080,"resets_at":1796226788},
    "credits":{"has_credits":false,"unlimited":false,"balance":null},
    "individual_limit":null,"spend_control_reached":null,
    "plan_type":"<plan>","rate_limit_reached_type":null}}}
```

- `RateLimitWindow` (`protocol.rs:2749`): `used_percent: f64` ("Percentage of the allowance consumed during the window. **Can exceed 100.**"), `window_minutes: Option<i64>`, `resets_at: Option<i64>` (Unix seconds).
- `RateLimitSnapshot` (`protocol.rs:2706`) has `limit_id`, `limit_name`, an optional `normal_model_slug` (omitted when absent), `primary`, `secondary`, `credits`, `individual_limit` (`SpendControlLimitSnapshot { limit, used, remaining_percent, resets_at }`, `protocol.rs:2768`), `spend_control_reached`, `plan_type` and `rate_limit_reached_type`. The last is one of `rate_limit_reached`, `workspace_owner_credits_depleted`, `workspace_member_credits_depleted`, `workspace_owner_usage_limit_reached` or `workspace_member_usage_limit_reached` (`protocol.rs:2725`).
- "Primary" and "weekly" are not names in the source. The window length comes from `window_minutes`. Local data: 3,188 snapshots with `(300, 10080)`, 2 with `(300, null)`, and 5 with `limit_id: "premium"`, both windows `null` and `rate_limit_reached_type: "workspace_member_credits_depleted"`. Label windows by `window_minutes` and handle a missing window or a non-`codex` `limit_id`.
- `info` can be `null` (seen locally on 0.167.x), and so can `rate_limits` (by the type).
- Context use: the TUI treats `last_token_usage.total_tokens` as the tokens in context (`TokenUsage::tokens_in_context_window`, `protocol.rs:2796`) against `model_context_window`. Its "% left" subtracts a 12,000-token baseline (`percent_of_context_window_remaining`, `protocol.rs:2810`, `BASELINE_TOKENS`). `task_started` also carries `model_context_window`.
- Rate limits are per account, not per session. The newest `token_count` across all rollout files is the current snapshot.

**`token_usage_record`.** One per completed model response. Struct `TokenUsageRecord` (`protocol.rs:2622`): `thread_id`, `turn_id`, `session_id`, `root_turn_id`, `response_id`, `usage`, `turn_token_usage` and `thread_token_usage`, all three of type `TokenUsage`.

**`TokenUsage`** (`protocol.rs:2599`): `input_tokens`, `cached_input_tokens`, `cache_write_input_tokens` (`#[serde(default)]`, so older files may lack it), `output_tokens`, `reasoning_output_tokens` and `total_tokens`. `cached_input_tokens` is a **subset** of `input_tokens` (`non_cached_input = input_tokens - cached_input_tokens`, `protocol.rs:2787`). This is unlike Claude, where cache fields are separate from `input_tokens`.

**Version history of field names** (from `protocol.rs` at tags):

| Tag | Field names |
|---|---|
| rust-v0.40.0 | flat `primary_used_percent`, `secondary_used_percent`, `primary_window_minutes`, … |
| rust-v0.43.0 to rust-v0.46.0 | nested `primary`/`secondary` with `used_percent` and `resets_in_seconds` |
| rust-v0.48.0, rust-v0.50.0 through rust-v0.172.0 | `resets_at` (epoch seconds) |

All local files (0.167.0-alpha to 0.172.0) use the current shape.

### 4.2 Other Codex state

- `~/.codex/state_5.sqlite` and others exist. The `state` crate has a `rate_limits` field on thread rows (`codex-rs/state/src/runtime/threads.rs:4020`, `main`, set to `None` there). I did not inspect the database, so **reading limits from SQLite is unconfirmed**. Rollout files are the documented-by-source path.
- The app-server's rate-limit read (`account/rateLimits/read`) was not investigated. It would likely contact OpenAI, which the "nothing leaves the computer" goal rules out. **Unconfirmed.**

### 4.3 Codex hooks and `notify`

- Hook input schemas (`codex-rs/hooks/schema/generated/*.command.input.schema.json`, `main`) for `Stop`, `SessionStart` and `UserPromptSubmit`: `session_id`, `cwd`, `model`, `permission_mode`, `hook_event_name`, `transcript_path` and event fields. **No rate limits or token counts.** `transcript_path` is the rollout file, so it leads to §4.1.
- `PostModelRequest` hook (`codex-rs/hooks/src/events/model_request.rs:26`, present at rust-v0.172.0) carries `token_usage: TokenUsage | null`, `status`, `response_id` and `error`. It has **no rate limits**, and Agent Pad does not register it. I could not fetch the hooks docs (`developers.openai.com/codex/hooks` redirects to `learn.chatgpt.com/docs/hooks`, which timed out), so whether it is **documented is unconfirmed**.
- Legacy `notify` (`codex-rs/hooks/src/legacy_notify.rs:29`) sends `agent-turn-complete` with `thread-id`, `turn-id`, `cwd`, `client`, `input-messages` and `last-assistant-message`. **No usage data.**

## 5. Ticket 30: token data for 24-hour stats and burn rates

| | Claude Code | Codex |
|---|---|---|
| Per-response record | `assistant` line, deduped by `message.id` | `token_usage_record` (per `response_id`), or `token_count.info.last_token_usage` |
| Timestamp | line `timestamp` (ISO 8601 UTC) | line `timestamp` (ISO 8601 UTC) |
| Input | `input_tokens` (excludes cache) | `input_tokens` (includes cached) |
| Cache read | `cache_read_input_tokens` | `cached_input_tokens` |
| Cache write | `cache_creation_input_tokens` (+ `cache_creation.ephemeral_5m/1h_input_tokens`) | `cache_write_input_tokens` |
| Output | `output_tokens` (+ `output_tokens_details.thinking_tokens`) | `output_tokens` (+ `reasoning_output_tokens`) |
| Model | `message.model` | `turn_context.model` |
| Subagents | separate files under `<session>/subagents/` | `thread_id` / `root_turn_id` / `initiating_agent_path` (sub-threads share the rollout model; how they are filed was not checked) |
| Turn timing | `system` lines with `subtype: "turn_duration"`, `durationMs` | `task_complete`: `started_at`, `completed_at`, `duration_ms` |

- **24-hour bars:** both harnesses give per-response counts with timestamps. Summing over the last 24 hours means scanning files modified in the last 24 hours: Claude under `~/.claude/projects/**`, Codex under `~/.codex/sessions/YYYY/MM/DD/` for today and yesterday. Rollouts are compressed only after 7 days, so the 24-hour window stays plain JSONL.
- **Burn rate:** the most direct measure is percentage points per hour of a quota, from successive snapshots of `used_percent` (Codex) or `used_percentage` (Claude, status line only) within one window, i.e. the same `resets_at`. A token-per-hour rate is computable from the tables above for both harnesses, but tokens cannot be converted to quota percent: neither harness exposes the absolute limit. Without the status line, Claude Code gets a token burn rate but **no quota burn rate**.

### 5.1 `~/.claude/stats-cache.json` (not usable)

This file has `dailyModelTokens[{date, tokensByModel}]`, `dailyActivity`, `modelUsage`, `hourCounts` and `version: 5`. But on this machine `lastComputedDate` is 2026-08-12 and the file was last written in August. It is undocumented, has daily granularity, and is stale, so it is not a source for live 24-hour stats.

## 6. Risks

1. **Undocumented file formats.** Claude transcript JSONL and Codex rollout JSONL are internal formats. Codex rate-limit field names changed twice (flat → `resets_in_seconds` → `resets_at`) between v0.40 and v0.48. Claude's assistant lines carry many fields that appeared recently (`iterations`, `speed`, `fallback_credit`). Parse defensively, ignore unknown fields, and show nothing on a missing field, as ticket 21 requires.
2. **The status line is documented, but installing it is invasive.** There is only one `statusLine` per settings file, and the user already has one here. Wrapping adds latency to every status line refresh, and an in-flight script is cancelled on each new update. It is skipped in untrusted folders and disabled by `disableAllHooks` or `allowManagedHooksOnly`, and a project-level `statusLine` may shadow it (unconfirmed).
3. **Claude rate limits are subscriber-only** (Pro, Max, Ultra or a gateway), only appear after the first response, and windows vanish once `resets_at` passes. API-key users will never see them.
4. **Codex `used_percent` can exceed 100**, windows can be `null`, and other `limit_id`s (`premium`) appear with no windows. Do not hard-code primary = 5 h and secondary = weekly; read `window_minutes`.
5. **Account-wide versus per-session.** Both harnesses' limits are per account. Showing them per Session card repeats the same figure. Context use is per session.
6. **Transcript duplication** (Claude): count by `message.id`, or totals inflate about 1.6× (from the local sample).
7. **Codex docs could not be fetched** (`learn.chatgpt.com` timed out). Codex claims here rest on source at rust-v0.172.0 and on local files.
8. **Staleness:** a rollout's last `token_count` is only as fresh as the last Codex turn. Hide snapshots whose `resets_at` has passed, as ticket 21 asks.

## 7. Recommendation for ticket 21 scope

**Option 1: full, including the status line install.**
- Install a wrapping `statusLine` with the same consent, preview and receipt flow as hooks, and add `transcript_path` to `HookEvent`.
- **Claude Code shows:** 5-hour and weekly % used plus reset time (subscribers only), the spend limit (gateway), context % and window size, session cost, and a quota burn rate from successive snapshots.
- **Codex shows:** primary and weekly % plus reset time, context % (`last_token_usage.total_tokens / model_context_window`), and the reached type.
- Ticket 30 gets everything it asks for.
- Cost: a second settings mutation in a field the user already customises, the wrapper's latency, and the trust and managed-settings edge cases.

**Option 2: only data already received or readable from files.**
- No new install. Keep `transcript_path` from hook payloads and tail the files.
- **Codex shows:** everything in Option 1. The rollout has full limits, resets and context.
- **Claude Code shows:** no 5-hour or weekly limits and no reset times. It does show:
  - context *tokens* (from the last assistant `usage`: `input + cache_creation + cache_read`, the same formula as `used_percentage`), but no percentage, because the window size is not in the transcript;
  - per-response tokens for 24-hour bars and a token-per-hour rate;
  - a "rate limit hit" marker if `StopFailure` (`error: "rate_limit"`) is registered.
- Ticket 21's acceptance line "for Claude Code, the 5-hour and weekly limits" **cannot be met** under this option. Following the ticket's "never a guess" rule, the card shows nothing for those figures.

A middle path is Option 2 now, with the status line wrapper as an opt-in setting ("Show Claude Code usage limits: installs a status line wrapper"). That keeps the default install footprint unchanged and gives Claude Code rate limits only to users who agree.
