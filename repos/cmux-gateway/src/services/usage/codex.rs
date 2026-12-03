use serde::Deserialize;
use serde_json::Value;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use super::http::{curl_get_json, home_dir, now_ms, parse_reset_timestamp};
use super::{
    ProviderUsage, UsageFetchResult, UsageProvider, UsageWindow, SESSION_WINDOW_MINUTES,
    WEEKLY_WINDOW_MINUTES,
};

pub struct CodexUsageProvider;

impl UsageProvider for CodexUsageProvider {
    fn id(&self) -> &'static str {
        "codex"
    }

    fn fetch(&self) -> Pin<Box<dyn Future<Output = UsageFetchResult> + Send + '_>> {
        Box::pin(fetch_codex_usage())
    }
}

#[derive(Deserialize)]
struct CodexAuthJson {
    tokens: Option<CodexAuthTokens>,
}

#[derive(Deserialize)]
struct CodexAuthTokens {
    access_token: Option<String>,
    account_id: Option<String>,
}

async fn fetch_codex_usage() -> UsageFetchResult {
    let now = now_ms();
    let base = ProviderUsage::unavailable("codex", "Codex", now);

    let codex_home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|h| h.join(".codex")));
    let Some(auth_path) = codex_home.map(|d| d.join("auth.json")) else {
        return UsageFetchResult::ok(base);
    };
    let Ok(raw) = tokio::fs::read_to_string(auth_path).await else {
        return UsageFetchResult::ok(base);
    };
    let Ok(parsed) = serde_json::from_str::<CodexAuthJson>(&raw) else {
        return UsageFetchResult::ok(base);
    };
    let Some(tokens) = parsed.tokens else {
        return UsageFetchResult::ok(base);
    };
    let Some(access_token) = tokens.access_token.filter(|t| !t.trim().is_empty()) else {
        return UsageFetchResult::ok(base);
    };

    let mut headers = vec![
        format!("Authorization: Bearer {access_token}"),
        "User-Agent: codex-cli".to_string(),
        "OpenAI-Beta: codex-1".to_string(),
        "originator: Codex Desktop".to_string(),
    ];
    if let Some(acc) = tokens.account_id.filter(|a| !a.trim().is_empty()) {
        headers.push(format!("ChatGPT-Account-Id: {acc}"));
    }

    match curl_get_json("https://chatgpt.com/backend-api/wham/usage", &headers).await {
        Ok(resp) if resp.status == 200 => {
            let usage = parse_codex_usage_body(&resp.body, now).unwrap_or(ProviderUsage {
                status: "error".into(),
                error: Some("Invalid Codex usage response.".into()),
                ..base
            });
            UsageFetchResult::ok(usage)
        }
        Ok(resp) if resp.status == 401 || resp.status == 403 => UsageFetchResult::ok(base),
        Ok(resp) if resp.status == 429 => UsageFetchResult::rate_limited(
            ProviderUsage {
                status: "error".into(),
                error: Some("Codex usage endpoint is rate-limited.".into()),
                ..base
            },
            resp.retry_after_ms,
        ),
        Ok(resp) => UsageFetchResult::ok(ProviderUsage {
            status: "error".into(),
            error: Some(format!("Codex usage API returned HTTP {}.", resp.status)),
            ..base
        }),
        Err(e) => UsageFetchResult::ok(ProviderUsage {
            status: "error".into(),
            error: Some(e),
            ..base
        }),
    }
}

pub fn parse_codex_usage_body(body: &str, now: u64) -> Option<ProviderUsage> {
    let v: Value = serde_json::from_str(body).ok()?;
    let plan_type = v.get("plan_type").and_then(|p| p.as_str()).map(str::to_string);
    let rl = v.get("rate_limit")?;
    let primary = map_codex_raw_window(rl.get("primary_window"));
    let secondary = map_codex_raw_window(rl.get("secondary_window"));

    let mut session: Option<UsageWindow> = None;
    let mut weekly: Option<UsageWindow> = None;
    for w in [&primary, &secondary].into_iter().flatten() {
        if w.window_minutes.abs_diff(SESSION_WINDOW_MINUTES) <= 1 && session.is_none() {
            session = Some(w.clone());
        } else if w.window_minutes.abs_diff(WEEKLY_WINDOW_MINUTES) <= 1 && weekly.is_none() {
            weekly = Some(w.clone());
        }
    }
    if session.is_none()
        && let Some(p) = primary
        && p.window_minutes.abs_diff(WEEKLY_WINDOW_MINUTES) > 1
    {
        session = Some(p);
    }
    if weekly.is_none()
        && let Some(s) = secondary
        && s.window_minutes.abs_diff(SESSION_WINDOW_MINUTES) > 1
    {
        weekly = Some(s);
    }

    if session.is_none() && weekly.is_none() {
        return None;
    }

    Some(ProviderUsage {
        provider: "codex".into(),
        display_name: "Codex".into(),
        status: "ok".into(),
        plan_type,
        session,
        weekly,
        buckets: Vec::new(),
        error: None,
        updated_at: now,
    })
}

fn map_codex_raw_window(raw: Option<&Value>) -> Option<UsageWindow> {
    let raw = raw?;
    let pct = raw.get("used_percent").and_then(|n| n.as_f64())?;
    if !pct.is_finite() {
        return None;
    }
    let secs = raw.get("limit_window_seconds").and_then(|s| s.as_f64()).unwrap_or(0.0);
    let window_minutes = if secs > 0.0 { (secs / 60.0).ceil() as u32 } else { 0 };
    Some(UsageWindow {
        used_percent: pct.round().clamp(0.0, 100.0) as u8,
        window_minutes,
        resets_at: raw.get("reset_at").and_then(parse_reset_timestamp),
    })
}
