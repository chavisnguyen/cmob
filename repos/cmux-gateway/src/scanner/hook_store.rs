use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use crate::protocol::event::AgentLifecycleState;

/// Single session record stored in ~/.cmuxterm/*-hook-sessions.json
/// Sources:
/// - ref/cmux/agent-chat/transcript-sources.ts:1-60
/// - ref/cmux/CLI/cmux.swift:2337-2382
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HookSessionRecord {
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "surfaceId")]
    pub surface_id: String,
    #[serde(rename = "workspaceId")]
    pub workspace_id: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(rename = "agentLifecycle", default)]
    pub agent_lifecycle: Option<String>,
    #[serde(rename = "runtimeStatus", default)]
    pub runtime_status: Option<String>,
    #[serde(rename = "transcriptPath", default)]
    pub transcript_path: Option<String>,
    #[serde(rename = "lastBody", default)]
    pub last_body: Option<String>,
    #[serde(rename = "lastSubtitle", default)]
    pub last_subtitle: Option<String>,
    #[serde(rename = "hookEventName", default)]
    pub hook_event_name: Option<String>,
    #[serde(rename = "updatedAt", default)]
    pub updated_at: Option<f64>,
    #[serde(rename = "startedAt", default)]
    pub started_at: Option<f64>,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(rename = "turnSettled", default)]
    pub turn_settled: Option<bool>,
    #[serde(rename = "launchCommand", default)]
    pub launch_command: Option<HookLaunchCommand>,
    /// Inferred or explicit agent kind ("claude", "antigravity", "codex", "kiro")
    #[serde(default)]
    pub agent_kind: Option<String>,
    #[serde(rename = "toolName", default)]
    pub tool_name: Option<String>,
    /// True when this record belongs to a subagent/sidechain worker rather than the main chat.
    #[serde(skip)]
    pub is_subagent: bool,
}

const STALE_AFTER_SECS: f64 = 30.0 * 60.0;
const TAIL_BYTES: u64 = 512 * 1024;
const MAX_STATIC_CACHE: usize = 512;

fn file_mtime_and_len(path: &Path) -> Option<(u128, u64)> {
    let meta = fs::metadata(path).ok()?;
    let ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some((ns, meta.len()))
}

static LAST_RECORD_CACHE: LazyLock<Mutex<HashMap<String, (u128, u64, Option<serde_json::Value>)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Last complete JSON record of a JSONL file (reads only the tail, cached by mtime+len).
pub(crate) fn last_jsonl_record(path: &str) -> Option<serde_json::Value> {
    let (mtime_ns, len) = file_mtime_and_len(Path::new(path))?;
    if let Ok(c) = LAST_RECORD_CACHE.lock() {
        if let Some((cm, cl, val)) = c.get(path) {
            if *cm == mtime_ns && *cl == len {
                return val.clone();
            }
        }
    }
    let mut f = fs::File::open(path).ok()?;
    let start = len.saturating_sub(TAIL_BYTES);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let rec = text
        .lines()
        .rev()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .find_map(|l| serde_json::from_str::<serde_json::Value>(l).ok());
    if let Ok(mut c) = LAST_RECORD_CACHE.lock() {
        if c.len() >= MAX_STATIC_CACHE {
            c.clear();
        }
        c.insert(path.to_string(), (mtime_ns, len, rec.clone()));
    }
    rec
}

/// Antigravity transcript_full.jsonl: a turn ends with `PLANNER_RESPONSE`, `status: DONE`, and no
/// `tool_calls`. Measured on 226 local transcripts: 1256/1257 records right before the next
/// `USER_INPUT` match; mid-turn matches (521) are followed by a `SYSTEM_MESSAGE` wake-up in 506 cases,
/// i.e. the agent finished and waits for helpers (Orca does not show working then either:
/// `workingMode: 'monitoring'` => null, native-chat-live-status.ts:100).
pub fn antigravity_record_is_final_reply(r: &serde_json::Value) -> bool {
    r.get("type").and_then(|t| t.as_str()) == Some("PLANNER_RESPONSE")
        && r.get("status").and_then(|t| t.as_str()) == Some("DONE")
        && r.get("tool_calls").map_or(true, |t| t.is_null() || t.as_array().is_some_and(|a| a.is_empty()))
}

/// True when the last Antigravity JSONL record is a `PLANNER_RESPONSE` waiting on `ask_question` /
/// `ask_permission` (verified live: cmux keeps `hookEventName: "PreInvocation"` and `runtimeStatus:
/// "running"` while `agy`'s TUI question menu blocks for user selection).
pub fn antigravity_record_is_awaiting_input(r: &serde_json::Value) -> bool {
    r.get("type").and_then(|t| t.as_str()) == Some("PLANNER_RESPONSE")
        && r.get("status").and_then(|t| t.as_str()) == Some("DONE")
        && r.get("tool_calls")
            .and_then(|t| t.as_array())
            .is_some_and(|calls| {
                calls.iter().any(|tc| {
                    matches!(
                        tc.get("name").and_then(|n| n.as_str()),
                        Some("ask_question" | "ask_permission" | "AskUserQuestion" | "ask_user_question")
                    )
                })
            })
}

/// Codex subagent rollouts (`thread_source: "subagent"`) carry their parent in `session_meta.payload`
/// (`parent_thread_id`, also `source.subagent.thread_spawn.parent_thread_id`). Verified on
/// ~/.codex/sessions/2026/11/14/rollout-*-01a1d922-7cdb-*.jsonl (parent `01a1d910-...`, source `cli`).
pub fn codex_parent_thread_id(first_line: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(first_line.trim()).ok()?;
    if v.get("type").and_then(|t| t.as_str()) != Some("session_meta") {
        return None;
    }
    let payload = v.get("payload")?;
    payload
        .get("parent_thread_id")
        .or_else(|| payload.pointer("/source/subagent/thread_spawn/parent_thread_id"))
        .and_then(|x| x.as_str())
        .map(str::to_string)
}

/// `~/.codex/sessions/<Y>/<M>/<D>/rollout-<timestamp>-<thread id>.jsonl` for a thread id.
pub fn find_codex_rollout(thread_id: &str, near: &Path) -> Option<PathBuf> {
    let suffix = format!("-{thread_id}.jsonl");
    let matches_in = |dir: &Path| -> Option<PathBuf> {
        fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("rollout-") && n.ends_with(&suffix))
        })
    };
    // Parent and child are normally created on the same day.
    if let Some(found) = near.parent().and_then(matches_in) {
        return Some(found);
    }
    // Otherwise walk the date tree, newest first.
    let root = near.ancestors().find(|a| a.file_name().and_then(|n| n.to_str()) == Some("sessions"))?;
    let sorted_dirs = |dir: &Path| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = fs::read_dir(dir)
            .map(|r| r.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
            .unwrap_or_default();
        v.sort();
        v.reverse();
        v
    };
    for y in sorted_dirs(root) {
        for m in sorted_dirs(&y) {
            for d in sorted_dirs(&m) {
                if let Some(found) = matches_in(&d) {
                    return Some(found);
                }
            }
        }
    }
    None
}

