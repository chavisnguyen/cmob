use serde_json::Value;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::time::Duration;
use tokio::process::Command;

use super::http::{curl_get_json, home_dir, now_ms, parse_reset_timestamp};
use super::{
    ProviderUsage, UsageFetchResult, UsageProvider, UsageWindow, SESSION_WINDOW_MINUTES,
    WEEKLY_WINDOW_MINUTES,
};

/// Anthropic's OAuth usage endpoint rate-limits aggressively when polled sub-minute.
const CLAUDE_CACHE_TTL_MS: u64 = 120_000;

pub struct ClaudeUsageProvider;

impl UsageProvider for ClaudeUsageProvider {
    fn id(&self) -> &'static str {
        "claude"
    }

    fn cache_ttl_ms(&self) -> u64 {
        CLAUDE_CACHE_TTL_MS
    }

    fn fetch(&self) -> Pin<Box<dyn Future<Output = UsageFetchResult> + Send + '_>> {
        Box::pin(fetch_claude_usage())
    }
}

async fn read_claude_oauth_token() -> Option<String> {
    let config_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|h| h.join(".claude")));
    if let Some(dir) = config_dir {
        let creds_path = dir.join(".credentials.json");
        if let Ok(raw) = tokio::fs::read_to_string(creds_path).await
            && let Some(tok) = extract_claude_oauth_token(&raw)
        {
            return Some(tok);
        }
    }

    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("/usr/bin/security");
        cmd.args(["find-generic-password", "-s", "Claude Code-credentials", "-w"])
            .kill_on_drop(true);
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(3), cmd.output()).await
            && out.status.success()
        {
            let raw = String::from_utf8_lossy(&out.stdout);
            if let Some(tok) = extract_claude_oauth_token(raw.trim()) {
                return Some(tok);
            }
        }
    }

    None
}

fn extract_claude_oauth_token(raw: &str) -> Option<String> {
    let v: Value = serde_json::from_str(raw).ok()?;
    v.pointer("/claudeAiOauth/accessToken")
        .and_then(|t| t.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

async fn fetch_claude_usage() -> UsageFetchResult {
    let now = now_ms();
    let base = ProviderUsage::unavailable("claude", "Claude Code", now);

    let Some(token) = read_claude_oauth_token().await else {
        return UsageFetchResult::ok(base);
    };

    let headers = [
        format!("Authorization: Bearer {token}"),
        "anthropic-beta: oauth-2025-04-20".to_string(),
        "User-Agent: claude-code/2.1.0".to_string(),
    ];
    match curl_get_json("https://api.anthropic.com/api/oauth/usage", &headers).await {
        Ok(resp) if resp.status == 200 => {
            let usage = parse_claude_usage_body(&resp.body, now).unwrap_or(ProviderUsage {
                status: "error".into(),
                error: Some("Invalid Claude usage response.".into()),
                ..base
            });
            UsageFetchResult::ok(usage)
        }
        Ok(resp) if resp.status == 401 || resp.status == 403 => UsageFetchResult::ok(base),
        Ok(resp) if resp.status == 429 => UsageFetchResult::rate_limited(
            ProviderUsage {
                status: "error".into(),
                error: Some("Claude usage endpoint is rate-limited.".into()),
                ..base
            },
            resp.retry_after_ms,
        ),
        Ok(resp) => UsageFetchResult::ok(ProviderUsage {
            status: "error".into(),
            error: Some(format!("Claude usage API returned HTTP {}.", resp.status)),
            ..base
        }),
        Err(e) => UsageFetchResult::ok(ProviderUsage {
            status: "error".into(),
            error: Some(e),
            ..base
        }),
    }
}

pub fn parse_claude_usage_body(body: &str, now: u64) -> Option<ProviderUsage> {
    let v: Value = serde_json::from_str(body).ok()?;
    let session = map_claude_window(v.get("five_hour"), SESSION_WINDOW_MINUTES);
    let weekly = map_claude_window(v.get("seven_day"), WEEKLY_WINDOW_MINUTES);
    if session.is_none() && weekly.is_none() {
        return None;
    }
    Some(ProviderUsage {
        provider: "claude".into(),
        display_name: "Claude Code".into(),
        status: "ok".into(),
        plan_type: None,
        session,
        weekly,
        buckets: Vec::new(),
        error: None,
        updated_at: now,
    })
}

fn map_claude_window(raw: Option<&Value>, window_minutes: u32) -> Option<UsageWindow> {
    let raw = raw?;
    let pct = raw
        .get("utilization")
        .or_else(|| raw.get("used_percentage"))
        .and_then(|n| n.as_f64())?;
    if !pct.is_finite() {
        return None;
    }
    Some(UsageWindow {
        used_percent: pct.round().clamp(0.0, 100.0) as u8,
        window_minutes,
        resets_at: raw.get("resets_at").and_then(parse_reset_timestamp),
    })
}
