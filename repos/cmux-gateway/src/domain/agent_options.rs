//! Pure model / effort option catalogs and CLI/TUI command validation per coding agent.
//!
//! Sources:
//! - Orca catalog seed: `ref/orca/src/shared/agent-session/options/catalog-providers/agent-session-option-catalog-claude-codex.ts`
//! - Local CLI verification (`codex-cli 0.180.0`, `agy 1.6.4`) on 2026-12-27.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelOption {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub efforts: Vec<Choice>,
    /// `/fast` toggle available (Claude Opus).
    pub fast: bool,
    /// Hidden by default (e.g. Codex `visibility: "hide"`); shown when selected or searching.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentOptions {
    pub agent_kind: String,
    pub models: Vec<ModelOption>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    /// Active model reported by the CLI (e.g. `agy -p "/model" --output-format json`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_model: Option<String>,
    /// Active effort reported by the CLI (e.g. `agy -p "/effort" --output-format json`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_effort: Option<String>,
    /// `command`: changes apply by typing a slash command (`/model <id>`, `/effort <level>`).
    /// `resume`: changes exit the running TUI and resume the thread with updated CLI flags.
    /// `picker`: the agent shows its own picker that must be answered in the terminal.
    pub mid_session: String,
}

fn c(value: &str, label: &str) -> Choice {
    Choice {
        value: value.to_string(),
        label: label.to_string(),
    }
}

fn effort_label(value: &str) -> String {
    match value {
        "none" => "None".into(),
        "minimal" => "Minimal".into(),
        "low" => "Low".into(),
        "medium" => "Medium".into(),
        "high" => "High".into(),
        "xhigh" => "Extra high".into(),
        "max" => "Max".into(),
        "ultra" => "Ultra".into(),
        "persistent" => "Persistent".into(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        }
    }
}

const CLAUDE_EFFORTS: [(&str, &str); 5] = [
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "Extra high"),
    ("max", "Max"),
];

const CODEX_EFFORTS: [(&str, &str); 8] = [
    ("minimal", "Minimal"),
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "Extra high"),
    ("max", "Max"),
    ("ultra", "Ultra"),
    ("persistent", "Persistent"),
];

const AGY_EFFORTS: [(&str, &str); 6] = [
    ("none", "None"),
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "Extra high"),
    ("max", "Max"),
];

fn pairs_to_choices(pairs: &[(&str, &str)]) -> Vec<Choice> {
    pairs.iter().map(|(v, l)| c(v, l)).collect()
}

fn codex_efforts_up_to(ceiling: &str) -> Vec<Choice> {
    let idx = CODEX_EFFORTS
        .iter()
        .position(|(v, _)| *v == ceiling)
        .unwrap_or(CODEX_EFFORTS.len() - 1);
    pairs_to_choices(&CODEX_EFFORTS[..=idx])
}

pub fn is_antigravity(kind: &str) -> bool {
    crate::domain::agents::spec_for(kind).map(|s| s.kind) == Some("antigravity")
}

pub fn is_codex(kind: &str) -> bool {
    crate::domain::agents::spec_for(kind).map(|s| s.kind) == Some("codex")
}

/// Parses `agy models` output (`<id>\t<label>` per model) into `ModelOption` entries.
pub fn parse_agy_models_options(out: &str, efforts: &[Choice]) -> Vec<ModelOption> {
    out.lines()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(id, _)| valid_token(id.trim()))
        .map(|(id, label)| ModelOption {
            id: id.trim().to_string(),
            label: label.trim().to_string(),
            description: None,
            efforts: efforts.to_vec(),
            fast: false,
            hidden: false,
        })
        .collect()
}

/// Legacy JSON helper retained for callers/tests inspecting raw parsed `agy models` entries.
pub fn parse_agy_models(out: &str) -> Vec<serde_json::Value> {
    parse_agy_models_options(out, &[])
        .into_iter()
        .map(|m| serde_json::json!({ "id": m.id, "label": m.label, "efforts": [], "fast": false }))
        .collect()
}