static CODEX_ROLLOUT_CACHE: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Upper bound when reading the first line of a transcript (a corrupt/huge single-line file must not
/// be pulled into memory every scan). Codex `session_meta` lines are far smaller than this.
const MAX_FIRST_LINE_BYTES: u64 = 1024 * 1024;

/// The hook record's `sessionId` is the user's conversation, but its `transcriptPath` is overwritten
/// by whichever thread fired the latest hook, including subagents. Follow `parent_thread_id` up to
/// the top-level rollout (max 4 hops). Returns the input path when it is already top-level or the
/// parent rollout cannot be found.
pub fn resolve_codex_top_level_rollout(path: &str) -> String {
    if let Some(hit) = CODEX_ROLLOUT_CACHE.lock().ok().and_then(|c| c.get(path).cloned()) {
        return hit;
    }
    let mut current = PathBuf::from(path);
    let mut all_complete_lines = true;
    for _ in 0..4 {
        let Ok(file) = fs::File::open(&current) else { return path.to_string() };
        let mut first = String::new();
        if BufReader::new(std::io::Read::take(file, MAX_FIRST_LINE_BYTES))
            .read_line(&mut first)
            .is_err()
            || first.trim().is_empty()
        {
            return path.to_string(); // not written yet: do not cache
        }
        if !first.ends_with('\n') {
            all_complete_lines = false;
        }
        match codex_parent_thread_id(&first).and_then(|id| find_codex_rollout(&id, &current)) {
            Some(parent) => current = parent,
            None => break,
        }
    }
    let resolved = current.to_string_lossy().into_owned();
    if all_complete_lines
        && let Ok(mut c) = CODEX_ROLLOUT_CACHE.lock()
    {
        if c.len() >= MAX_STATIC_CACHE {
            c.clear();
        }
        c.insert(path.to_string(), resolved.clone());
    }
    resolved
}

/// transcript path -> parent session id (`None` = top-level). The first transcript line never
/// changes once newline-terminated, so it is read once per path.
static PARENT_CACHE: LazyLock<Mutex<HashMap<String, Option<String>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static SIDECHAIN_CACHE: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static CODEX_IS_SUBAGENT_CACHE: LazyLock<Mutex<HashMap<String, bool>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn is_codex_subagent_rollout(path: &str) -> bool {
    if let Some(hit) = CODEX_IS_SUBAGENT_CACHE.lock().ok().and_then(|c| c.get(path).copied()) {
        return hit;
    }
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    let mut first = String::new();
    if BufReader::new(std::io::Read::take(file, MAX_FIRST_LINE_BYTES))
        .read_line(&mut first)
        .is_err()
        || first.trim().is_empty()
    {
        return false;
    }
    let res = codex_parent_thread_id(&first).is_some();
    if first.ends_with('\n')
        && let Ok(mut c) = CODEX_IS_SUBAGENT_CACHE.lock()
    {
        if c.len() >= MAX_STATIC_CACHE {
            c.clear();
        }
        c.insert(path.to_string(), res);
    }
    res
}

pub fn is_claude_sidechain_file(path: &str) -> bool {
    if let Some(hit) = SIDECHAIN_CACHE.lock().ok().and_then(|c| c.get(path).copied()) {
        return hit;
    }
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    let mut first = String::new();
    if BufReader::new(std::io::Read::take(file, MAX_FIRST_LINE_BYTES))
        .read_line(&mut first)
        .is_err()
        || first.trim().is_empty()
    {
        return false;
    }
    let sidechain = serde_json::from_str::<serde_json::Value>(first.trim())
        .ok()
        .and_then(|v| v.get("isSidechain").and_then(|s| s.as_bool()))
        == Some(true);
    if first.ends_with('\n')
        && let Ok(mut c) = SIDECHAIN_CACHE.lock()
    {
        if c.len() >= MAX_STATIC_CACHE {
            c.clear();
        }
        c.insert(path.to_string(), sidechain);
    }
    sidechain
}

/// Parent conversation of a subagent transcript, from its first JSONL record.
/// Verified on real Antigravity transcripts (~/.gemini/antigravity-cli/brain/<id>/.system_generated/logs/
/// transcript_full.jsonl): a top-level conversation starts with `"type":"USER_INPUT"`; a subagent starts
/// with `"type":"SYSTEM_MESSAGE"` whose content contains `sender=<parent-uuid>`.
/// `sender=<uuid>` inside an Antigravity SYSTEM_MESSAGE `content`.
pub fn parse_system_message_sender(content: &str) -> Option<String> {
    let start = content.find("sender=")? + "sender=".len();
    let id: String = content[start..]
        .chars()
        .take_while(|c| c.is_ascii_hexdigit() || *c == '-')
        .collect();
    (id.len() == 36).then_some(id)
}

pub fn parse_subagent_parent(first_line: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(first_line.trim()).ok()?;
    if v.get("type").and_then(|t| t.as_str()) != Some("SYSTEM_MESSAGE") {
        return None;
    }
    let content = v.get("content").and_then(|c| c.as_str())?;
    let start = content.find("sender=")? + "sender=".len();
    let id: String = content[start..]
        .chars()
        .take_while(|c| c.is_ascii_hexdigit() || *c == '-')
        .collect();
    (id.len() == 36).then_some(id)
}

impl HookSessionRecord {
    /// True when this hook record represents a subagent worker (Antigravity, Claude, or Codex).
    pub fn is_subagent_session(&self) -> bool {
        if self.is_subagent || self.parent_session_id().is_some() {
            return true;
        }
        if self.resolved_agent_kind() == "claude" {
            if let Some(path) = self.transcript_path.as_deref() {
                if is_claude_sidechain_file(path) {
                    return true;
                }
            }
        }
        false
    }

    /// Completion timestamp of the latest finished turn in the transcript (if available), used to
    /// deduplicate turn notifications (matching Orca `turnCompletedAt`).
    pub fn turn_completed_stamp(&self) -> Option<f64> {
        use crate::scanner::turn_marks::{cached_claude_mark, cached_codex_mark, TurnMark};
        let kind = crate::cmux::agents::spec_for(self.resolved_agent_kind()).map(|s| s.kind)?;
        match kind {
            "claude" => {
                let path = self.transcript_path.as_deref()?;
                let mark = cached_claude_mark(path)?;
                (mark.state == TurnMark::Completed).then_some(mark.at).flatten()
            }
            "codex" => {
                let path = self.transcript_path.as_deref()?;
                let mark = cached_codex_mark(path)?;
                (mark.state == TurnMark::Completed).then_some(mark.at).flatten()
            }
            "antigravity" => {
                if let Some(path) = self.transcript_path.as_deref()
                    && let Some(last) = last_jsonl_record(path)
                    && antigravity_record_is_final_reply(&last)
                {
                    if let Some(ms) = crate::domain::noise_filter::record_timestamp_ms(&last) {
                        return Some(ms as f64 / 1000.0);
                    }
                    if let Some((mtime_ns, _)) = file_mtime_and_len(Path::new(path)) {
                        return Some(mtime_ns as f64 / 1_000_000_000.0);
                    }
                }
                (self.turn_settled == Some(true) || self.hook_event_name.as_deref() == Some("Stop"))
                    .then_some(self.updated_at)
                    .flatten()
            }
            "kiro" | "opencode" => {
                (self.turn_settled == Some(true) || self.hook_event_name.as_deref() == Some("Stop"))
                    .then_some(self.updated_at)
                    .flatten()
            }
            _ => None,
        }
    }

    /// `Some(parent_id)` when this session is a subagent spawned by another conversation.
    pub fn parent_session_id(&self) -> Option<String> {
        let path = self.transcript_path.as_deref()?;
        if let Some(hit) = PARENT_CACHE.lock().ok().and_then(|c| c.get(path).cloned()) {
            return hit;
        }
        let file = fs::File::open(path).ok()?;
        let mut first = String::new();
        BufReader::new(std::io::Read::take(file, MAX_FIRST_LINE_BYTES)).read_line(&mut first).ok()?;
        if first.trim().is_empty() {
            return None; // not written yet; do not cache
        }
        let parent = parse_subagent_parent(&first);
        if first.ends_with('\n')
            && let Ok(mut c) = PARENT_CACHE.lock()
        {
            if c.len() >= MAX_STATIC_CACHE {
                c.clear();
            }
            c.insert(path.to_string(), parent.clone());
        }
        parent
    }

    /// Resolved agent lifecycle matching Orca's multi-lane status feed:
    /// Idle, Working, Waiting, Done, Error.
    /// Sources:
    /// - ref/orca/src/shared/agent-status/contracts/agent-status-types.ts:29-35
    /// - ref/orca/src/shared/agent-hook-listener/providers/antigravity-events.ts:80-125
    pub fn resolved_lifecycle(&self) -> AgentLifecycleState {
        // 1. Errors
        if let Some(event) = self.hook_event_name.as_deref() {
            if event == "StopFailure" {
                return AgentLifecycleState::Error;
            }
        }
        if matches!(self.runtime_status.as_deref(), Some("error")) {
            return AgentLifecycleState::Error;
        }

        // 2. Explicit Waiting hook events (permission prompt, ask_question tool, Notification needsInput)
        if let Some(event) = self.hook_event_name.as_deref() {
            if event == "PermissionRequest" {
                return AgentLifecycleState::Waiting;
            }
            if event == "PreToolUse" {
                if let Some(tool) = self.tool_name.as_deref() {
                    if matches!(
                        tool,
                        "ask_question" | "ask_permission" | "AskUserQuestion" | "ask_user_question"
                    ) {
                        return AgentLifecycleState::Waiting;
                    }
                }
            }
            if event == "Notification"
                && (matches!(self.agent_lifecycle.as_deref(), Some("needsInput"))
                    || matches!(self.runtime_status.as_deref(), Some("needsInput")))
            {
                return AgentLifecycleState::Waiting;
            }
        }

        // 3. Done / Finished (authoritative Stop / turnSettled overrides stale needsInput)
        if let Some(event) = self.hook_event_name.as_deref() {
            if matches!(event, "Stop" | "session.created") {
                return AgentLifecycleState::Done;
            }
        }
        if self.turn_settled == Some(true) {
            return AgentLifecycleState::Done;
        }

        // 4. Active prompt/tool hook with running status (Codex UserPromptSubmit leaves stale runtimeStatus: needsInput)
        if matches!(
            self.hook_event_name.as_deref(),
            Some("PreInvocation" | "UserPromptSubmit" | "PostToolUse" | "PostInvocation")
        ) && (self.agent_lifecycle.as_deref() == Some("running")
            || self.runtime_status.as_deref() == Some("running"))
        {
            return AgentLifecycleState::Working;
        }

        // 5. Fallback Waiting when no overriding Stop/running hook supersedes needsInput
        if matches!(self.agent_lifecycle.as_deref(), Some("needsInput"))
            || matches!(self.runtime_status.as_deref(), Some("needsInput"))
        {
            return AgentLifecycleState::Waiting;
        }

        // 6. Working / In-flight
        if matches!(
            self.hook_event_name.as_deref(),
            Some("PreInvocation" | "UserPromptSubmit" | "PostToolUse" | "PostInvocation")
        ) || self.turn_settled == Some(false)
            || self.runtime_status.as_deref() == Some("running")
            || self.agent_lifecycle.as_deref() == Some("running")
        {
            return AgentLifecycleState::Working;
        }

        AgentLifecycleState::Idle
    }

    /// `resolved_lifecycle` (last hook event only) corrected with evidence the hook store misses:
    /// 1. Staleness (Orca `AGENT_STATUS_STALE_AFTER_MS`, ref/orca/src/shared/agent-status/contracts/
    ///    agent-status-freshness.ts:3-4): Working/Waiting with no hook update for 30 min => Idle.
    /// 2. Transcript override (Orca `liveStatusOverride`, src/shared/native-chat/native-chat-live-status.ts:
    ///    133-167): the transcript was written after the last hook event and shows a finished reply => Done.
    ///    Fixes turns whose `Stop` hook was never recorded (live case: last event `PreInvocation`).
    pub fn live_lifecycle(&self) -> AgentLifecycleState {
        let base = self.resolved_lifecycle();
        if !matches!(base, AgentLifecycleState::Working | AgentLifecycleState::Waiting) {
            return base;
        }
        let age = self.updated_at.map(|u| unix_now() - u);
        self.live_lifecycle_with_liveness_and_age(base, age, None)
    }

    pub fn live_lifecycle_in(
        &self,
        runtime: &crate::scanner::liveness::WorkspaceRuntimeStore,
    ) -> AgentLifecycleState {
        let base = self.resolved_lifecycle();
        if matches!(
            base,
            AgentLifecycleState::Idle | AgentLifecycleState::Error | AgentLifecycleState::Done
        ) {
            return base;
        }
        let age = self.updated_at.map(|u| unix_now() - u);
        let process_alive = if base == AgentLifecycleState::Waiting
            && age.is_some_and(|a| a > STALE_AFTER_SECS)
        {
            runtime.surface_has_agent_process(&self.surface_id)
        } else {
            None
        };
        self.live_lifecycle_with_liveness_and_age(base, age, process_alive)
    }

    pub fn live_lifecycle_with_liveness(&self, process_alive: Option<bool>) -> AgentLifecycleState {
        let base = self.resolved_lifecycle();
        let age = self.updated_at.map(|u| unix_now() - u);
        self.live_lifecycle_with_liveness_and_age(base, age, process_alive)
    }

    fn live_lifecycle_with_liveness_and_age(
        &self,
        base: AgentLifecycleState,
        age: Option<f64>,
        process_alive: Option<bool>,
    ) -> AgentLifecycleState {
        let override_state = if matches!(base, AgentLifecycleState::Working | AgentLifecycleState::Waiting)
            && age.is_none_or(|a| a <= STALE_AFTER_SECS || base == AgentLifecycleState::Waiting)
        {
            self.transcript_override(base)
        } else {
            None
        };
        crate::domain::lifecycle::apply_staleness_and_override(
            base,
            age,
            process_alive,
            override_state,
        )
    }

    /// What the transcript says about a turn the hook still reports as Working or Waiting:
    /// - finished => Done, interrupted (Esc) => Idle
    /// - if Codex `PermissionRequest` is owned by `auto_review` or `approval_policy = "never"` (Orca STA-7698) => Working
    /// - if hook says Waiting (`PermissionRequest` / `needsInput`), yet the transcript kept
    ///   recording new reasoning/tool activity >0.35s after `updated_at` => Working
    /// - otherwise => None (trust the hook).
    fn transcript_override(&self, base: AgentLifecycleState) -> Option<AgentLifecycleState> {
        use crate::scanner::turn_marks::{
            cached_claude_mark, cached_codex_mark, cached_latest_activity_at,
            codex_permission_is_non_human, TurnMark,
        };
        let kind = crate::cmux::agents::spec_for(self.resolved_agent_kind()).map(|s| s.kind)?;
        if kind == "antigravity" {
            return self.antigravity_transcript_state();
        }
        let (path, updated) = (self.transcript_path.as_deref()?, self.updated_at?);
        let mark = match kind {
            "claude" => cached_claude_mark(path),
            "codex" => cached_codex_mark(path),
            _ => None,
        };
        if let Some(mark) = mark {
            // The mark must be newer than the hook event it would override. A new prompt fires its hook before the
            // agent writes anything, so a previous turn's "completed" mark is older than that hook and is ignored.
            // Records carry their own timestamp; fall back to the file's mtime when one is missing.
            let newer = match mark.at {
                Some(at) => at >= updated - 1.0,
                None => fs::metadata(path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .is_some_and(|d| d.as_secs_f64() >= updated),
            };
            if newer {
                match mark.state {
                    TurnMark::Completed => return Some(AgentLifecycleState::Done),
                    TurnMark::Interrupted => return Some(AgentLifecycleState::Idle),
                    TurnMark::Working => {}
                }
            }
        }
        if base == AgentLifecycleState::Waiting
            && kind == "codex"
            && self.hook_event_name.as_deref() == Some("PermissionRequest")
            && self.tool_name.as_deref() != Some("request_user_input")
            && codex_permission_is_non_human(path)
        {
            return Some(AgentLifecycleState::Working);
        }
        if base == AgentLifecycleState::Waiting
            && matches!(kind, "codex" | "claude")
            && cached_latest_activity_at(path, kind).is_some_and(|ts| ts >= updated + 0.35)
        {
            return Some(AgentLifecycleState::Working);
        }
        None
    }

    /// Antigravity transcript-derived lifecycle override:
    /// - Last record calls `ask_question` / `ask_permission` (unanswered) => `Waiting`
    /// - Last record is a completed `PLANNER_RESPONSE` with no `tool_calls` newer than hook => `Done`
    fn antigravity_transcript_state(&self) -> Option<AgentLifecycleState> {
        let kind = crate::cmux::agents::spec_for(self.resolved_agent_kind()).map(|s| s.kind)?;
        if kind != "antigravity" {
            return None;
        }
        let path = self.transcript_path.as_deref()?;
        let mtime = fs::metadata(path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64())?;
        let last = last_jsonl_record(path)?;
        if self.updated_at.is_none_or(|updated| mtime >= updated - 2.0)
            && antigravity_record_is_awaiting_input(&last)
        {
            return Some(AgentLifecycleState::Waiting);
        }
        if let Some(updated) = self.updated_at
            && mtime >= updated
            && antigravity_record_is_final_reply(&last)
        {
            return Some(AgentLifecycleState::Done);
        }
        None
    }

    /// Check if this session is currently active/running.
    pub fn is_running(&self) -> bool {
        self.live_lifecycle() == AgentLifecycleState::Working
    }

    /// Best effort detection of agent kind
    pub fn resolved_agent_kind(&self) -> &str {
        if let Some(kind) = &self.agent_kind {
            return kind.as_str();
        }
        if let Some(launcher) = self.launch_command.as_ref().and_then(|cmd| cmd.launcher.as_deref()) {
            return launcher;
        }
        "agent"
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookLaunchCommand {
    #[serde(default)]
    pub launcher: Option<String>,
    #[serde(rename = "executablePath", default)]
    pub executable_path: Option<String>,
    #[serde(rename = "workingDirectory", default)]
    pub working_directory: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveSurfaceEntry {
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "updatedAt", default)]
    pub updated_at: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveWorkspaceEntry {
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "updatedAt", default)]
    pub updated_at: Option<f64>,
}

/// Structure of a ~/.cmuxterm/*-hook-sessions.json file
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HookSessionsFile {
    #[serde(default)]
    pub version: Option<u32>,
    #[serde(default)]
    pub sessions: HashMap<String, HookSessionRecord>,
    #[serde(rename = "activeSessionsBySurface", default)]
    pub active_sessions_by_surface: HashMap<String, ActiveSurfaceEntry>,
    #[serde(rename = "activeSessionsByWorkspace", default)]
    pub active_sessions_by_workspace: HashMap<String, ActiveWorkspaceEntry>,
}

type HookDirCacheEntry = (Vec<(PathBuf, u128, u64)>, std::time::Instant, HookStoreIndex);
static HOOK_DIR_CACHE: LazyLock<Mutex<HashMap<PathBuf, HookDirCacheEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
const HOOK_DIR_MAX_TTL: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Debug, Clone)]
struct CodexFeedEvent {
    session_id: String,
    hook_event_name: String,
    workspace_id: Option<String>,
    cwd: Option<String>,
    tool_name: Option<String>,
    occurred_at: f64,
}

