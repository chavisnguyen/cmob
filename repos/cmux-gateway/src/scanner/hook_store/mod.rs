use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use crate::protocol::event::AgentLifecycleState;
use crate::services::workspace_service::WorkspaceService;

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
    /// Status Claude itself reports for a background session whose hooks have gone quiet
    /// (`apply_claude_background_status`). Kept apart from `updated_at`, which decides the active session.
    #[serde(skip)]
    pub reported_status: Option<AgentLifecycleState>,
}

const STALE_AFTER_SECS: f64 = 30.0 * 60.0;

mod codex_feed;
mod transcript_hints;

use codex_feed::scan_codex_feed_events;
pub use transcript_hints::{
    antigravity_record_is_awaiting_input, antigravity_record_is_final_reply,
    codex_parent_thread_id, find_codex_rollout, is_claude_sidechain_file,
    is_codex_subagent_rollout, parse_subagent_parent, parse_system_message_sender,
    resolve_codex_top_level_rollout,
};
pub(crate) use transcript_hints::last_jsonl_record;
use transcript_hints::{file_mtime_and_len, MAX_FIRST_LINE_BYTES, MAX_STATIC_CACHE, PARENT_CACHE};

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
        let kind = crate::domain::agents::spec_for(self.resolved_agent_kind()).map(|s| s.kind)?;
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
        if let Some(status) = self.reported_status {
            return status;
        }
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
        // Its age and transcript marks would be judged against the outdated hook time.
        if let Some(status) = self.reported_status {
            return status;
        }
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
        let kind = crate::domain::agents::spec_for(self.resolved_agent_kind()).map(|s| s.kind)?;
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
            // A `Notification` never opens a turn, so its time is no fence: when Claude's Stop hook is dropped, the
            // 60 s idle nag ("waiting for your input") is written as `needsInput` because the record is still
            // `running` (ref/cmux CLI/cmux.swift:32316-32326,32385-32399) and bumps `updatedAt` past the
            // `end_turn` (:2196); without this the finished turn stayed "Waiting" with a fake approval card.
            let notification = self.hook_event_name.as_deref() == Some("Notification");
            let newer = notification || match mark.at {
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
        let kind = crate::domain::agents::spec_for(self.resolved_agent_kind()).map(|s| s.kind)?;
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
    /// Authoritative `surfaceId -> sessionId` mapping from `codex-turn-ledger.json` (`surfaceOwners`).
    pub surface_owners: HashMap<String, String>,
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
            let ledger_path = dir.join("codex-turn-ledger.json");
            if let Some((lm, ll)) = file_mtime_and_len(&ledger_path) {
                s.push((ledger_path, lm, ll));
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
        index.load_codex_turn_ledger(&dir.join("codex-turn-ledger.json"));
        index.reconcile_codex_clear_from_events(&dir.join("events.jsonl"));
        // Not part of `stamps`: a change here is picked up within HOOK_DIR_MAX_TTL.
        if let Some(claude_dir) = std::env::var_os("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".claude")))
        {
            index.apply_claude_background_status(&claude_dir.join("sessions"));
        }

        if let Ok(mut cache) = HOOK_DIR_CACHE.lock() {
            if cache.len() >= 16 {
                cache.clear();
            }
            cache.insert(dir.to_path_buf(), (stamps, std::time::Instant::now(), index.clone()));
        }

        index
    }

    /// Load `surfaceOwners` from `codex-turn-ledger.json` so multi-session Codex surfaces
    /// resolve to the authoritative owner session instead of a stale swept `SessionStart` record.
    pub fn load_codex_turn_ledger(&mut self, path: &Path) {
        #[derive(Deserialize)]
        struct LedgerFile {
            #[serde(rename = "surfaceOwners", default)]
            surface_owners: HashMap<String, String>,
        }
        let Ok(content) = fs::read_to_string(path) else {
            return;
        };
        let Ok(ledger) = serde_json::from_str::<LedgerFile>(&content) else {
            return;
        };
        for (surface_id, session_id) in ledger.surface_owners {
            if !surface_id.is_empty() && !session_id.is_empty() {
                self.surface_owners.insert(surface_id, session_id);
            }
        }
    }

    /// Claude keeps `<config>/sessions/<pid>.json` for every running session. A background session
    /// (`kind: "bg"`, viewed through `claude agents`) can outlive cmux's hooks for its surface, so once that
    /// file is clearly newer than the last hook its `status` replaces the outdated hook state.
    /// Only the values observed on disk are mapped; anything else keeps the hook state.
    fn apply_claude_background_status(&mut self, registry: &Path) {
        /// Hooks and status normally change together; hooks carry more detail (tool, prompt) and win then.
        const HOOKS_QUIET_SECS: f64 = 60.0;
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Entry {
            pid: u32,
            session_id: String,
            kind: String,
            status: String,
            status_updated_at: f64,
        }
        for file in fs::read_dir(registry).into_iter().flatten().flatten() {
            let path = file.path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let Some(entry) = fs::read_to_string(&path)
                .ok()
                .and_then(|c| serde_json::from_str::<Entry>(&c).ok())
            else {
                continue;
            };
            let status = match entry.status.as_str() {
                "busy" => AgentLifecycleState::Working,
                "waiting" => AgentLifecycleState::Waiting,
                "idle" => AgentLifecycleState::Done,
                _ => continue,
            };
            let quiet = self.sessions_by_id.get(&entry.session_id).is_some_and(|r| {
                entry.status_updated_at / 1000.0 > r.updated_at.unwrap_or(0.0) + HOOKS_QUIET_SECS
            });
            if entry.kind != "bg" || !quiet || !WorkspaceService::is_pid_alive(entry.pid) {
                continue;
            }
            self.sessions_by_id
                .values_mut()
                .chain(self.sessions_by_surface.values_mut().flatten())
                .chain(self.sessions_by_workspace.values_mut().flatten())
                .filter(|r| r.session_id == entry.session_id)
                .for_each(|r| {
                    r.reported_status = Some(status);
                    r.hook_event_name = None;
                    r.tool_name = None;
                    r.last_body = None;
                    r.last_subtitle = None;
                });
        }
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
                reported_status: None,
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
                let canonical = crate::domain::agents::spec_for(raw)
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
        // `/clear` or a restart leaves the old Claude record behind; cmux may keep naming it active. A record whose
        // process exited must not hide one that is still running. (A recycled pid only falls back to latest-wins.)
        let claude_alive = |r: &HookSessionRecord| r.pid.is_none_or(WorkspaceService::is_pid_alive);
        let is_claude = |r: &HookSessionRecord| r.resolved_agent_kind() == "claude";
        let has_live_claude = list
            .iter()
            .any(|r| is_claude(r) && !r.is_subagent_session() && claude_alive(r));
        let not_superseded = |r: &&HookSessionRecord| !(has_live_claude && is_claude(r) && !claude_alive(r));
        let mut current = self
            .surface_owners
            .get(surface_id)
            .and_then(|owner_id| self.sessions_by_id.get(owner_id))
            .filter(|r| r.surface_id == surface_id && !r.is_subagent_session() && kind_matches(r))
            .or_else(|| {
                list.iter()
                    .filter(|r| !r.is_subagent_session())
                    .filter(kind_matches)
                    .filter(not_superseded)
                    .max_by(by_latest)
                    .or_else(|| list.iter().filter(kind_matches).max_by(by_latest))
            })?;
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
mod tests;