/// Parses `agy -p "/model" --output-format json` returning the active model id.
pub fn parse_agy_current_model(out: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(out.trim()).ok()?;
    let id = v.pointer("/command/data/id")?.as_str()?.trim();
    valid_token(id).then(|| id.to_string())
}

/// Parses `agy -p "/effort" --output-format json` returning `(current, available_choices)`.
pub fn parse_agy_current_effort(out: &str) -> Option<(Option<String>, Vec<Choice>)> {
    let v: serde_json::Value = serde_json::from_str(out.trim()).ok()?;
    let data = v.pointer("/command/data")?;
    let adjustable = data
        .get("adjustable")
        .and_then(|b| b.as_bool())
        .unwrap_or(true);
    let current = data
        .get("current")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| valid_token(s))
        .map(str::to_string);
    let choices = if !adjustable {
        Vec::new()
    } else {
        data.get("available")
            .and_then(|a| a.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| item.as_str().map(str::trim))
                    .filter(|s| valid_token(s))
                    .map(|s| Choice {
                        value: s.to_string(),
                        label: effort_label(s),
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    Some((current, choices))
}

/// Default `agy` effort choices from `agy --help`.
pub fn default_agy_efforts() -> Vec<Choice> {
    pairs_to_choices(&AGY_EFFORTS)
}

/// Parses `~/.codex/models_cache.json` (verified against `codex-cli 0.180.0`).
pub fn parse_codex_models_cache(raw: &str) -> Option<AgentOptions> {
    #[derive(Deserialize)]
    struct CacheFile {
        models: Vec<CacheModel>,
    }
    #[derive(Deserialize)]
    struct CacheModel {
        slug: String,
        #[serde(default)]
        display_name: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        visibility: Option<String>,
        #[serde(default)]
        priority: Option<i64>,
        #[serde(default)]
        supported_reasoning_levels: Vec<CacheEffort>,
    }
    #[derive(Deserialize)]
    struct CacheEffort {
        effort: String,
    }

    let parsed: CacheFile = serde_json::from_str(raw).ok()?;
    let mut entries: Vec<(i64, usize, ModelOption)> = parsed
        .models
        .into_iter()
        .enumerate()
        .filter_map(|(idx, m)| {
            let id = m.slug.trim().to_string();
            if !valid_token(&id) {
                return None;
            }
            let label = m
                .display_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&id)
                .to_string();
            let description = m
                .description
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let efforts: Vec<Choice> = m
                .supported_reasoning_levels
                .into_iter()
                .filter_map(|e| {
                    let v = e.effort.trim();
                    valid_token(v).then(|| Choice {
                        value: v.to_string(),
                        label: effort_label(v),
                    })
                })
                .collect();
            let hidden = matches!(m.visibility.as_deref(), Some("hide"));
            Some((
                m.priority.unwrap_or(i64::MAX),
                idx,
                ModelOption {
                    id,
                    label,
                    description,
                    efforts,
                    fast: false,
                    hidden,
                },
            ))
        })
        .collect();

    if entries.is_empty() {
        return None;
    }
    entries.sort_by_key(|(prio, idx, _)| (*prio, *idx));
    let models = entries.into_iter().map(|(_, _, m)| m).collect();

    Some(AgentOptions {
        agent_kind: "codex".into(),
        models,
        default_model: None,
        default_effort: Some("medium".into()),
        current_model: None,
        current_effort: None,
        mid_session: "resume".into(),
    })
}

fn canonical(kind: &str) -> Option<&'static str> {
    match crate::domain::agents::spec_for(kind)?.kind {
        "claude" => Some("claude"),
        "codex" => Some("codex"),
        _ => None,
    }
}

