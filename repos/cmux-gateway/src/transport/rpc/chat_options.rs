//! Interactive dialog/question answering, model/effort options, and conversation fork RPC handlers.

use crate::domain::dialog::QuestionAnswerSelection;
use crate::protocol::{
    JsonRpcError, JsonRpcRequest, JsonRpcResponse, METHOD_AGENT_OPTIONS, METHOD_CHAT_ANSWER_DIALOG,
    METHOD_CHAT_ANSWER_QUESTION, METHOD_CHAT_FORK, METHOD_CHAT_SET_OPTION,
};
use crate::server::AppState;
use crate::services::workspace_service::WorkspaceService;
use crate::transport::rpc::workspace::workspace_dir;

pub async fn try_dispatch(req: &JsonRpcRequest, state: &AppState) -> Option<JsonRpcResponse> {
    let resp = match req.method.as_str() {
        METHOD_CHAT_ANSWER_DIALOG => handle_answer_dialog(req, state).await,
        METHOD_CHAT_ANSWER_QUESTION => handle_answer_question(req, state).await,
        METHOD_AGENT_OPTIONS => handle_agent_options(req, state).await,
        METHOD_CHAT_SET_OPTION => handle_set_option(req, state).await,
        METHOD_CHAT_FORK => handle_fork(req, state).await,
        _ => return None,
    };
    Some(resp)
}

async fn handle_answer_dialog(req: &JsonRpcRequest, state: &AppState) -> JsonRpcResponse {
    let surface = req.params.get("surface_id").and_then(|v| v.as_str()).unwrap_or("");
    let fingerprint = req.params.get("fingerprint").and_then(|v| v.as_str()).unwrap_or("");
    let choice = req.params.get("choice").and_then(|v| v.as_u64());
    match choice {
        Some(choice) if !surface.is_empty() && !fingerprint.is_empty() => {
            match state
                .cmux_bridge
                .answer_dialog(surface, fingerprint, choice as usize)
                .await
            {
                Ok(label) => JsonRpcResponse::result(
                    req.id.clone(),
                    serde_json::json!({ "status": "answered", "choice": label }),
                )
                .unwrap(),
                Err(e) => JsonRpcResponse::error(
                    Some(req.id.clone()),
                    JsonRpcError::internal_error(e.to_string()),
                ),
            }
        }
        _ => JsonRpcResponse::error(
            Some(req.id.clone()),
            JsonRpcError::invalid_params("surface_id, fingerprint and choice are required"),
        ),
    }
}

async fn handle_answer_question(req: &JsonRpcRequest, state: &AppState) -> JsonRpcResponse {
    let surface = req.params.get("surface_id").and_then(|v| v.as_str()).unwrap_or("");
    if surface.is_empty() {
        return JsonRpcResponse::error(
            Some(req.id.clone()),
            JsonRpcError::invalid_params("surface_id is required"),
        );
    }
    let agent_kind = req.params.get("agent_kind").and_then(|v| v.as_str()).unwrap_or("agent");

    if let Some(batch_val) = req.params.get("answers") {
        let Ok(selections) = serde_json::from_value::<Vec<QuestionAnswerSelection>>(batch_val.clone())
        else {
            return JsonRpcResponse::error(
                Some(req.id.clone()),
                JsonRpcError::invalid_params("answers must be an array of question selections"),
            );
        };
        if selections.is_empty()
            || selections.iter().any(|s| {
                s.indices.is_empty() && s.other.as_deref().map(str::trim).unwrap_or("").is_empty()
            })
        {
            return JsonRpcResponse::error(
                Some(req.id.clone()),
                JsonRpcError::invalid_params(
                    "Each entry in answers requires non-empty indices or other",
                ),
            );
        }
        return match state
            .cmux_bridge
            .answer_questions_batch(surface, agent_kind, &selections)
            .await
        {
            Ok(()) => {
                JsonRpcResponse::result(req.id.clone(), serde_json::json!({ "status": "answered" }))
                    .unwrap()
            }
            Err(e) => JsonRpcResponse::error(
                Some(req.id.clone()),
                JsonRpcError::internal_error(e.to_string()),
            ),
        };
    }

    let indices: Vec<usize> = req
        .params
        .get("indices")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(|x| x.as_u64().map(|n| n as usize)).collect())
        .unwrap_or_default();
    let other = req.params.get("other").and_then(|v| v.as_str());
    let option_count = req.params.get("option_count").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let multi_select = req.params.get("multi_select").and_then(|v| v.as_bool()).unwrap_or(false);

    if indices.is_empty() && other.map(str::trim).unwrap_or("").is_empty() {
        return JsonRpcResponse::error(
            Some(req.id.clone()),
            JsonRpcError::invalid_params("indices or other is required"),
        );
    }

    match state
        .cmux_bridge
        .answer_question(surface, agent_kind, &indices, other, option_count, multi_select)
        .await
    {
        Ok(()) => {
            JsonRpcResponse::result(req.id.clone(), serde_json::json!({ "status": "answered" }))
                .unwrap()
        }
        Err(e) => JsonRpcResponse::error(
            Some(req.id.clone()),
            JsonRpcError::internal_error(e.to_string()),
        ),
    }
}

