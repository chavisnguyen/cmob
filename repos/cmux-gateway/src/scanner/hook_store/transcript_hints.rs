use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

const TAIL_BYTES: u64 = 512 * 1024;
pub(super) const MAX_STATIC_CACHE: usize = 512;

pub(super) fn file_mtime_and_len(path: &Path) -> Option<(u128, u64)> {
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

pub use crate::providers::codex::find_codex_rollout;

static CODEX_ROLLOUT_CACHE: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Upper bound when reading the first line of a transcript (a corrupt/huge single-line file must not
/// be pulled into memory every scan). Codex `session_meta` lines are far smaller than this.
pub(super) const MAX_FIRST_LINE_BYTES: u64 = 1024 * 1024;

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
pub(super) static PARENT_CACHE: LazyLock<Mutex<HashMap<String, Option<String>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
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

