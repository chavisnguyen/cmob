//! Real-time provider quota and rate-limit usage scanner for Antigravity (`agy`), Claude Code, and Codex.
//!
//! Sources (verified in `ref/orca`):
//! - Antigravity: `ref/orca/src/main/rate-limits/providers/antigravity/antigravity-usage-command.ts` &
//!   `antigravity-usage-response.ts` (`agy -p /usage --output-format json --print-timeout 20s`).
//! - Claude Code: `ref/orca/src/main/rate-limits/providers/claude/claude-oauth-credentials.ts`,
//!   `claude-oauth-usage-request.ts`, & `claude-oauth-usage-error.ts` (`https://api.anthropic.com/api/oauth/usage`).
//! - Codex: `ref/orca/src/main/rate-limits/providers/codex/codex-backend-auth.ts` &
//!   `codex-backend-usage-client.ts` (`https://chatgpt.com/backend-api/wham/usage`).
//! - Rate-limit cooldown & stale-display policy: `ref/orca/src/main/rate-limits/service/service-fetch-policy.ts`
//!   & `service-result-policy.ts`.

mod antigravity;
mod claude;
mod codex;
mod http;

use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::Mutex;

pub use antigravity::{agy_stdout_shows_model_turn, parse_agy_usage_stdout, parse_agy_version_ok};
pub use claude::parse_claude_usage_body;
pub use codex::parse_codex_usage_body;
pub use http::{escape_curl_cfg, parse_reset_timestamp, parse_retry_after_ms};