pub fn options_for(kind: &str) -> Option<AgentOptions> {
    match canonical(kind)? {
        "claude" => Some(AgentOptions {
            agent_kind: "claude".into(),
            models: vec![
                ModelOption {
                    id: "fable".into(),
                    label: "Fable".into(),
                    description: Some("Most capable for the hardest, longest-running tasks".into()),
                    efforts: pairs_to_choices(&CLAUDE_EFFORTS),
                    fast: false,
                    hidden: false,
                },
                ModelOption {
                    id: "opus".into(),
                    label: "Opus".into(),
                    description: Some("Best for everyday, complex tasks".into()),
                    efforts: pairs_to_choices(&CLAUDE_EFFORTS),
                    fast: true,
                    hidden: false,
                },
                ModelOption {
                    id: "sonnet".into(),
                    label: "Sonnet".into(),
                    description: Some("Efficient for routine tasks".into()),
                    efforts: pairs_to_choices(&CLAUDE_EFFORTS),
                    fast: false,
                    hidden: false,
                },
                ModelOption {
                    id: "haiku".into(),
                    label: "Haiku".into(),
                    description: Some("Fastest for quick answers".into()),
                    efforts: vec![],
                    fast: false,
                    hidden: false,
                },
            ],
            default_model: Some("sonnet".into()),
            default_effort: Some("high".into()),
            current_model: None,
            current_effort: None,
            mid_session: "command".into(),
        }),
        "codex" => Some(AgentOptions {
            agent_kind: "codex".into(),
            models: vec![
                ModelOption {
                    id: "gpt-5.6-sol".into(),
                    label: "GPT-5.6 Sol".into(),
                    description: None,
                    efforts: codex_efforts_up_to("ultra"),
                    fast: false,
                    hidden: false,
                },
                ModelOption {
                    id: "gpt-5.6-terra".into(),
                    label: "GPT-5.6 Terra".into(),
                    description: None,
                    efforts: codex_efforts_up_to("ultra"),
                    fast: false,
                    hidden: false,
                },
                ModelOption {
                    id: "gpt-5.6-luna".into(),
                    label: "GPT-5.6 Luna".into(),
                    description: None,
                    efforts: codex_efforts_up_to("max"),
                    fast: false,
                    hidden: false,
                },
                ModelOption {
                    id: "gpt-5.5".into(),
                    label: "GPT-5.5".into(),
                    description: None,
                    efforts: codex_efforts_up_to("xhigh"),
                    fast: false,
                    hidden: false,
                },
                ModelOption {
                    id: "gpt-5.2-codex".into(),
                    label: "GPT-5.2 Codex".into(),
                    description: None,
                    efforts: codex_efforts_up_to("xhigh"),
                    fast: false,
                    hidden: false,
                },
            ],
            default_model: None,
            default_effort: Some("medium".into()),
            current_model: None,
            current_effort: None,
            mid_session: "resume".into(),
        }),
        _ => None,
    }
}

pub fn valid_token(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(f) if f.is_ascii_alphanumeric())
        && s.len() <= 64
        && s.chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

fn effort_allowed(opts: &AgentOptions, model: Option<&str>, effort: &str) -> bool {
    if !valid_token(effort) {
        return false;
    }
    let known = model.and_then(|m| opts.models.iter().find(|x| x.id == m));
    match known {
        Some(m) => m.efforts.iter().any(|e| e.value == effort),
        None => {
            let widest: &[(&str, &str)] = if opts.agent_kind == "codex" {
                &CODEX_EFFORTS
            } else {
                &CLAUDE_EFFORTS
            };
            widest.iter().any(|(v, _)| *v == effort)
        }
    }
}