async fn handle_agent_options(req: &JsonRpcRequest, state: &AppState) -> JsonRpcResponse {
    let Some(kind) = req.params.get("agent_kind").and_then(|v| v.as_str()) else {
        return JsonRpcResponse::error(
            Some(req.id.clone()),
            JsonRpcError::invalid_params("Missing agent_kind parameter"),
        );
    };
    if crate::cmux::agent_options::is_antigravity(kind) {
        return match crate::cmux::agent_options::antigravity_options().await {
            Ok(opts) => {
                JsonRpcResponse::result(req.id.clone(), serde_json::to_value(opts).unwrap())
                    .unwrap()
            }
            Err(msg) => {
                JsonRpcResponse::error(Some(req.id.clone()), JsonRpcError::internal_error(msg))
            }
        };
    }
    if crate::cmux::agent_options::is_codex(kind) {
        let catalog_override = if let Some(surface) = req
            .params
            .get("surface_id")
            .and_then(|v| v.as_str())
            .filter(|v| !v.is_empty())
        {
            WorkspaceService::lookup_codex_resume_target(state, surface)
                .await
                .ok()
                .and_then(|t| {
                    crate::cmux::agent_options::extract_codex_model_catalog_path(&t.argv)
                })
                .map(std::path::PathBuf::from)
        } else {
            None
        };
        let opts = crate::cmux::agent_options::codex_options(catalog_override).await;
        return JsonRpcResponse::result(req.id.clone(), serde_json::to_value(opts).unwrap())
            .unwrap();
    }
    match crate::cmux::agent_options::options_for(kind) {
        Some(opts) => {
            JsonRpcResponse::result(req.id.clone(), serde_json::to_value(opts).unwrap()).unwrap()
        }
        None => JsonRpcResponse::error(
            Some(req.id.clone()),
            JsonRpcError::invalid_params("This agent has no model/effort options"),
        ),
    }
}

