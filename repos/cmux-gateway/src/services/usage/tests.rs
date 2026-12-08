use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn parses_iso8601_and_numeric_resets() {
    assert_eq!(
        parse_reset_timestamp(&serde_json::json!(1_700_000_000)),
        Some(1_700_000_000_000)
    );
    assert_eq!(
        parse_reset_timestamp(&serde_json::json!(1_700_000_000_123u64)),
        Some(1_700_000_000_123)
    );
    assert_eq!(
        parse_reset_timestamp(&serde_json::json!("1970-01-01T00:01:00Z")),
        Some(60_000)
    );
    assert_eq!(
        parse_reset_timestamp(&serde_json::json!("2026-12-01T19:00:47Z")),
        Some(1_796_151_647_000)
    );
    assert_eq!(
        parse_reset_timestamp(&serde_json::json!("2026-12-02T02:00:47+07:00")),
        Some(1_796_151_647_000)
    );
}

#[test]
fn parses_live_antigravity_usage_envelope() {
    let stdout = r#"{"conversation_id":"","status":"SUCCESS","num_turns":0,"command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","description":"Models within this group: Gemini 4 Hydrogen, Gemini 3.8 Flash","buckets":[{"id":"gemini-weekly","name":"Weekly Limit Remaining","window":"weekly","remaining_fraction":0.94,"reset_time":"2026-12-01T19:00:47Z"},{"id":"gemini-5h","name":"Five Hour Limit Remaining","window":"5h","remaining_fraction":0.79,"reset_time":"2026-11-25T00:00:47Z"}]},{"name":"Claude and GPT models","buckets":[{"id":"3p-5h","name":"Five Hour Limit Remaining","window":"5h","remaining_fraction":1,"reset_time":"2026-11-25T00:07:22Z"},{"id":"disabled-pool","name":"Hidden","window":"5h","remaining_fraction":0,"disabled":true}]}]}}}"#;
    assert!(!agy_stdout_shows_model_turn(stdout));
    let parsed = parse_agy_usage_stdout(stdout, 12345).expect("parse agy");
    assert_eq!(parsed.status, "ok");
    assert_eq!(parsed.buckets.len(), 3);
    assert_eq!(parsed.buckets[0].name, "Gemini Models · Weekly Limit Remaining");
    assert_eq!(parsed.buckets[0].used_percent, 6);
    assert_eq!(
        parsed.buckets[0].group_description.as_deref(),
        Some("Gemini 4 Hydrogen, Gemini 3.8 Flash")
    );
    assert_eq!(parsed.buckets[1].used_percent, 21);
    assert_eq!(parsed.buckets[2].name, "Claude and GPT models");
    assert_eq!(parsed.session.as_ref().unwrap().used_percent, 21);
    assert_eq!(parsed.weekly.as_ref().unwrap().used_percent, 6);
}

#[test]
fn detects_agy_model_turn_guard() {
    let bad = r#"{"conversation_id":"conv-1","num_turns":1,"status":"SUCCESS"}"#;
    assert!(agy_stdout_shows_model_turn(bad));
}

#[test]
fn parses_claude_and_codex_responses() {
    let claude = r#"{"five_hour":{"utilization":34.6,"resets_at":"2026-11-25T04:00:00Z"},"seven_day":{"used_percentage":18,"resets_at":1796151647}}"#;
    let cu = parse_claude_usage_body(claude, 999).expect("claude");
    assert_eq!(cu.session.as_ref().unwrap().used_percent, 35);
    assert_eq!(cu.weekly.as_ref().unwrap().used_percent, 18);
    assert_eq!(cu.weekly.as_ref().unwrap().resets_at, Some(1_796_151_647_000));

    let codex = r#"{"plan_type":"plus","rate_limit":{"primary_window":{"used_percent":42,"limit_window_seconds":18000,"reset_at":1796000000},"secondary_window":{"used_percent":12,"limit_window_seconds":604800,"reset_at":1796500000}}}"#;
    let xu = parse_codex_usage_body(codex, 999).expect("codex");
    assert_eq!(xu.plan_type.as_deref(), Some("plus"));
    assert_eq!(xu.session.as_ref().unwrap().used_percent, 42);
    assert_eq!(xu.weekly.as_ref().unwrap().used_percent, 12);
}

#[test]
fn parses_prerelease_agy_semver_and_strips_curl_cfg_newlines() {
    assert!(parse_agy_version_ok("agy 1.2.0-beta.1"));
    assert!(parse_agy_version_ok("v1.1.11-rc.2+build9"));
    assert!(!parse_agy_version_ok("agy 1.1.10-beta.5"));
    assert_eq!(
        escape_curl_cfg("Authorization: Bearer tok\r\nurl = \"https://evil.test\"\0"),
        "Authorization: Bearer tokurl = \\\"https://evil.test\\\""
    );
}

