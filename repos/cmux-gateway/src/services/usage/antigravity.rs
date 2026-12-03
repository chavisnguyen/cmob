use serde_json::Value;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tokio::process::Command;
use tokio::sync::Mutex;

use super::http::{home_dir, now_ms, parse_reset_timestamp};
use super::{
    ProviderUsage, UsageBucket, UsageFetchResult, UsageProvider, UsageWindow,
    SESSION_WINDOW_MINUTES, WEEKLY_WINDOW_MINUTES,
};

pub struct AntigravityUsageProvider {
    pub unsupported_latch: Arc<AtomicBool>,
}

impl UsageProvider for AntigravityUsageProvider {
    fn id(&self) -> &'static str {
        "antigravity"
    }

    fn fetch(&self) -> Pin<Box<dyn Future<Output = UsageFetchResult> + Send + '_>> {
        Box::pin(async move { UsageFetchResult::ok(fetch_antigravity_usage(&self.unsupported_latch).await) })
    }
}

fn find_agy_bin() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("CMUX_AGY_BIN") {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join("agy");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let mut fixed = vec![
        PathBuf::from("/opt/homebrew/bin/agy"),
        PathBuf::from("/usr/local/bin/agy"),
    ];
    if let Some(home) = home_dir() {
        fixed.push(home.join(".local/bin/agy"));
    }
    fixed.into_iter().find(|p| p.is_file())
}

pub fn parse_agy_version_ok(stdout: &str) -> bool {
    // Require >= 1.1.11 so `/usage` never executes as a billed model turn (Orca antigravity-usage-command.ts:22).
    // Tolerates leading `v` and semver pre-release / build suffixes (`1.2.0-beta.1`, `v1.1.11+sha`).
    let trimmed = stdout.trim();
    let token = trimmed
        .split_whitespace()
        .map(|w| w.trim_start_matches(['v', 'V']))
        .find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit()) && w.contains('.'))
        .unwrap_or("");
    let nums: Vec<u32> = token
        .split('.')
        .take(3)
        .filter_map(|part| {
            let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
            (!digits.is_empty()).then(|| digits.parse().ok()).flatten()
        })
        .collect();
    if nums.len() < 3 {
        return false;
    }
    (nums[0], nums[1], nums[2]) >= (1, 1, 11)
}

static AGY_BIN_CACHE: LazyLock<Mutex<Option<(std::time::Instant, PathBuf)>>> =
    LazyLock::new(|| Mutex::new(None));
const AGY_BIN_TTL: Duration = Duration::from_secs(300);

async fn resolve_verified_agy_bin(unsupported_latch: &AtomicBool) -> Option<PathBuf> {
    if unsupported_latch.load(Ordering::Relaxed) {
        return None;
    }
    if let Some((at, path)) = AGY_BIN_CACHE.lock().await.clone()
        && at.elapsed() < AGY_BIN_TTL
        && path.is_file()
    {
        return Some(path);
    }
    let agy_bin = find_agy_bin()?;
    let mut ver_cmd = Command::new(&agy_bin);
    ver_cmd
        .arg("--version")
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .kill_on_drop(true);
    let Ok(Ok(ver_out)) = tokio::time::timeout(Duration::from_secs(5), ver_cmd.output()).await else {
        return None;
    };
    if !ver_out.status.success() || !parse_agy_version_ok(&String::from_utf8_lossy(&ver_out.stdout)) {
        unsupported_latch.store(true, Ordering::Relaxed);
        return None;
    }
    *AGY_BIN_CACHE.lock().await = Some((std::time::Instant::now(), agy_bin.clone()));
    Some(agy_bin)
}

async fn fetch_antigravity_usage(unsupported_latch: &AtomicBool) -> ProviderUsage {
    let now = now_ms();
    let base = ProviderUsage::unavailable("antigravity", "Antigravity", now);

    if unsupported_latch.load(Ordering::Relaxed) {
        return ProviderUsage {
            status: "error".into(),
            error: Some("Installed agy version does not support /usage safely; update agy.".into()),
            ..base
        };
    }

    let Some(agy_bin) = resolve_verified_agy_bin(unsupported_latch).await else {
        if unsupported_latch.load(Ordering::Relaxed) {
            return ProviderUsage {
                status: "error".into(),
                error: Some("Update agy (>= 1.1.11) to read quota safely.".into()),
                ..base
            };
        }
        return base;
    };

    let mut cmd = Command::new(&agy_bin);
    cmd.args(["-p", "/usage", "--output-format", "json", "--print-timeout", "20s"])
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .kill_on_drop(true);

    let out = match tokio::time::timeout(Duration::from_secs(25), cmd.output()).await {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => {
            return ProviderUsage { status: "error".into(), error: Some(e.to_string()), ..base };
        }
        Err(_) => {
            return ProviderUsage {
                status: "error".into(),
                error: Some("Timed out reading Antigravity quota.".into()),
                ..base
            };
        }
    };

    let stdout = String::from_utf8_lossy(&out.stdout);
    if agy_stdout_shows_model_turn(&stdout) {
        unsupported_latch.store(true, Ordering::Relaxed);
        return ProviderUsage {
            status: "error".into(),
            error: Some("agy /usage executed as a model turn; polling disabled.".into()),
            ..base
        };
    }

    if let Some(parsed) = parse_agy_usage_stdout(&stdout, now) {
        return parsed;
    }

    if let Some(err_msg) = read_agy_error_envelope(&stdout) {
        let lower = err_msg.to_ascii_lowercase();
        let is_unauth = lower.contains("sign in") || lower.contains("not signed") || lower.contains("login");
        return ProviderUsage {
            status: if is_unauth { "unavailable" } else { "error" }.into(),
            error: Some(err_msg),
            ..base
        };
    }

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if stderr.to_ascii_lowercase().contains("sign in") {
            return base;
        }
        if !stderr.is_empty() {
            return ProviderUsage { status: "error".into(), error: Some(stderr), ..base };
        }
    }

    base
}

