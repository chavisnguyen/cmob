import { lazy, Suspense, useState } from "react";
import { ChevronLeft, GitBranch, MoreVertical, Pencil, Plus, RefreshCw, X } from "lucide-react";
import { shortPath } from "../components/chat/textUtils";
import { AgentStatus } from "../components/common/AgentStatus";
import { agentDisplayName } from "../components/common/agentBrand";
import { Pressable } from "../components/common/Pressable";
import { SurfaceGlyph } from "../components/common/SurfaceGlyph";
import { UnreadCountBadge } from "../components/common/UnreadCountBadge";
import { CloseSurfaceDialog } from "../components/surface/CloseSurfaceDialog";
import { NewSurfaceModal, type CreateSurfaceParams } from "../components/surface/NewSurfaceModal";
import { RenameSurfaceModal } from "../components/surface/RenameSurfaceModal";
import { displaySurfaceTitle } from "../components/surface/surfaceTitle";
import type { SurfaceNode, WorkspaceNode } from "../protocol/rpc";

const LazyChangesPanel = lazy(() =>
  import("../components/git/ChangesPanel").then((m) => ({ default: m.ChangesPanel })),
);

interface SurfaceListViewProps {
  workspace: WorkspaceNode;
  onBack: () => void;
  onSelectSurface: (surface: SurfaceNode) => void;
  onCreateSurface?: (params: CreateSurfaceParams) => Promise<void>;
  onRenameSurface?: (surfaceId: string, title: string) => Promise<void>;
  onCloseSurface?: (surfaceId: string) => Promise<void>;
  onRefresh?: () => void;
}