async fn handle_set_option(req: &JsonRpcRequest, state: &AppState) -> JsonRpcResponse {
    use crate::cmux::agent_options::{build_codex_resume_command, mid_session, MidSession};
    let (Some(surface), Some(kind), Some(option)) = (
        req.params.get("surface_id").and_then(|v| v.as_str()).filter(|v| !v.is_empty()),
        req.params.get("agent_kind").and_then(|v| v.as_str()),
        req.params.get("option").and_then(|v| v.as_str()),
    ) else {
        return JsonRpcResponse::error(
            Some(req.id.clone()),
            JsonRpcError::invalid_params("surface_id, agent_kind and option are required"),
        );
    };
    let value = req.params.get("value").and_then(|v| v.as_str());
    let action = match mid_session(kind, option, value) {
        Ok(a) => a,
        Err(msg) => {
            return JsonRpcResponse::error(Some(req.id.clone()), JsonRpcError::invalid_params(msg))
        }
    };
    let bridge = &state.cmux_bridge;
    match action {
        MidSession::Command(text) => match bridge
            .submit_prompt(Some(surface), &text, kind, true)
            .await
        {
            Ok(()) => JsonRpcResponse::result(
                req.id.clone(),
                serde_json::json!({ "status": "applied" }),
            )
            .unwrap(),
            Err(e) => JsonRpcResponse::error(
                Some(req.id.clone()),
                JsonRpcError::internal_error(e.to_string()),
            ),
        },
        MidSession::TypedPicker(text) => match bridge.ensure_no_startup_dialog(Some(surface)).await {
            Ok(()) => match bridge.send_text(Some(surface), &text).await {
                Ok(()) => match bridge.send_key(Some(surface), "enter").await {
                    Ok(()) => JsonRpcResponse::result(
                        req.id.clone(),
                        serde_json::json!({ "status": "picker_opened" }),
                    )
                    .unwrap(),
                    Err(e) => JsonRpcResponse::error(
                        Some(req.id.clone()),
                        JsonRpcError::internal_error(e.to_string()),
                    ),
                },
                Err(e) => JsonRpcResponse::error(
                    Some(req.id.clone()),
                    JsonRpcError::internal_error(e.to_string()),
                ),
            },
            Err(e) => JsonRpcResponse::error(
                Some(req.id.clone()),
                JsonRpcError::internal_error(e.to_string()),
            ),
        },
        MidSession::Resume { model, effort } => {
            // Warm surface metadata cache so TTY fallback works on a cold gateway.
            let _ = WorkspaceService::get_surface(state, surface).await;
            let target = match WorkspaceService::lookup_codex_resume_target(state, surface).await {
                Ok(t) => t,
                Err(msg) => {
                    return JsonRpcResponse::error(
                        Some(req.id.clone()),
                        JsonRpcError::internal_error(msg),
                    );
                }
            };
            let Some(old_pid) = target.pid else {
                return JsonRpcResponse::error(
                    Some(req.id.clone()),
                    JsonRpcError::internal_error(
                        "Could not locate the running Codex process in this tab. Open the Terminal /model picker instead.",
                    ),
                );
            };
            let cmd = match build_codex_resume_command(
                &target.session_id,
                &target.cwd,
                &target.argv,
                model.as_deref(),
                effort.as_deref(),
            ) {
                Ok(c) => c,
                Err(msg) => {
                    return JsonRpcResponse::error(
                        Some(req.id.clone()),
                        JsonRpcError::invalid_params(msg),
                    );
                }
            };
            if let Err(e) = bridge.ensure_no_startup_dialog(Some(&target.surface_id)).await {
                return JsonRpcResponse::error(
                    Some(req.id.clone()),
                    JsonRpcError::internal_error(e.to_string()),
                );
            }
            if let Err(e) = bridge
                .submit_prompt(Some(&target.surface_id), "/exit", "codex", true)
                .await
            {
                return JsonRpcResponse::error(
                    Some(req.id.clone()),
                    JsonRpcError::internal_error(e.to_string()),
                );
            }
            // Wait up to 8s for Codex to exit cleanly before typing the resume command into the shell.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
            while WorkspaceService::is_pid_alive(old_pid) {
                if std::time::Instant::now() >= deadline {
                    return JsonRpcResponse::error(
                        Some(req.id.clone()),
                        JsonRpcError::internal_error(
                            "Codex did not exit in time; nothing was restarted.",
                        ),
                    );
                }
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            if let Err(e) = bridge.send_text(Some(&target.surface_id), &cmd).await {
                return JsonRpcResponse::error(
                    Some(req.id.clone()),
                    JsonRpcError::internal_error(e.to_string()),
                );
            }
            if let Err(e) = bridge.send_key(Some(&target.surface_id), "enter").await {
                return JsonRpcResponse::error(
                    Some(req.id.clone()),
                    JsonRpcError::internal_error(e.to_string()),
                );
            }
            WorkspaceService::invalidate_tree_cache(state);
            JsonRpcResponse::result(
                req.id.clone(),
                serde_json::json!({ "status": "resumed", "session_id": target.session_id }),
            )
            .unwrap()
        }
    }
}

async fn handle_fork(req: &JsonRpcRequest, state: &AppState) -> JsonRpcResponse {
    let (Some(ws), Some(session), Some(kind)) = (
        req.params.get("workspace_id").and_then(|v| v.as_str()).filter(|v| !v.is_empty()),
        req.params.get("session_id").and_then(|v| v.as_str()),
        req.params.get("agent_kind").and_then(|v| v.as_str()),
    ) else {
        return JsonRpcResponse::error(
            Some(req.id.clone()),
            JsonRpcError::invalid_params("workspace_id, session_id and agent_kind are required"),
        );
    };
    let Some(command) = crate::domain::agents::fork_command(kind, session) else {
        return JsonRpcResponse::error(
            Some(req.id.clone()),
            JsonRpcError::invalid_params("This agent cannot fork conversations from here"),
        );
    };
    if let Err(e) = workspace_dir(state, &req.params).await {
        return JsonRpcResponse::error(Some(req.id.clone()), e);
    }
    let Some(cwd) = WorkspaceService::lookup_session_cwd(session).await else {
        return JsonRpcResponse::error(
            Some(req.id.clone()),
            JsonRpcError::invalid_params("Unknown session"),
        );
    };
    match state
        .cmux_bridge
        .new_surface_with_cwd(Some(ws), Some(&command), cwd.as_deref())
        .await
    {
        Ok(out) => JsonRpcResponse::result(
            req.id.clone(),
            serde_json::json!({ "status": "forked", "output": out }),
        )
        .unwrap(),
        Err(e) => JsonRpcResponse::error(
            Some(req.id.clone()),
            JsonRpcError::internal_error(e.to_string()),
        ),
    }
}