#[derive(Debug, Clone, Default)]
struct CodexEventsCursor {
    mtime_ns: u128,
    len: u64,
    offset: u64,
    carry: String,
    by_pid: HashMap<u32, CodexFeedEvent>,
}

static CODEX_EVENTS_CACHE: LazyLock<Mutex<HashMap<PathBuf, CodexEventsCursor>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
const CODEX_EVENTS_COLD_TAIL: u64 = 256 * 1024;

fn decode_cmux_feed_session_id(raw: &str) -> Option<String> {
    use base64::Engine;
    let b64 = raw.strip_prefix("cmux-feed-v1:")?.split(':').nth(1)?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(b64))
        .ok()?;
    let decoded = String::from_utf8(bytes).ok()?;
    (!decoded.trim().is_empty()).then_some(decoded)
}

fn parse_codex_feed_line(trimmed: &str, by_pid: &mut HashMap<u32, CodexFeedEvent>) {
    if !(trimmed.contains("\"codex\"") && trimmed.contains("\"agent\"")) {
        return;
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) else {
        return;
    };
    if v.get("category").and_then(|c| c.as_str()) != Some("agent") {
        return;
    }
    let Some(payload) = v.get("payload") else {
        return;
    };
    let is_codex = v.get("source").and_then(|s| s.as_str()) == Some("codex")
        || payload.get("_source").and_then(|s| s.as_str()) == Some("codex");
    if !is_codex {
        return;
    }
    let Some(ppid) = payload.get("_ppid").and_then(|p| p.as_u64()).map(|p| p as u32) else {
        return;
    };
    let Some(hook_event_name) = payload.get("hook_event_name").and_then(|h| h.as_str()) else {
        return;
    };
    if !matches!(
        hook_event_name,
        "SessionStart" | "UserPromptSubmit" | "PreToolUse" | "PostToolUse" | "PermissionRequest" | "Stop"
    ) {
        return;
    }
    let Some(raw_sid) = payload.get("session_id").and_then(|s| s.as_str()) else {
        return;
    };
    let Some(session_id) = decode_cmux_feed_session_id(raw_sid) else {
        return;
    };
    let Some(occurred_at) = v
        .get("occurred_at")
        .and_then(|t| t.as_str())
        .and_then(crate::domain::noise_filter::parse_rfc3339_secs)
    else {
        return;
    };
    if by_pid
        .get(&ppid)
        .is_some_and(|prev| occurred_at < prev.occurred_at)
    {
        return;
    }
    by_pid.insert(
        ppid,
        CodexFeedEvent {
            session_id,
            hook_event_name: hook_event_name.to_string(),
            workspace_id: payload
                .get("workspace_id")
                .and_then(|w| w.as_str())
                .or_else(|| v.get("workspace_id").and_then(|w| w.as_str()))
                .map(str::to_string),
            cwd: payload.get("cwd").and_then(|c| c.as_str()).map(str::to_string),
            tool_name: payload
                .get("tool_name")
                .and_then(|t| t.as_str())
                .map(str::to_string),
            occurred_at,
        },
    );
}

