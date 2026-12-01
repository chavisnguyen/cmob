import { useCallback, useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  ChevronLeft,
  GitBranch,
  Loader2,
  Minus,
  Plus,
  RefreshCw,
  RotateCcw,
  Search,
  WrapText,
  X,
} from "lucide-react";
import { RPC_METHODS, type FileReadResult } from "../../protocol/rpc";
import { wsClient } from "../../transport/wsClient";
import { CodeFileBody } from "../files/CodeFileBody";
import { classifyDiffLine, diffStat, statusLabel, type DiffLineKind } from "./diffLines";

interface GitFile {
  path: string;
  index: string;
  worktree: string;
  orig_path?: string;
}
interface GitStatus {
  branch?: string;
  upstream?: string;
  ahead: number;
  behind: number;
  files: GitFile[];
}
interface DiffResult {
  diff: string;
  truncated: boolean;
}

type StatusFilter = "all" | "staged" | "unstaged";
type DetailTab = "diff" | "file";
type GitWriteOp = "stage" | "unstage" | "discard";

const LINE_CLASS: Record<DiffLineKind, string> = {
  add: "bg-status-ok/10 text-status-ok",
  del: "bg-status-err/10 text-status-err",
  hunk: "text-muted bg-sidebar",
  meta: "text-dim",
  context: "text-fg-soft",
};

const DIFF_LINE_HEIGHT_PX = 20;

function isStaged(f: GitFile): boolean {
  return f.index !== " " && f.index !== "?";
}

function isUnstaged(f: GitFile): boolean {
  return (f.worktree !== " " && f.worktree !== "?") || (f.index === "?" && f.worktree === "?");
}

function VirtualizedChangesDiff({
  lines,
  truncated,
  scrollElementRef,
}: {
  lines: string[];
  truncated: boolean;
  scrollElementRef: RefObject<HTMLDivElement | null>;
}) {
  // oxlint-disable-next-line react/incompatible-library
  const virtualizer = useVirtualizer({
    count: lines.length,
    getScrollElement: () => scrollElementRef.current,
    estimateSize: () => DIFF_LINE_HEIGHT_PX,
    overscan: 20,
    scrollMargin: 8,
  });

  useEffect(() => {
    if (scrollElementRef.current) {
      scrollElementRef.current.scrollTop = 0;
    }
  }, [lines, scrollElementRef]);

  const virtualItems = virtualizer.getVirtualItems();
  const totalHeight = virtualizer.getTotalSize();
  const first = virtualItems[0];
  const last = virtualItems[virtualItems.length - 1];
  const topSpacer = first ? Math.max(0, first.start - 8) : 0;
  const bottomSpacer = last ? Math.max(0, totalHeight - (last.end - 8)) : 0;

  return (
    <pre className="text-[12px] leading-[20px] font-mono min-w-max pb-6 pt-2">
      {topSpacer > 0 && (
        <div aria-hidden="true" style={{ height: topSpacer, overflowAnchor: "none" }} />
      )}
      {virtualItems.map((item) => {
        const line = lines[item.index] ?? "";
        return (
          <div
            key={item.key}
            className={`h-[20px] px-3 whitespace-pre ${LINE_CLASS[classifyDiffLine(line)]}`}
          >
            {line || " "}
          </div>
        );
      })}
      {bottomSpacer > 0 && (
        <div aria-hidden="true" style={{ height: bottomSpacer, overflowAnchor: "none" }} />
      )}
      {truncated && (
        <div className="px-3 py-2 text-status-wait">Diff truncated (too large for the client).</div>
      )}
    </pre>
  );
}

