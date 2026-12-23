import type {
  AgentTurn,
  AwaitingInput,
  StartupDialogInfo,
  SubagentEntry,
} from "../../protocol/event";
import type { ChatTimelineItem, LiveActivityLineState } from "./types";

function lastTurnEndedWithDone(turns: readonly AgentTurn[]): boolean {
  if (turns.length === 0) return false;
  const lastTurn = turns[turns.length - 1];
  if (lastTurn.role !== "assistant") return false;
  for (let i = lastTurn.events.length - 1; i >= 0; i -= 1) {
    const ev = lastTurn.events[i];
    if (ev.kind === "usage") continue;
    return ev.kind === "done";
  }
  return false;
}

function lastTurnInterrupted(turns: readonly AgentTurn[]): boolean {
  const last = turns[turns.length - 1];
  const ev = last?.events[last.events.length - 1];
  return ev?.kind === "status" && ev.text === "Interrupted";
}

/** Timestamp of the latest user prompt: the start of the current turn ("epoch" in Orca). */
function currentTurnStartedAt(turns: readonly AgentTurn[]): number | null {
  for (let i = turns.length - 1; i >= 0; i -= 1) {
    if (turns[i].role === "user") return turns[i].timestamp ?? null;
  }
  return null;
}

/**
 * A subagent started in the current turn that is still running. Orca keeps the chat working for these after the
 * lead's Stop, but only for the current epoch, so a stale roster from an earlier turn cannot hold it
 * (`ref/orca/src/shared/native-chat/transcript/streaming/native-chat-live-status.ts:103-114,147-150`).
 * Background shells are excluded: they are `monitoring`, never chat-working (same file `:100`).
 */
function hasCurrentTurnWorkingSubagent(
  turns: readonly AgentTurn[],
  activeSubagents: readonly SubagentEntry[],
): boolean {
  const epoch = currentTurnStartedAt(turns);
  const latest = new Map<string, SubagentEntry>();
  for (const a of activeSubagents) latest.set(a.id, a);
  for (const t of turns) {
    for (const ev of t.events) {
      if (ev.kind === "subagents") for (const a of ev.agents) latest.set(a.id, a);
    }
  }
  for (const a of latest.values()) {
    if (a.state !== "working") continue;
    if (epoch == null || (a.started_at != null && a.started_at >= epoch)) return true;
  }
  return false;
}

/**
 * Whether the chat shows the agent as working (Stop button, live activity line), ported from Orca's
 * `mergeNativeChatLiveSession` / `liveStatusOverride` (`native-chat-live-status.ts:44-188`) and mobile Stop
 * suppression (`mobile/.../use-mobile-native-chat-terminal-turn.ts:93-124`):
 * - a startup dialog or a pending approval/question is "waiting", not working;
 * - after the user taps Stop the chat stops showing working at once (`stopSuppressed`), whatever the hooks say;
 * - an interrupted turn ends the aggregate turn even if child status still reports work;
 * - a subagent started in this turn keeps it working after the lead finished;
 * - otherwise the gateway's lifecycle decides, with the transcript's `done` settling a dropped Stop hook.
 * Pending sends never make the chat working (Orca terminal turn `:70`); the echo bubble shows the send.
 */
export function computeEffectivelyWorking(params: {
  isWorking: boolean;
  snapshotConfirmed?: boolean;
  startupDialog?: StartupDialogInfo | null;
  effectiveAwaiting?: AwaitingInput | null;
  turns: readonly AgentTurn[];
  activeSubagents?: readonly SubagentEntry[];
  stopSuppressed?: boolean;
}): boolean {
  const {
    isWorking,
    snapshotConfirmed = true,
    startupDialog = null,
    effectiveAwaiting = null,
    turns,
    activeSubagents = [],
    stopSuppressed = false,
  } = params;

  if (startupDialog || effectiveAwaiting) return false;
  if (!snapshotConfirmed || stopSuppressed) return false;
  if (lastTurnInterrupted(turns)) return false;
  if (hasCurrentTurnWorkingSubagent(turns, activeSubagents)) return true;
  if (!isWorking) return false;
  return !lastTurnEndedWithDone(turns);
}

function tailHasInlineLiveIndicator(timeline: readonly ChatTimelineItem[]): boolean {
  if (timeline.length === 0) return false;
  const last = timeline[timeline.length - 1];
  if (last.kind !== "assistant" || last.blocks.length === 0) return false;
  const tailBlock = last.blocks[last.blocks.length - 1];
  if (tailBlock.kind === "live-reasoning" && tailBlock.live) return true;
  if (tailBlock.kind === "work-run" && tailBlock.live) return true;
  return false;
}

/**
 * Computes `LiveActivityLineState` (`visible`, `activityText`, `stopping`), suppressing the
 * redundant bottom `Thinking…` spinner whenever the tail block is already an inline pulsing
 * `live` Reasoning or WorkRun row.
 */
export function selectLiveActivityLine(params: {
  effectivelyWorking: boolean;
  isSubmitting: boolean;
  activityText: string | null;
  timeline: readonly ChatTimelineItem[];
}): LiveActivityLineState {
  const { effectivelyWorking, isSubmitting, activityText, timeline } = params;

  if (!effectivelyWorking && !isSubmitting) {
    return {
      visible: false,
      activityText: null,
      stopping: false,
    };
  }

  if (!isSubmitting && tailHasInlineLiveIndicator(timeline)) {
    return {
      visible: false,
      activityText: null,
      stopping: false,
    };
  }

  return {
    visible: true,
    activityText: activityText || "Thinking…",
    stopping: false,
  };
}