/// CLI arguments to append to the agent's launch command.
pub fn launch_flags(
    kind: &str,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<Vec<String>, String> {
    if is_antigravity(kind) {
        let mut flags = Vec::new();
        if let Some(m) = model.filter(|m| !m.is_empty()) {
            if !valid_token(m) {
                return Err("invalid model id".into());
            }
            flags.extend(["--model".into(), m.into()]);
        }
        if let Some(e) = effort.filter(|e| !e.is_empty()) {
            if !AGY_EFFORTS.iter().any(|(v, _)| *v == e) {
                return Err("unknown effort level".into());
            }
            flags.extend(["--effort".into(), e.into()]);
        }
        return Ok(flags);
    }
    let opts = options_for(kind).ok_or("this agent has no model/effort options")?;
    let mut flags = Vec::new();
    if let Some(m) = model.filter(|m| !m.is_empty()) {
        if !valid_token(m) {
            return Err("invalid model id".into());
        }
        match opts.agent_kind.as_str() {
            "claude" => flags.extend(["--model".to_string(), m.to_string()]),
            _ => flags.extend(["-m".to_string(), m.to_string()]),
        }
    }
    if let Some(e) = effort.filter(|e| !e.is_empty()) {
        if !effort_allowed(&opts, model.filter(|m| !m.is_empty()), e) {
            return Err("effort level not supported by this model".into());
        }
        match opts.agent_kind.as_str() {
            "claude" => flags.extend(["--effort".to_string(), e.to_string()]),
            // Verified on codex-cli 0.180.0: interactive `codex` / `codex resume` reject `--effort`.
            _ => flags.extend(["-c".to_string(), format!("model_reasoning_effort={e}")]),
        }
    }
    Ok(flags)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MidSession {
    Command(String),
    TypedPicker(String),
    Resume {
        model: Option<String>,
        effort: Option<String>,
    },
}

pub fn mid_session(kind: &str, option: &str, value: Option<&str>) -> Result<MidSession, String> {
    if is_antigravity(kind) {
        return match option {
            "model" => {
                let v = value
                    .filter(|v| valid_token(v))
                    .ok_or("a valid model id is required")?;
                Ok(MidSession::Command(format!("/model {v}")))
            }
            "effort" => {
                let v = value
                    .filter(|v| AGY_EFFORTS.iter().any(|(k, _)| *k == *v))
                    .ok_or("unknown effort level")?;
                Ok(MidSession::Command(format!("/effort {v}")))
            }
            "picker" => Ok(MidSession::TypedPicker("/model".into())),
            _ => Err("unknown option".into()),
        };
    }
    let opts = options_for(kind).ok_or("this agent has no model/effort options")?;
    if opts.agent_kind == "codex" {
        return match option {
            "model" => {
                let v = value
                    .filter(|v| valid_token(v))
                    .ok_or("a valid model id is required")?;
                Ok(MidSession::Resume {
                    model: Some(v.to_string()),
                    effort: None,
                })
            }
            "effort" => {
                let v = value
                    .filter(|v| CODEX_EFFORTS.iter().any(|(k, _)| *k == *v))
                    .ok_or("unknown effort level")?;
                Ok(MidSession::Resume {
                    model: None,
                    effort: Some(v.to_string()),
                })
            }
            "picker" => Ok(MidSession::TypedPicker("/model".into())),
            _ => Err("unknown option".into()),
        };
    }
    match option {
        "model" => {
            let v = value
                .filter(|v| valid_token(v))
                .ok_or("a valid model id is required")?;
            Ok(MidSession::Command(format!("/model {v}")))
        }
        "effort" => {
            let v = value.ok_or("an effort level is required")?;
            if !effort_allowed(&opts, None, v) {
                return Err("unknown effort level".into());
            }
            Ok(MidSession::Command(format!("/effort {v}")))
        }
        "fast" => Ok(MidSession::Command("/fast".into())),
        _ => Err("unknown option".into()),
    }
}

fn posix_shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/' | b'=' | b':' | b','))
    {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

fn is_safe_session_id(session_id: &str) -> bool {
    let ok_len = (8..=80).contains(&session_id.len());
    let first_ok = session_id
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric());
    ok_len
        && first_ok
        && session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn is_config_effort_entry(val: &str) -> bool {
    val.trim_start()
        .strip_prefix("model_reasoning_effort")
        .is_some_and(|rest| rest.trim_start().starts_with('='))
}

/// Wrapper-injected `-c hooks.*=[...]` entries are regenerated by `cmux-codex-wrapper` on launch,
/// so preserving them inflates the resume command (~2KB) and risks stale/duplicate hook paths.
fn is_cmux_wrapper_hook_entry(val: &str) -> bool {
    val.trim_start().starts_with("hooks.")
}

/// Extracts `-c model_catalog_json=<path>` from a Codex process's argv (stripping optional TOML quotes).
pub fn extract_codex_model_catalog_path(argv: &[String]) -> Option<String> {
    let parse_val = |entry: &str| -> Option<String> {
        let rest = entry.trim_start().strip_prefix("model_catalog_json")?;
        let val = rest.trim_start().strip_prefix('=')?.trim();
        let unquoted = val
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| val.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .unwrap_or(val);
        (!unquoted.is_empty()).then(|| unquoted.to_string())
    };
    let mut i = 0;
    while i < argv.len() {
        let tok = argv[i].as_str();
        if (tok == "-c" || tok == "--config")
            && let Some(val) = argv.get(i + 1)
            && let Some(path) = parse_val(val)
        {
            return Some(path);
        }
        if let Some(val) = tok.strip_prefix("--config=")
            && let Some(path) = parse_val(val)
        {
            return Some(path);
        }
        i += 1;
    }
    None
}

/// Builds a shell-safe `codex resume <session_id> -C <cwd> ...` command that preserves safe flags
/// from the running Codex process's argv while overriding `model` and/or `model_reasoning_effort`.
///
/// Verified flags from `codex resume --help` (`codex-cli 0.180.0`):
/// - `-C <cwd>` is always passed to avoid the interactive session-directory prompt.
/// - Effort uses `-c model_reasoning_effort=<level>` because `codex resume` rejects `--effort`.
pub fn build_codex_resume_command(
    session_id: &str,
    cwd: &str,
    preserved_argv: &[String],
    new_model: Option<&str>,
    new_effort: Option<&str>,
) -> Result<String, String> {
    if !is_safe_session_id(session_id) {
        return Err("invalid session id".into());
    }
    if cwd.is_empty() || !cwd.starts_with('/') || cwd.contains('\0') {
        return Err("session working directory must be an absolute path".into());
    }
    if let Some(m) = new_model
        && !valid_token(m)
    {
        return Err("invalid model id".into());
    }
    if let Some(e) = new_effort
        && !CODEX_EFFORTS.iter().any(|(k, _)| *k == e)
    {
        return Err("unknown effort level".into());
    }

    const VALUE_FLAGS: &[&str] = &[
        "-s",
        "--sandbox",
        "-a",
        "--ask-for-approval",
        "-p",
        "--profile",
        "--add-dir",
        "--enable",
        "--disable",
        "--local-provider",
        "--remote",
        "--remote-auth-token-env",
        "--env",
    ];
    const BOOL_FLAGS: &[&str] = &[
        "--search",
        "--approve-for-me",
        "--dangerously-bypass-approvals-and-sandbox",
        "--dangerously-bypass-hook-trust",
        "--no-alt-screen",
        "--no-daemon",
        "--strict-config",
        "--oss",
        "--cloud",
        "--include-non-interactive",
    ];
    const SKIP_VALUE_FLAGS: &[&str] = &["-C", "--cd", "-i", "--image"];

    let mut out: Vec<String> = vec![
        "codex".into(),
        "resume".into(),
        session_id.to_string(),
        "-C".into(),
        posix_shell_quote(cwd),
    ];

    // Skip argv[0] (executable path) and optional `resume` subcommand token.
    let mut i = if preserved_argv.is_empty() { 0 } else { 1 };
    if preserved_argv.get(i).map(String::as_str) == Some("resume") {
        i += 1;
    }

    while i < preserved_argv.len() {
        let tok = preserved_argv[i].as_str();
        if tok == "--" {
            break;
        }
        // Handle `-m` / `--model`
        if tok == "-m" || tok == "--model" {
            if let Some(val) = preserved_argv.get(i + 1)
                && new_model.is_none()
            {
                out.push("-m".into());
                out.push(posix_shell_quote(val));
            }
            i += 2;
            continue;
        }
        if let Some(val) = tok.strip_prefix("--model=") {
            if new_model.is_none() {
                out.push("-m".into());
                out.push(posix_shell_quote(val));
            }
            i += 1;
            continue;
        }
        // Handle `-c` / `--config`
        if tok == "-c" || tok == "--config" {
            if let Some(val) = preserved_argv.get(i + 1)
                && !is_cmux_wrapper_hook_entry(val)
                && !(new_effort.is_some() && is_config_effort_entry(val))
            {
                out.push("-c".into());
                out.push(posix_shell_quote(val));
            }
            i += 2;
            continue;
        }
        if let Some(val) = tok.strip_prefix("--config=") {
            if !is_cmux_wrapper_hook_entry(val)
                && !(new_effort.is_some() && is_config_effort_entry(val))
            {
                out.push("-c".into());
                out.push(posix_shell_quote(val));
            }
            i += 1;
            continue;
        }
        if SKIP_VALUE_FLAGS.contains(&tok) {
            i += 2;
            continue;
        }
        if tok.starts_with("--cd=") || tok.starts_with("--image=") {
            i += 1;
            continue;
        }
        if VALUE_FLAGS.contains(&tok) {
            if let Some(val) = preserved_argv.get(i + 1) {
                out.push(tok.to_string());
                out.push(posix_shell_quote(val));
            }
            i += 2;
            continue;
        }
        if let Some((flag, val)) = tok.split_once('=')
            && VALUE_FLAGS.contains(&flag)
        {
            out.push(flag.to_string());
            out.push(posix_shell_quote(val));
            i += 1;
            continue;
        }
        if BOOL_FLAGS.contains(&tok) {
            out.push(tok.to_string());
            i += 1;
            continue;
        }
        // Skip positional args (old session id, initial prompt) or unknown flags.
        i += 1;
    }

    if let Some(m) = new_model {
        out.push("-m".into());
        out.push(posix_shell_quote(m));
    }
    if let Some(e) = new_effort {
        out.push("-c".into());
        out.push(posix_shell_quote(&format!("model_reasoning_effort={e}")));
    }

    Ok(out.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_matches_orca_seed() {
        let claude = options_for("claude").unwrap();
        assert_eq!(
            claude.models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["fable", "opus", "sonnet", "haiku"]
        );
        assert!(claude.models.iter().find(|m| m.id == "opus").unwrap().fast);
        assert!(claude.models.iter().find(|m| m.id == "haiku").unwrap().efforts.is_empty());
        let codex = options_for("codex").unwrap();
        let luna = codex.models.iter().find(|m| m.id == "gpt-5.6-luna").unwrap();
        assert_eq!(luna.efforts.last().unwrap().value, "max");
        assert_eq!(codex.mid_session, "resume");
        assert!(options_for("kiro").is_none());
        assert!(options_for("openclaude").is_some(), "alias resolves to claude");
    }

    #[test]
    fn antigravity_models_and_json_reports_parse() {
        let out = "Fetching available models...\ngemini-3.8-flash-high\tGemini 3.8 Flash (High)\nclaude-sonnet-4-6\tClaude Sonnet 4.6 (Thinking)\n";
        let m = parse_agy_models(out);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0]["id"], "gemini-3.8-flash-high");
        assert_eq!(m[1]["label"], "Claude Sonnet 4.6 (Thinking)");

        let model_json = r#"{"status":"SUCCESS","command":{"name":"model","data":{"id":"gemini-helium-high","label":"Gemini Helium (High)","effort":"high"}}}"#;
        assert_eq!(parse_agy_current_model(model_json).as_deref(), Some("gemini-helium-high"));

        let effort_json = r#"{"status":"SUCCESS","command":{"name":"effort","data":{"adjustable":true,"current":"high","available":["low","medium","high","xhigh"]}}}"#;
        let (cur, choices) = parse_agy_current_effort(effort_json).unwrap();
        assert_eq!(cur.as_deref(), Some("high"));
        assert_eq!(
            choices.iter().map(|c| c.value.as_str()).collect::<Vec<_>>(),
            ["low", "medium", "high", "xhigh"]
        );

        let non_adj = r#"{"status":"SUCCESS","command":{"name":"effort","data":{"adjustable":false,"current":"low","available":["low"]}}}"#;
        let (_, choices) = parse_agy_current_effort(non_adj).unwrap();
        assert!(choices.is_empty());

        assert_eq!(
            launch_flags("agy", Some("claude-sonnet-4-6"), Some("high")).unwrap(),
            ["--model", "claude-sonnet-4-6", "--effort", "high"]
        );
        assert!(launch_flags("antigravity", None, Some("bogus")).is_err());
        assert!(launch_flags("agy", Some("--sandbox"), None).is_err());
    }

    #[test]
    fn codex_models_cache_parses_priority_visibility_and_persistent() {
        let raw = r#"{
            "models": [
                {
                    "slug": "gpt-5.6-sol",
                    "display_name": "GPT-5.6-Sol",
                    "visibility": "hide",
                    "priority": 10,
                    "supported_reasoning_levels": [{"effort": "low"}, {"effort": "high"}]
                },
                {
                    "slug": "gpt-6.3-astra",
                    "display_name": "GPT-6.3-Astra",
                    "description": "Flagship",
                    "visibility": "list",
                    "priority": 1,
                    "supported_reasoning_levels": [{"effort": "low"}, {"effort": "persistent"}]
                }
            ]
        }"#;
        let opts = parse_codex_models_cache(raw).unwrap();
        assert_eq!(opts.mid_session, "resume");
        assert_eq!(opts.models.len(), 2);
        assert_eq!(opts.models[0].id, "gpt-6.3-astra");
        assert!(!opts.models[0].hidden);
        assert_eq!(opts.models[0].description.as_deref(), Some("Flagship"));
        assert_eq!(opts.models[0].efforts.last().unwrap().value, "persistent");
        assert_eq!(opts.models[1].id, "gpt-5.6-sol");
        assert!(opts.models[1].hidden);
    }

    #[test]
    fn launch_flags_follow_orca_cli_forms() {
        assert_eq!(
            launch_flags("claude", Some("sonnet"), Some("high")).unwrap(),
            ["--model", "sonnet", "--effort", "high"]
        );
        assert_eq!(
            launch_flags("codex", Some("gpt-5.5"), Some("xhigh")).unwrap(),
            ["-m", "gpt-5.5", "-c", "model_reasoning_effort=xhigh"]
        );
        assert_eq!(
            launch_flags("codex", Some("gpt-6.3-astra"), Some("persistent")).unwrap(),
            ["-m", "gpt-6.3-astra", "-c", "model_reasoning_effort=persistent"]
        );
        assert!(launch_flags("claude", None, None).unwrap().is_empty());
    }

    #[test]
    fn launch_flags_reject_unsafe_or_unsupported_values() {
        assert!(launch_flags("claude", Some("--dangerously-skip-permissions"), None).is_err());
        assert!(launch_flags("claude", Some("opus; rm -rf ~"), None).is_err());
        assert!(launch_flags("claude", Some("haiku"), Some("high")).is_err(), "haiku has no effort levels");
        assert!(launch_flags("codex", Some("gpt-5.5"), Some("ultra")).is_err(), "above the model's ceiling");
        assert!(launch_flags("claude", Some("sonnet"), Some("bogus")).is_err());
        assert!(launch_flags("kiro", Some("x"), None).is_err());
        assert_eq!(
            launch_flags("claude", Some("claude-sonnet-5-5"), None).unwrap(),
            ["--model", "claude-sonnet-5-5"]
        );
    }

    #[test]
    fn mid_session_commands() {
        assert_eq!(
            mid_session("claude", "model", Some("opus")).unwrap(),
            MidSession::Command("/model opus".into())
        );
        assert_eq!(
            mid_session("claude", "effort", Some("low")).unwrap(),
            MidSession::Command("/effort low".into())
        );
        assert_eq!(
            mid_session("claude", "fast", None).unwrap(),
            MidSession::Command("/fast".into())
        );
        assert_eq!(
            mid_session("agy", "model", Some("gemini-helium-low")).unwrap(),
            MidSession::Command("/model gemini-helium-low".into())
        );
        assert_eq!(
            mid_session("agy", "effort", Some("medium")).unwrap(),
            MidSession::Command("/effort medium".into())
        );
        assert_eq!(
            mid_session("agy", "picker", None).unwrap(),
            MidSession::TypedPicker("/model".into())
        );
        assert_eq!(
            mid_session("codex", "model", Some("gpt-6-luna")).unwrap(),
            MidSession::Resume {
                model: Some("gpt-6-luna".into()),
                effort: None
            }
        );
        assert_eq!(
            mid_session("codex", "effort", Some("persistent")).unwrap(),
            MidSession::Resume {
                model: None,
                effort: Some("persistent".into())
            }
        );
        assert_eq!(
            mid_session("codex", "picker", None).unwrap(),
            MidSession::TypedPicker("/model".into())
        );
        assert!(mid_session("claude", "model", Some("opus\n/exit")).is_err());
        assert!(mid_session("claude", "model", Some("-x")).is_err());
        assert!(mid_session("claude", "effort", Some("ultra")).is_err());
        assert!(mid_session("claude", "model", None).is_err());
        assert!(mid_session("claude", "temperature", Some("1")).is_err());
        assert!(mid_session("agy", "effort", Some("ultra")).is_err());
        assert!(mid_session("codex", "model", Some("bad;rm")).is_err());
    }

    #[test]
    fn codex_resume_command_preserves_safe_flags_and_overrides_selection() {
        let tid = "01a2b70f-2854-7661-95f7-05b1f2a096e3";
        let argv = vec![
            "/opt/homebrew/bin/codex".into(),
            "resume".into(),
            "old-id-12345".into(),
            "-s".into(),
            "workspace-write".into(),
            "-a".into(),
            "on-request".into(),
            "--search".into(),
            "-m".into(),
            "gpt-5.6-luna".into(),
            "-c".into(),
            "model_reasoning_effort=low".into(),
            "-c".into(),
            "custom_key=1".into(),
            "-c".into(),
            "hooks.Stop=[{hooks=[{type=\"command\",command='''/tmp/h.sh'''}]}]".into(),
            "--add-dir".into(),
            "/tmp/my dir".into(),
            "-C".into(),
            "/tmp/wrong".into(),
            "initial prompt ignored".into(),
        ];
        let cmd = build_codex_resume_command(
            tid,
            "/Users/me/my project",
            &argv,
            Some("gpt-6-luna"),
            None,
        )
        .unwrap();
        assert_eq!(
            cmd,
            "codex resume 01a2b70f-2854-7661-95f7-05b1f2a096e3 -C '/Users/me/my project' -s workspace-write -a on-request --search -c model_reasoning_effort=low -c custom_key=1 --add-dir '/tmp/my dir' -m gpt-6-luna"
        );

        let cmd_effort = build_codex_resume_command(
            tid,
            "/tmp/proj",
            &argv,
            None,
            Some("medium"),
        )
        .unwrap();
        assert_eq!(
            cmd_effort,
            "codex resume 01a2b70f-2854-7661-95f7-05b1f2a096e3 -C /tmp/proj -s workspace-write -a on-request --search -m gpt-5.6-luna -c custom_key=1 --add-dir '/tmp/my dir' -c model_reasoning_effort=medium"
        );

        assert!(build_codex_resume_command("--evil", "/tmp", &[], None, None).is_err());
        assert!(build_codex_resume_command(tid, "relative/path", &[], None, None).is_err());
        assert!(build_codex_resume_command(tid, "/tmp", &[], Some("-x"), None).is_err());

        let aistudio_argv = vec![
            "/opt/homebrew/bin/codex".into(),
            "-p".into(),
            "aistudio".into(),
            "-c".into(),
            r#"model_catalog_json="/Users/me/.codex/aistudio-models.json""#.into(),
        ];
        assert_eq!(
            extract_codex_model_catalog_path(&aistudio_argv).as_deref(),
            Some("/Users/me/.codex/aistudio-models.json")
        );
    }

    #[test]
    fn tokens() {
        assert!(valid_token("gpt-5.6-sol"));
        assert!(valid_token("claude-sonnet-5-5"));
        assert!(!valid_token(""));
        assert!(!valid_token("-x"));
        assert!(!valid_token("a b"));
        assert!(!valid_token(&"a".repeat(65)));
    }
}
