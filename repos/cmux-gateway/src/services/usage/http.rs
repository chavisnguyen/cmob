use serde_json::Value;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

/// Cap corrupt/hostile Retry-After headers so they cannot suppress polling indefinitely (Orca `usage-retry-after.ts:4`).
const MAX_RETRY_AFTER_MS: u64 = 24 * 60 * 60 * 1000;

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Parses ISO-8601 (`2026-12-01T19:00:47Z` or `+07:00`) or numeric epoch seconds/ms into Unix ms.
pub fn parse_reset_timestamp(val: &Value) -> Option<u64> {
    if let Some(n) = val.as_u64() {
        return Some(if n > 10_000_000_000 { n } else { n.saturating_mul(1000) });
    }
    if let Some(f) = val.as_f64() {
        if f.is_finite() && f >= 0.0 {
            let ms = if f > 10_000_000_000.0 { f } else { f * 1000.0 };
            return Some(ms as u64);
        }
        return None;
    }
    let s = val.as_str()?.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(n) = s.parse::<f64>()
        && n.is_finite()
        && n >= 0.0
    {
        let ms = if n > 10_000_000_000.0 { n } else { n * 1000.0 };
        return Some(ms as u64);
    }
    crate::domain::noise_filter::parse_rfc3339_ms(s)
}

/// Parses numeric `Retry-After` seconds (or HTTP-date when numeric fails is ignored) into ms, capped at 24h.
pub fn parse_retry_after_ms(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let secs = trimmed.parse::<f64>().ok()?;
    if !secs.is_finite() || secs <= 0.0 {
        return None;
    }
    let ms = (secs * 1000.0).ceil() as u64;
    Some(ms.min(MAX_RETRY_AFTER_MS))
}

pub struct HttpResponse {
    pub status: u16,
    pub body: String,
    pub retry_after_ms: Option<u64>,
}

/// Secure HTTP GET via `curl -K -` (headers never appear in argv/ps).
pub async fn curl_get_json(url: &str, headers: &[String]) -> Result<HttpResponse, String> {
    let mut cfg = format!("url = \"{}\"\n", escape_curl_cfg(url));
    for h in headers {
        cfg.push_str(&format!("header = \"{}\"\n", escape_curl_cfg(h)));
    }

    let mut cmd = Command::new("/usr/bin/curl");
    cmd.args([
        "-sS",
        "--max-time",
        "10",
        "-w",
        "\n%{http_code}\n%header{retry-after}",
        "-K",
        "-",
    ])
    .stdin(std::process::Stdio::piped())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped())
    .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| format!("Failed to spawn curl: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(cfg.as_bytes()).await;
    }

    let output = tokio::time::timeout(Duration::from_secs(12), child.wait_with_output())
        .await
        .map_err(|_| "Usage HTTP request timed out.".to_string())?
        .map_err(|e| format!("curl error: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() { "HTTP request failed".into() } else { stderr });
    }

    let full = String::from_utf8_lossy(&output.stdout);
    let (rest, retry_raw) = full
        .rsplit_once('\n')
        .ok_or_else(|| "Malformed HTTP output".to_string())?;
    let (body, code_str) = rest
        .rsplit_once('\n')
        .ok_or_else(|| "Malformed HTTP output".to_string())?;
    let status = code_str
        .trim()
        .parse::<u16>()
        .map_err(|_| "Invalid HTTP status code".to_string())?;
    let retry_after_ms = parse_retry_after_ms(retry_raw);
    Ok(HttpResponse {
        status,
        body: body.to_string(),
        retry_after_ms,
    })
}

pub fn escape_curl_cfg(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '\r' | '\n' | '\0'))
        .collect::<String>()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
}