const CACHE_TTL_MS: u64 = 30_000;
const DEFAULT_RATE_LIMIT_COOLDOWN_MS: u64 = 3 * 60 * 1000;
const MAX_RATE_LIMIT_COOLDOWN_MS: u64 = 30 * 60 * 1000;
const STALE_THRESHOLD_MS: u64 = 5 * 60 * 1000;
const LONG_STALE_THRESHOLD_MS: u64 = 15 * 60 * 1000;
const SESSION_WINDOW_MINUTES: u32 = 300;
const WEEKLY_WINDOW_MINUTES: u32 = 10_080;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UsageWindow {
    pub used_percent: u8,
    pub window_minutes: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UsageBucket {
    pub id: String,
    pub name: String,
    pub group: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_name: Option<String>,
    pub used_percent: u8,
    pub window_minutes: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProviderUsage {
    pub provider: String,
    pub display_name: String,
    /// `"ok"` | `"unavailable"` | `"error"`
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<UsageWindow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly: Option<UsageWindow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buckets: Vec<UsageBucket>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub updated_at: u64,
}

impl ProviderUsage {
    pub fn unavailable(provider: &str, display_name: &str, updated_at: u64) -> Self {
        Self {
            provider: provider.to_string(),
            display_name: display_name.to_string(),
            status: "unavailable".into(),
            plan_type: None,
            session: None,
            weekly: None,
            buckets: Vec::new(),
            error: None,
            updated_at,
        }
    }

    pub fn has_data(&self) -> bool {
        self.session.is_some() || self.weekly.is_some() || !self.buckets.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UsageSnapshot {
    pub providers: Vec<ProviderUsage>,
    pub updated_at: u64,
    /// The data is past its TTL and a background refresh is running: ask again shortly.
    #[serde(default)]
    pub refreshing: bool,
}

#[derive(Debug, Clone)]
pub struct UsageFetchResult {
    pub usage: ProviderUsage,
    pub rate_limited: bool,
    pub retry_after_ms: Option<u64>,
}

impl UsageFetchResult {
    pub fn ok(usage: ProviderUsage) -> Self {
        Self {
            usage,
            rate_limited: false,
            retry_after_ms: None,
        }
    }

    pub fn rate_limited(usage: ProviderUsage, retry_after_ms: Option<u64>) -> Self {
        Self {
            usage,
            rate_limited: true,
            retry_after_ms,
        }
    }
}

pub trait UsageProvider: Send + Sync {
    fn id(&self) -> &'static str;

    fn cache_ttl_ms(&self) -> u64 {
        CACHE_TTL_MS
    }

    fn fetch(&self) -> Pin<Box<dyn Future<Output = UsageFetchResult> + Send + '_>>;
}

#[derive(Default, Clone)]
struct ProviderCacheEntry {
    last_ok: Option<ProviderUsage>,
    last_result: Option<ProviderUsage>,
    fetched_at_ms: u64,
    retry_after_until_ms: u64,
    rate_limit_streak: u32,
}

#[derive(Clone)]
pub struct UsageService {
    providers: Vec<Arc<dyn UsageProvider>>,
    state: Arc<Mutex<HashMap<&'static str, ProviderCacheEntry>>>,
    refresh_lock: Arc<Mutex<()>>,
    bg_refreshing: Arc<AtomicBool>,
}

impl Default for UsageService {
    fn default() -> Self {
        Self::new()
    }
}

impl UsageService {
    pub fn new() -> Self {
        let agy_unsupported = Arc::new(AtomicBool::new(false));
        Self::with_providers(vec![
            Arc::new(antigravity::AntigravityUsageProvider {
                unsupported_latch: agy_unsupported,
            }),
            Arc::new(claude::ClaudeUsageProvider),
            Arc::new(codex::CodexUsageProvider),
        ])
    }

    pub fn with_providers(providers: Vec<Arc<dyn UsageProvider>>) -> Self {
        Self {
            providers,
            state: Arc::new(Mutex::new(HashMap::new())),
            refresh_lock: Arc::new(Mutex::new(())),
            bg_refreshing: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Stale-while-revalidate: once every provider has a result, a non-forced read answers from cache
    /// at once and refreshes in the background. `agy -p /usage` alone takes ~3.4 s, and the client
    /// polls every 45 s against a 30 s TTL, so waiting on the probe made almost every read slow.
    pub async fn get_snapshot(&self, force_refresh: bool) -> UsageSnapshot {
        if !force_refresh && let Some(snap) = self.cached_snapshot().await {
            if snap.refreshing {
                self.spawn_background_refresh();
            }
            return snap;
        }
        self.refresh_snapshot(force_refresh).await
    }

    /// `None` until every provider has produced a result once.
    async fn cached_snapshot(&self) -> Option<UsageSnapshot> {
        let now = http::now_ms();
        let state = self.state.lock().await;
        let mut providers = Vec::new();
        let mut stale = false;
        let mut oldest = now;
        for provider in &self.providers {
            let entry = state.get(provider.id())?;
            let last = entry.last_result.as_ref()?;
            let fresh = now < entry.retry_after_until_ms
                || now.saturating_sub(entry.fetched_at_ms) < provider.cache_ttl_ms();
            stale |= !fresh;
            oldest = oldest.min(entry.fetched_at_ms);
            if last.has_data() || last.status == "error" {
                providers.push(last.clone());
            }
        }
        Some(UsageSnapshot {
            providers,
            updated_at: oldest,
            refreshing: stale,
        })
    }

    fn spawn_background_refresh(&self) {
        if self.bg_refreshing.swap(true, Ordering::AcqRel) {
            return;
        }
        struct ClearOnDrop(Arc<AtomicBool>);
        impl Drop for ClearOnDrop {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let svc = self.clone();
        tokio::spawn(async move {
            let _clear = ClearOnDrop(svc.bg_refreshing.clone());
            svc.refresh_snapshot(false).await;
        });
    }

    async fn refresh_snapshot(&self, force_refresh: bool) -> UsageSnapshot {
        // Single-flight refresh lock so concurrent tabs/clients do not spawn duplicate CLI/API probes.
        let _refresh_guard = self.refresh_lock.lock().await;
        let now = http::now_ms();
        let existing_state = self.state.lock().await.clone();

        let futures = self.providers.iter().map(|provider| {
            let id = provider.id();
            let ttl = provider.cache_ttl_ms();
            let entry = existing_state.get(id).cloned().unwrap_or_default();
            async move {
                let in_cooldown = now < entry.retry_after_until_ms;
                let cache_fresh = entry.last_result.is_some()
                    && now.saturating_sub(entry.fetched_at_ms) < ttl;
                // A forced refresh still honours a provider's rate-limit cooldown.
                if in_cooldown || (!force_refresh && cache_fresh) {
                    if let Some(cached) = entry.last_result {
                        return (id, None, cached);
                    }
                }
                let res = provider.fetch().await;
                (id, Some(res), ProviderUsage::unavailable(id, id, now))
            }
        });

        let outcomes = join_all(futures).await;
        let finished_at = http::now_ms();
        let mut guard = self.state.lock().await;
        let mut visible = Vec::new();

        for (id, fetched_opt, cached_fallback) in outcomes {
            let usage = match fetched_opt {
                None => cached_fallback,
                Some(res) => {
                    let entry = guard.entry(id).or_default();
                    entry.fetched_at_ms = finished_at;
                    if res.usage.status == "ok" {
                        entry.rate_limit_streak = 0;
                        entry.retry_after_until_ms = 0;
                        entry.last_ok = Some(res.usage.clone());
                        entry.last_result = Some(res.usage.clone());
                        res.usage
                    } else if res.usage.status == "unavailable" {
                        entry.rate_limit_streak = 0;
                        entry.retry_after_until_ms = 0;
                        entry.last_ok = None;
                        entry.last_result = Some(res.usage.clone());
                        res.usage
                    } else {
                        if res.rate_limited {
                            let backoff = res.retry_after_ms.unwrap_or_else(|| {
                                let shift = entry.rate_limit_streak.min(4);
                                DEFAULT_RATE_LIMIT_COOLDOWN_MS
                                    .saturating_mul(1u64 << shift)
                                    .min(MAX_RATE_LIMIT_COOLDOWN_MS)
                            });
                            entry.rate_limit_streak = entry.rate_limit_streak.saturating_add(1);
                            entry.retry_after_until_ms = finished_at.saturating_add(backoff);
                        }
                        let merged = apply_stale_policy(
                            res.usage,
                            entry.last_ok.as_ref(),
                            res.rate_limited,
                            finished_at,
                        );
                        entry.last_result = Some(merged.clone());
                        merged
                    }
                }
            };

            if usage.has_data() || usage.status == "error" {
                visible.push(usage);
            }
        }

        UsageSnapshot {
            providers: visible,
            updated_at: finished_at,
            refreshing: false,
        }
    }
}

fn without_reset_windows(mut usage: ProviderUsage, now: u64) -> ProviderUsage {
    let is_current = |w: &UsageWindow| w.resets_at.is_none_or(|ts| ts > now);
    usage.session = usage.session.filter(is_current);
    usage.weekly = usage.weekly.filter(is_current);
    usage.buckets.retain(|b| b.resets_at.is_none_or(|ts| ts > now));
    usage
}

fn apply_stale_policy(
    fresh: ProviderUsage,
    previous_ok: Option<&ProviderUsage>,
    rate_limited: bool,
    now: u64,
) -> ProviderUsage {
    let Some(prev) = previous_ok else {
        return fresh;
    };
    let threshold = if rate_limited {
        LONG_STALE_THRESHOLD_MS
    } else {
        STALE_THRESHOLD_MS
    };
    if now.saturating_sub(prev.updated_at) > threshold {
        return fresh;
    }
    let preserved = without_reset_windows(prev.clone(), now);
    if !preserved.has_data() {
        return fresh;
    }
    ProviderUsage {
        status: fresh.status,
        error: fresh.error,
        ..preserved
    }
}

#[cfg(test)]
mod tests;
