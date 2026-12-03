use std::collections::HashMap;
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::UNIX_EPOCH;

use crate::protocol::event::{AgentEvent, AgentLifecycleState};
use crate::scanner::hook_store::HookSessionRecord;
use crate::scanner::transcript::TranscriptReader;

use super::{
    is_generic_placeholder, normalize_text, strip_markdown_for_notification, NotificationContent,
    SurfaceContext, BODY_MAX_CHARS, MAX_PUSH_TAG_LEN, TITLE_MAX_CHARS,
};

pub(super) fn next_notification_id(seq: &mut u64, surface_id: &str) -> String {
    *seq = seq.wrapping_add(1);
    format!("notif-{}-{}", sanitize_id_part(surface_id, 12), *seq)
}

/// Deterministic, <= 32-char `[A-Za-z0-9_-]` Web Push & Service Worker tag per `(surface_id, category)`.
pub fn make_push_tag(surface_id: &str, category: &str) -> String {
    let prefix = match category {
        "needs-permission" => "cmux_p_",
        "turn-finished" => "cmux_d_",
        "agent-error" => "cmux_e_",
        "cmux-dialog" => "cmux_g_",
        _ => "cmux_a_",
    };
    let hash = fnv1a_64(format!("{surface_id}:{category}").as_bytes());
    let short_surf = sanitize_id_part(surface_id, 8);
    let tag = if short_surf.is_empty() {
        format!("{prefix}{hash:016x}")
    } else {
        format!("{prefix}{short_surf}_{hash:016x}")
    };
    tag.chars().take(MAX_PUSH_TAG_LEN).collect()
}

pub fn all_surface_tags(surface_id: &str) -> Vec<String> {
    ["needs-permission", "turn-finished", "agent-error", "cmux-dialog"]
        .into_iter()
        .map(|cat| make_push_tag(surface_id, cat))
        .collect()
}

pub(super) fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

pub(super) fn sanitize_id_part(raw: &str, max_len: usize) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(max_len)
        .collect()
}

pub fn format_context_label(ctx: &SurfaceContext) -> String {
    let ws = normalize_text(ctx.workspace_title.as_deref(), TITLE_MAX_CHARS);
    let dir_name = ctx
        .workspace_dir
        .as_deref()
        .and_then(|d| Path::new(d).file_name())
        .and_then(|n| n.to_str())
        .map(|s| normalize_text(Some(s), TITLE_MAX_CHARS))
        .unwrap_or_default();
    let repo_label = if !ws.is_empty() { ws } else { dir_name };
    let surf_label = normalize_text(ctx.surface_title.as_deref(), TITLE_MAX_CHARS);

    let combined = match (repo_label.is_empty(), surf_label.is_empty()) {
        (false, false) if !repo_label.eq_ignore_ascii_case(&surf_label) => {
            format!("{repo_label} / {surf_label}")
        }
        (false, _) => repo_label,
        (true, false) => surf_label,
        (true, true) => "workspace".to_string(),
    };
    normalize_text(Some(&combined), TITLE_MAX_CHARS)
}

struct SnippetCacheMap {
    clock: u64,
    entries: HashMap<String, (u64, u128, u64, Option<String>)>,
}

static WORKSPACE_SNIPPET_CACHE: LazyLock<Mutex<SnippetCacheMap>> = LazyLock::new(|| {
    Mutex::new(SnippetCacheMap {
        clock: 0,
        entries: HashMap::new(),
    })
});
const MAX_WORKSPACE_SNIPPET_CACHE: usize = 128;

fn transcript_stamp_for_snippet(transcript_path: &str) -> Option<(u128, u64)> {
    let target = match crate::scanner::opencode_store::parse_pseudo_path(Path::new(transcript_path)) {
        Some((db, _)) => db,
        None => std::path::PathBuf::from(transcript_path),
    };
    let meta = std::fs::metadata(target).ok()?;
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some((mtime_ns, meta.len()))
}

