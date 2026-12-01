import { useEffect, useMemo, useRef, type RefObject } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";

const LINE_HEIGHT_PX = 20;

interface CodeFileBodyProps {
  content: string;
  highlightLine?: number;
  wrap?: boolean;
  scrollElementRef?: RefObject<HTMLDivElement | null>;
}

function VirtualizedCodeLines({
  lines,
  highlightLine,
  scrollElementRef,
}: {
  lines: string[];
  highlightLine?: number;
  scrollElementRef: RefObject<HTMLDivElement | null>;
}) {
  // oxlint-disable-next-line react/incompatible-library
  const virtualizer = useVirtualizer({
    count: lines.length,
    getScrollElement: () => scrollElementRef.current,
    estimateSize: () => LINE_HEIGHT_PX,
    overscan: 25,
    scrollMargin: 8,
  });

  useEffect(() => {
    if (highlightLine && highlightLine > 0 && highlightLine <= lines.length) {
      virtualizer.scrollToIndex(highlightLine - 1, { align: "center" });
    }
  }, [highlightLine, lines.length, virtualizer]);

  const items = virtualizer.getVirtualItems();
  const totalHeight = virtualizer.getTotalSize();
  const first = items[0];
  const last = items[items.length - 1];
  const topSpacer = first ? Math.max(0, first.start - 8) : 0;
  const bottomSpacer = last ? Math.max(0, totalHeight - (last.end - 8)) : 0;
  const gutterDigits = String(lines.length).length;

  return (
    <div className="font-mono text-[12px] leading-[20px] min-w-max py-2">
      {topSpacer > 0 && (
        <div aria-hidden="true" style={{ height: topSpacer, overflowAnchor: "none" }} />
      )}
      {items.map((item) => {
        const lineNo = item.index + 1;
        const active = highlightLine === lineNo;
        return (
          <div
            key={item.key}
            className={`flex h-[20px] px-3 whitespace-pre ${
              active ? "bg-accent/15 text-fg" : "text-fg-soft"
            }`}
          >
            <span
              className="select-none shrink-0 pr-3 text-right text-dim/70 tabular-nums"
              style={{ minWidth: `${gutterDigits + 1}ch` }}
            >
              {lineNo}
            </span>
            <span>{lines[item.index] || " "}</span>
          </div>
        );
      })}
      {bottomSpacer > 0 && (
        <div aria-hidden="true" style={{ height: bottomSpacer, overflowAnchor: "none" }} />
      )}
    </div>
  );
}

/**
 * Line-numbered source/text viewer shared by `MarkdownFileViewer` and `ChangesPanel`.
 * Uses virtualization when unwrapped and a scroll container ref is available so large files stay
 * responsive on mobile devices.
 */
export function CodeFileBody({
  content,
  highlightLine,
  wrap = false,
  scrollElementRef,
}: CodeFileBodyProps) {
  const lines = useMemo(() => content.split("\n"), [content]);
  const activeRowRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (wrap && highlightLine && activeRowRef.current) {
      activeRowRef.current.scrollIntoView({ block: "center" });
    }
  }, [wrap, highlightLine, content]);

  if (!wrap && scrollElementRef) {
    return (
      <VirtualizedCodeLines
        lines={lines}
        highlightLine={highlightLine}
        scrollElementRef={scrollElementRef}
      />
    );
  }

  const gutterDigits = String(lines.length).length;
  return (
    <div className="font-mono text-[12px] leading-[20px] py-2">
      {lines.map((line, idx) => {
        const lineNo = idx + 1;
        const active = highlightLine === lineNo;
        return (
          <div
            key={lineNo}
            ref={active ? activeRowRef : undefined}
            className={`flex px-3 ${
              wrap ? "whitespace-pre-wrap break-words" : "whitespace-pre min-w-max"
            } ${active ? "bg-accent/15 text-fg" : "text-fg-soft"}`}
          >
            <span
              className="select-none shrink-0 pr-3 text-right text-dim/70 tabular-nums"
              style={{ minWidth: `${gutterDigits + 1}ch` }}
            >
              {lineNo}
            </span>
            <span className="min-w-0 flex-1">{line || " "}</span>
          </div>
        );
      })}
    </div>
  );
}
