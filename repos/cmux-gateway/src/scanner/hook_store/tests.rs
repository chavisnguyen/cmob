    use super::*;

    #[test]
    fn test_deserialize_claude_hook_session() {
        let json = r#"{
            "activeSessionsBySurface": {
                "4BEC6107-D94C-4DDE-93AF-3835F68B0E93": {
                    "sessionId": "f6c4368e-faef-4b60-9432-e1ca1a198168",
                    "updatedAt": 1794480443.85
                }
            },
            "sessions": {
                "f6c4368e-faef-4b60-9432-e1ca1a198168": {
                    "sessionId": "f6c4368e-faef-4b60-9432-e1ca1a198168",
                    "surfaceId": "4BEC6107-D94C-4DDE-93AF-3835F68B0E93",
                    "workspaceId": "4EA5F151-84D5-41E3-A92B-D9A082DD1EBC",
                    "cwd": "/Users/dev/project-a",
                    "agentLifecycle": "idle",
                    "runtimeStatus": "idle",
                    "lastBody": "Đã lưu vào work/, commit và push (3cb442d).",
                    "updatedAt": 1794480443.85,
                    "transcriptPath": "/tmp/f6c4368e.jsonl"
                }
            }
        }"#;

        let parsed: HookSessionsFile = serde_json::from_str(json).expect("parse hook file");
        assert_eq!(parsed.sessions.len(), 1);
        let s = parsed.sessions.get("f6c4368e-faef-4b60-9432-e1ca1a198168").unwrap();
        assert_eq!(s.surface_id, "4BEC6107-D94C-4DDE-93AF-3835F68B0E93");
        assert_eq!(s.workspace_id, "4EA5F151-84D5-41E3-A92B-D9A082DD1EBC");
        assert_eq!(s.is_running(), false);
        assert_eq!(s.last_body.as_deref(), Some("Đã lưu vào work/, commit và push (3cb442d)."));
    }

    #[test]
    fn test_running_state_detection() {
        let mut index = HookStoreIndex::default();
        let record_running = HookSessionRecord {
            session_id: "s1".to_string(),
            surface_id: "surf1".to_string(),
            workspace_id: "ws1".to_string(),
            cwd: None,
            agent_lifecycle: Some("running".to_string()),
            runtime_status: Some("running".to_string()),
            transcript_path: None,
            last_body: Some("Working on tests...".to_string()),
            last_subtitle: None,
            hook_event_name: None,
            updated_at: Some(unix_now()) /* fresh: live_lifecycle decays records idle > 30 min */,
            started_at: None,
            pid: None,
            turn_settled: None,
            launch_command: None,
            agent_kind: Some("antigravity".to_string()),
            tool_name: None,
            is_subagent: false,
            reported_status: None,
        };

        index.sessions_by_workspace.entry("ws1".to_string()).or_default().push(record_running.clone());
        index.sessions_by_surface.entry("surf1".to_string()).or_default().push(record_running.clone());

        assert!(index.is_workspace_running("ws1"));
        assert!(!index.is_workspace_running("ws-unknown"));
        assert_eq!(index.get_workspace_snippet("ws1").as_deref(), Some("Working on tests..."));

        // When the newest session (e.g. Antigravity) has `lastBody: None`, `get_workspace_snippet`
        // reads its transcript tail rather than falling back to an older session or `[Image #1]`.
        let tmp_tx = std::env::temp_dir().join(format!("cmux-agy-snip-{}.jsonl", uuid::Uuid::new_v4()));
        std::fs::write(
            &tmp_tx,
            "{\"type\":\"USER_INPUT\",\"content\":\"sync messages\"}\n{\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"content\":\"Đã sync nốt tin nhắn cuối, commit và push.\"}\n",
        )
        .unwrap();
        let mut agy_record = record_running.clone();
        agy_record.session_id = "agy-latest".to_string();
        agy_record.workspace_id = "ws-idbf".to_string();
        agy_record.last_body = None;
        agy_record.updated_at = Some(unix_now() + 10.0);
        agy_record.transcript_path = Some(tmp_tx.to_string_lossy().into_owned());
        index
            .sessions_by_workspace
            .entry("ws-idbf".to_string())
            .or_default()
            .push(agy_record);
        assert_eq!(
            index.get_workspace_snippet("ws-idbf").as_deref(),
            Some("Đã sync nốt tin nhắn cuối, commit và push.")
        );
        let _ = std::fs::remove_file(&tmp_tx);
        assert_eq!(record_running.resolved_lifecycle(), AgentLifecycleState::Working);

        // Test waiting state on needsInput
        let mut record_waiting = record_running.clone();
        record_waiting.agent_lifecycle = Some("needsInput".to_string());
        assert_eq!(record_waiting.resolved_lifecycle(), AgentLifecycleState::Waiting);
        assert!(!record_waiting.is_running());

        // Test waiting state on PreToolUse with ask_question
        let mut record_ask = record_running.clone();
        record_ask.hook_event_name = Some("PreToolUse".to_string());
        record_ask.tool_name = Some("ask_question".to_string());
        assert_eq!(record_ask.resolved_lifecycle(), AgentLifecycleState::Waiting);
        assert!(!record_ask.is_running());

        // Test error state on StopFailure
        let mut record_err = record_running.clone();
        record_err.hook_event_name = Some("StopFailure".to_string());
        assert_eq!(record_err.resolved_lifecycle(), AgentLifecycleState::Error);
        assert!(!record_err.is_running());

        // Verify that Stop hook event marks session as NOT running even if process is running
        let record_stopped = HookSessionRecord {
            hook_event_name: Some("Stop".to_string()),
            turn_settled: Some(false),
            ..record_running.clone()
        };
        assert!(!record_stopped.is_running());

        // Verify that StopFailure marks session as NOT running
        let record_failed = HookSessionRecord {
            hook_event_name: Some("StopFailure".to_string()),
            ..record_stopped.clone()
        };
        assert!(!record_failed.is_running());

        // Verify that PreInvocation marks session as running
        let record_in_flight = HookSessionRecord {
            hook_event_name: Some("PreInvocation".to_string()),
            ..record_stopped
        };
        assert!(record_in_flight.is_running());
    }

    #[test]
    fn test_parse_subagent_parent() {
        let sub = r#"{"step_index":0,"source":"SYSTEM","type":"SYSTEM_MESSAGE","content":"x <SYSTEM_MESSAGE>\n[Message] timestamp=2026-11-14T00:22:30Z sender=56296f97-9a38-4be0-8aac-c1d2f9fc36da priority=HIGH"}"#;
        assert_eq!(parse_subagent_parent(sub).as_deref(), Some("56296f97-9a38-4be0-8aac-c1d2f9fc36da"));
        let main = r#"{"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"<USER_REQUEST>pull</USER_REQUEST>"}"#;
        assert_eq!(parse_subagent_parent(main), None);
    }

    #[test]
    fn test_active_session_prefers_parent_over_subagent() {
        let dir = std::env::temp_dir().join(format!("cmux-sub-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let parent_id = "56296f97-9a38-4be0-8aac-c1d2f9fc36da";
        let main_t = dir.join("main.jsonl");
        let sub_t = dir.join("sub.jsonl");
        fs::write(&main_t, "{\"type\":\"USER_INPUT\",\"content\":\"hi\"}\n").unwrap();
        fs::write(&sub_t, format!("{{\"type\":\"SYSTEM_MESSAGE\",\"content\":\"sender={parent_id} x\"}}\n")).unwrap();
        let json = serde_json::json!({
            "sessions": {
                parent_id: {"sessionId": parent_id, "surfaceId": "S", "workspaceId": "W", "updatedAt": 1.0,
                            "transcriptPath": main_t.to_string_lossy()},
                "sub": {"sessionId": "sub", "surfaceId": "S", "workspaceId": "W", "updatedAt": 2.0,
                        "transcriptPath": sub_t.to_string_lossy()}
            }
        });
        let f = dir.join("antigravity-hook-sessions.json");
        fs::write(&f, json.to_string()).unwrap();
        let mut idx = HookStoreIndex::default();
        idx.load_file(&f, "antigravity");
        assert_eq!(idx.get_active_session_for_surface("S").unwrap().session_id, parent_id);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_antigravity_final_reply_detection() {
        let done = serde_json::json!({"type":"PLANNER_RESPONSE","status":"DONE","content":"1, 2, 3"});
        let tool = serde_json::json!({"type":"PLANNER_RESPONSE","status":"DONE","tool_calls":[{"name":"read_file"}]});
        let generic = serde_json::json!({"type":"GENERIC","status":"RUNNING"});
        assert!(antigravity_record_is_final_reply(&done));
        assert!(!antigravity_record_is_final_reply(&tool));
        assert!(!antigravity_record_is_final_reply(&generic));
    }

    fn working_record(updated_at: f64, transcript: Option<String>) -> HookSessionRecord {
        serde_json::from_value(serde_json::json!({
            "sessionId": "s", "surfaceId": "S", "workspaceId": "W",
            "hookEventName": "PreInvocation", "agentLifecycle": "running", "turnSettled": false,
            "updatedAt": updated_at, "agent_kind": "antigravity", "transcriptPath": transcript
        }))
        .unwrap()
    }

    #[test]
    fn test_live_lifecycle_stale_and_transcript_override() {
        // Stale working => idle
        let stale = working_record(unix_now() - 31.0 * 60.0, None);
        assert_eq!(stale.resolved_lifecycle(), AgentLifecycleState::Working);
        assert_eq!(stale.live_lifecycle(), AgentLifecycleState::Idle);

        let dir = std::env::temp_dir().join(format!("cmux-lc-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let t = dir.join("t.jsonl");
        fs::write(&t, "{\"type\":\"USER_INPUT\",\"status\":\"DONE\"}\n{\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"content\":\"ok\"}\n").unwrap();
        let path = t.to_string_lossy().into_owned();

        // Transcript written after the last hook event with a final reply => done
        let finished = working_record(unix_now() - 60.0, Some(path.clone()));
        assert_eq!(finished.live_lifecycle(), AgentLifecycleState::Done);

        // Hook newer than transcript (new prompt just submitted) => still working
        let new_turn = working_record(unix_now() + 5.0, Some(path));
        assert_eq!(new_turn.live_lifecycle(), AgentLifecycleState::Working);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn test_codex_subagent_rollout_resolves_to_parent() {
        let dir = std::env::temp_dir().join(format!("cmux-codex-{}", std::process::id())).join("sessions/2026/11/14");
        let _ = fs::create_dir_all(&dir);
        let parent = "01a1d910-1e30-7e92-ac12-4130aeed880f";
        let child = "01a1d922-7cdb-7410-87e9-07e98987d18d";
        let parent_f = dir.join(format!("rollout-2026-11-14T15-17-54-{parent}.jsonl"));
        let child_f = dir.join(format!("rollout-2026-11-14T15-17-58-{child}.jsonl"));
        fs::write(&parent_f, format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{parent}\",\"source\":\"cli\"}}}}\n")).unwrap();
        fs::write(
            &child_f,
            format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{child}\",\"thread_source\":\"subagent\",\"source\":{{\"subagent\":{{\"thread_spawn\":{{\"parent_thread_id\":\"{parent}\"}}}}}}}}}}\n"),
        )
        .unwrap();
        assert_eq!(
            resolve_codex_top_level_rollout(&child_f.to_string_lossy()),
            parent_f.to_string_lossy()
        );
        // Top-level stays as is
        assert_eq!(resolve_codex_top_level_rollout(&parent_f.to_string_lossy()), parent_f.to_string_lossy());
        let first = fs::read_to_string(&child_f).unwrap();
        assert_eq!(codex_parent_thread_id(&first).as_deref(), Some(parent));
        let _ = fs::remove_dir_all(dir.parent().unwrap().parent().unwrap().parent().unwrap().parent().unwrap());
    }

    fn claude_record(updated_at: f64, transcript: &str, event: &str) -> HookSessionRecord {
        serde_json::from_value(serde_json::json!({
            "sessionId": "s", "surfaceId": "S", "workspaceId": "W",
            "hookEventName": event, "agentLifecycle": "running", "turnSettled": false,
            "updatedAt": updated_at, "agent_kind": "claude", "transcriptPath": transcript
        }))
        .unwrap()
    }

    /// The reported bug: the agent finished (and wrote `end_turn`) but the hook still says Working, so the chat
    /// kept showing "Thinking…" for up to 30 minutes.
    #[test]
    fn claude_finished_turn_is_done_even_if_the_hook_still_says_working() {
        let dir = std::env::temp_dir().join(format!("cmux-claude-lc-{}-{}", std::process::id(), line!()));
        let _ = fs::create_dir_all(&dir);
        let t = dir.join("t.jsonl");
        let now = unix_now();
        let iso = |secs: f64| {
            // seconds -> RFC3339 via the same civil-date math, inverted for the test
            let days = (secs / 86400.0).floor() as i64;
            let rem = secs - days as f64 * 86400.0;
            let z = days + 719_468;
            let era = z.div_euclid(146_097);
            let doe = z - era * 146_097;
            let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
            let y = yoe + era * 400;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let d = doy - (153 * mp + 2) / 5 + 1;
            let m = if mp < 10 { mp + 3 } else { mp - 9 };
            let y = if m <= 2 { y + 1 } else { y };
            format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:06.3}Z", (rem / 3600.0) as i64, ((rem % 3600.0) / 60.0) as i64, rem % 60.0)
        };
        let prompt = format!(r#"{{"type":"user","timestamp":"{}","message":{{"role":"user","content":"go"}}}}"#, iso(now - 50.0));
        let reply = format!(r#"{{"type":"assistant","timestamp":"{}","message":{{"stop_reason":"end_turn","content":[{{"type":"text","text":"done"}}]}}}}"#, iso(now - 10.0));
        fs::write(&t, format!("{prompt}\n{reply}\n{{\"type\":\"cost-state\"}}\n")).unwrap();
        let path = t.to_string_lossy().into_owned();

        // hook last heard from 60 s ago (PostToolUse), the reply landed 10 s ago => finished
        let rec = claude_record(now - 60.0, &path, "PostToolUse");
        assert_eq!(rec.resolved_lifecycle(), AgentLifecycleState::Working);
        assert_eq!(rec.live_lifecycle(), AgentLifecycleState::Done);

        // a NEW prompt's hook (5 s ago) is newer than that reply: the old "completed" mark must not win
        let new_turn = claude_record(now - 5.0, &path, "UserPromptSubmit");
        assert_eq!(new_turn.live_lifecycle(), AgentLifecycleState::Working);

        // Stop hook dropped, then Claude's 60 s idle nag lands as Notification/needsInput AFTER the end_turn:
        // the turn is still finished, not waiting for an approval.
        let mut nag = claude_record(now + 50.0, &path, "Notification");
        nag.agent_lifecycle = Some("needsInput".into());
        assert_eq!(nag.resolved_lifecycle(), AgentLifecycleState::Waiting);
        assert_eq!(nag.live_lifecycle(), AgentLifecycleState::Done);

        // a real permission Notification mid-turn (no end_turn yet) still waits
        let tool = format!(r#"{{"type":"assistant","timestamp":"{}","message":{{"stop_reason":"tool_use","content":[{{"type":"tool_use","id":"t1","name":"Bash","input":{{}}}}]}}}}"#, iso(now - 10.0));
        fs::write(&t, format!("{prompt}\n{tool}\n")).unwrap();
        let mut ask = claude_record(now - 1.0, &path, "Notification");
        ask.agent_lifecycle = Some("needsInput".into());
        assert_eq!(ask.live_lifecycle(), AgentLifecycleState::Waiting);

        // interrupted with Esc => idle, not "working" and not "turn finished"
        let intr = format!(r#"{{"type":"user","interruptedMessageId":"x","timestamp":"{}","message":{{"role":"user","content":[{{"type":"text","text":"[Request interrupted by user]"}}]}}}}"#, iso(now - 3.0));
        fs::write(&t, format!("{prompt}\n{intr}\n{{\"type\":\"cost-state\"}}\n")).unwrap();
        assert_eq!(claude_record(now - 20.0, &path, "PreToolUse").live_lifecycle(), AgentLifecycleState::Idle);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn stale_needs_input_does_not_override_stop_or_running_user_prompt_submit() {
        let mut codex_prompt = working_record(unix_now(), None);
        codex_prompt.agent_kind = Some("codex".into());
        codex_prompt.hook_event_name = Some("UserPromptSubmit".into());
        codex_prompt.agent_lifecycle = Some("running".into());
        codex_prompt.runtime_status = Some("needsInput".into());
        assert_eq!(codex_prompt.resolved_lifecycle(), AgentLifecycleState::Working);

        let mut codex_stop = codex_prompt.clone();
        codex_stop.hook_event_name = Some("Stop".into());
        codex_stop.agent_lifecycle = Some("needsInput".into());
        assert_eq!(codex_stop.resolved_lifecycle(), AgentLifecycleState::Done);
    }

    #[test]
    fn waiting_permission_request_is_overridden_when_codex_rollout_completes_turn() {
        let dir = std::env::temp_dir().join(format!("cmux-codex-wait-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let t = dir.join("rollout.jsonl");
        let now = unix_now();
        // Write task_complete timestamp slightly newer than PermissionRequest updated_at.
        let secs = now.floor() as i64 + 2;
        let days = secs.div_euclid(86400);
        let rem = secs.rem_euclid(86400);
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = mp + if mp < 10 { 3 } else { -9 };
        let y = y + if m <= 2 { 1 } else { 0 };
        let ts = format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, (rem % 3600) / 60, rem % 60);
        fs::write(&t, format!(r#"{{"timestamp":"{ts}","type":"event_msg","payload":{{"type":"task_complete"}}}}"#)).unwrap();

        let mut rec = working_record(now, Some(t.to_string_lossy().into_owned()));
        rec.agent_kind = Some("codex".into());
        rec.hook_event_name = Some("PermissionRequest".into());
        rec.agent_lifecycle = Some("needsInput".into());
        rec.runtime_status = Some("needsInput".into());
        assert_eq!(rec.resolved_lifecycle(), AgentLifecycleState::Waiting);
        assert_eq!(rec.live_lifecycle(), AgentLifecycleState::Done);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn waiting_permission_request_is_overridden_to_working_when_codex_rollout_advances() {
        let dir = std::env::temp_dir().join(format!("cmux-codex-active-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let t = dir.join("rollout.jsonl");
        let now = unix_now();
        let fmt_ts = |secs: i64| {
            let days = secs.div_euclid(86400);
            let rem = secs.rem_euclid(86400);
            let z = days + 719_468;
            let era = z.div_euclid(146_097);
            let doe = z - era * 146_097;
            let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
            let y = yoe + era * 400;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let d = doy - (153 * mp + 2) / 5 + 1;
            let m = mp + if mp < 10 { 3 } else { -9 };
            let y = y + if m <= 2 { 1 } else { 0 };
            format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, (rem % 3600) / 60, rem % 60)
        };
        let started_ts = fmt_ts(now.floor() as i64 - 5);
        let step_ts = fmt_ts(now.floor() as i64 + 4);
        fs::write(
            &t,
            format!(
                "{{\"timestamp\":\"{started_ts}\",\"type\":\"event_msg\",\"payload\":{{\"type\":\"task_started\"}}}}\n\
                 {{\"timestamp\":\"{step_ts}\",\"type\":\"event_msg\",\"payload\":{{\"type\":\"item_completed\",\"item\":{{\"type\":\"Reasoning\"}}}}}}\n"
            ),
        )
        .unwrap();

        let mut rec = working_record(now, Some(t.to_string_lossy().into_owned()));
        rec.agent_kind = Some("codex".into());
        rec.hook_event_name = Some("PermissionRequest".into());
        rec.agent_lifecycle = Some("needsInput".into());
        rec.runtime_status = Some("needsInput".into());
        assert_eq!(rec.resolved_lifecycle(), AgentLifecycleState::Waiting);
        assert_eq!(rec.live_lifecycle(), AgentLifecycleState::Working);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn codex_permission_request_with_auto_review_or_never_stays_working() {
        let dir = std::env::temp_dir().join(format!("cmux-codex-own-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let t = dir.join("rollout.jsonl");
        let now = unix_now();
        fs::write(
            &t,
            "{\"type\":\"turn_context\",\"payload\":{\"approval_policy\":\"on-request\",\"approvals_reviewer\":\"auto_review\"}}\n",
        )
        .unwrap();

        let mut rec = working_record(now, Some(t.to_string_lossy().into_owned()));
        rec.agent_kind = Some("codex".into());
        rec.hook_event_name = Some("PermissionRequest".into());
        rec.agent_lifecycle = Some("needsInput".into());
        rec.runtime_status = Some("needsInput".into());
        assert_eq!(rec.live_lifecycle(), AgentLifecycleState::Working);

        // request_user_input still blocks a human even under auto_review (#9861).
        rec.tool_name = Some("request_user_input".into());
        assert_eq!(rec.live_lifecycle(), AgentLifecycleState::Waiting);

        // Switching back to user + on-request makes normal PermissionRequest wait again.
        rec.tool_name = Some("Bash".into());
        fs::write(
            &t,
            "{\"type\":\"turn_context\",\"payload\":{\"approval_policy\":\"on-request\",\"approvals_reviewer\":\"user\"}}\n",
        )
        .unwrap();
        assert_eq!(rec.live_lifecycle(), AgentLifecycleState::Waiting);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn codex_clear_session_is_recovered_from_events_jsonl_when_surface_id_is_null() {
        use base64::Engine;
        let root = std::env::temp_dir().join(format!("cmux-codex-clear-{}", std::process::id()));
        let cmuxterm_dir = root.join("cmuxterm");
        let sessions_dir = root.join("sessions/2026/12/03");
        let _ = fs::create_dir_all(&cmuxterm_dir);
        let _ = fs::create_dir_all(&sessions_dir);

        let old_id = "01a237fd-6fd6-7ef1-9f6a-a0d39d3dbbc5";
        let new_id = "01a239cf-84f8-7e61-a5a6-12c59d12f99f";
        let old_rollout = sessions_dir.join(format!("rollout-2026-12-03T01-21-25-{old_id}.jsonl"));
        let new_rollout = sessions_dir.join(format!("rollout-2026-12-03T09-50-31-{new_id}.jsonl"));
        fs::write(&old_rollout, format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{old_id}\",\"source\":\"cli\"}}}}\n")).unwrap();
        fs::write(&new_rollout, format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{new_id}\",\"source\":\"cli\"}}}}\n")).unwrap();

        fs::write(
            cmuxterm_dir.join("codex-hook-sessions.json"),
            serde_json::json!({
                "sessions": {
                    old_id: {
                        "sessionId": old_id,
                        "surfaceId": "SURF-CODEX",
                        "workspaceId": "WS-1",
                        "pid": 86272,
                        "hookEventName": "Stop",
                        "agentLifecycle": "done",
                        "turnSettled": true,
                        "updatedAt": 1_796_265_247.0,
                        "transcriptPath": old_rollout.to_string_lossy(),
                    }
                }
            })
            .to_string(),
        )
        .unwrap();

        let encoded_sid = format!(
            "cmux-feed-v1:Y29kZXg=:{}",
            base64::engine::general_purpose::STANDARD.encode(new_id)
        );
        fs::write(
            cmuxterm_dir.join("events.jsonl"),
            format!(
                "{}\n",
                serde_json::json!({
                    "category": "agent",
                    "name": "agent.hook.UserPromptSubmit",
                    "occurred_at": "2026-12-03T02:51:37.859Z",
                    "source": "codex",
                    "surface_id": null,
                    "workspace_id": "WS-1",
                    "payload": {
                        "_ppid": 86272,
                        "_source": "codex",
                        "hook_event_name": "UserPromptSubmit",
                        "session_id": encoded_sid,
                        "surface_id": null,
                        "workspace_id": "WS-1",
                        "cwd": "/tmp/luyennoicom"
                    }
                })
            ),
        )
        .unwrap();

        let idx = HookStoreIndex::scan_dir(&cmuxterm_dir);
        let active = idx.get_active_session_for_surface("SURF-CODEX").unwrap();
        assert_eq!(active.session_id, new_id);
        assert_eq!(
            active.transcript_path.as_deref(),
            Some(new_rollout.to_string_lossy().as_ref())
        );
        assert_eq!(active.resolved_lifecycle(), AgentLifecycleState::Working);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn test_scan_dir_resolves_opencode_transcript_path() {
        let dir = std::env::temp_dir().join(format!("cmux-oc-hook-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let hook_file = dir.join("opencode-hook-sessions.json");
        let fake_db = dir.join("opencode.db");

        // Set up fake SQLite DB with ses_test123
        let schema = "CREATE TABLE session_v2 (id text PRIMARY KEY);";
        let insert = "INSERT INTO session_v2 VALUES ('ses_test123');";
        let setup = std::process::Command::new("sqlite3")
            .arg(&fake_db)
            .arg(schema)
            .arg(insert)
            .output()
            .unwrap();
        assert!(setup.status.success());

        // Override OPENCODE_DB
        unsafe { std::env::set_var("OPENCODE_DB", &fake_db) };

        let json = r#"{
            "activeSessionsBySurface": {
                "surf-oc-1": { "sessionId": "ses_test123", "updatedAt": 1794480000.0 }
            },
            "sessions": {
                "ses_test123": {
                    "sessionId": "ses_test123",
                    "surfaceId": "surf-oc-1",
                    "workspaceId": "ws-oc-1",
                    "cwd": "/tmp",
                    "agentLifecycle": "running",
                    "runtimeStatus": "running",
                    "updatedAt": 1794480000.0
                }
            }
        }"#;
        fs::write(&hook_file, json).unwrap();

        let index = HookStoreIndex::scan_dir(&dir);

        let rec = index.sessions_by_id.get("ses_test123").expect("found ses_test123");
        assert_eq!(rec.agent_kind.as_deref(), Some("opencode"));
        assert_eq!(
            rec.transcript_path.as_deref(),
            Some(format!("{}#ses_test123", fake_db.to_string_lossy()).as_str())
        );

        unsafe { std::env::remove_var("OPENCODE_DB") };
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn antigravity_ask_question_overrides_working_hook_to_waiting() {
        let dir = std::env::temp_dir().join(format!("cmux-agy-ask-lc-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let t = dir.join("transcript.jsonl");
        fs::write(
            &t,
            concat!(
                r#"{"type":"USER_INPUT","status":"DONE","content":"tiếp"}"#,
                "\n",
                r#"{"type":"PLANNER_RESPONSE","status":"DONE","content":"Bạn chọn hướng nào?","tool_calls":[{"name":"ask_question","args":{"questions":"[{\"question\":\"Chọn hướng?\"}]"}}]}"#,
                "\n"
            ),
        )
        .unwrap();
        let path = t.to_string_lossy().into_owned();

        // When hook_event_name stays `PreInvocation` (`running`) from the start of the turn,
        // an unanswered `ask_question` written in the transcript forces `Waiting`.
        let rec = working_record(unix_now() - 10.0, Some(path.clone()));
        assert_eq!(rec.resolved_lifecycle(), AgentLifecycleState::Working);
        assert_eq!(rec.live_lifecycle(), AgentLifecycleState::Waiting);
        assert!(!rec.is_running());

        // If a brand-new `PreInvocation` fires after the user cancelled/re-prompted before the transcript
        // flushes (`updated_at > mtime + 2s`), do not get stuck on the older question.
        let fresh_prompt = working_record(unix_now() + 5.0, Some(path.clone()));
        assert_eq!(fresh_prompt.live_lifecycle(), AgentLifecycleState::Working);

        // Once the user answers (`GENERIC` record appended), session resumes `Working`.
        fs::write(
            &t,
            concat!(
                r#"{"type":"USER_INPUT","status":"DONE","content":"tiếp"}"#,
                "\n",
                r#"{"type":"PLANNER_RESPONSE","status":"DONE","tool_calls":[{"name":"ask_question","args":{}}]}"#,
                "\n",
                r#"{"type":"GENERIC","status":"DONE","content":"A1: Phương án 1"}"#,
                "\n"
            ),
        )
        .unwrap();
        assert_eq!(rec.live_lifecycle(), AgentLifecycleState::Working);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn codex_turn_ledger_surface_owner_overrides_newer_stale_session_start() {
        let dir = std::env::temp_dir().join(format!("cmux_ledger_owner_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let now = unix_now();
        fs::write(
            dir.join("codex-hook-sessions.json"),
            format!(
                r#"{{
                    "sessions": {{
                        "stale-session": {{
                            "sessionId": "stale-session",
                            "surfaceId": "surf-1",
                            "workspaceId": "ws-1",
                            "agentLifecycle": "unknown",
                            "hookEventName": "SessionStart",
                            "updatedAt": {}
                        }},
                        "real-session": {{
                            "sessionId": "real-session",
                            "surfaceId": "surf-1",
                            "workspaceId": "ws-1",
                            "agentLifecycle": "idle",
                            "hookEventName": "Stop",
                            "updatedAt": {}
                        }}
                    }}
                }}"#,
                now + 0.02,
                now
            ),
        )
        .unwrap();

        fs::write(
            dir.join("codex-turn-ledger.json"),
            r#"{"surfaceOwners": {"surf-1": "real-session"}}"#,
        )
        .unwrap();

        let idx = HookStoreIndex::scan_dir(&dir);
        let active = idx.get_active_session_for_surface("surf-1").expect("active session");
        assert_eq!(active.session_id, "real-session");

        let _ = fs::remove_dir_all(dir);
    }

    /// Live case (2026-12-29): `/clear` left an empty record whose process exited, while the real chat kept
    /// running as a background session cmux's hooks no longer updated. Both records share one `updatedAt`.
    #[test]
    fn live_background_claude_session_wins_over_a_dead_cleared_one() {
        let dir = std::env::temp_dir().join(format!("cmux_bg_claude_{}", uuid::Uuid::new_v4()));
        let registry = dir.join("claude-sessions");
        fs::create_dir_all(&registry).unwrap();
        let hook_at = unix_now() - 6.0 * 86_400.0;
        let mut dead = std::process::Command::new("true").spawn().unwrap();
        let dead_pid = dead.id();
        dead.wait().unwrap();
        let me = std::process::id();
        let record = |id: &str, pid: u32, at: f64, event: &str| {
            serde_json::json!({"sessionId": id, "surfaceId": "surf", "workspaceId": "ws", "pid": pid,
                "hookEventName": event, "agentLifecycle": "idle", "lastBody": "old body", "updatedAt": at})
        };
        let load = |sessions: serde_json::Value| {
            let file = dir.join("claude-hook-sessions.json");
            fs::write(&file, serde_json::json!({ "sessions": sessions }).to_string()).unwrap();
            let mut idx = HookStoreIndex::default();
            idx.load_file(&file, "claude");
            idx.apply_claude_background_status(&registry);
            idx
        };
        let write_status = |status: &str, kind: &str, at: f64| {
            let body = serde_json::json!({"pid": me, "sessionId": "chat", "kind": kind, "status": status,
                "statusUpdatedAt": at * 1000.0});
            fs::write(registry.join(format!("{me}.json")), body.to_string()).unwrap();
        };
        let both = serde_json::json!({
            "chat": record("chat", me, hook_at, "Stop"),
            "cleared": record("cleared", dead_pid, hook_at + 1.0, "SessionStart"),
        });

        // Status comes from Claude itself, even for a turn that has been busy past the 30 min staleness cut-off.
        for (status, expected) in [
            ("busy", AgentLifecycleState::Working),
            ("waiting", AgentLifecycleState::Waiting),
            ("idle", AgentLifecycleState::Done),
        ] {
            write_status(status, "bg", unix_now() - 3_600.0);
            let idx = load(both.clone());
            let active = idx.get_active_session_for_surface("surf").unwrap();
            assert_eq!(active.session_id, "chat");
            assert_eq!(active.live_lifecycle(), expected, "{status}");
            assert_eq!(active.last_body, None, "days-old hook text must not be shown as current");
        }

        // Hooks that keep up are more specific than the registry; interactive sessions always use hooks.
        write_status("busy", "bg", hook_at + 5.0);
        assert_eq!(load(both.clone()).sessions_by_id["chat"].live_lifecycle(), AgentLifecycleState::Done);
        write_status("busy", "interactive", unix_now());
        assert_eq!(load(both).sessions_by_id["chat"].live_lifecycle(), AgentLifecycleState::Done);

        // A new Claude started in the tab while the background one lives on is the chat the user is having.
        write_status("busy", "bg", unix_now());
        let idx = load(serde_json::json!({
            "chat": record("chat", me, hook_at, "Stop"),
            "fresh": record("fresh", me, unix_now() - 60.0, "SessionStart"),
        }));
        assert_eq!(idx.get_active_session_for_surface("surf").unwrap().session_id, "fresh");

        let _ = fs::remove_dir_all(dir);
    }
