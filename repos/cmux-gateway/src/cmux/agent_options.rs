//! Agent model / effort option catalog adapter (re-exporting pure domain logic + live probes).

pub use crate::domain::agent_options::*;

use std::path::PathBuf;
use std::time::Duration;

fn codex_models_cache_path() -> PathBuf {
    let base = std::env::var_os("CODEX_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
            PathBuf::from(home).join(".codex")
        });
    base.join("models_cache.json")
}

/// Reads Codex's live model catalog from `catalog_override` (e.g. a surface's
/// `-c model_catalog_json=...`) or `$CODEX_HOME/models_cache.json` (`~/.codex/models_cache.json`),
/// falling back to the static seed catalog when missing or unparseable.
pub async fn codex_options(catalog_override: Option<PathBuf>) -> AgentOptions {
    let path = catalog_override.unwrap_or_else(codex_models_cache_path);
    let parsed = tokio::fs::read_to_string(&path)
        .await
        .ok()
        .and_then(|raw| parse_codex_models_cache(&raw));
    if parsed.is_some() {
        return parsed.unwrap();
    }
    let fallback_path = codex_models_cache_path();
    if path != fallback_path
        && let Some(opts) = tokio::fs::read_to_string(&fallback_path)
            .await
            .ok()
            .and_then(|raw| parse_codex_models_cache(&raw))
    {
        return opts;
    }
    options_for("codex").expect("codex static fallback exists")
}

async fn run_agy(args: &[&str], timeout_secs: u64) -> Result<String, String> {
    let mut cmd = tokio::process::Command::new("agy");
    cmd.args(args).kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output())
        .await
        .map_err(|_| format!("agy {} timed out", args.join(" ")))?
        .map_err(|e| format!("could not run agy: {e}"))?;
    if !out.status.success() {
        return Err(format!("agy {} failed", args.join(" ")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Live model & effort catalog of Antigravity (`agy models`, `agy -p "/model"`, `agy -p "/effort"`).
pub async fn antigravity_options() -> Result<AgentOptions, String> {
    let (models_res, current_model_res, current_effort_res) = tokio::join!(
        run_agy(&["models"], 15),
        run_agy(&["-p", "/model", "--output-format", "json"], 10),
        run_agy(&["-p", "/effort", "--output-format", "json"], 10),
    );
    let models_out = models_res?;
    let current_model = current_model_res
        .ok()
        .and_then(|out| parse_agy_current_model(&out));
    let (current_effort, parsed_efforts) = current_effort_res
        .ok()
        .and_then(|out| parse_agy_current_effort(&out))
        .unwrap_or((None, default_agy_efforts()));

    let models = parse_agy_models_options(&models_out, &parsed_efforts);
    if models.is_empty() {
        return Err("agy returned no models".into());
    }
    Ok(AgentOptions {
        agent_kind: "antigravity".into(),
        models,
        default_model: None,
        default_effort: current_effort.clone(),
        current_model,
        current_effort,
        mid_session: "command".into(),
    })
}