fn is_bare_image_placeholder(text: &str) -> bool {
    let t = text.trim();
    t.starts_with("[Image") && t.ends_with(']') && !t[1..t.len() - 1].contains(']')
}

/// Cached latest conversation snippet from a session transcript (matching cmux desktop sidebar:
/// prefers the newest assistant reply / active prompt over stale `latest_conversation_message`).
pub fn cached_transcript_workspace_snippet(transcript_path: &str, surface_id: &str) -> Option<String> {
    let (mtime_ns, len) = transcript_stamp_for_snippet(transcript_path)?;
    if let Ok(mut store) = WORKSPACE_SNIPPET_CACHE.lock() {
        store.clock = store.clock.wrapping_add(1);
        let tick = store.clock;
        if let Some((used_at, c_mtime, c_len, cached)) = store.entries.get_mut(transcript_path) {
            if *c_mtime == mtime_ns && *c_len == len {
                *used_at = tick;
                return cached.clone();
            }
        }
    }

    let computed = (|| -> Option<String> {
        let turns = TranscriptReader::read_recent_turns(Path::new(transcript_path), surface_id, 6).ok()?;
        // 1. Newest assistant reply / awaiting-input / error across recent turns.
        for turn in turns.iter().rev() {
            for ev in turn.events.iter().rev() {
                match ev {
                    AgentEvent::AwaitingInput(ai) => {
                        let s = normalize_text(Some(&ai.prompt), BODY_MAX_CHARS);
                        if !s.is_empty() && !is_generic_placeholder(&s) {
                            return Some(s);
                        }
                    }
                    AgentEvent::Error { message } => {
                        let s = normalize_text(Some(message), BODY_MAX_CHARS);
                        if !s.is_empty() && !is_generic_placeholder(&s) {
                            return Some(s);
                        }
                    }
                    AgentEvent::Assistant { text } => {
                        let stripped = strip_markdown_for_notification(text);
                        let s = normalize_text(Some(&stripped), BODY_MAX_CHARS);
                        if !s.is_empty() && !is_generic_placeholder(&s) {
                            return Some(s);
                        }
                    }
                    _ => {}
                }
            }
        }
        // 2. Brand-new session before any assistant reply: use the user's prompt unless it is a bare image chip.
        for turn in turns.iter().rev() {
            for ev in turn.events.iter().rev() {
                if let AgentEvent::User { text } = ev {
                    let cleaned = TranscriptReader::clean_user_prompt(text);
                    let stripped = strip_markdown_for_notification(&cleaned);
                    let s = normalize_text(Some(&stripped), BODY_MAX_CHARS);
                    if !s.is_empty() && !is_generic_placeholder(&s) && !is_bare_image_placeholder(&s) {
                        return Some(s);
                    }
                }
            }
        }
        None
    })();

    if let Ok(mut store) = WORKSPACE_SNIPPET_CACHE.lock() {
        store.clock = store.clock.wrapping_add(1);
        let tick = store.clock;
        while store.entries.len() >= MAX_WORKSPACE_SNIPPET_CACHE
            && !store.entries.contains_key(transcript_path)
        {
            let Some(oldest) = store
                .entries
                .iter()
                .min_by_key(|(_, (used_at, _, _, _))| *used_at)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            store.entries.remove(&oldest);
        }
        store.entries.insert(
            transcript_path.to_string(),
            (tick, mtime_ns, len, computed.clone()),
        );
    }

    computed
}

/// Extracts a concise preview from the session transcript when hook metadata lacks rich text.
pub fn extract_transcript_preview(
    transcript_path: &str,
    surface_id: &str,
    lifecycle: AgentLifecycleState,
) -> Option<String> {
    let turns = TranscriptReader::read_recent_turns(Path::new(transcript_path), surface_id, 6).ok()?;
    crate::domain::lifecycle::extract_transcript_preview_from_turns(&turns, lifecycle)
}