fn scan_codex_feed_events(events_path: &Path) -> HashMap<u32, CodexFeedEvent> {
    let Some((mtime_ns, len)) = file_mtime_and_len(events_path) else {
        if let Ok(mut cache) = CODEX_EVENTS_CACHE.lock() {
            cache.remove(events_path);
        }
        return HashMap::new();
    };

    let mut cursor = {
        let Ok(cache) = CODEX_EVENTS_CACHE.lock() else {
            return HashMap::new();
        };
        if let Some(existing) = cache.get(events_path) {
            if existing.mtime_ns == mtime_ns && existing.len == len {
                return existing.by_pid.clone();
            }
            if len >= existing.offset {
                existing.clone()
            } else {
                CodexEventsCursor {
                    offset: len.saturating_sub(CODEX_EVENTS_COLD_TAIL),
                    ..Default::default()
                }
            }
        } else {
            CodexEventsCursor {
                offset: len.saturating_sub(CODEX_EVENTS_COLD_TAIL),
                ..Default::default()
            }
        }
    };

    if len > cursor.offset
        && let Ok(mut f) = fs::File::open(events_path)
        && f.seek(SeekFrom::Start(cursor.offset)).is_ok()
    {
        let start_offset = cursor.offset;
        let mut buf = Vec::new();
        if let Ok(read_bytes) = f.read_to_end(&mut buf) {
            cursor.offset = cursor.offset.saturating_add(read_bytes as u64);
            let chunk = String::from_utf8_lossy(&buf);
            let mut combined = String::with_capacity(cursor.carry.len() + chunk.len());
            combined.push_str(&cursor.carry);
            combined.push_str(&chunk);
            let ends_with_newline = combined.ends_with('\n');
            cursor.carry.clear();
            let mut lines = combined.split('\n').peekable();
            let mut is_first_cold = start_offset > 0 && cursor.by_pid.is_empty();
            while let Some(raw) = lines.next() {
                let trimmed = raw.trim();
                if is_first_cold {
                    is_first_cold = false;
                    // On a cold mid-file seek, the first slice may be a truncated line.
                    if serde_json::from_str::<serde_json::Value>(trimmed).is_err() {
                        continue;
                    }
                }
                if lines.peek().is_none() && !ends_with_newline {
                    if serde_json::from_str::<serde_json::Value>(trimmed).is_ok() {
                        parse_codex_feed_line(trimmed, &mut cursor.by_pid);
                    } else if !trimmed.is_empty() {
                        cursor.carry.push_str(raw);
                    }
                    break;
                }
                if !trimmed.is_empty() {
                    parse_codex_feed_line(trimmed, &mut cursor.by_pid);
                }
            }
        }
    }

    cursor.mtime_ns = mtime_ns;
    cursor.len = len;
    let out = cursor.by_pid.clone();
    if let Ok(mut cache) = CODEX_EVENTS_CACHE.lock() {
        if cache.len() >= 16 {
            cache.clear();
        }
        cache.insert(events_path.to_path_buf(), cursor);
    }
    out
}

fn unix_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}
#[derive(Debug, Clone, Default)]
pub struct HookStoreIndex {
    pub sessions_by_id: HashMap<String, HookSessionRecord>,
    pub sessions_by_surface: HashMap<String, Vec<HookSessionRecord>>,
    pub sessions_by_workspace: HashMap<String, Vec<HookSessionRecord>>,
}

impl HookStoreIndex {
    /// Return the default directory where cmux stores hook session JSON files (~/.cmuxterm/)
    pub fn default_cmuxterm_dir() -> PathBuf {
        if let Ok(override_dir) = std::env::var("CMUX_HOOK_SESSIONS_DIR") {
            return PathBuf::from(override_dir);
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".cmuxterm")
    }

    /// Async wrapper that executes `scan_dir` on a blocking worker thread.
    pub async fn scan_dir_async(dir: PathBuf) -> Self {
        tokio::task::spawn_blocking(move || Self::scan_dir(&dir))
            .await
            .unwrap_or_default()
    }

    /// Load and scan hook files from the given directory (e.g. ~/.cmuxterm), cached by file mtime+size.
    pub fn scan_dir(dir: &Path) -> Self {
        let mut index = Self::default();
        if !dir.exists() || !dir.is_dir() {
            return index;
        }

        let entries = match fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => return index,
        };