export function ChangesPanel({
  workspaceId,
  workspaceTitle,
  onClose,
}: {
  workspaceId: string;
  workspaceTitle: string;
  onClose: () => void;
}) {
  const [status, setStatus] = useState<GitStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<StatusFilter>("all");
  const [open, setOpen] = useState<{ file: GitFile; staged: boolean } | null>(null);
  const [detailTab, setDetailTab] = useState<DetailTab>("diff");
  const [wrapFile, setWrapFile] = useState(false);
  const [diff, setDiff] = useState<DiffResult | null>(null);
  const [diffLoading, setDiffLoading] = useState(false);
  const [diffError, setDiffError] = useState<string | null>(null);
  const [fileView, setFileView] = useState<FileReadResult | null>(null);
  const [fileLoading, setFileLoading] = useState(false);
  const [fileError, setFileError] = useState<string | null>(null);
  const [busyPath, setBusyPath] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [confirmDiscardPath, setConfirmDiscardPath] = useState<string | null>(null);
  const [reloadNonce, setReloadNonce] = useState(0);
  const loadSeq = useRef(0);

  const load = useCallback(async () => {
    const seq = (loadSeq.current += 1);
    setLoading(true);
    setError(null);
    try {
      const resp = await wsClient.call<{ status: GitStatus }>(RPC_METHODS.GIT_STATUS, {
        workspace_id: workspaceId,
      });
      if (seq === loadSeq.current) {
        setStatus(resp.status);
        setOpen((prev) => {
          if (!prev) return null;
          const next = resp.status.files.find((f) => f.path === prev.file.path);
          if (!next) return null;
          if (prev.staged && isStaged(next)) return { file: next, staged: true };
          if (!prev.staged && isUnstaged(next)) return { file: next, staged: false };
          return isStaged(next)
            ? { file: next, staged: true }
            : isUnstaged(next)
              ? { file: next, staged: false }
              : null;
        });
      }
    } catch (err) {
      if (seq !== loadSeq.current) return;
      setStatus(null);
      setError(err instanceof Error ? err.message : "Could not read git status.");
    } finally {
      if (seq === loadSeq.current) setLoading(false);
    }
  }, [workspaceId]);

  useEffect(() => {
    setOpen(null);
    setQuery("");
    setFilter("all");
    setConfirmDiscardPath(null);
    setActionError(null);
    void load();
  }, [load]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose]);

  useEffect(() => {
    if (!open || detailTab !== "diff") {
      if (!open) setDiff(null);
      return;
    }
    let cancelled = false;
    setDiffLoading(true);
    setDiff(null);
    setDiffError(null);
    wsClient
      .call<DiffResult>(RPC_METHODS.GIT_DIFF, {
        workspace_id: workspaceId,
        path: open.file.path,
        staged: open.staged,
      })
      .then((r) => !cancelled && setDiff(r))
      .catch(
        (err) =>
          !cancelled && setDiffError(err instanceof Error ? err.message : "Could not read diff."),
      )
      .finally(() => !cancelled && setDiffLoading(false));
    return () => {
      cancelled = true;
    };
  }, [open, detailTab, workspaceId, reloadNonce]);

  useEffect(() => {
    if (!open || detailTab !== "file") {
      if (!open) setFileView(null);
      return;
    }
    let cancelled = false;
    setFileLoading(true);
    setFileView(null);
    setFileError(null);
    wsClient
      .call<FileReadResult>(RPC_METHODS.FILE_READ, {
        workspace_id: workspaceId,
        path: open.file.path,
      })
      .then((r) => !cancelled && setFileView(r))
      .catch(
        (err) =>
          !cancelled && setFileError(err instanceof Error ? err.message : "Could not read file."),
      )
      .finally(() => !cancelled && setFileLoading(false));
    return () => {
      cancelled = true;
    };
  }, [open, detailTab, workspaceId, reloadNonce]);

  const runGitAction = useCallback(
    async (op: GitWriteOp, file: GitFile) => {
      if (busyPath) return;
      setBusyPath(file.path);
      setActionError(null);
      setConfirmDiscardPath(null);
      const method =
        op === "stage"
          ? RPC_METHODS.GIT_STAGE
          : op === "unstage"
            ? RPC_METHODS.GIT_UNSTAGE
            : RPC_METHODS.GIT_DISCARD;
      try {
        const resp = await wsClient.call<{ status: GitStatus }>(method, {
          workspace_id: workspaceId,
          path: file.path,
        });
        setStatus(resp.status);
        setOpen((prev) => {
          if (!prev || prev.file.path !== file.path) return prev;
          const next = resp.status.files.find((f) => f.path === file.path);
          if (!next) return null;
          if (op === "stage" && isStaged(next)) return { file: next, staged: true };
          if (op === "unstage" && isUnstaged(next)) return { file: next, staged: false };
          if (prev.staged && isStaged(next)) return { file: next, staged: true };
          if (!prev.staged && isUnstaged(next)) return { file: next, staged: false };
          return isStaged(next)
            ? { file: next, staged: true }
            : isUnstaged(next)
              ? { file: next, staged: false }
              : null;
        });
        setReloadNonce((n) => n + 1);
      } catch (err) {
        setActionError(err instanceof Error ? err.message : `Git ${op} failed.`);
      } finally {
        setBusyPath(null);
      }
    },
    [busyPath, workspaceId],
  );

  const counts = useMemo(() => {
    const files = status?.files ?? [];
    return {
      all: files.length,
      staged: files.filter(isStaged).length,
      unstaged: files.filter(isUnstaged).length,
    };
  }, [status]);

  const filteredFiles = useMemo(() => {
    const files = status?.files ?? [];
    const q = query.trim().toLowerCase();
    return files.filter((f) => {
      if (filter === "staged" && !isStaged(f)) return false;
      if (filter === "unstaged" && !isUnstaged(f)) return false;
      if (!q) return true;
      return f.path.toLowerCase().includes(q) || Boolean(f.orig_path?.toLowerCase().includes(q));
    });
  }, [status, query, filter]);

  const diffScrollRef = useRef<HTMLDivElement>(null);
  const stat = useMemo(() => (diff ? diffStat(diff.diff) : null), [diff]);
  const diffLines = useMemo(() => (diff ? diff.diff.split("\n") : []), [diff]);

  return (
    <div
      className="fixed inset-0 z-50 flex flex-col lg:items-center lg:justify-center lg:p-6 bg-bg lg:bg-black/65 lg:backdrop-blur-[1px] text-fg select-text"
      onClick={onClose}
    >
      <div
        role="dialog"
        aria-label="Git changes"
        onClick={(e) => e.stopPropagation()}
        className="flex flex-col flex-1 min-h-0 w-full lg:flex-initial lg:w-full lg:max-w-5xl lg:h-[82vh] lg:rounded-xl lg:bg-bg lg:border lg:border-line-strong lg:shadow-2xl overflow-hidden"
      >
        <header className="flex items-center gap-2 px-3 pt-[calc(0.5rem+env(safe-area-inset-top,0px))] lg:pt-2 pb-2 bg-sidebar border-b border-line shrink-0">
          <button
            type="button"
            onClick={() => (open ? setOpen(null) : onClose())}
            className="w-8 h-8 rounded-md hover:bg-raised flex items-center justify-center lg:hidden"
            aria-label="Back"
          >
            <ChevronLeft className="w-4 h-4" />
          </button>
          <div className="min-w-0 flex-1">
            <div className="text-[13.5px] font-semibold truncate">
              <span className="lg:hidden">{open ? open.file.path : "Changes"}</span>
              <span className="hidden lg:inline">Changes{open ? ` · ${open.file.path}` : ""}</span>
            </div>
            <div className="text-[11.5px] text-dim font-mono truncate flex items-center gap-1">
              {open ? (
                <span>
                  {detailTab === "diff"
                    ? `${open.staged ? "Staged" : "Unstaged"}${stat ? ` · +${stat.added} −${stat.removed}` : ""}`
                    : fileView
                      ? `${fileView.size.toLocaleString()} B`
                      : "File preview"}
                </span>
              ) : (
                <>
                  <GitBranch className="w-3 h-3" />
                  <span>
                    {status?.branch ?? workspaceTitle}
                    {status && (status.ahead > 0 || status.behind > 0)
                      ? ` · ↑${status.ahead} ↓${status.behind}`
                      : ""}
                  </span>
                </>
              )}
            </div>
          </div>

          {open && (
            <div className="flex items-center gap-1 shrink-0">
              <div className="flex items-center rounded-md bg-bg border border-line p-0.5 text-[11px] font-medium">
                <button
                  type="button"
                  onClick={() => setDetailTab("diff")}
                  className={`px-2 py-0.5 rounded transition-colors ${
                    detailTab === "diff" ? "bg-raised text-fg" : "text-muted hover:text-fg"
                  }`}
                >
                  Diff
                </button>
                <button
                  type="button"
                  onClick={() => setDetailTab("file")}
                  className={`px-2 py-0.5 rounded transition-colors ${
                    detailTab === "file" ? "bg-raised text-fg" : "text-muted hover:text-fg"
                  }`}
                >
                  File
                </button>
              </div>
              {detailTab === "file" && (
                <button
                  type="button"
                  onClick={() => setWrapFile((v) => !v)}
                  className={`w-7 h-7 rounded-md flex items-center justify-center transition-colors ${
                    wrapFile ? "bg-raised text-fg" : "text-muted hover:bg-raised hover:text-fg"
                  }`}
                  title={wrapFile ? "Disable line wrap" : "Wrap lines"}
                  aria-label="Toggle line wrap"
                >
                  <WrapText className="w-3.5 h-3.5" />
                </button>
              )}
              {open.staged ? (
                <button
                  type="button"
                  disabled={busyPath === open.file.path}
                  onClick={() => void runGitAction("unstage", open.file)}
                  className="h-7 px-2 rounded-md bg-raised hover:bg-line-strong text-[11px] font-medium text-fg-soft disabled:opacity-50 inline-flex items-center gap-1"
                  title="Unstage file"
                >
                  <Minus className="w-3 h-3" />
                  <span className="hidden sm:inline">Unstage</span>
                </button>
              ) : (
                <button
                  type="button"
                  disabled={busyPath === open.file.path}
                  onClick={() => void runGitAction("stage", open.file)}
                  className="h-7 px-2 rounded-md bg-status-ok/15 hover:bg-status-ok/25 text-[11px] font-medium text-status-ok disabled:opacity-50 inline-flex items-center gap-1"
                  title="Stage file"
                >
                  <Plus className="w-3 h-3" />
                  <span className="hidden sm:inline">Stage</span>
                </button>
              )}
            </div>
          )}

          <button
            type="button"
            onClick={() => void load()}
            className={`w-7 h-7 rounded-md hover:bg-raised text-muted hover:text-fg items-center justify-center ${
              open ? "hidden lg:flex" : "flex"
            }`}
            aria-label="Refresh"
          >
            {loading ? (
              <Loader2 className="w-3.5 h-3.5 animate-spin" />
            ) : (
              <RefreshCw className="w-3.5 h-3.5" />
            )}
          </button>
          <button
            type="button"
            onClick={onClose}
            className="hidden lg:flex w-7 h-7 rounded-md hover:bg-raised items-center justify-center text-muted hover:text-fg"
            aria-label="Close"
          >
            <X className="w-4 h-4" />
          </button>
        </header>

        {actionError && (
          <div className="px-3 py-1.5 bg-status-err/10 border-b border-status-err/25 text-[12px] text-status-err flex items-center justify-between gap-2 shrink-0">
            <span className="truncate">{actionError}</span>
            <button
              type="button"
              onClick={() => setActionError(null)}
              className="text-muted hover:text-fg shrink-0"
              aria-label="Dismiss error"
            >
              <X className="w-3.5 h-3.5" />
            </button>
          </div>
        )}

        <div className="flex-1 min-h-0 flex flex-col lg:flex-row overflow-hidden">
          <div
            className={`${
              open ? "hidden lg:flex" : "flex"
            } flex-col flex-1 lg:flex-none lg:w-80 lg:shrink-0 bg-sidebar lg:border-r lg:border-line min-h-0`}
          >
            {status && status.files.length > 0 && (
              <div className="p-2.5 border-b border-line space-y-2 shrink-0">
                <div className="relative flex items-center">
                  <Search className="w-3.5 h-3.5 text-dim absolute left-2.5 pointer-events-none" />
                  <input
                    type="text"
                    value={query}
                    onChange={(e) => setQuery(e.target.value)}
                    placeholder="Filter files…"
                    className="w-full h-7 pl-7 pr-7 rounded-md bg-bg border border-line text-[12px] text-fg placeholder:text-dim focus:outline-none focus:border-line-strong"
                  />
                  {query && (
                    <button
                      type="button"
                      onClick={() => setQuery("")}
                      className="absolute right-1.5 w-5 h-5 rounded hover:bg-raised text-dim hover:text-fg flex items-center justify-center"
                      aria-label="Clear filter"
                    >
                      <X className="w-3 h-3" />
                    </button>
                  )}
                </div>
                <div className="flex items-center gap-1 text-[11px]">
                  {(
                    [
                      ["all", `All (${counts.all})`],
                      ["staged", `Staged (${counts.staged})`],
                      ["unstaged", `Unstaged (${counts.unstaged})`],
                    ] as const
                  ).map(([key, label]) => (
                    <button
                      key={key}
                      type="button"
                      onClick={() => setFilter(key)}
                      className={`px-2 py-0.5 rounded font-medium transition-colors ${
                        filter === key
                          ? "bg-raised text-fg"
                          : "text-muted hover:text-fg hover:bg-raised/50"
                      }`}
                    >
                      {label}
                    </button>
                  ))}
                </div>
              </div>
            )}

            <div className="flex-1 min-h-0 overflow-y-auto divide-y divide-line">
              {error && <p className="m-4 text-[12.5px] text-status-wait">{error}</p>}

              {status && status.files.length === 0 && !error && (
                <p className="m-6 text-center text-[13px] text-muted">Working tree clean.</p>
              )}

              {status && status.files.length > 0 && filteredFiles.length === 0 && (
                <p className="m-6 text-center text-[12.5px] text-muted">No matching files.</p>
              )}

              {filteredFiles.map((f) => {
                const isSelected = open?.file.path === f.path;
                const staged = isStaged(f);
                const unstaged = isUnstaged(f);
                const isBusy = busyPath === f.path;
                const confirmingDiscard = confirmDiscardPath === f.path;

                return (
                  <div
                    key={f.path}
                    className={`px-3.5 py-2.5 transition-colors ${isSelected ? "bg-raised/60" : ""}`}
                  >
                    <div className="text-[12.5px] font-mono text-fg break-all">{f.path}</div>
                    {f.orig_path && (
                      <div className="text-[11px] text-dim break-all">from {f.orig_path}</div>
                    )}
                    <div className="mt-1.5 flex items-center justify-between gap-2">
                      <div className="flex flex-wrap gap-1.5 min-w-0">
                        {staged && (
                          <button
                            type="button"
                            onClick={() => {
                              setOpen({ file: f, staged: true });
                            }}
                            className={`h-6 px-2 rounded text-[11px] font-medium ${
                              open?.file.path === f.path && open.staged
                                ? "bg-status-ok/25 text-status-ok ring-1 ring-status-ok/50"
                                : "bg-status-ok/10 text-status-ok hover:bg-status-ok/20"
                            }`}
                          >
                            Staged · {statusLabel(f.index)}
                          </button>
                        )}
                        {unstaged && (
                          <button
                            type="button"
                            onClick={() => {
                              setOpen({ file: f, staged: false });
                            }}
                            className={`h-6 px-2 rounded text-[11px] font-medium ${
                              open?.file.path === f.path && !open.staged
                                ? "bg-fg text-bg"
                                : "bg-raised text-fg-soft hover:bg-line-strong"
                            }`}
                          >
                            {f.index === "?"
                              ? "Untracked"
                              : `Unstaged · ${statusLabel(f.worktree)}`}
                          </button>
                        )}
                      </div>

                      <div className="flex items-center gap-1 shrink-0">
                        {confirmingDiscard ? (
                          <>
                            <button
                              type="button"
                              disabled={isBusy}
                              onClick={() => void runGitAction("discard", f)}
                              className="h-6 px-2 rounded text-[11px] font-medium bg-status-err/20 text-status-err hover:bg-status-err/30 disabled:opacity-50"
                            >
                              Discard?
                            </button>
                            <button
                              type="button"
                              disabled={isBusy}
                              onClick={() => setConfirmDiscardPath(null)}
                              className="h-6 px-1.5 rounded text-[11px] text-muted hover:text-fg hover:bg-raised"
                            >
                              Cancel
                            </button>
                          </>
                        ) : (
                          <>
                            {unstaged && (
                              <>
                                <button
                                  type="button"
                                  disabled={isBusy}
                                  onClick={() => void runGitAction("stage", f)}
                                  className="w-6 h-6 rounded hover:bg-status-ok/20 text-status-ok flex items-center justify-center disabled:opacity-40"
                                  title="Stage changes"
                                  aria-label={`Stage ${f.path}`}
                                >
                                  {isBusy ? (
                                    <Loader2 className="w-3.5 h-3.5 animate-spin" />
                                  ) : (
                                    <Plus className="w-3.5 h-3.5" />
                                  )}
                                </button>
                                <button
                                  type="button"
                                  disabled={isBusy}
                                  onClick={() => setConfirmDiscardPath(f.path)}
                                  className="w-6 h-6 rounded hover:bg-status-err/20 text-muted hover:text-status-err flex items-center justify-center disabled:opacity-40"
                                  title="Discard unstaged changes"
                                  aria-label={`Discard ${f.path}`}
                                >
                                  <RotateCcw className="w-3 h-3" />
                                </button>
                              </>
                            )}
                            {staged && (
                              <button
                                type="button"
                                disabled={isBusy}
                                onClick={() => void runGitAction("unstage", f)}
                                className="w-6 h-6 rounded hover:bg-raised text-muted hover:text-fg flex items-center justify-center disabled:opacity-40"
                                title="Unstage changes"
                                aria-label={`Unstage ${f.path}`}
                              >
                                <Minus className="w-3.5 h-3.5" />
                              </button>
                            )}
                          </>
                        )}
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          </div>

          <div
            ref={diffScrollRef}
            className={`${open ? "block" : "hidden lg:block"} flex-1 overflow-auto bg-[#10100f]`}
          >
            {!open && (
              <div className="h-full flex items-center justify-center p-6 text-[12.5px] text-dim">
                Select a file on the left to inspect its diff.
              </div>
            )}
            {open && detailTab === "diff" && diffError && (
              <p className="m-4 text-[12.5px] text-status-wait">{diffError}</p>
            )}
            {open && detailTab === "diff" && diffLoading && (
              <div className="p-6 flex justify-center">
                <Loader2 className="w-4 h-4 animate-spin text-muted" />
              </div>
            )}
            {open && detailTab === "diff" && diff && (
              <VirtualizedChangesDiff
                lines={diffLines}
                truncated={diff.truncated}
                scrollElementRef={diffScrollRef}
              />
            )}

            {open && detailTab === "file" && fileError && (
              <p className="m-4 text-[12.5px] text-status-wait">{fileError}</p>
            )}
            {open && detailTab === "file" && fileLoading && (
              <div className="p-6 flex justify-center">
                <Loader2 className="w-4 h-4 animate-spin text-muted" />
              </div>
            )}
            {open && detailTab === "file" && fileView && (
              <>
                {fileView.truncated && (
                  <div className="mx-3 mt-3 rounded-lg bg-status-wait/10 border border-status-wait/25 px-3 py-2 text-[12px] text-status-wait">
                    File is large — showing the first part only.
                  </div>
                )}
                <CodeFileBody
                  content={fileView.content}
                  wrap={wrapFile}
                  scrollElementRef={diffScrollRef}
                />
              </>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