/// Builds Orca-style notification title, subtitle, body, and tag for an agent lifecycle event.
pub fn build_notification_content(
    record: &HookSessionRecord,
    lifecycle: AgentLifecycleState,
    ctx: &SurfaceContext,
) -> NotificationContent {
    let agent_kind = record.resolved_agent_kind().to_string();
    let agent_display = crate::domain::agents::display_name(&agent_kind);
    let context_label = format_context_label(ctx);

    let (category, urgent, verb) = match lifecycle {
        AgentLifecycleState::Waiting => {
            let is_permission = record.hook_event_name.as_deref() == Some("PermissionRequest")
                || record.tool_name.as_deref().is_some_and(|t| !t.trim().is_empty())
                || record
                    .last_body
                    .as_deref()
                    .is_some_and(|b| b.to_ascii_lowercase().contains("permission"));
            (
                "needs-permission",
                true,
                if is_permission { "needs approval" } else { "needs input" },
            )
        }
        AgentLifecycleState::Error => ("agent-error", true, "failed"),
        _ => ("turn-finished", false, "finished"),
    };

    let title = format!("{context_label} - {agent_display} {verb}");

    let subtitle_candidate = ctx
        .surface_title
        .as_deref()
        .or(ctx.workspace_title.as_deref());
    let subtitle = {
        let s = normalize_text(subtitle_candidate, TITLE_MAX_CHARS);
        (!s.is_empty()).then_some(s)
    };

    let stale_waiting_hook = lifecycle == AgentLifecycleState::Waiting
        && crate::domain::lifecycle::is_stale_in_flight_hook_body(record.hook_event_name.as_deref());

    let rich_hook_text = if stale_waiting_hook {
        None
    } else {
        [record.last_body.as_deref(), record.last_subtitle.as_deref()]
            .into_iter()
            .flatten()
            .map(|s| normalize_text(Some(s), BODY_MAX_CHARS))
            .find(|s| !is_generic_placeholder(s))
    };

    let transcript_preview = if rich_hook_text.is_none() {
        record
            .transcript_path
            .as_deref()
            .and_then(|p| extract_transcript_preview(p, &record.surface_id, lifecycle))
    } else {
        None
    };

    let tool_fallback = if lifecycle == AgentLifecycleState::Waiting {
        record
            .tool_name
            .as_deref()
            .map(|t| normalize_text(Some(t), 60))
            .filter(|t| !t.is_empty())
            .map(|t| format!("Approve tool: {t}"))
    } else {
        None
    };

    let body = rich_hook_text
        .or(transcript_preview)
        .or(tool_fallback)
        .unwrap_or_else(|| format!("{agent_display} {verb}."));

    NotificationContent {
        title,
        subtitle,
        body,
        tag: make_push_tag(&record.surface_id, category),
        category,
        urgent,
        agent_kind,
        agent_display,
    }
}

pub fn build_dialog_notification_content(
    surface_id: &str,
    agent_kind: &str,
    dialog_title: &str,
    ctx: &SurfaceContext,
) -> NotificationContent {
    let agent_display = crate::domain::agents::display_name(agent_kind);
    let context_label = format_context_label(ctx);
    let body = {
        let b = normalize_text(Some(dialog_title), BODY_MAX_CHARS);
        if b.is_empty() {
            format!("{agent_display} needs your answer.")
        } else {
            b
        }
    };
    let subtitle = {
        let s = normalize_text(
            ctx.surface_title.as_deref().or(ctx.workspace_title.as_deref()),
            TITLE_MAX_CHARS,
        );
        (!s.is_empty()).then_some(s)
    };

    NotificationContent {
        title: format!("{context_label} - {agent_display} needs your answer"),
        subtitle,
        body,
        tag: make_push_tag(surface_id, "cmux-dialog"),
        category: "cmux-dialog",
        urgent: true,
        agent_kind: agent_kind.to_string(),
        agent_display,
    }
}