#[test]
fn parses_retry_after_header_values() {
    assert_eq!(parse_retry_after_ms("120"), Some(120_000));
    assert_eq!(parse_retry_after_ms(" 45.5 "), Some(45_500));
    assert_eq!(parse_retry_after_ms("9999999"), Some(24 * 60 * 60 * 1000));
    assert_eq!(parse_retry_after_ms("0"), None);
    assert_eq!(parse_retry_after_ms(""), None);
    assert_eq!(parse_retry_after_ms("invalid"), None);
}

struct MockRateLimitedProvider {
    calls: AtomicUsize,
}

impl UsageProvider for MockRateLimitedProvider {
    fn id(&self) -> &'static str {
        "claude"
    }

    fn cache_ttl_ms(&self) -> u64 {
        0
    }

    fn fetch(&self) -> Pin<Box<dyn Future<Output = UsageFetchResult> + Send + '_>> {
        Box::pin(async move {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            let now = http::now_ms();
            if n == 0 {
                UsageFetchResult::ok(ProviderUsage {
                    provider: "claude".into(),
                    display_name: "Claude Code".into(),
                    status: "ok".into(),
                    plan_type: None,
                    session: Some(UsageWindow {
                        used_percent: 42,
                        window_minutes: 300,
                        resets_at: Some(now + 3_600_000),
                    }),
                    weekly: None,
                    buckets: Vec::new(),
                    error: None,
                    updated_at: now,
                })
            } else {
                UsageFetchResult::rate_limited(
                    ProviderUsage {
                        status: "error".into(),
                        error: Some("Claude usage endpoint is rate-limited.".into()),
                        ..ProviderUsage::unavailable("claude", "Claude Code", now)
                    },
                    Some(60_000),
                )
            }
        })
    }
}

#[tokio::test]
async fn rate_limit_preserves_last_ok_and_enforces_cooldown() {
    let provider = Arc::new(MockRateLimitedProvider {
        calls: AtomicUsize::new(0),
    });
    let svc = UsageService::with_providers(vec![provider.clone()]);

    let first = svc.get_snapshot(false).await;
    assert_eq!(first.providers[0].status, "ok");
    assert_eq!(first.providers[0].session.as_ref().unwrap().used_percent, 42);

    // Force refresh triggers 429; last_ok session window must be preserved alongside error message.
    let second = svc.get_snapshot(true).await;
    assert_eq!(second.providers[0].status, "error");
    assert_eq!(
        second.providers[0].error.as_deref(),
        Some("Claude usage endpoint is rate-limited.")
    );
    assert_eq!(second.providers[0].session.as_ref().unwrap().used_percent, 42);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);

    // Non-forced poll during Retry-After cooldown must NOT hit the provider again.
    let third = svc.get_snapshot(false).await;
    assert_eq!(third.providers[0].session.as_ref().unwrap().used_percent, 42);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn prefers_unexpired_claude_oauth_token_over_expired_file_token() {
    let now = 1_796_000_000_000u64;
    let expired = claude::extract_claude_oauth_token(
        r#"{"claudeAiOauth":{"accessToken":"tok-old","expiresAt":1787826638327}}"#,
        now,
    )
    .unwrap();
    let fresh = claude::extract_claude_oauth_token(
        r#"{"claudeAiOauth":{"accessToken":"tok-new","expiresAt":1796331827516}}"#,
        now,
    )
    .unwrap();
    assert!(!expired.1);
    assert!(fresh.1);
    assert_eq!(
        claude::pick_best_claude_token(vec![expired, fresh]).as_deref(),
        Some("tok-new")
    );
}


struct SlowProvider {
    calls: AtomicUsize,
}

impl UsageProvider for SlowProvider {
    fn id(&self) -> &'static str {
        "antigravity"
    }

    fn cache_ttl_ms(&self) -> u64 {
        0
    }

    fn fetch(&self) -> Pin<Box<dyn Future<Output = UsageFetchResult> + Send + '_>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            let now = http::now_ms();
            UsageFetchResult::ok(ProviderUsage {
                status: "ok".into(),
                session: Some(UsageWindow { used_percent: 10, window_minutes: 300, resets_at: None }),
                ..ProviderUsage::unavailable("antigravity", "Antigravity", now)
            })
        })
    }
}

#[tokio::test]
async fn stale_cache_answers_at_once_and_refreshes_in_background() {
    let provider = Arc::new(SlowProvider { calls: AtomicUsize::new(0) });
    let svc = UsageService::with_providers(vec![provider.clone()]);

    // Cold: nothing cached yet, so the first read has to wait for the probe.
    let first = svc.get_snapshot(false).await;
    assert!(!first.refreshing);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);

    // Stale (TTL 0): answered from cache without waiting, one background refresh started.
    let t = std::time::Instant::now();
    let second = svc.get_snapshot(false).await;
    let third = svc.get_snapshot(false).await;
    assert!(t.elapsed() < std::time::Duration::from_millis(100));
    assert!(second.refreshing && third.refreshing);
    assert_eq!(second.providers[0].session.as_ref().unwrap().used_percent, 10);
    tokio::time::sleep(std::time::Duration::from_millis(450)).await;
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2, "single-flight background refresh");
}
