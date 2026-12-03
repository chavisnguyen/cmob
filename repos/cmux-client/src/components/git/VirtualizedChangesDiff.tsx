import { useEffect, type RefObject } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { classifyDiffLine, type DiffLineKind } from "./diffLines";

const LINE_CLASS: Record<DiffLineKind, string> = {
  add: "bg-status-ok/10 text-status-ok",
  del: "bg-status-err/10 text-status-err",
  hunk: "text-muted bg-sidebar",
  meta: "text-dim",
  context: "text-fg-soft",
};

const DIFF_LINE_HEIGHT_PX = 20;

export function VirtualizedChangesDiff({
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
