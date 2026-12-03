use std::collections::HashMap;
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use crate::protocol::event::{AgentEvent, AgentLifecycleState};
use crate::scanner::hook_store::HookSessionRecord;
use crate::scanner::liveness::WorkspaceRuntimeStore;
use crate::scanner::transcript::TranscriptReader;

pub use crate::domain::notification_text::{
    is_generic_placeholder, normalize_text, strip_markdown_for_notification, BODY_MAX_CHARS,
    MAX_PUSH_TAG_LEN, TITLE_MAX_CHARS,
};

/// Wait out brief Done -> Working transitions (e.g. Antigravity mid-turn PLANNER_RESPONSE
/// followed by SYSTEM_MESSAGE wake-up) before announcing a finished turn.
/// Matches Orca `AGENT_DONE_QUIET_MS` (ref/orca/src/shared/agent-status/lifecycle/agent-transitions.ts:11).
pub const AGENT_DONE_QUIET_MS: u64 = 1_500;

/// Brief quiet window before alerting on `Waiting` (`PermissionRequest` / `needsInput`), so
/// fast auto-approved or post-tool-resolved calls never spam push or desktop banners.
pub const AGENT_WAITING_QUIET_MS: u64 = 1_500;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SurfaceContext {
    pub workspace_title: Option<String>,
    pub workspace_dir: Option<String>,
    pub surface_title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationContent {
    pub title: String,
    pub subtitle: Option<String>,
    pub body: String,
    pub tag: String,
    pub category: &'static str,
    pub urgent: bool,
    pub agent_kind: String,
    pub agent_display: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EngineEvent {
    Alert {
        notification_id: String,
        surface_id: String,
        workspace_id: String,
        session_id: String,
        lifecycle: AgentLifecycleState,
        record: HookSessionRecord,
    },
    Dismiss {
        surface_id: String,
        tags: Vec<String>,
    },
}

#[derive(Debug, Clone)]
struct PendingDone {
    deadline: Instant,
    turn_stamp: Option<f64>,
    record: HookSessionRecord,
}

#[derive(Debug, Clone)]
struct PendingWaiting {
    deadline: Instant,
    record: HookSessionRecord,
}

#[derive(Debug, Clone, Default)]
struct SurfaceTracker {
    session_id: String,
    last_lifecycle: Option<AgentLifecycleState>,
    working_seen: bool,
    announced_turn_stamp: Option<f64>,
    pending_done: Option<PendingDone>,
    pending_waiting: Option<PendingWaiting>,
    active_alert: bool,
}

/// Stateful per-surface turn notification engine matching Orca's `TerminalAgentTurnNews`
/// (ref/orca/src/main/runtime/push/notifications/terminal-agent-turn-news.ts).
pub struct NotificationEngine {
    quiet_window: Duration,
    waiting_quiet_window: Duration,
    trackers: HashMap<String, SurfaceTracker>,
    seq: u64,
}

impl Default for NotificationEngine {
    fn default() -> Self {
        Self::with_quiet_windows(
            Duration::from_millis(AGENT_DONE_QUIET_MS),
            Duration::from_millis(AGENT_WAITING_QUIET_MS),
        )
    }
}

impl NotificationEngine {
    pub fn new(quiet_window: Duration) -> Self {
        Self::with_quiet_windows(quiet_window, Duration::ZERO)
    }

    pub fn with_quiet_windows(quiet_window: Duration, waiting_quiet_window: Duration) -> Self {
        Self {
            quiet_window,
            waiting_quiet_window,
            trackers: HashMap::new(),
            seq: 0,
        }
    }

    /// Seeds baseline state from existing hook sessions without emitting notifications.
    pub fn seed(&mut self, sessions: &[&HookSessionRecord]) {
        self.seed_with(sessions, HookSessionRecord::live_lifecycle);
    }

    pub fn seed_in(&mut self, sessions: &[&HookSessionRecord], runtime: &WorkspaceRuntimeStore) {
        self.seed_with(sessions, |rec| rec.live_lifecycle_in(runtime));
    }

    fn seed_with(
        &mut self,
        sessions: &[&HookSessionRecord],
        lifecycle_fn: impl Fn(&HookSessionRecord) -> AgentLifecycleState,
    ) {
        for rec in sessions {
            let lifecycle = lifecycle_fn(rec);
            let mut tracker = SurfaceTracker {
                session_id: rec.session_id.clone(),
                last_lifecycle: Some(lifecycle),
                working_seen: lifecycle == AgentLifecycleState::Working,
                announced_turn_stamp: None,
                pending_done: None,
                pending_waiting: None,
                active_alert: false,
            };
            if lifecycle == AgentLifecycleState::Done {
                tracker.announced_turn_stamp = rec.turn_completed_stamp();
            }
            self.trackers.insert(rec.surface_id.clone(), tracker);
        }
    }

    /// Processes the latest active top-level sessions per surface and returns any immediate alerts,
    /// matured quiet-window alerts, or dismissals.
    pub fn step(&mut self, sessions: &[&HookSessionRecord], now: Instant) -> Vec<EngineEvent> {
        self.step_with(sessions, now, HookSessionRecord::live_lifecycle)
    }

    pub fn step_in(
        &mut self,
        sessions: &[&HookSessionRecord],
        now: Instant,
        runtime: &WorkspaceRuntimeStore,
    ) -> Vec<EngineEvent> {
        self.step_with(sessions, now, |rec| rec.live_lifecycle_in(runtime))
    }

    fn step_with(
        &mut self,
        sessions: &[&HookSessionRecord],
        now: Instant,
        lifecycle_fn: impl Fn(&HookSessionRecord) -> AgentLifecycleState,
    ) -> Vec<EngineEvent> {
        let mut events = Vec::new();
        let mut present_surfaces = std::collections::HashSet::with_capacity(sessions.len());

        for rec in sessions {
            present_surfaces.insert(rec.surface_id.clone());
            let lifecycle = lifecycle_fn(rec);
            let tracker = self.trackers.entry(rec.surface_id.clone()).or_default();

            if !tracker.session_id.is_empty() && tracker.session_id != rec.session_id {
                tracker.pending_done = None;
                tracker.pending_waiting = None;
                tracker.announced_turn_stamp = None;
                tracker.last_lifecycle = None;
                tracker.working_seen = false;
                if tracker.active_alert && matches!(lifecycle, AgentLifecycleState::Working | AgentLifecycleState::Idle) {
                    tracker.active_alert = false;
                    events.push(EngineEvent::Dismiss {
                        surface_id: rec.surface_id.clone(),
                        tags: all_surface_tags(&rec.surface_id),
                    });
                }
            }
            tracker.session_id = rec.session_id.clone();
            let prev = tracker.last_lifecycle;

            match lifecycle {
                AgentLifecycleState::Working => {
                    tracker.working_seen = true;
                    tracker.announced_turn_stamp = None;
                    tracker.pending_done = None;
                    tracker.pending_waiting = None;
                    if tracker.active_alert && prev != Some(AgentLifecycleState::Working) {
                        tracker.active_alert = false;
                        events.push(EngineEvent::Dismiss {
                            surface_id: rec.surface_id.clone(),
                            tags: all_surface_tags(&rec.surface_id),
                        });
                    }
                }
                AgentLifecycleState::Idle => {
                    tracker.working_seen = false;
                    tracker.announced_turn_stamp = None;
                    tracker.pending_done = None;
                    tracker.pending_waiting = None;
                    if tracker.active_alert && prev != Some(AgentLifecycleState::Idle) {
                        tracker.active_alert = false;
                        events.push(EngineEvent::Dismiss {
                            surface_id: rec.surface_id.clone(),
                            tags: all_surface_tags(&rec.surface_id),
                        });
                    }
                }
                AgentLifecycleState::Waiting => {
                    tracker.pending_done = None;
                    if prev != Some(AgentLifecycleState::Waiting) {
                        if !self.waiting_quiet_window.is_zero() {
                            tracker.pending_waiting = Some(PendingWaiting {
                                deadline: now + self.waiting_quiet_window,
                                record: (*rec).clone(),
                            });
                        } else {
                            tracker.pending_waiting = None;
                            tracker.active_alert = true;
                            let id = next_notification_id(&mut self.seq, &rec.surface_id);
                            events.push(EngineEvent::Alert {
                                notification_id: id,
                                surface_id: rec.surface_id.clone(),
                                workspace_id: rec.workspace_id.clone(),
                                session_id: rec.session_id.clone(),
                                lifecycle,
                                record: (*rec).clone(),
                            });
                        }
                    } else if let Some(pending) = tracker.pending_waiting.as_mut() {
                        pending.record = (*rec).clone();
                    }
                }
                AgentLifecycleState::Error => {
                    tracker.pending_done = None;
                    tracker.pending_waiting = None;
                    if prev != Some(AgentLifecycleState::Error) {
                        tracker.active_alert = true;
                        let id = next_notification_id(&mut self.seq, &rec.surface_id);
                        events.push(EngineEvent::Alert {
                            notification_id: id,
                            surface_id: rec.surface_id.clone(),
                            workspace_id: rec.workspace_id.clone(),
                            session_id: rec.session_id.clone(),
                            lifecycle,
                            record: (*rec).clone(),
                        });
                    }
                }
                AgentLifecycleState::Done => {
                    tracker.pending_waiting = None;
                    let turn_stamp = rec.turn_completed_stamp();
                    let new_turn_between_polls = prev == Some(AgentLifecycleState::Done)
                        && turn_stamp.is_some()
                        && tracker.announced_turn_stamp.is_some()
                        && turn_stamp != tracker.announced_turn_stamp;
                    let entered_done = matches!(
                        prev,
                        Some(AgentLifecycleState::Working | AgentLifecycleState::Waiting)
                    ) || new_turn_between_polls;

                    if entered_done {
                        let already_announced = turn_stamp.is_some()
                            && tracker.announced_turn_stamp == turn_stamp;
                        if !already_announced {
                            let wait_quiet = tracker.working_seen && !self.quiet_window.is_zero();
                            if wait_quiet {
                                let should_schedule = tracker
                                    .pending_done
                                    .as_ref()
                                    .is_none_or(|p| p.turn_stamp != turn_stamp);
                                if should_schedule {
                                    tracker.pending_done = Some(PendingDone {
                                        deadline: now + self.quiet_window,
                                        turn_stamp,
                                        record: (*rec).clone(),
                                    });
                                } else if let Some(pending) = tracker.pending_done.as_mut() {
                                    // Refresh record during the 1.5s quiet window so a late `lastBody`
                                    // update is included when the matured notification fires!
                                    pending.record = (*rec).clone();
                                }
                            } else {
                                tracker.working_seen = false;
                                tracker.pending_done = None;
                                if let Some(stamp) = turn_stamp {
                                    tracker.announced_turn_stamp = Some(stamp);
                                }
                                tracker.active_alert = true;
                                let id = next_notification_id(&mut self.seq, &rec.surface_id);
                                events.push(EngineEvent::Alert {
                                    notification_id: id,
                                    surface_id: rec.surface_id.clone(),
                                    workspace_id: rec.workspace_id.clone(),
                                    session_id: rec.session_id.clone(),
                                    lifecycle,
                                    record: (*rec).clone(),
                                });
                            }
                        }
                    }
                }
            }

            tracker.last_lifecycle = Some(lifecycle);
        }

        // Remove surfaces that no longer have an active top-level session.
        self.trackers.retain(|surface_id, tracker| {
            if present_surfaces.contains(surface_id) {
                return true;
            }
            if tracker.active_alert {
                events.push(EngineEvent::Dismiss {
                    surface_id: surface_id.clone(),
                    tags: all_surface_tags(surface_id),
                });
            }
            false
        });

        // Fire matured Waiting quiet windows.
        let ready_waiting: Vec<String> = self
            .trackers
            .iter()
            .filter_map(|(sid, t)| {
                t.pending_waiting
                    .as_ref()
                    .filter(|p| now >= p.deadline)
                    .map(|_| sid.clone())
            })
            .collect();

        for surface_id in ready_waiting {
            let id = next_notification_id(&mut self.seq, &surface_id);
            if let Some(tracker) = self.trackers.get_mut(&surface_id)
                && let Some(pending) = tracker.pending_waiting.take()
            {
                tracker.active_alert = true;
                events.push(EngineEvent::Alert {
                    notification_id: id,
                    surface_id,
                    workspace_id: pending.record.workspace_id.clone(),
                    session_id: pending.record.session_id.clone(),
                    lifecycle: AgentLifecycleState::Waiting,
                    record: pending.record,
                });
            }
        }

        // Fire matured quiet windows.
        let ready_surfaces: Vec<String> = self
            .trackers
            .iter()
            .filter_map(|(sid, t)| {
                t.pending_done
                    .as_ref()
                    .filter(|p| now >= p.deadline)
                    .map(|_| sid.clone())
            })
            .collect();

        for surface_id in ready_surfaces {
            let id = next_notification_id(&mut self.seq, &surface_id);
            if let Some(tracker) = self.trackers.get_mut(&surface_id) {
                if let Some(pending) = tracker.pending_done.take() {
                    tracker.working_seen = false;
                    if let Some(stamp) = pending.turn_stamp {
                        tracker.announced_turn_stamp = Some(stamp);
                    }
                    tracker.active_alert = true;
                    events.push(EngineEvent::Alert {
                        notification_id: id,
                        surface_id,
                        workspace_id: pending.record.workspace_id.clone(),
                        session_id: pending.record.session_id.clone(),
                        lifecycle: AgentLifecycleState::Done,
                        record: pending.record,
                    });
                }
            }
        }

        events
    }

}


mod content;

pub use content::{
    all_surface_tags, build_dialog_notification_content, build_notification_content,
    cached_transcript_workspace_snippet, extract_transcript_preview, format_context_label,
    make_push_tag,
};
use content::next_notification_id;

#[cfg(test)]
mod tests;
