import { useEffect, useRef, useState } from "react";
import { ChevronRight, Loader2, QrCode, RefreshCw } from "lucide-react";
import { plainSnippet, shortPath } from "../components/chat/textUtils";
import { AgentStatus } from "../components/common/AgentStatus";
import { Pressable } from "../components/common/Pressable";
import { SurfaceGlyph } from "../components/common/SurfaceGlyph";
import { UnreadCountBadge } from "../components/common/UnreadCountBadge";
import { displaySurfaceTitle } from "../components/surface/surfaceTitle";
import { agentStatusKind, surfaceIdentity, surfacesNeedingUser } from "../domain/workspaceTree";
import type { SurfaceNode, WorkspaceNode } from "../protocol/rpc";
import type { ConnectionState } from "../transport/wsClient";

interface WorkspaceListViewProps {
  workspaces: WorkspaceNode[];
  loading: boolean;
  syncing?: boolean;
  onRefresh: () => void;
  onSelectWorkspace: (workspace: WorkspaceNode) => void;
  /** Opens an agent's tab straight from the list, skipping the tab list. */
  onOpenSurface?: (surface: SurfaceNode) => void;
  hostsCount?: number;
  connState?: ConnectionState;
  onPairHost?: () => void;
  selectedWorkspaceId?: string | null;
  hideOnboarding?: boolean;
}

