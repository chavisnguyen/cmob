import { agentStatusKind, type AgentStatusKind } from "../../domain/workspaceTree";

const STATUS: Record<AgentStatusKind, { label: string; text: string; dot: string }> = {
  waiting: { label: "Needs you", text: "text-status-wait", dot: "bg-status-wait" },
  error: { label: "Error", text: "text-status-err", dot: "bg-status-err" },
  running: { label: "Working", text: "text-status-run", dot: "bg-status-run animate-pulse" },
  idle: { label: "Idle", text: "text-dim", dot: "" },
};

/** The one way the app shows agent status: same words and colours on every screen. */
export function AgentStatus({
  status,
  showIdle = false,
}: {
  status: string | null | undefined;
  showIdle?: boolean;
}) {
  const kind = agentStatusKind(status);
  if (kind === "idle" && !showIdle) return null;
  const s = STATUS[kind];
  return (
    <span className={`inline-flex items-center gap-1.5 text-[12px] font-medium shrink-0 ${s.text}`}>
      {s.dot && <span className={`w-1.5 h-1.5 rounded-full ${s.dot}`} />}
      {s.label}
    </span>
  );
}
