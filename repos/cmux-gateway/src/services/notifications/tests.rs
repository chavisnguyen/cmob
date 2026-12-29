    use super::*;

    // ── strip_markdown_for_notification ──────────────────────────────────────

    #[test]
    fn strip_bold_and_italic() {
        assert_eq!(strip_markdown_for_notification("**bold** and *italic*"), "bold and italic");
        assert_eq!(strip_markdown_for_notification("__bold__ and _italic_"), "bold and italic");
    }

    #[test]
    fn strip_headings() {
        assert_eq!(strip_markdown_for_notification("# Title\nSome text."), "Title Some text.");
        assert_eq!(strip_markdown_for_notification("## Sub\nBody."), "Sub Body.");
    }

    #[test]
    fn strip_inline_code() {
        assert_eq!(strip_markdown_for_notification("Run `cargo test` to verify."), "Run cargo test to verify.");
    }

    #[test]
    fn strip_links() {
        assert_eq!(
            strip_markdown_for_notification("See [the docs](https://example.com) for details."),
            "See the docs for details."
        );
    }

    #[test]
    fn strip_tables() {
        let md = "| col1 | col2 |\n| --- | --- |\n| a | b |\nDone.";
        let out = strip_markdown_for_notification(md);
        assert!(!out.contains('|'), "table pipes should be gone: {out}");
        assert!(out.contains("Done"), "prose should survive: {out}");
    }

    #[test]
    fn strip_blockquotes() {
        assert_eq!(strip_markdown_for_notification("> Note: be careful."), "Note: be careful.");
    }

    #[test]
    fn strip_hr() {
        let out = strip_markdown_for_notification("Above\n---\nBelow");
        assert!(!out.contains("---"), "hr should be dropped: {out}");
        assert!(out.contains("Above") && out.contains("Below"));
    }

    #[test]
    fn plain_text_passthrough() {
        let plain = "Refactored push dispatcher and all tests pass.";
        assert_eq!(strip_markdown_for_notification(plain), plain);
    }

    #[test]
    fn realistic_claude_response() {
        let md = "## Summary\n\nI've updated `server.rs` to:\n\n- **Fix** the token reload bug\n- Add `muted_categories` support\n\n| File | Change |\n| --- | --- |\n| server.rs | patched |\n\nAll tests pass.";
        let out = strip_markdown_for_notification(md);
        assert!(!out.contains("##"), "headings stripped: {out}");
        assert!(!out.contains("**"), "bold stripped: {out}");
        assert!(!out.contains('|'), "table stripped: {out}");
        assert!(!out.contains('`'), "code stripped: {out}");
        assert!(out.contains("server.rs"), "filenames kept: {out}");
        assert!(out.contains("All tests pass"), "prose kept: {out}");
    }

    fn write_temp_transcript(name: &str, content: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("cmux-notif-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(name);
        std::fs::write(&path, content).unwrap();
        path
    }

    fn make_record(surface_id: &str, session_id: &str, hook_event: &str) -> HookSessionRecord {
        HookSessionRecord {
            session_id: session_id.to_string(),
            surface_id: surface_id.to_string(),
            workspace_id: "ws-1".to_string(),
            cwd: Some("/tmp/cmux-mobile".to_string()),
            agent_lifecycle: None,
            runtime_status: None,
            transcript_path: None,
            last_body: None,
            last_subtitle: None,
            hook_event_name: Some(hook_event.to_string()),
            updated_at: Some(9_999_999_999.0),
            started_at: Some(9_999_999_900.0),
            pid: None,
            turn_settled: None,
            launch_command: None,
            agent_kind: Some("claude".to_string()),
            tool_name: None,
            is_subagent: false,
            reported_status: None,
        }
    }

    #[test]
    fn quiet_window_cancels_when_working_resumes_and_fires_when_quiet_expires() {
        let mut engine = NotificationEngine::new(Duration::from_millis(1500));
        let t0 = Instant::now();
        let rec_work = make_record("surf-1", "sess-1", "PreInvocation");
        engine.seed(&[&rec_work]);

        // Mid-turn Done starts quiet window, does not alert yet.
        let rec_done = make_record("surf-1", "sess-1", "Stop");
        let evs = engine.step(&[&rec_done], t0 + Duration::from_millis(200));
        assert!(evs.is_empty(), "Done should wait out quiet window");

        // Resuming Working within 1500ms cancels the pending Done.
        let evs = engine.step(&[&rec_work], t0 + Duration::from_millis(900));
        assert!(evs.is_empty(), "Working within quiet window must cancel Done");

        // Waiting past original deadline still produces nothing because it was cancelled.
        let evs = engine.step(&[&rec_work], t0 + Duration::from_millis(2000));
        assert!(evs.is_empty());

        // Now transition to Done again and let the quiet window expire.
        let evs = engine.step(&[&rec_done], t0 + Duration::from_millis(2100));
        assert!(evs.is_empty());
        let evs = engine.step(&[&rec_done], t0 + Duration::from_millis(3700));
        assert_eq!(evs.len(), 1);
        match &evs[0] {
            EngineEvent::Alert { lifecycle, surface_id, .. } => {
                assert_eq!(*lifecycle, AgentLifecycleState::Done);
                assert_eq!(surface_id, "surf-1");
            }
            other => panic!("expected Alert, got {other:?}"),
        }
    }

    #[test]
    fn waiting_and_error_alert_immediately_and_dismiss_on_working() {
        let mut engine = NotificationEngine::new(Duration::from_millis(1500));
        let t0 = Instant::now();
        let rec_work = make_record("surf-1", "sess-1", "UserPromptSubmit");
        engine.seed(&[&rec_work]);

        let mut rec_wait = make_record("surf-1", "sess-1", "PermissionRequest");
        rec_wait.tool_name = Some("Bash".to_string());
        let evs = engine.step(&[&rec_wait], t0 + Duration::from_millis(100));
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            EngineEvent::Alert { lifecycle: AgentLifecycleState::Waiting, .. }
        ));

        // Returning to Working emits Dismiss for that surface's tags.
        let evs = engine.step(&[&rec_work], t0 + Duration::from_millis(200));
        assert_eq!(evs.len(), 1);
        assert!(matches!(&evs[0], EngineEvent::Dismiss { surface_id, .. } if surface_id == "surf-1"));

        // StopFailure emits Error immediately.
        let rec_err = make_record("surf-1", "sess-1", "StopFailure");
        let evs = engine.step(&[&rec_err], t0 + Duration::from_millis(300));
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            EngineEvent::Alert { lifecycle: AgentLifecycleState::Error, .. }
        ));
    }

    #[test]
    fn waiting_quiet_window_suppresses_transient_permission_flicker() {
        let mut engine = NotificationEngine::default();
        let t0 = Instant::now();
        let rec_work = make_record("surf-1", "sess-1", "UserPromptSubmit");
        engine.seed(&[&rec_work]);

        let mut rec_wait = make_record("surf-1", "sess-1", "PermissionRequest");
        rec_wait.tool_name = Some("Bash".to_string());

        // Brief Waiting starts quiet window without alerting yet.
        assert!(engine.step(&[&rec_wait], t0 + Duration::from_millis(100)).is_empty());

        // Resuming Working within 1500ms cancels silently (no Alert, no Dismiss).
        assert!(engine.step(&[&rec_work], t0 + Duration::from_millis(900)).is_empty());

        // Sustained Waiting past 1500ms alerts once, then Working dismisses it.
        assert!(engine.step(&[&rec_wait], t0 + Duration::from_millis(2000)).is_empty());
        let evs = engine.step(&[&rec_wait], t0 + Duration::from_millis(3600));
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            EngineEvent::Alert { lifecycle: AgentLifecycleState::Waiting, .. }
        ));
        let evs = engine.step(&[&rec_work], t0 + Duration::from_millis(3800));
        assert!(matches!(&evs[0], EngineEvent::Dismiss { surface_id, .. } if surface_id == "surf-1"));
    }

    #[test]
    fn idle_or_session_created_does_not_fire_done_alert() {
        let mut engine = NotificationEngine::new(Duration::from_millis(1500));
        let t0 = Instant::now();
        // Brand-new session starting in Done (e.g. OpenCode session.created) must not notify.
        let rec_created = make_record("surf-new", "sess-new", "session.created");
        let evs = engine.step(&[&rec_created], t0 + Duration::from_millis(100));
        assert!(evs.is_empty());
        let evs = engine.step(&[&rec_created], t0 + Duration::from_millis(3000));
        assert!(evs.is_empty());
    }

    #[test]
    fn turn_stamp_deduplicates_already_announced_turn() {
        let f = write_temp_transcript(
            "dedupe.jsonl",
            r#"{"type":"assistant","timestamp":"2026-11-16T00:00:10Z","message":{"role":"assistant","content":[{"type":"text","text":"Patched server.rs and verified."}]}}
"#,
        );
        let path = f.to_string_lossy().into_owned();

        let mut engine = NotificationEngine::new(Duration::from_millis(1500));
        let t0 = Instant::now();
        let mut rec_done = make_record("surf-1", "sess-1", "Stop");
        rec_done.transcript_path = Some(path.clone());
        // Seed already-finished session: stamp is latched, no alert.
        engine.seed(&[&rec_done]);

        let evs = engine.step(&[&rec_done], t0 + Duration::from_millis(2000));
        assert!(evs.is_empty());
    }

    #[test]
    fn build_notification_content_enriches_with_workspace_and_transcript() {
        let f = write_temp_transcript(
            "enrich.jsonl",
            r#"{"type":"assistant","timestamp":"2026-11-16T00:00:10Z","message":{"role":"assistant","content":[{"type":"text","text":"Refactored push dispatcher and all tests pass."}]}}
"#,
        );

        let mut rec = make_record("surf-123", "sess-1", "Stop");
        rec.last_body = Some("Turn finished".to_string()); // generic placeholder should be bypassed
        rec.transcript_path = Some(f.to_string_lossy().into_owned());

        let ctx = SurfaceContext {
            workspace_title: Some("cmux-mobile".to_string()),
            workspace_dir: Some("/Users/test/cmux-mobile".to_string()),
            surface_title: Some("Notification Engine".to_string()),
        };

        let content = build_notification_content(&rec, AgentLifecycleState::Done, &ctx);
        assert_eq!(content.title, "cmux-mobile / Notification Engine - Claude finished");
        assert_eq!(content.body, "Refactored push dispatcher and all tests pass.");
        assert_eq!(content.category, "turn-finished");
        assert!(!content.urgent);
        assert!(content.tag.len() <= MAX_PUSH_TAG_LEN);
        assert!(content.tag.starts_with("cmux_d_"));
    }

    #[test]
    fn build_notification_content_permission_uses_tool_fallback() {
        let mut rec = make_record("surf-abc", "sess-2", "PermissionRequest");
        rec.agent_kind = Some("codex".to_string());
        rec.tool_name = Some("Bash".to_string());
        rec.last_body = Some("Permission".to_string()); // generic placeholder

        let ctx = SurfaceContext {
            workspace_title: Some("cmux-mobile".to_string()),
            workspace_dir: None,
            surface_title: None,
        };

        let content = build_notification_content(&rec, AgentLifecycleState::Waiting, &ctx);
        assert_eq!(content.title, "cmux-mobile - Codex needs approval");
        assert_eq!(content.body, "Approve tool: Bash");
        assert_eq!(content.category, "needs-permission");
        assert!(content.urgent);
    }

    #[test]
    fn push_tags_are_distinct_and_rfc8030_safe() {
        let t1 = make_push_tag("7D3B5E12-AAAA-BBBB-CCCC-111122223333", "needs-permission");
        let t2 = make_push_tag("7D3B5E12-AAAA-BBBB-CCCC-111122223333", "turn-finished");
        let t3 = make_push_tag("99999999-AAAA-BBBB-CCCC-111122223333", "needs-permission");
        for t in [&t1, &t2, &t3] {
            assert!(t.len() <= MAX_PUSH_TAG_LEN);
            assert!(t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        }
        assert_ne!(t1, t2);
        assert_ne!(t1, t3);
    }

    #[test]
    fn strip_markdown_preserves_snake_case_while_stripping_emphasis() {
        let out = strip_markdown_for_notification(
            "Updated **turn_digest** and _italic text_ in chat_watcher_stream_v2.",
        );
        assert_eq!(
            out,
            "Updated turn_digest and italic text in chat_watcher_stream_v2."
        );
    }