        let mut files: Vec<(PathBuf, String, u128, u64)> = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if let Some(agent_kind) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|name| name.strip_suffix("-hook-sessions.json"))
            {
                let (mtime_ns, len) = file_mtime_and_len(&path).unwrap_or((0, 0));
                files.push((path.clone(), agent_kind.to_string(), mtime_ns, len));
            }
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));

        let stamps: Vec<(PathBuf, u128, u64)> = {
            let mut s: Vec<(PathBuf, u128, u64)> =
                files.iter().map(|(p, _, m, l)| (p.clone(), *m, *l)).collect();
            let events_path = dir.join("events.jsonl");
            if let Some((em, el)) = file_mtime_and_len(&events_path) {
                s.push((events_path, em, el));
            }
            s
        };
        if let Ok(cache) = HOOK_DIR_CACHE.lock() {
            if let Some((cached_stamps, cached_at, cached_idx)) = cache.get(dir) {
                if *cached_stamps == stamps && cached_at.elapsed() < HOOK_DIR_MAX_TTL {
                    return cached_idx.clone();
                }
            }
        }

        for (path, agent_kind, _, _) in &files {
            index.load_file(path, agent_kind);
        }
        index.reconcile_codex_clear_from_events(&dir.join("events.jsonl"));

        if let Ok(mut cache) = HOOK_DIR_CACHE.lock() {
            if cache.len() >= 16 {
                cache.clear();
            }
            cache.insert(dir.to_path_buf(), (stamps, std::time::Instant::now(), index.clone()));
        }

        index
    }

    /// Load a single hook sessions file and merge into the index
    pub fn load_file(&mut self, path: &Path, agent_kind: &str) {
        let content = match fs::read_to_string(path) {
            Ok(c) => c,
            Err(_) => return,
        };

        let file_data: HookSessionsFile = match serde_json::from_str(&content) {
            Ok(d) => d,
            Err(_) => return,
        };

        for (_, mut record) in file_data.sessions {
            if record.agent_kind.is_none() {
                record.agent_kind = Some(agent_kind.to_string());
            }
            if record.agent_kind.as_deref() == Some("codex") {
                if let Some(path) = record.transcript_path.take() {
                    if is_codex_subagent_rollout(&path) {
                        record.is_subagent = true;
                    }
                    record.transcript_path = Some(resolve_codex_top_level_rollout(&path));
                }
            }
            // OpenCode's hook file carries no transcript path; its conversation lives in SQLite and is
            // referenced as `<db>#<session id>` (`scanner::opencode_store`).
            if record.agent_kind.as_deref() == Some("opencode")
                && record.transcript_path.is_none()
                && record.session_id.starts_with("ses_")
            {
                record.transcript_path =
                    crate::scanner::opencode_store::resolve_transcript_path(&record.session_id);
            }
            if record.is_subagent_session() {
                record.is_subagent = true;
            }

            self.sessions_by_surface
                .entry(record.surface_id.clone())
                .or_default()
                .push(record.clone());

            self.sessions_by_workspace
                .entry(record.workspace_id.clone())
                .or_default()
                .push(record.clone());

            self.sessions_by_id
                .insert(record.session_id.clone(), record);
        }
    }

    /// Recovers Codex `/clear` session transitions when `cmux` writes the new session's hooks to
    /// `events.jsonl` with `surface_id: null` (leaving `codex-hook-sessions.json` on the pre-clear session).
    fn reconcile_codex_clear_from_events(&mut self, events_path: &Path) {
        let by_pid = scan_codex_feed_events(events_path);
        if by_pid.is_empty() {
            return;
        }
        let surface_ids: Vec<String> = self.sessions_by_surface.keys().cloned().collect();
        for surface_id in surface_ids {
            let Some(base) = self.get_active_session_for_surface(&surface_id).cloned() else {
                continue;
            };
            if base.resolved_agent_kind() != "codex" {
                continue;
            }
            let Some(pid) = base.pid else {
                continue;
            };
            let Some(ev) = by_pid.get(&pid) else {
                continue;
            };
            if ev.session_id == base.session_id
                || ev.occurred_at <= base.updated_at.unwrap_or(0.0)
                || self.sessions_by_id.contains_key(&ev.session_id)
            {
                continue;
            }
            if let Some(ev_ws) = ev.workspace_id.as_deref()
                && !base.workspace_id.is_empty()
                && ev_ws != base.workspace_id
            {
                continue;
            }

            let near_path = base
                .transcript_path
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
                    PathBuf::from(home).join(".codex/sessions/placeholder")
                });
            let Some(rollout_path) = find_codex_rollout(&ev.session_id, &near_path) else {
                continue;
            };
            let rollout_str = rollout_path.to_string_lossy().into_owned();
            if is_codex_subagent_rollout(&rollout_str) {
                continue;
            }

            let lifecycle_str = match ev.hook_event_name.as_str() {
                "Stop" => "done",
                "PermissionRequest" => "needsInput",
                "SessionStart" => "idle",
                _ => "running",
            };
            let synthetic = HookSessionRecord {
                session_id: ev.session_id.clone(),
                surface_id: base.surface_id.clone(),
                workspace_id: base.workspace_id.clone(),
                cwd: ev.cwd.clone().or_else(|| base.cwd.clone()),
                agent_lifecycle: Some(lifecycle_str.to_string()),
                runtime_status: Some(lifecycle_str.to_string()),
                transcript_path: Some(rollout_str),
                last_body: None,
                last_subtitle: None,
                hook_event_name: Some(ev.hook_event_name.clone()),
                updated_at: Some(ev.occurred_at),
                started_at: Some(ev.occurred_at),
                pid: Some(pid),
                turn_settled: Some(matches!(
                    ev.hook_event_name.as_str(),
                    "Stop" | "SessionStart"
                )),
                launch_command: base.launch_command.clone(),
                agent_kind: Some("codex".to_string()),
                tool_name: ev.tool_name.clone(),
                is_subagent: false,
            };

            self.sessions_by_surface
                .entry(synthetic.surface_id.clone())
                .or_default()
                .push(synthetic.clone());
            self.sessions_by_workspace
                .entry(synthetic.workspace_id.clone())
                .or_default()
                .push(synthetic.clone());
            self.sessions_by_id
                .insert(synthetic.session_id.clone(), synthetic);
        }
    }

    /// Retrieve the most relevant (latest updated) session for a given surface
    /// Latest-updated session on the surface, walking up from a subagent to its top-level
    /// conversation: subagents share the surface/pid with their parent and are updated more
    /// recently, but they are not the chat the user is having.
    pub fn get_active_session_for_surface(&self, surface_id: &str) -> Option<&HookSessionRecord> {
        self.get_active_session_for_surface_filtered(surface_id, None)
    }

    /// Like `get_active_session_for_surface`, optionally filtering to hook sessions whose canonical
    /// `agent_kind` matches one of the live processes currently attached to the surface's TTY.
    pub fn get_active_session_for_surface_filtered(
        &self,
        surface_id: &str,
        live_kinds: Option<&std::collections::HashSet<&'static str>>,
    ) -> Option<&HookSessionRecord> {
        let list = self.sessions_by_surface.get(surface_id)?;
        let kind_matches = |r: &&HookSessionRecord| match live_kinds {
            None => true,
            Some(kinds) => {
                if kinds.is_empty() {
                    return false;
                }
                let raw = r.resolved_agent_kind();
                if raw == "agent" {
                    return true;
                }
                let canonical = crate::cmux::agents::spec_for(raw)
                    .map(|s| s.kind)
                    .unwrap_or(raw);
                kinds.contains(canonical)
            }
        };
        let by_latest = |a: &&HookSessionRecord, b: &&HookSessionRecord| {
            let a_time = a.updated_at.unwrap_or(0.0);
            let b_time = b.updated_at.unwrap_or(0.0);
            a_time
                .partial_cmp(&b_time)
                .unwrap_or(std::cmp::Ordering::Equal)
        };
        let mut current = list
            .iter()
            .filter(|r| !r.is_subagent_session())
            .filter(kind_matches)
            .max_by(by_latest)
            .or_else(|| list.iter().filter(kind_matches).max_by(by_latest))?;
        for _ in 0..8 {
            match current
                .parent_session_id()
                .and_then(|p| self.sessions_by_id.get(&p))
            {
                Some(parent) => current = parent,
                None => break,
            }
        }
        Some(current)
    }

    /// Returns one active, top-level (non-subagent) session per surface.
    pub fn active_top_level_sessions_by_surface(&self) -> Vec<&HookSessionRecord> {
        self.sessions_by_surface
            .keys()
            .filter_map(|surface_id| {
                let rec = self.get_active_session_for_surface(surface_id)?;
                (!rec.is_subagent_session()).then_some(rec)
            })
            .collect()
    }

    /// Check if any session belonging to this workspace is currently running
    /// Mirrors Swift cmux logic: ref/cmux/CLI/cmux.swift:2337-2382
    pub fn is_workspace_running(&self, workspace_id: &str) -> bool {
        if let Some(sessions) = self.sessions_by_workspace.get(workspace_id) {
            sessions.iter().any(|s| s.is_running())
        } else {
            false
        }
    }

    /// Get the latest turn snippet for a workspace: checks each session newest-first, using
    /// non-generic `lastBody` when present and falling back to that session's cached transcript
    /// tail (since Antigravity / OpenCode / SessionStart hooks leave `lastBody: null`).
    pub fn get_workspace_snippet(&self, workspace_id: &str) -> Option<String> {
        let sessions = self.sessions_by_workspace.get(workspace_id)?;
        let mut sorted = sessions.clone();
        sorted.sort_by(|a, b| {
            let b_time = b.updated_at.unwrap_or(0.0);
            let a_time = a.updated_at.unwrap_or(0.0);
            b_time
                .partial_cmp(&a_time)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        for s in sorted {
            if let Some(body) = s.last_body.as_deref() {
                let trimmed = body.trim();
                if !trimmed.is_empty()
                    && !crate::domain::notification_text::is_generic_placeholder(trimmed)
                {
                    return Some(trimmed.to_string());
                }
            }
            if let Some(path) = s.transcript_path.as_deref() {
                if let Some(from_transcript) =
                    crate::notifications::cached_transcript_workspace_snippet(path, &s.surface_id)
                {
                    return Some(from_transcript);
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_deserialize_claude_hook_session() {
        let json = r#"{
            "activeSessionsBySurface": {
                "4BEC6107-D94C-4DDE-93AF-3835F68B0E93": {
                    "sessionId": "f6c4368e-faef-4b60-9432-e1ca1a198168",
                    "updatedAt": 1794480443.85
                }
            },
            "sessions": {
                "f6c4368e-faef-4b60-9432-e1ca1a198168": {
                    "sessionId": "f6c4368e-faef-4b60-9432-e1ca1a198168",
                    "surfaceId": "4BEC6107-D94C-4DDE-93AF-3835F68B0E93",
                    "workspaceId": "4EA5F151-84D5-41E3-A92B-D9A082DD1EBC",
                    "cwd": "/Users/dev/project-a",
                    "agentLifecycle": "idle",
                    "runtimeStatus": "idle",
                    "lastBody": "Đã lưu vào work/, commit và push (3cb442d).",
                    "updatedAt": 1794480443.85,
                    "transcriptPath": "/tmp/f6c4368e.jsonl"
                }
            }
        }"#;

        let parsed: HookSessionsFile = serde_json::from_str(json).expect("parse hook file");
        assert_eq!(parsed.sessions.len(), 1);
        let s = parsed.sessions.get("f6c4368e-faef-4b60-9432-e1ca1a198168").unwrap();
        assert_eq!(s.surface_id, "4BEC6107-D94C-4DDE-93AF-3835F68B0E93");
        assert_eq!(s.workspace_id, "4EA5F151-84D5-41E3-A92B-D9A082DD1EBC");
        assert_eq!(s.is_running(), false);
        assert_eq!(s.last_body.as_deref(), Some("Đã lưu vào work/, commit và push (3cb442d)."));
    }

    #[test]
    fn test_running_state_detection() {
        let mut index = HookStoreIndex::default();
        let record_running = HookSessionRecord {
            session_id: "s1".to_string(),
            surface_id: "surf1".to_string(),
            workspace_id: "ws1".to_string(),
            cwd: None,
            agent_lifecycle: Some("running".to_string()),
            runtime_status: Some("running".to_string()),
            transcript_path: None,
            last_body: Some("Working on tests...".to_string()),
            last_subtitle: None,
            hook_event_name: None,
            updated_at: Some(unix_now()) /* fresh: live_lifecycle decays records idle > 30 min */,
            started_at: None,
            pid: None,
            turn_settled: None,
            launch_command: None,
            agent_kind: Some("antigravity".to_string()),
            tool_name: None,
            is_subagent: false,
        };

        index.sessions_by_workspace.entry("ws1".to_string()).or_default().push(record_running.clone());
        index.sessions_by_surface.entry("surf1".to_string()).or_default().push(record_running.clone());

        assert!(index.is_workspace_running("ws1"));
        assert!(!index.is_workspace_running("ws-unknown"));
        assert_eq!(index.get_workspace_snippet("ws1").as_deref(), Some("Working on tests..."));

        // When the newest session (e.g. Antigravity) has `lastBody: None`, `get_workspace_snippet`
        // reads its transcript tail rather than falling back to an older session or `[Image #1]`.
        let tmp_tx = std::env::temp_dir().join(format!("cmux-agy-snip-{}.jsonl", uuid::Uuid::new_v4()));
        std::fs::write(
            &tmp_tx,
            "{\"type\":\"USER_INPUT\",\"content\":\"sync messages\"}\n{\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"content\":\"Đã sync nốt tin nhắn cuối, commit và push.\"}\n",
        )
        .unwrap();
        let mut agy_record = record_running.clone();
        agy_record.session_id = "agy-latest".to_string();
        agy_record.workspace_id = "ws-idbf".to_string();
        agy_record.last_body = None;
        agy_record.updated_at = Some(unix_now() + 10.0);
        agy_record.transcript_path = Some(tmp_tx.to_string_lossy().into_owned());
        index
            .sessions_by_workspace
            .entry("ws-idbf".to_string())
            .or_default()
            .push(agy_record);
        assert_eq!(
            index.get_workspace_snippet("ws-idbf").as_deref(),
            Some("Đã sync nốt tin nhắn cuối, commit và push.")
        );
        let _ = std::fs::remove_file(&tmp_tx);
        assert_eq!(record_running.resolved_lifecycle(), AgentLifecycleState::Working);

        // Test waiting state on needsInput
        let mut record_waiting = record_running.clone();
        record_waiting.agent_lifecycle = Some("needsInput".to_string());
        assert_eq!(record_waiting.resolved_lifecycle(), AgentLifecycleState::Waiting);
        assert!(!record_waiting.is_running());

        // Test waiting state on PreToolUse with ask_question
        let mut record_ask = record_running.clone();
        record_ask.hook_event_name = Some("PreToolUse".to_string());
        record_ask.tool_name = Some("ask_question".to_string());
        assert_eq!(record_ask.resolved_lifecycle(), AgentLifecycleState::Waiting);
        assert!(!record_ask.is_running());

        // Test error state on StopFailure
        let mut record_err = record_running.clone();
        record_err.hook_event_name = Some("StopFailure".to_string());
        assert_eq!(record_err.resolved_lifecycle(), AgentLifecycleState::Error);
        assert!(!record_err.is_running());

        // Verify that Stop hook event marks session as NOT running even if process is running
        let record_stopped = HookSessionRecord {
            hook_event_name: Some("Stop".to_string()),
            turn_settled: Some(false),
            ..record_running.clone()
        };
        assert!(!record_stopped.is_running());

        // Verify that StopFailure marks session as NOT running
        let record_failed = HookSessionRecord {
            hook_event_name: Some("StopFailure".to_string()),
            ..record_stopped.clone()
        };
        assert!(!record_failed.is_running());

        // Verify that PreInvocation marks session as running
        let record_in_flight = HookSessionRecord {
            hook_event_name: Some("PreInvocation".to_string()),
            ..record_stopped
        };
        assert!(record_in_flight.is_running());
    }

    #[test]
    fn test_parse_subagent_parent() {
        let sub = r#"{"step_index":0,"source":"SYSTEM","type":"SYSTEM_MESSAGE","content":"x <SYSTEM_MESSAGE>\n[Message] timestamp=2026-11-14T00:22:30Z sender=56296f97-9a38-4be0-8aac-c1d2f9fc36da priority=HIGH"}"#;
        assert_eq!(parse_subagent_parent(sub).as_deref(), Some("56296f97-9a38-4be0-8aac-c1d2f9fc36da"));
        let main = r#"{"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"<USER_REQUEST>pull</USER_REQUEST>"}"#;
        assert_eq!(parse_subagent_parent(main), None);
    }

    #[test]
    fn test_active_session_prefers_parent_over_subagent() {
        let dir = std::env::temp_dir().join(format!("cmux-sub-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let parent_id = "56296f97-9a38-4be0-8aac-c1d2f9fc36da";
        let main_t = dir.join("main.jsonl");
        let sub_t = dir.join("sub.jsonl");
        fs::write(&main_t, "{\"type\":\"USER_INPUT\",\"content\":\"hi\"}\n").unwrap();
        fs::write(&sub_t, format!("{{\"type\":\"SYSTEM_MESSAGE\",\"content\":\"sender={parent_id} x\"}}\n")).unwrap();
        let json = serde_json::json!({
            "sessions": {
                parent_id: {"sessionId": parent_id, "surfaceId": "S", "workspaceId": "W", "updatedAt": 1.0,
                            "transcriptPath": main_t.to_string_lossy()},
                "sub": {"sessionId": "sub", "surfaceId": "S", "workspaceId": "W", "updatedAt": 2.0,
                        "transcriptPath": sub_t.to_string_lossy()}
            }
        });
        let f = dir.join("antigravity-hook-sessions.json");
        fs::write(&f, json.to_string()).unwrap();
        let mut idx = HookStoreIndex::default();
        idx.load_file(&f, "antigravity");
        assert_eq!(idx.get_active_session_for_surface("S").unwrap().session_id, parent_id);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_antigravity_final_reply_detection() {
        let done = serde_json::json!({"type":"PLANNER_RESPONSE","status":"DONE","content":"1, 2, 3"});
        let tool = serde_json::json!({"type":"PLANNER_RESPONSE","status":"DONE","tool_calls":[{"name":"read_file"}]});
        let generic = serde_json::json!({"type":"GENERIC","status":"RUNNING"});
        assert!(antigravity_record_is_final_reply(&done));
        assert!(!antigravity_record_is_final_reply(&tool));
        assert!(!antigravity_record_is_final_reply(&generic));
    }

    fn working_record(updated_at: f64, transcript: Option<String>) -> HookSessionRecord {
        serde_json::from_value(serde_json::json!({
            "sessionId": "s", "surfaceId": "S", "workspaceId": "W",
            "hookEventName": "PreInvocation", "agentLifecycle": "running", "turnSettled": false,
            "updatedAt": updated_at, "agent_kind": "antigravity", "transcriptPath": transcript
        }))
        .unwrap()
    }

    #[test]
    fn test_live_lifecycle_stale_and_transcript_override() {
        // Stale working => idle
        let stale = working_record(unix_now() - 31.0 * 60.0, None);
        assert_eq!(stale.resolved_lifecycle(), AgentLifecycleState::Working);
        assert_eq!(stale.live_lifecycle(), AgentLifecycleState::Idle);

        let dir = std::env::temp_dir().join(format!("cmux-lc-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let t = dir.join("t.jsonl");
        fs::write(&t, "{\"type\":\"USER_INPUT\",\"status\":\"DONE\"}\n{\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"content\":\"ok\"}\n").unwrap();
        let path = t.to_string_lossy().into_owned();

        // Transcript written after the last hook event with a final reply => done
        let finished = working_record(unix_now() - 60.0, Some(path.clone()));
        assert_eq!(finished.live_lifecycle(), AgentLifecycleState::Done);

        // Hook newer than transcript (new prompt just submitted) => still working
        let new_turn = working_record(unix_now() + 5.0, Some(path));
        assert_eq!(new_turn.live_lifecycle(), AgentLifecycleState::Working);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_codex_subagent_rollout_resolves_to_parent() {
        let dir = std::env::temp_dir().join(format!("cmux-codex-{}", std::process::id())).join("sessions/2026/11/14");
        let _ = fs::create_dir_all(&dir);
        let parent = "01a1d910-1e30-7e92-ac12-4130aeed880f";
        let child = "01a1d922-7cdb-7410-87e9-07e98987d18d";
        let parent_f = dir.join(format!("rollout-2026-11-14T15-17-54-{parent}.jsonl"));
        let child_f = dir.join(format!("rollout-2026-11-14T15-17-58-{child}.jsonl"));
        fs::write(&parent_f, format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{parent}\",\"source\":\"cli\"}}}}\n")).unwrap();
        fs::write(
            &child_f,
            format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{child}\",\"thread_source\":\"subagent\",\"source\":{{\"subagent\":{{\"thread_spawn\":{{\"parent_thread_id\":\"{parent}\"}}}}}}}}}}\n"),
        )
        .unwrap();
        assert_eq!(
            resolve_codex_top_level_rollout(&child_f.to_string_lossy()),
            parent_f.to_string_lossy()
        );
        // Top-level stays as is
        assert_eq!(resolve_codex_top_level_rollout(&parent_f.to_string_lossy()), parent_f.to_string_lossy());
        let first = fs::read_to_string(&child_f).unwrap();
        assert_eq!(codex_parent_thread_id(&first).as_deref(), Some(parent));
        let _ = fs::remove_dir_all(dir.parent().unwrap().parent().unwrap().parent().unwrap().parent().unwrap());
    }

    fn claude_record(updated_at: f64, transcript: &str, event: &str) -> HookSessionRecord {
        serde_json::from_value(serde_json::json!({
            "sessionId": "s", "surfaceId": "S", "workspaceId": "W",
            "hookEventName": event, "agentLifecycle": "running", "turnSettled": false,
            "updatedAt": updated_at, "agent_kind": "claude", "transcriptPath": transcript
        }))
        .unwrap()
    }

    /// The reported bug: the agent finished (and wrote `end_turn`) but the hook still says Working, so the chat
    /// kept showing "Thinking…" for up to 30 minutes.
    #[test]
    fn claude_finished_turn_is_done_even_if_the_hook_still_says_working() {
        let dir = std::env::temp_dir().join(format!("cmux-claude-lc-{}-{}", std::process::id(), line!()));
        let _ = fs::create_dir_all(&dir);
        let t = dir.join("t.jsonl");
        let now = unix_now();
        let iso = |secs: f64| {
            // seconds -> RFC3339 via the same civil-date math, inverted for the test
            let days = (secs / 86400.0).floor() as i64;
            let rem = secs - days as f64 * 86400.0;
            let z = days + 719_468;
            let era = z.div_euclid(146_097);
            let doe = z - era * 146_097;
            let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
            let y = yoe + era * 400;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let d = doy - (153 * mp + 2) / 5 + 1;
            let m = if mp < 10 { mp + 3 } else { mp - 9 };
            let y = if m <= 2 { y + 1 } else { y };
            format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:06.3}Z", (rem / 3600.0) as i64, ((rem % 3600.0) / 60.0) as i64, rem % 60.0)
        };
        let prompt = format!(r#"{{"type":"user","timestamp":"{}","message":{{"role":"user","content":"go"}}}}"#, iso(now - 50.0));
        let reply = format!(r#"{{"type":"assistant","timestamp":"{}","message":{{"stop_reason":"end_turn","content":[{{"type":"text","text":"done"}}]}}}}"#, iso(now - 10.0));
        fs::write(&t, format!("{prompt}\n{reply}\n{{\"type\":\"cost-state\"}}\n")).unwrap();
        let path = t.to_string_lossy().into_owned();

        // hook last heard from 60 s ago (PostToolUse), the reply landed 10 s ago => finished
        let rec = claude_record(now - 60.0, &path, "PostToolUse");
        assert_eq!(rec.resolved_lifecycle(), AgentLifecycleState::Working);
        assert_eq!(rec.live_lifecycle(), AgentLifecycleState::Done);

        // a NEW prompt's hook (5 s ago) is newer than that reply: the old "completed" mark must not win
        let new_turn = claude_record(now - 5.0, &path, "UserPromptSubmit");
        assert_eq!(new_turn.live_lifecycle(), AgentLifecycleState::Working);

        // interrupted with Esc => idle, not "working" and not "turn finished"
        let intr = format!(r#"{{"type":"user","interruptedMessageId":"x","timestamp":"{}","message":{{"role":"user","content":[{{"type":"text","text":"[Request interrupted by user]"}}]}}}}"#, iso(now - 3.0));
        fs::write(&t, format!("{prompt}\n{intr}\n{{\"type\":\"cost-state\"}}\n")).unwrap();
        assert_eq!(claude_record(now - 20.0, &path, "PreToolUse").live_lifecycle(), AgentLifecycleState::Idle);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn stale_needs_input_does_not_override_stop_or_running_user_prompt_submit() {
        let mut codex_prompt = working_record(unix_now(), None);
        codex_prompt.agent_kind = Some("codex".into());
        codex_prompt.hook_event_name = Some("UserPromptSubmit".into());
        codex_prompt.agent_lifecycle = Some("running".into());
        codex_prompt.runtime_status = Some("needsInput".into());
        assert_eq!(codex_prompt.resolved_lifecycle(), AgentLifecycleState::Working);

        let mut codex_stop = codex_prompt.clone();
        codex_stop.hook_event_name = Some("Stop".into());
        codex_stop.agent_lifecycle = Some("needsInput".into());
        assert_eq!(codex_stop.resolved_lifecycle(), AgentLifecycleState::Done);
    }

    #[test]
    fn waiting_permission_request_is_overridden_when_codex_rollout_completes_turn() {
        let dir = std::env::temp_dir().join(format!("cmux-codex-wait-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let t = dir.join("rollout.jsonl");
        let now = unix_now();
        // Write task_complete timestamp slightly newer than PermissionRequest updated_at.
        let secs = now.floor() as i64 + 2;
        let days = secs.div_euclid(86400);
        let rem = secs.rem_euclid(86400);
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = mp + if mp < 10 { 3 } else { -9 };
        let y = y + if m <= 2 { 1 } else { 0 };
        let ts = format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, (rem % 3600) / 60, rem % 60);
        fs::write(&t, format!(r#"{{"timestamp":"{ts}","type":"event_msg","payload":{{"type":"task_complete"}}}}"#)).unwrap();

        let mut rec = working_record(now, Some(t.to_string_lossy().into_owned()));
        rec.agent_kind = Some("codex".into());
        rec.hook_event_name = Some("PermissionRequest".into());
        rec.agent_lifecycle = Some("needsInput".into());
        rec.runtime_status = Some("needsInput".into());
        assert_eq!(rec.resolved_lifecycle(), AgentLifecycleState::Waiting);
        assert_eq!(rec.live_lifecycle(), AgentLifecycleState::Done);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn waiting_permission_request_is_overridden_to_working_when_codex_rollout_advances() {
        let dir = std::env::temp_dir().join(format!("cmux-codex-active-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let t = dir.join("rollout.jsonl");
        let now = unix_now();
        let fmt_ts = |secs: i64| {
            let days = secs.div_euclid(86400);
            let rem = secs.rem_euclid(86400);
            let z = days + 719_468;
            let era = z.div_euclid(146_097);
            let doe = z - era * 146_097;
            let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
            let y = yoe + era * 400;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let d = doy - (153 * mp + 2) / 5 + 1;
            let m = mp + if mp < 10 { 3 } else { -9 };
            let y = y + if m <= 2 { 1 } else { 0 };
            format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, (rem % 3600) / 60, rem % 60)
        };
        let started_ts = fmt_ts(now.floor() as i64 - 5);
        let step_ts = fmt_ts(now.floor() as i64 + 4);
        fs::write(
            &t,
            format!(
                "{{\"timestamp\":\"{started_ts}\",\"type\":\"event_msg\",\"payload\":{{\"type\":\"task_started\"}}}}\n\
                 {{\"timestamp\":\"{step_ts}\",\"type\":\"event_msg\",\"payload\":{{\"type\":\"item_completed\",\"item\":{{\"type\":\"Reasoning\"}}}}}}\n"
            ),
        )
        .unwrap();

        let mut rec = working_record(now, Some(t.to_string_lossy().into_owned()));
        rec.agent_kind = Some("codex".into());
        rec.hook_event_name = Some("PermissionRequest".into());
        rec.agent_lifecycle = Some("needsInput".into());
        rec.runtime_status = Some("needsInput".into());
        assert_eq!(rec.resolved_lifecycle(), AgentLifecycleState::Waiting);
        assert_eq!(rec.live_lifecycle(), AgentLifecycleState::Working);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn codex_permission_request_with_auto_review_or_never_stays_working() {
        let dir = std::env::temp_dir().join(format!("cmux-codex-own-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let t = dir.join("rollout.jsonl");
        let now = unix_now();
        fs::write(
            &t,
            "{\"type\":\"turn_context\",\"payload\":{\"approval_policy\":\"on-request\",\"approvals_reviewer\":\"auto_review\"}}\n",
        )
        .unwrap();

        let mut rec = working_record(now, Some(t.to_string_lossy().into_owned()));
        rec.agent_kind = Some("codex".into());
        rec.hook_event_name = Some("PermissionRequest".into());
        rec.agent_lifecycle = Some("needsInput".into());
        rec.runtime_status = Some("needsInput".into());
        assert_eq!(rec.live_lifecycle(), AgentLifecycleState::Working);

        // request_user_input still blocks a human even under auto_review (#9861).
        rec.tool_name = Some("request_user_input".into());
        assert_eq!(rec.live_lifecycle(), AgentLifecycleState::Waiting);

        // Switching back to user + on-request makes normal PermissionRequest wait again.
        rec.tool_name = Some("Bash".into());
        fs::write(
            &t,
            "{\"type\":\"turn_context\",\"payload\":{\"approval_policy\":\"on-request\",\"approvals_reviewer\":\"user\"}}\n",
        )
        .unwrap();
        assert_eq!(rec.live_lifecycle(), AgentLifecycleState::Waiting);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn codex_clear_session_is_recovered_from_events_jsonl_when_surface_id_is_null() {
        use base64::Engine;
        let root = std::env::temp_dir().join(format!("cmux-codex-clear-{}", std::process::id()));
        let cmuxterm_dir = root.join("cmuxterm");
        let sessions_dir = root.join("sessions/2026/12/03");
        let _ = fs::create_dir_all(&cmuxterm_dir);
        let _ = fs::create_dir_all(&sessions_dir);

        let old_id = "01a237fd-6fd6-7ef1-9f6a-a0d39d3dbbc5";
        let new_id = "01a239cf-84f8-7e61-a5a6-12c59d12f99f";
        let old_rollout = sessions_dir.join(format!("rollout-2026-12-03T01-21-25-{old_id}.jsonl"));
        let new_rollout = sessions_dir.join(format!("rollout-2026-12-03T09-50-31-{new_id}.jsonl"));
        fs::write(&old_rollout, format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{old_id}\",\"source\":\"cli\"}}}}\n")).unwrap();
        fs::write(&new_rollout, format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{new_id}\",\"source\":\"cli\"}}}}\n")).unwrap();

        fs::write(
            cmuxterm_dir.join("codex-hook-sessions.json"),
            serde_json::json!({
                "sessions": {
                    old_id: {
                        "sessionId": old_id,
                        "surfaceId": "SURF-CODEX",
                        "workspaceId": "WS-1",
                        "pid": 86272,
                        "hookEventName": "Stop",
                        "agentLifecycle": "done",
                        "turnSettled": true,
                        "updatedAt": 1_796_265_247.0,
                        "transcriptPath": old_rollout.to_string_lossy(),
                    }
                }
            })
            .to_string(),
        )
        .unwrap();

        let encoded_sid = format!(
            "cmux-feed-v1:Y29kZXg=:{}",
            base64::engine::general_purpose::STANDARD.encode(new_id)
        );
        fs::write(
            cmuxterm_dir.join("events.jsonl"),
            format!(
                "{}\n",
                serde_json::json!({
                    "category": "agent",
                    "name": "agent.hook.UserPromptSubmit",
                    "occurred_at": "2026-12-03T02:51:37.859Z",
                    "source": "codex",
                    "surface_id": null,
                    "workspace_id": "WS-1",
                    "payload": {
                        "_ppid": 86272,
                        "_source": "codex",
                        "hook_event_name": "UserPromptSubmit",
                        "session_id": encoded_sid,
                        "surface_id": null,
                        "workspace_id": "WS-1",
                        "cwd": "/tmp/luyennoicom"
                    }
                })
            ),
        )
        .unwrap();

        let idx = HookStoreIndex::scan_dir(&cmuxterm_dir);
        let active = idx.get_active_session_for_surface("SURF-CODEX").unwrap();
        assert_eq!(active.session_id, new_id);
        assert_eq!(
            active.transcript_path.as_deref(),
            Some(new_rollout.to_string_lossy().as_ref())
        );
        assert_eq!(active.resolved_lifecycle(), AgentLifecycleState::Working);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn test_scan_dir_resolves_opencode_transcript_path() {
        let dir = std::env::temp_dir().join(format!("cmux-oc-hook-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let hook_file = dir.join("opencode-hook-sessions.json");
        let fake_db = dir.join("opencode.db");

        // Set up fake SQLite DB with ses_test123
        let schema = "CREATE TABLE session_v2 (id text PRIMARY KEY);";
        let insert = "INSERT INTO session_v2 VALUES ('ses_test123');";
        let setup = std::process::Command::new("sqlite3")
            .arg(&fake_db)
            .arg(schema)
            .arg(insert)
            .output()
            .unwrap();
        assert!(setup.status.success());

        // Override OPENCODE_DB
        unsafe { std::env::set_var("OPENCODE_DB", &fake_db) };

        let json = r#"{
            "activeSessionsBySurface": {
                "surf-oc-1": { "sessionId": "ses_test123", "updatedAt": 1794480000.0 }
            },
            "sessions": {
                "ses_test123": {
                    "sessionId": "ses_test123",
                    "surfaceId": "surf-oc-1",
                    "workspaceId": "ws-oc-1",
                    "cwd": "/tmp",
                    "agentLifecycle": "running",
                    "runtimeStatus": "running",
                    "updatedAt": 1794480000.0
                }
            }
        }"#;
        fs::write(&hook_file, json).unwrap();

        let index = HookStoreIndex::scan_dir(&dir);

        let rec = index.sessions_by_id.get("ses_test123").expect("found ses_test123");
        assert_eq!(rec.agent_kind.as_deref(), Some("opencode"));
        assert_eq!(
            rec.transcript_path.as_deref(),
            Some(format!("{}#ses_test123", fake_db.to_string_lossy()).as_str())
        );

        unsafe { std::env::remove_var("OPENCODE_DB") };
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn antigravity_ask_question_overrides_working_hook_to_waiting() {
        let dir = std::env::temp_dir().join(format!("cmux-agy-ask-lc-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let t = dir.join("transcript.jsonl");
        fs::write(
            &t,
            concat!(
                r#"{"type":"USER_INPUT","status":"DONE","content":"tiếp"}"#,
                "\n",
                r#"{"type":"PLANNER_RESPONSE","status":"DONE","content":"Bạn chọn hướng nào?","tool_calls":[{"name":"ask_question","args":{"questions":"[{\"question\":\"Chọn hướng?\"}]"}}]}"#,
                "\n"
            ),
        )
        .unwrap();
        let path = t.to_string_lossy().into_owned();

        // When hook_event_name stays `PreInvocation` (`running`) from the start of the turn,
        // an unanswered `ask_question` written in the transcript forces `Waiting`.
        let rec = working_record(unix_now() - 10.0, Some(path.clone()));
        assert_eq!(rec.resolved_lifecycle(), AgentLifecycleState::Working);
        assert_eq!(rec.live_lifecycle(), AgentLifecycleState::Waiting);
        assert!(!rec.is_running());

        // If a brand-new `PreInvocation` fires after the user cancelled/re-prompted before the transcript
        // flushes (`updated_at > mtime + 2s`), do not get stuck on the older question.
        let fresh_prompt = working_record(unix_now() + 5.0, Some(path.clone()));
        assert_eq!(fresh_prompt.live_lifecycle(), AgentLifecycleState::Working);

        // Once the user answers (`GENERIC` record appended), session resumes `Working`.
        fs::write(
            &t,
            concat!(
                r#"{"type":"USER_INPUT","status":"DONE","content":"tiếp"}"#,
                "\n",
                r#"{"type":"PLANNER_RESPONSE","status":"DONE","tool_calls":[{"name":"ask_question","args":{}}]}"#,
                "\n",
                r#"{"type":"GENERIC","status":"DONE","content":"A1: Phương án 1"}"#,
                "\n"
            ),
        )
        .unwrap();
        assert_eq!(rec.live_lifecycle(), AgentLifecycleState::Working);

        let _ = fs::remove_dir_all(dir);
    }
}