pub fn agy_stdout_shows_model_turn(stdout: &str) -> bool {
    stdout.lines().any(|line| {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            return false;
        }
        let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
            return false;
        };
        let turns = v.get("num_turns").and_then(|n| n.as_u64()).unwrap_or(0);
        let conv = v.get("conversation_id").and_then(|c| c.as_str()).unwrap_or("");
        turns > 0 || !conv.is_empty()
    })
}

pub fn read_agy_error_envelope(stdout: &str) -> Option<String> {
    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if v.get("status").and_then(|s| s.as_str()) == Some("ERROR")
            && let Some(err) = v.get("error").and_then(|e| e.as_str()).filter(|e| !e.is_empty())
        {
            return Some(err.to_string());
        }
    }
    None
}

pub fn parse_agy_usage_stdout(stdout: &str, now: u64) -> Option<ProviderUsage> {
    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if val.get("status").and_then(|s| s.as_str()) != Some("SUCCESS") {
            continue;
        }
        let cmd = val.get("command")?;
        if cmd.get("name").and_then(|n| n.as_str()) != Some("usage") {
            continue;
        }
        let groups = cmd.get("data")?.get("groups")?.as_array()?;
        let mut buckets = Vec::new();
        for group in groups {
            let Some(group_name) = group.get("name").and_then(|n| n.as_str()).filter(|s| !s.is_empty()) else {
                continue;
            };
            let group_desc = group
                .get("description")
                .and_then(|d| d.as_str())
                .map(|s| s.trim_start_matches("Models within this group:").trim().to_string())
                .filter(|s| !s.is_empty());
            let Some(raw_buckets) = group.get("buckets").and_then(|b| b.as_array()) else {
                continue;
            };
            let enabled: Vec<&Value> = raw_buckets
                .iter()
                .filter(|b| b.get("disabled").and_then(|d| d.as_bool()) != Some(true))
                .collect();
            let siblings = enabled.len();
            for b in enabled {
                let Some(id) = b.get("id").and_then(|s| s.as_str()).filter(|s| !s.is_empty()) else {
                    continue;
                };
                let Some(fraction) = b.get("remaining_fraction").and_then(|f| f.as_f64()) else {
                    continue;
                };
                if !fraction.is_finite() {
                    continue;
                }
                let used_percent = ((1.0 - fraction) * 100.0).round().clamp(0.0, 100.0) as u8;
                let window_name = b.get("name").and_then(|n| n.as_str()).filter(|s| !s.is_empty());
                let name = match (siblings > 1, window_name) {
                    (true, Some(wn)) => format!("{group_name} · {wn}"),
                    _ => group_name.to_string(),
                };
                let window_minutes = match b.get("window").and_then(|w| w.as_str()) {
                    Some("5h") => SESSION_WINDOW_MINUTES,
                    Some("weekly") => WEEKLY_WINDOW_MINUTES,
                    _ => 0,
                };
                let resets_at = b.get("reset_time").and_then(parse_reset_timestamp);
                buckets.push(UsageBucket {
                    id: id.to_string(),
                    name,
                    group: group_name.to_string(),
                    group_description: group_desc.clone(),
                    window_name: window_name.map(str::to_string),
                    used_percent,
                    window_minutes,
                    resets_at,
                });
            }
        }
        if !groups.is_empty() && buckets.is_empty() {
            return None;
        }
        let session = most_constrained_window(&buckets, SESSION_WINDOW_MINUTES);
        let weekly = most_constrained_window(&buckets, WEEKLY_WINDOW_MINUTES);
        return Some(ProviderUsage {
            provider: "antigravity".into(),
            display_name: "Antigravity".into(),
            status: "ok".into(),
            plan_type: None,
            session,
            weekly,
            buckets,
            error: None,
            updated_at: now,
        });
    }
    None
}

fn most_constrained_window(buckets: &[UsageBucket], minutes: u32) -> Option<UsageWindow> {
    buckets
        .iter()
        .filter(|b| b.window_minutes == minutes)
        .max_by(|a, b| {
            a.used_percent.cmp(&b.used_percent).then_with(|| {
                let ra = a.resets_at.unwrap_or(u64::MAX);
                let rb = b.resets_at.unwrap_or(u64::MAX);
                rb.cmp(&ra)
            })
        })
        .map(|b| UsageWindow {
            used_percent: b.used_percent,
            window_minutes: minutes,
            resets_at: b.resets_at,
        })
}
