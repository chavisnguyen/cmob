import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Check,
  ChevronLeft,
  Copy,
  FileCode2,
  FileText,
  Loader2,
  RefreshCw,
  WrapText,
  X,
} from "lucide-react";
import { ChatFileLinkContext } from "../chat/ChatFileLinkContext";
import { isMarkdownFilePath, resolveSiblingPath } from "../chat/mdPath";
import { NativeChatProse } from "../chat/NativeChatProse";
import type { FileReadResult } from "../../protocol/rpc";
import { readWorkspaceOrMarkdownFile } from "../../state/gatewayActions";
import { CodeFileBody } from "./CodeFileBody";

const POLL_MS = 4_000;

interface ViewerEntry {
  path: string | null;
  line?: number;
}

/**
 * Read-only viewer for a markdown, text, or workspace source file (the phone counterpart of
 * cmux's `cmux markdown open` panel plus code-file navigation from chat). Re-checks the file every
 * few seconds while visible and re-renders when it changes on disk.
 */
export function MarkdownFileViewer({
  workspaceId,
  initialPath,
  initialLine,
  surfaceId,
  sessionId,
  inline = false,
  onClose,
}: {
  workspaceId: string;
  sessionId?: string;
  initialPath?: string;
  initialLine?: number;
  surfaceId?: string;
  inline?: boolean;
  onClose?: () => void;
}) {
  // `null` = the markdown tab's own file; strings are links followed from inside a document.
  const [stack, setStack] = useState<ViewerEntry[]>([
    surfaceId ? { path: null } : { path: initialPath ?? "", line: initialLine },
  ]);
  const current = stack[stack.length - 1];
  const path = current.path;
  const [file, setFile] = useState<FileReadResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [rawMode, setRawMode] = useState(false);
  const [wrapLines, setWrapLines] = useState(false);
  const [copied, setCopied] = useState(false);
  const mtimeRef = useRef<number | null>(null);
  const inFlightRef = useRef(false);
  const scrollRef = useRef<HTMLDivElement>(null);

  const load = useCallback(
    async (opts: { reset: boolean }) => {
      if (inFlightRef.current) return;
      inFlightRef.current = true;
      try {
        const sinceMtimeMs = opts.reset ? null : mtimeRef.current;
        const res = await readWorkspaceOrMarkdownFile({
          surfaceId,
          workspaceId,
          sessionId,
          path: path ?? undefined,
          sinceMtimeMs,
        });
        mtimeRef.current = res.mtime_ms;
        setError(null);
        if (!res.unchanged) setFile(res);
      } catch (err) {
        setError(err instanceof Error ? err.message : "Could not open file.");
      } finally {
        inFlightRef.current = false;
        setLoading(false);
      }
    },
    [workspaceId, surfaceId, sessionId, path],
  );

  useEffect(() => {
    mtimeRef.current = null;
    setFile(null);
    setError(null);
    setLoading(true);
    setRawMode(false);
    void load({ reset: true });
    const timer = setInterval(() => {
      if (document.visibilityState === "visible") void load({ reset: false });
    }, POLL_MS);
    return () => clearInterval(timer);
  }, [load]);

  useEffect(() => {
    if (inline || !onClose) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose, inline]);

  // Links inside the document resolve relative to this file, not the workspace root.
  const openLinked = useMemo(
    () => (target: string, line?: number) =>
      setStack((s) => [
        ...s,
        { path: resolveSiblingPath(file?.path ?? s[s.length - 1]?.path ?? "", target), line },
      ]),
    [file?.path],
  );

  const shownPath = file?.path ?? path ?? "";
  const shownName = file?.name ?? shownPath.split("/").pop() ?? "";
  const isMarkdown = isMarkdownFilePath(shownName);
  const showCodeView = !isMarkdown || rawMode;

  const handleCopy = async () => {
    if (!file) return;
    try {
      await navigator.clipboard.writeText(file.content);
      setCopied(true);
      setTimeout(() => setCopied(false), 1800);
    } catch {
      // ignore
    }
  };

  const ambiguousMatches = useMemo(() => {
    if (!error || !error.startsWith("Multiple files named ")) return null;
    const paths = error
      .split("\n")
      .slice(1)
      .map((line) => (line.startsWith("- ") ? line.slice(2).trim() : ""))
      .filter(Boolean);
    return paths.length > 0 ? paths : null;
  }, [error]);

  const panel = (
    <>
      <header className="flex items-center gap-1 px-2 h-[44px] bg-sidebar border-b border-line shrink-0 pt-[env(safe-area-inset-top,0px)] box-content">
        {stack.length > 1 ? (
          <button
            type="button"
            onClick={() => setStack((s) => s.slice(0, -1))}
            className="w-8 h-8 rounded-md hover:bg-raised text-muted hover:text-fg flex items-center justify-center"
            aria-label="Back"
          >
            <ChevronLeft className="w-4 h-4" />
          </button>
        ) : isMarkdown ? (
          <FileText className="w-4 h-4 text-accent mx-2 shrink-0" />
        ) : (
          <FileCode2 className="w-4 h-4 text-accent mx-2 shrink-0" />
        )}
        <div className="min-w-0 flex-1">
          <div className="text-[13px] font-semibold text-fg truncate">{shownName || "File"}</div>
          <div className="text-[11px] text-dim font-mono truncate">
            {current.line ? `${shownPath}:${current.line}` : shownPath}
          </div>
        </div>
        {file && isMarkdown && (
          <button
            type="button"
            onClick={() => setRawMode((v) => !v)}
            className={`px-2 h-7 rounded-md text-[11px] font-medium transition-colors ${
              rawMode ? "bg-raised text-fg" : "text-muted hover:bg-raised hover:text-fg"
            }`}
            title={rawMode ? "Show rendered markdown" : "Show raw source"}
          >
            {rawMode ? "Preview" : "Raw"}
          </button>
        )}
        {file && showCodeView && (
          <button
            type="button"
            onClick={() => setWrapLines((v) => !v)}
            className={`w-8 h-8 rounded-md flex items-center justify-center transition-colors ${
              wrapLines ? "bg-raised text-fg" : "text-muted hover:bg-raised hover:text-fg"
            }`}
            title={wrapLines ? "Disable line wrap" : "Wrap lines"}
            aria-label="Toggle line wrap"
          >
            <WrapText className="w-3.5 h-3.5" />
          </button>
        )}
        {file && (
          <button
            type="button"
            onClick={() => void handleCopy()}
            className="w-8 h-8 rounded-md hover:bg-raised text-muted hover:text-fg flex items-center justify-center"
            title="Copy file content"
            aria-label="Copy file content"
          >
            {copied ? (
              <Check className="w-3.5 h-3.5 text-status-ok" />
            ) : (
              <Copy className="w-3.5 h-3.5" />
            )}
          </button>
        )}
        <button
          type="button"
          onClick={() => void load({ reset: true })}
          className="w-8 h-8 rounded-md hover:bg-raised text-muted hover:text-fg flex items-center justify-center"
          title="Reload"
          aria-label="Reload file"
        >
          <RefreshCw className={`w-3.5 h-3.5 ${loading ? "animate-spin" : ""}`} />
        </button>
        {!inline && onClose && (
          <button
            type="button"
            onClick={onClose}
            className="w-8 h-8 rounded-md hover:bg-raised text-muted hover:text-fg flex items-center justify-center"
            aria-label="Close"
          >
            <X className="w-4 h-4" />
          </button>
        )}
      </header>

      <div
        ref={scrollRef}
        className={`flex-1 min-h-0 overflow-auto scrollbar-sleek pb-[calc(1.5rem+env(safe-area-inset-bottom,0px))] ${
          showCodeView ? "bg-[#10100f]" : "px-4 py-4"
        }`}
      >
        {loading && !file && (
          <div className="flex items-center justify-center py-12 text-muted gap-2">
            <Loader2 className="w-4 h-4 animate-spin" />
            <span className="text-[12.5px]">Opening…</span>
          </div>
        )}
        {error && ambiguousMatches ? (
          <div className="m-4 space-y-2">
            <div className="rounded-lg bg-status-wait/10 border border-status-wait/25 px-3 py-2 text-[12.5px] text-status-wait">
              Multiple matching files found — pick one to open:
            </div>
            <div className="rounded-lg border border-line bg-surface divide-y divide-line overflow-hidden">
              {ambiguousMatches.map((candidate) => (
                <button
                  key={candidate}
                  type="button"
                  onClick={() =>
                    setStack((s) => [...s.slice(0, -1), { path: candidate, line: current.line }])
                  }
                  className="w-full text-left px-3 py-2 text-[12px] font-mono text-fg hover:bg-raised active:bg-raised flex items-center gap-2 transition-colors"
                >
                  <FileText className="w-3.5 h-3.5 text-accent shrink-0" />
                  <span className="truncate">{candidate}</span>
                </button>
              ))}
            </div>
          </div>
        ) : (
          error && (
            <div className="m-4 rounded-lg bg-status-err/10 border border-status-err/25 px-3 py-2 text-[12.5px] text-status-err">
              {error}
            </div>
          )
        )}
        {file && (
          <ChatFileLinkContext.Provider value={openLinked}>
            {file.truncated && (
              <div className="mx-3 mt-3 mb-2 rounded-lg bg-status-wait/10 border border-status-wait/25 px-3 py-2 text-[12px] text-status-wait">
                File is large — showing the first part only.
              </div>
            )}
            {showCodeView ? (
              <CodeFileBody
                content={file.content}
                highlightLine={current.line}
                wrap={wrapLines}
                scrollElementRef={scrollRef}
              />
            ) : (
              <NativeChatProse content={file.content} />
            )}
          </ChatFileLinkContext.Provider>
        )}
      </div>
    </>
  );

  if (inline) {
    return (
      <div
        role="document"
        aria-label="File viewer"
        className="flex flex-col flex-1 min-h-0 w-full bg-bg text-fg select-text overflow-hidden"
      >
        {panel}
      </div>
    );
  }

  return (
    <div
      className="fixed inset-0 z-50 flex flex-col lg:items-center lg:justify-center lg:p-6 bg-bg lg:bg-black/65 lg:backdrop-blur-[1px] text-fg select-text"
      onClick={onClose}
    >
      <div
        role="dialog"
        aria-label="File viewer"
        onClick={(e) => e.stopPropagation()}
        className="flex flex-col flex-1 min-h-0 w-full lg:flex-initial lg:max-w-3xl lg:h-[85vh] lg:rounded-xl lg:bg-bg lg:border lg:border-line-strong lg:shadow-2xl overflow-hidden"
      >
        {panel}
      </div>
    </div>
  );
}