export function SurfaceListView({
  workspace,
  onBack,
  onSelectSurface,
  onCreateSurface,
  onRenameSurface,
  onCloseSurface,
  onRefresh,
}: SurfaceListViewProps) {
  const [showNewModal, setShowNewModal] = useState(false);
  const [showChanges, setShowChanges] = useState(false);
  const [menuFor, setMenuFor] = useState<string | null>(null);
  const [surfaceToRename, setSurfaceToRename] = useState<SurfaceNode | null>(null);
  const [surfaceToClose, setSurfaceToClose] = useState<SurfaceNode | null>(null);

  const handleConfirmRename = async (nextTitle: string) => {
    if (!surfaceToRename || !onRenameSurface) return;
    const id = surfaceToRename.id || surfaceToRename.ref;
    await onRenameSurface(id, nextTitle);
    setSurfaceToRename(null);
  };

  const handleConfirmClose = async () => {
    if (!surfaceToClose || !onCloseSurface) return;
    const id = surfaceToClose.id || surfaceToClose.ref;
    await onCloseSurface(id);
    setSurfaceToClose(null);
  };

  return (
    <div className="flex flex-col h-full w-full max-w-3xl lg:max-w-none mx-auto bg-bg text-fg">
      <header className="flex items-center justify-between gap-2 px-2 pt-[env(safe-area-inset-top,0px)] min-h-[calc(3.25rem+env(safe-area-inset-top,0px))] bg-bg border-b border-line w-full shrink-0 select-none">
        <div className="flex items-center gap-1 min-w-0 flex-1">
          <button
            type="button"
            onClick={onBack}
            className="w-10 h-10 rounded-lg hover:bg-raised active:bg-raised text-fg flex items-center justify-center transition-colors shrink-0"
            title="Back to Workspaces"
            aria-label="Back to Workspaces"
          >
            <ChevronLeft className="w-5 h-5" />
          </button>

          <div className="min-w-0 flex-1">
            <h1 className="text-[15px] font-semibold text-fg truncate leading-tight">
              {workspace.title}
            </h1>
            <p className="text-[12px] text-dim truncate mt-0.5">
              {shortPath(workspace.current_directory, 3)}
            </p>
          </div>
        </div>

        <div className="flex items-center gap-1 shrink-0">
          {onRefresh && (
            <button
              type="button"
              onClick={onRefresh}
              className="w-10 h-10 rounded-lg hover:bg-raised active:bg-raised text-muted hover:text-fg flex items-center justify-center transition-colors"
              title="Refresh tabs"
              aria-label="Refresh tabs"
            >
              <RefreshCw className="w-4 h-4" />
            </button>
          )}
          <button
            type="button"
            onClick={() => setShowChanges(true)}
            className="w-10 h-10 rounded-lg hover:bg-raised active:bg-raised text-muted hover:text-fg flex items-center justify-center transition-colors"
            title="Git changes"
            aria-label="Git changes"
          >
            <GitBranch className="w-4 h-4" />
          </button>
          {onCreateSurface && (
            <button
              type="button"
              onClick={() => setShowNewModal(true)}
              className="h-9 px-3 mr-1 rounded-lg bg-accent hover:bg-accent-strong active:opacity-80 text-bg text-[13.5px] font-semibold inline-flex items-center gap-1 transition-colors"
              title="New Tab"
            >
              <Plus className="w-3.5 h-3.5" />
              <span>Tab</span>
            </button>
          )}
        </div>
      </header>

      <div className="flex-1 overflow-y-auto divide-y divide-line pb-[calc(5rem+env(safe-area-inset-bottom,0px))]">
        {workspace.surfaces.length === 0 ? (
          <div className="p-10 text-center text-muted text-[13px] flex flex-col items-center justify-center gap-3">
            <p>No tabs open in this workspace.</p>
            {onCreateSurface && (
              <button
                type="button"
                onClick={() => setShowNewModal(true)}
                className="h-11 px-4 rounded-xl bg-accent hover:bg-accent-strong text-bg text-[14px] font-medium inline-flex items-center gap-1.5 transition-colors"
              >
                <Plus className="w-4 h-4" />
                <span>Open first tab</span>
              </button>
            )}
          </div>
        ) : (
          workspace.surfaces.map((surf) => {
            const title = displaySurfaceTitle(surf.title);
            const agentName = surf.agent && agentDisplayName(surf.agent.agent_kind);
            // Say only what the title does not already say.
            const detail = [
              agentName === title ? null : agentName,
              surf.selected ? "Open on your computer" : null,
              surf.agent ? null : surf.tty,
            ]
              .filter(Boolean)
              .join(" · ");

            return (
              <Pressable
                key={surf.id || surf.ref}
                onPress={() => onSelectSurface(surf)}
                className="flex items-center justify-between pl-4 pr-1.5 py-1.5 min-h-[56px] hover:bg-surface/60 active:bg-surface cursor-pointer transition-colors"
              >
                <div className="flex items-center gap-2.5 min-w-0 flex-1 pr-2">
                  <SurfaceGlyph surface={surf} size={20} />

                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-1.5 min-w-0">
                      <h2 className="text-[14.5px] font-medium text-fg truncate">{title}</h2>
                      <UnreadCountBadge count={surf.unread_count} size="sm" />
                    </div>
                    {detail && <p className="text-[12.5px] text-dim truncate">{detail}</p>}
                  </div>
                  <AgentStatus status={surf.agent?.status} showIdle={Boolean(surf.agent)} />
                </div>

                <div className="flex items-center gap-0.5 shrink-0 relative">
                  {(onRenameSurface || onCloseSurface) && (
                    <button
                      type="button"
                      onClick={(event) => {
                        event.stopPropagation();
                        setMenuFor((cur) =>
                          cur === (surf.id || surf.ref) ? null : surf.id || surf.ref,
                        );
                      }}
                      className="w-10 h-11 rounded-lg text-dim hover:text-fg hover:bg-raised flex items-center justify-center transition-colors"
                      title="Tab actions"
                      aria-label="Tab actions"
                      aria-expanded={menuFor === (surf.id || surf.ref)}
                    >
                      <MoreVertical className="w-4 h-4" />
                    </button>
                  )}
                  {menuFor === (surf.id || surf.ref) && (
                    <>
                      <div
                        className="fixed inset-0 z-40"
                        onClick={(event) => {
                          event.stopPropagation();
                          setMenuFor(null);
                        }}
                      />
                      <div className="absolute right-2 top-11 z-50 w-44 rounded-xl bg-raised border border-line-strong shadow-2xl py-1 overflow-hidden">
                        {onRenameSurface && (
                          <button
                            type="button"
                            onClick={(event) => {
                              event.stopPropagation();
                              setMenuFor(null);
                              setSurfaceToRename(surf);
                            }}
                            className="w-full min-h-[44px] px-3.5 flex items-center gap-3 text-[14px] font-medium text-fg-soft hover:text-fg hover:bg-line-strong"
                          >
                            <Pencil className="w-3.5 h-3.5 text-muted" />
                            <span>Rename</span>
                          </button>
                        )}
                        {onCloseSurface && (
                          <button
                            type="button"
                            onClick={(event) => {
                              event.stopPropagation();
                              setMenuFor(null);
                              setSurfaceToClose(surf);
                            }}
                            className="w-full min-h-[44px] px-3.5 flex items-center gap-3 text-[14px] font-medium text-status-err hover:bg-status-err/10"
                          >
                            <X className="w-3.5 h-3.5" />
                            <span>Close tab</span>
                          </button>
                        )}
                      </div>
                    </>
                  )}
                </div>
              </Pressable>
            );
          })
        )}
      </div>

      {onCreateSurface && (
        <NewSurfaceModal
          isOpen={showNewModal}
          workspaceId={workspace.id}
          workspaceTitle={workspace.title}
          onClose={() => setShowNewModal(false)}
          onCreate={onCreateSurface}
        />
      )}

      {surfaceToRename && onRenameSurface && (
        <RenameSurfaceModal
          isOpen={Boolean(surfaceToRename)}
          currentTitle={surfaceToRename.title}
          onClose={() => setSurfaceToRename(null)}
          onRename={handleConfirmRename}
        />
      )}

      {showChanges && (
        <Suspense fallback={null}>
          <LazyChangesPanel
            workspaceId={workspace.id}
            workspaceTitle={workspace.title}
            onClose={() => setShowChanges(false)}
          />
        </Suspense>
      )}

      {surfaceToClose && (
        <CloseSurfaceDialog
          isOpen={Boolean(surfaceToClose)}
          surfaceTitle={surfaceToClose.title}
          onClose={() => setSurfaceToClose(null)}
          onConfirm={handleConfirmClose}
        />
      )}
    </div>
  );
}
