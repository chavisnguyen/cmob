use std::collections::HashMap;
use std::fs;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use super::transcript_hints::file_mtime_and_len;

#[derive(Debug, Clone)]
pub(super) struct CodexFeedEvent {
    pub(super) session_id: String,
    pub(super) hook_event_name: String,
    pub(super) workspace_id: Option<String>,
    pub(super) cwd: Option<String>,
    pub(super) tool_name: Option<String>,
    pub(super) occurred_at: f64,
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

pub(super) fn scan_codex_feed_events(events_path: &Path) -> HashMap<u32, CodexFeedEvent> {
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