export function WorkspaceListView({
  workspaces,
  loading,
  syncing = false,
  onRefresh,
  onSelectWorkspace,
  onOpenSurface,
  hostsCount,
  connState,
  onPairHost,
  selectedWorkspaceId = null,
  hideOnboarding = false,
}: WorkspaceListViewProps) {
  const PULL_TRIGGER = 64;
  const [pull, setPull] = useState(0);
  const [refreshing, setRefreshing] = useState(false);
  useEffect(() => {
    if (!refreshing) return;
    const t = setTimeout(() => setRefreshing(false), 1500);
    return () => clearTimeout(t);
  }, [refreshing]);
  const startY = useRef<number | null>(null);
  const onTouchStart = (e: React.TouchEvent<HTMLDivElement>) => {
    startY.current = e.currentTarget.scrollTop === 0 ? e.touches[0].clientY : null;
  };
  const onTouchMove = (e: React.TouchEvent<HTMLDivElement>) => {
    if (startY.current === null) return;
    const dy = e.touches[0].clientY - startY.current;
    setPull(dy > 0 ? Math.min(dy * 0.5, PULL_TRIGGER * 1.5) : 0);
  };
  const onTouchEnd = () => {
    if (pull >= PULL_TRIGGER && !loading && !hasNoHosts) {
      setRefreshing(true);
      onRefresh();
    }
    startY.current = null;
    setPull(0);
  };

  const isConnecting = connState === "connecting" || connState === "authenticating";
  const hasNoHosts =
    typeof hostsCount === "number" &&
    hostsCount === 0 &&
    connState !== "connected" &&
    !isConnecting;

  const isSidebar = hideOnboarding;
  const needsUser = isSidebar ? [] : surfacesNeedingUser(workspaces);

  return (
    <div
      className={`flex flex-col h-full w-full max-w-3xl lg:max-w-none mx-auto text-fg ${
        isSidebar ? "bg-sidebar" : "bg-bg"
      }`}
    >
      <div
        onTouchStart={onTouchStart}
        onTouchMove={onTouchMove}
        onTouchEnd={onTouchEnd}
        onTouchCancel={onTouchEnd}
        className="flex-1 overflow-y-auto overscroll-contain scrollbar-sleek pb-[env(safe-area-inset-bottom,0px)]"
      >
        <div
          aria-hidden="true"
          style={{ height: refreshing ? 30 : pull }}
          className={`flex items-center justify-center overflow-hidden text-muted ${pull === 0 ? "transition-[height] duration-200" : ""}`}
        >
          <RefreshCw
            style={refreshing ? undefined : { transform: `rotate(${pull * 4}deg)` }}
            className={`w-3.5 h-3.5 ${refreshing ? "animate-spin" : ""}`}
          />
        </div>

        {hasNoHosts && !loading && hideOnboarding && (
          <div className="px-4 py-10 text-center text-dim text-[12.5px]">
            No computer paired yet.
          </div>
        )}

        {hasNoHosts && !loading && !hideOnboarding && (
          <div className="flex flex-col items-center justify-center px-6 py-16 text-center">
            <h2 className="text-[18px] font-semibold text-fg tracking-tight mb-1.5">
              Welcome to Cmob
            </h2>
            <p className="text-[13px] text-muted max-w-sm leading-relaxed mb-5">
              Connect your Mac to monitor cmux workspaces and control Claude Code, Antigravity,
              Codex, and Kiro from anywhere.
            </p>
            {onPairHost && (
              <button
                type="button"
                onClick={onPairHost}
                className="inline-flex items-center gap-2 px-4 min-h-[44px] rounded-xl bg-accent hover:bg-accent-strong text-bg text-[14px] font-medium transition-colors cursor-pointer"
              >
                <QrCode className="w-3.5 h-3.5" />
                <span>Connect Your Computer</span>
              </button>
            )}
            <code className="mt-4 text-[11.5px] text-muted bg-surface border border-line px-2.5 py-1 rounded-md font-mono">
              $ cmob qr --tailscale
            </code>
          </div>
        )}

        {workspaces.length === 0 && (loading || isConnecting) && (
          <div
            role="status"
            aria-live="polite"
            className="px-6 py-12 flex flex-col items-center justify-center gap-2 text-center text-muted text-[12.5px]"
          >
            <Loader2 className="w-4 h-4 animate-spin text-dim" />
            <span>{isConnecting ? "Connecting…" : "Loading workspaces…"}</span>
          </div>
        )}

        {!hasNoHosts && workspaces.length === 0 && !loading && !isConnecting && (
          <div className="px-6 py-12 text-center text-muted text-[13px]">
            No active workspaces found in cmux.
          </div>
        )}

        {!isSidebar && needsUser.length > 0 && (
          <section aria-labelledby="needs-you-heading" className="px-3 pt-3">
            <h2 id="needs-you-heading" className="px-1 pb-1.5 text-[13px] font-semibold text-fg">
              Needs you
            </h2>
            <div className="rounded-xl bg-status-wait/10 divide-y divide-status-wait/15 overflow-hidden">
              {needsUser.map(({ workspace, surface }) => (
                <button
                  key={surfaceIdentity(surface)}
                  type="button"
                  onClick={() => onOpenSurface?.(surface)}
                  className="w-full flex items-center gap-3 px-3.5 py-2.5 min-h-[52px] text-left active:bg-status-wait/10 transition-colors"
                >
                  <SurfaceGlyph surface={surface} size={20} />
                  <span className="min-w-0 flex-1">
                    <span className="flex items-baseline gap-2 min-w-0">
                      <span className="text-[14px] font-medium text-fg truncate">
                        {displaySurfaceTitle(surface.title)}
                      </span>
                      <span className="text-[12px] text-muted truncate">{workspace.title}</span>
                    </span>
                    {/* The snippet belongs to the workspace, so it is only this agent's when it is the only one. */}
                    {workspace.snippet &&
                      workspace.surfaces.filter((s) => s.agent).length === 1 && (
                        <span className="block text-[12.5px] text-fg-soft line-clamp-2 leading-snug">
                          {plainSnippet(workspace.snippet)}
                        </span>
                      )}
                  </span>
                  {agentStatusKind(surface.agent?.status) === "error" && (
                    <AgentStatus status="error" />
                  )}
                  <ChevronRight className="w-4 h-4 text-status-wait shrink-0" aria-hidden="true" />
                </button>
              ))}
            </div>
          </section>
        )}

        {(isSidebar || workspaces.length > 0) && (
          <div
            className={`flex items-center justify-between shrink-0 select-none ${isSidebar ? "px-3.5 h-[34px]" : "pl-4 pr-2 pt-2 h-[48px]"}`}
          >
            <div className="flex items-baseline gap-2 min-w-0">
              <h1
                className={
                  isSidebar
                    ? "text-[12px] font-medium text-muted"
                    : "text-[13px] font-semibold text-fg"
                }
              >
                Workspaces
              </h1>
              <span className="text-[12px] text-dim tabular-nums">{workspaces.length}</span>
              {workspaces.length > 0 && (syncing || isConnecting) && (
                <span
                  role="status"
                  aria-live="polite"
                  data-testid="workspaces-syncing-pill"
                  className="inline-flex items-center gap-1 text-[12px] text-muted shrink-0"
                >
                  <Loader2 className="w-3 h-3 animate-spin shrink-0" />
                  {!isSidebar && <span>{isConnecting ? "Connecting…" : "Syncing…"}</span>}
                </span>
              )}
            </div>
            <button
              type="button"
              onClick={onRefresh}
              disabled={loading || hasNoHosts}
              className={`${isSidebar ? "w-6 h-6" : "w-10 h-10"} rounded-lg hover:bg-raised active:bg-raised text-muted hover:text-fg flex items-center justify-center transition-colors disabled:opacity-40`}
              title="Refresh workspaces"
              aria-label="Refresh workspaces"
            >
              <RefreshCw
                className={`${isSidebar ? "w-3 h-3" : "w-4 h-4"} ${loading ? "animate-spin" : ""}`}
              />
            </button>
          </div>
        )}

        {workspaces.length > 0 && isSidebar && (
          <div className="border-t border-line divide-y divide-line/70">
            {workspaces.map((ws) => {
              const isSelected = Boolean(selectedWorkspaceId && selectedWorkspaceId === ws.id);
              return (
                <Pressable
                  key={ws.id}
                  onPress={() => onSelectWorkspace(ws)}
                  aria-current={isSelected ? "true" : undefined}
                  style={workspaceTint(ws.color, isSelected)}
                  className={`px-3.5 py-2 cursor-pointer transition-colors ${
                    isSelected ? "bg-raised" : "hover:bg-surface active:bg-raised"
                  }`}
                >
                  <div className="flex items-center gap-2 min-w-0">
                    <h2
                      className={`text-[13px] truncate leading-snug flex-1 ${
                        isSelected ? "font-semibold text-fg" : "font-medium text-fg-soft"
                      }`}
                    >
                      {ws.title}
                    </h2>
                    <UnreadCountBadge count={ws.unread_count} size="sm" />
                    <AgentStatus status={ws.status} />
                  </div>
                  <p
                    className="mt-0.5 text-[12px] text-muted truncate leading-snug"
                    title={ws.current_directory}
                  >
                    {ws.snippet ? plainSnippet(ws.snippet) : shortPath(ws.current_directory)}
                  </p>
                </Pressable>
              );
            })}
          </div>
        )}

        {workspaces.length > 0 && !isSidebar && (
          <div className="pb-4 space-y-3">
            {workspaces.map((ws) => {
              const isSelected = Boolean(selectedWorkspaceId && selectedWorkspaceId === ws.id);
              const agents = ws.surfaces.filter((s) => s.agent);
              const tabCount = ws.surfaces.length;
              // Unread already shown on an agent row below is not repeated on the workspace.
              const otherUnread =
                (ws.unread_count ?? 0) - agents.reduce((n, s) => n + (s.unread_count ?? 0), 0);
              return (
                <div
                  key={ws.id}
                  style={ws.color ? { boxShadow: `inset 3px 0 0 ${ws.color}` } : undefined}
                >
                  <Pressable
                    onPress={() => onSelectWorkspace(ws)}
                    aria-current={isSelected ? "true" : undefined}
                    // Only the title row is tinted: neighbours can share a colour, so the band marks where each starts.
                    style={workspaceTint(ws.color, true)}
                    className="flex items-center gap-2 pl-4 pr-3 min-h-[44px] bg-surface cursor-pointer active:bg-white/5 transition-colors"
                  >
                    <h2 className="text-[15.5px] font-semibold text-fg truncate leading-snug">
                      {ws.title}
                    </h2>
                    <UnreadCountBadge count={otherUnread} size="sm" />
                    <span className="ml-auto text-[12px] text-muted shrink-0 tabular-nums">
                      {tabCount} {tabCount === 1 ? "tab" : "tabs"}
                    </span>
                    <ChevronRight className="w-4 h-4 text-muted shrink-0" aria-hidden="true" />
                  </Pressable>

                  {agents.length === 0 && (
                    <p
                      className="pl-7 pr-4 py-2 text-[13px] text-muted truncate leading-snug"
                      title={ws.current_directory}
                    >
                      {ws.snippet ? plainSnippet(ws.snippet) : shortPath(ws.current_directory)}
                    </p>
                  )}

                  {agents.map((surface) => {
                    const unread = (surface.unread_count ?? 0) > 0;
                    return (
                      <button
                        key={surfaceIdentity(surface)}
                        type="button"
                        onClick={() => onOpenSurface?.(surface)}
                        aria-label={`Open ${displaySurfaceTitle(surface.title)} in ${ws.title}`}
                        className="w-full flex items-center gap-2.5 pl-7 pr-4 py-1 min-h-[44px] text-left active:bg-white/5 transition-colors"
                      >
                        <SurfaceGlyph surface={surface} />
                        <span className="min-w-0 flex-1">
                          <span
                            className={`block text-[14px] truncate leading-snug ${
                              unread ? "font-medium text-fg" : "text-fg-soft"
                            }`}
                          >
                            {displaySurfaceTitle(surface.title)}
                          </span>
                          {ws.snippet &&
                            agents.length === 1 &&
                            agentStatusKind(surface.agent?.status) !== "waiting" && (
                              <span className="block text-[12.5px] text-muted truncate leading-snug">
                                {plainSnippet(ws.snippet)}
                              </span>
                            )}
                        </span>
                        {/* Idle is the normal state and gets no label, so the ones that matter stand out. */}
                        <AgentStatus status={surface.agent?.status} />
                        <UnreadCountBadge count={surface.unread_count} size="sm" />
                      </button>
                    );
                  })}
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}

/** The workspace's cmux colour as a stripe and a fade: with several workspaces, colour is what tells them apart. */
function workspaceTint(color: string | undefined, strong = false): React.CSSProperties | undefined {
  if (!color) return undefined;
  const mix = (pct: number) => `color-mix(in srgb, ${color} ${pct}%, transparent)`;
  return {
    boxShadow: `inset 3px 0 0 ${color}`,
    backgroundImage: `linear-gradient(90deg, ${mix(strong ? 38 : 24)} 0%, ${mix(strong ? 16 : 8)} 52%, transparent 92%)`,
  };
}
