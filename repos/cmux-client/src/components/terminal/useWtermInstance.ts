import { useCallback, useEffect, useRef, useState } from "react";
import type { WTerm } from "@wterm/dom";
import {
  accumulateWheelLines,
  applyStickyModifiersToText,
  computeRenderGridFingerprint,
  normalizeWheelDeltaPx,
  type StickyModifierLatch,
  type TerminalViewportMode,
} from "../../domain/terminalState";
import type { RenderGridData, TerminalReplayPayload } from "../../protocol/rpc";
import { convertRenderGridToAnsi, type TerminalGridModes } from "./renderGridToAnsi";
import type { TerminalHandle } from "./terminalHandle";
import { useTerminalViewportGestures } from "./useTerminalViewportGestures";

const FIXED_FONT_SIZE = 12;
const LINE_HEIGHT = 1.25;
const TERMINAL_FONT_FAMILY =
  '"JetBrains Mono", "SF Mono", Menlo, Monaco, Consolas, "Liberation Mono", monospace';
const PALETTE_KEYS = [
  "black",
  "red",
  "green",
  "yellow",
  "blue",
  "magenta",
  "cyan",
  "white",
  "brightBlack",
  "brightRed",
  "brightGreen",
  "brightYellow",
  "brightBlue",
  "brightMagenta",
  "brightCyan",
  "brightWhite",
] as const;

/** True when the document selection is a non-empty range that starts inside `host`. */
function hasSelectionInside(host: HTMLElement): boolean {
  const selection = document.getSelection();
  if (!selection || selection.isCollapsed || !selection.anchorNode) return false;
  return host.contains(selection.anchorNode);
}

/**
 * wterm pins the element height to the initial row count once (`_lockHeight` at init, autoResize
 * off) and never updates it on `resize()`, so a bigger grid would scroll inside a short box with
 * blank space below. Re-pin it to `rows` after every resize.
 */
function lockElementHeight(el: HTMLElement, rows: number): void {
  const style = getComputedStyle(el);
  const rowHeight = parseFloat(style.getPropertyValue("--term-row-height")) || 17;
  const padding = (parseFloat(style.paddingTop) || 0) + (parseFloat(style.paddingBottom) || 0);
  el.style.height = `${rows * rowHeight + padding}px`;
}

function scrollElementTo(el: HTMLElement, top: number): void {
  el.scrollTop = top;
}

/** wterm publishes the cell size it measured itself as `--term-cell-width/--term-row-height`. */
function readPublishedCell(el: HTMLElement): { cellWidth: number; cellHeight: number } | null {
  const style = getComputedStyle(el);
  const width = parseFloat(style.getPropertyValue("--term-cell-width"));
  const height = parseFloat(style.getPropertyValue("--term-row-height"));
  return width > 0 && height > 0 ? { cellWidth: width, cellHeight: height } : null;
}

function measureCell(el: HTMLElement): { cellWidth: number; cellHeight: number } {
  const published = readPublishedCell(el);
  if (published) return published;
  const probe = document.createElement("span");
  probe.textContent = "M".repeat(20);
  probe.style.cssText =
    "position:absolute;visibility:hidden;white-space:pre;pointer-events:none;left:-9999px;top:0";
  el.appendChild(probe);
  const width = probe.getBoundingClientRect().width / 20;
  probe.remove();

  let height = el.querySelector<HTMLElement>(".term-row")?.getBoundingClientRect().height ?? 0;
  if (height <= 0) {
    const rowProbe = document.createElement("div");
    rowProbe.className = "term-row";
    rowProbe.style.cssText =
      "position:absolute;visibility:hidden;pointer-events:none;left:-9999px;top:0";
    rowProbe.textContent = "W";
    el.appendChild(rowProbe);
    height = rowProbe.getBoundingClientRect().height;
    rowProbe.remove();
  }
  if (!Number.isFinite(width) || !Number.isFinite(height) || width <= 0 || height <= 0) {
    throw new Error(`Failed to measure wterm cell metrics (${width}x${height})`);
  }
  return { cellWidth: width, cellHeight: height };
}

/**
 * wterm (DOM text + libghostty core) twin of `useXtermInstance`: same inputs and return shape, so
 * `RawTerminalView` can switch engines. DOM text makes native touch selection/copy possible; since
 * any write clears a selection, incoming frames are held while the user has one.
 */
export function useWtermInstance({
  surfaceId,
  viewportMode,
  viewportModeRef,
  ctrlLatchRef,
  altLatchRef,
  consumeLatches,
  onSendBytes,
  onSendPaste,
  onSendScroll,
  onSyncMobileViewport,
}: {
  surfaceId: string;
  viewportMode: TerminalViewportMode;
  viewportModeRef: React.RefObject<TerminalViewportMode>;
  ctrlLatchRef: React.RefObject<StickyModifierLatch>;
  altLatchRef: React.RefObject<StickyModifierLatch>;
  consumeLatches: () => void;
  onSendBytes: (bytes: string) => Promise<void>;
  onSendPaste: (text: string) => Promise<void>;
  onSendScroll: (deltaLines: number) => Promise<void>;
  onSyncMobileViewport: () => void;
}) {
  const [gridDims, setGridDims] = useState<{ cols: number; rows: number }>({ cols: 80, rows: 24 });
  const [showScrollBottomPill, setShowScrollBottomPill] = useState(false);
  const [selectionHold, setSelectionHold] = useState(false);
  const [engineReady, setEngineReady] = useState(false);
  const [engineError, setEngineError] = useState<string | null>(null);

  const viewportRef = useRef<HTMLDivElement | null>(null);
  const surfaceHostRef = useRef<HTMLDivElement | null>(null);
  const termRef = useRef<WTerm | null>(null);
  const handleRef = useRef<TerminalHandle | null>(null);
  const modesRef = useRef<TerminalGridModes>({
    altScreen: false,
    applicationCursorKeysMode: false,
    bracketedPasteMode: false,
    mouseTrackingMode: "none",
    sgrMouseMode: false,
    sgrMousePixelsMode: false,
  });
  const lastAppliedKeyRef = useRef("");
  const lastThemeKeyRef = useRef("");
  const wheelAccPxRef = useRef(0);
  const holdRef = useRef(false);
  const pendingPayloadRef = useRef<TerminalReplayPayload | undefined>(undefined);
  const applyRef = useRef<(payload: TerminalReplayPayload | undefined) => void>(() => {});
  const cellCacheRef = useRef<{ cellWidth: number; cellHeight: number } | null>(null);
  const syncViewportRef = useRef(onSyncMobileViewport);
  useEffect(() => {
    syncViewportRef.current = onSyncMobileViewport;
  }, [onSyncMobileViewport]);

  const gestures = useTerminalViewportGestures({
    viewportRef,
    termRef: handleRef,
    modesRef,
    viewportMode,
    viewportModeRef,
    onSendScroll,
    onSyncMobileViewport,
  });
  const { recomputeDesktopTransform } = gestures;

  const applyReplayPayload = useCallback(
    (payload: TerminalReplayPayload | undefined) => {
      if (!payload) return;
      if (payload.surface_id && payload.surface_id !== surfaceId) return;
      if (!payload.render_grid) return;
      const term = termRef.current;
      // Engine still loading, or the user is selecting text: keep only the newest frame.
      if (!term || holdRef.current) {
        pendingPayloadRef.current = payload;
        return;
      }

      const grid: RenderGridData = payload.render_grid;
      const frameKey = computeRenderGridFingerprint(grid, payload);
      if (frameKey === lastAppliedKeyRef.current) return;
      lastAppliedKeyRef.current = frameKey;

      const converted = convertRenderGridToAnsi(grid);
      modesRef.current = converted.modes;
      const themeKey = `${converted.theme.foreground ?? ""}:${converted.theme.background ?? ""}:${converted.theme.cursor ?? ""}`;
      if (themeKey !== lastThemeKeyRef.current) {
        lastThemeKeyRef.current = themeKey;
        const style = term.element.style;
        const theme = converted.theme as Record<string, string | undefined>;
        if (theme.foreground) style.setProperty("--term-fg", theme.foreground);
        if (theme.background) style.setProperty("--term-bg", theme.background);
        if (theme.cursor) style.setProperty("--term-cursor", theme.cursor);
        PALETTE_KEYS.forEach((key, index) => {
          const value = theme[key];
          if (value) style.setProperty(`--term-color-${index}`, value);
        });
      }

      if (term.cols !== converted.columns || term.rows !== converted.rows) {
        term.resize(converted.columns, converted.rows);
      }
      lockElementHeight(term.element, converted.rows);
      setGridDims((prev) =>
        prev.cols === converted.columns && prev.rows === converted.rows
          ? prev
          : { cols: converted.columns, rows: converted.rows },
      );

      term.write(converted.ansiPayload);
      if (converted.modes.altScreen) setShowScrollBottomPill(false);
      requestAnimationFrame(() => recomputeDesktopTransform(converted.columns));
    },
    [surfaceId, recomputeDesktopTransform],
  );

  useEffect(() => {
    applyRef.current = applyReplayPayload;
  }, [applyReplayPayload]);

  useEffect(() => {
    const host = surfaceHostRef.current;
    if (!host) return;
    lastAppliedKeyRef.current = "";
    lastThemeKeyRef.current = "";
    wheelAccPxRef.current = 0;
    holdRef.current = false;
    cellCacheRef.current = null;
    setEngineReady(false);
    setEngineError(null);
    setSelectionHold(false);
    setShowScrollBottomPill(false);

    let disposed = false;
    let term: WTerm | null = null;
    const cleanups: Array<() => void> = [];

    const onPaste = (event: ClipboardEvent) => {
      const text = event.clipboardData?.getData("text/plain") ?? "";
      if (!text) return;
      event.preventDefault();
      event.stopPropagation();
      void onSendPaste(text);
    };
    host.addEventListener("paste", onPaste, { capture: true });
    cleanups.push(() => host.removeEventListener("paste", onPaste, { capture: true }));

    void (async () => {
      const [{ WTerm: WTermCtor }, { GhosttyCore }] = await Promise.all([
        import("@wterm/dom"),
        import("@wterm/ghostty"),
      ]);
      await import("./wtermStyles");
      const core = await GhosttyCore.load({ scrollbackLines: 2000 });
      if (disposed) {
        core.dispose();
        return;
      }

      const el = document.createElement("div");
      el.className = "w-full h-full";
      host.appendChild(el);
      el.style.setProperty("--term-font-family", TERMINAL_FONT_FAMILY);
      el.style.setProperty("--term-font-size", `${FIXED_FONT_SIZE}px`);
      el.style.setProperty("--term-line-height", String(LINE_HEIGHT));

      const instance = new WTermCtor(el, {
        core,
        cols: 80,
        rows: 24,
        autoResize: false,
        onData: (rawData) => {
          const bytes = applyStickyModifiersToText(
            rawData,
            ctrlLatchRef.current,
            altLatchRef.current,
          );
          consumeLatches();
          void onSendBytes(bytes);
        },
      });
      await instance.init();
      await document.fonts?.ready;
      if (disposed) {
        instance.destroy();
        return;
      }
      cellCacheRef.current = measureCell(instance.element);
      term = instance;

      const handle: TerminalHandle = {
        get cols() {
          return instance.cols;
        },
        focus: () => instance.element.focus({ preventScroll: true }),
        scrollLines: (lines) => {
          const metrics = cellCacheRef.current ?? measureCell(instance.element);
          scrollElementTo(
            instance.element,
            instance.element.scrollTop + lines * metrics.cellHeight,
          );
        },
        // Not cached: the font can finish loading after the first measurement.
        cellMetrics: () => {
          cellCacheRef.current = measureCell(instance.element);
          return cellCacheRef.current;
        },
        contentSize: () => ({
          screenWidth: instance.element.querySelector<HTMLElement>(".term-grid")?.offsetWidth ?? 0,
          scrollWidth: instance.element.scrollWidth,
          scrollHeight: instance.element.scrollHeight,
        }),
      };
      handleRef.current = handle;
      termRef.current = instance;
      setEngineReady(true);

      const onScroll = () => {
        if (modesRef.current.altScreen) {
          setShowScrollBottomPill(false);
          return;
        }
        const e = instance.element;
        const atBottom = e.scrollHeight - e.scrollTop - e.clientHeight < 5;
        setShowScrollBottomPill(!atBottom && e.scrollHeight > e.clientHeight + 5);
      };
      instance.element.addEventListener("scroll", onScroll, { passive: true });
      cleanups.push(() => instance.element.removeEventListener("scroll", onScroll));

      const onWheel = (event: WheelEvent) => {
        if (!modesRef.current.altScreen && modesRef.current.mouseTrackingMode === "none") return;
        const deltaPx = normalizeWheelDeltaPx(event.deltaY, event.deltaMode, 16);
        const { lines, remainderPx } = accumulateWheelLines(wheelAccPxRef.current, deltaPx, 16);
        wheelAccPxRef.current = remainderPx;
        event.preventDefault();
        event.stopPropagation();
        if (lines !== 0) void onSendScroll(lines);
      };
      host.addEventListener("wheel", onWheel, { capture: true, passive: false });
      cleanups.push(() => host.removeEventListener("wheel", onWheel, { capture: true }));

      // Any write clears a selection, so hold incoming frames while one exists.
      const onSelectionChange = () => {
        const active = hasSelectionInside(host);
        if (active === holdRef.current) return;
        holdRef.current = active;
        setSelectionHold(active);
        if (!active && pendingPayloadRef.current) {
          const pending = pendingPayloadRef.current;
          pendingPayloadRef.current = undefined;
          applyRef.current(pending);
        }
      };
      document.addEventListener("selectionchange", onSelectionChange);
      cleanups.push(() => document.removeEventListener("selectionchange", onSelectionChange));

      // Frames that arrived while the engine was loading.
      const pending = pendingPayloadRef.current;
      pendingPayloadRef.current = undefined;
      if (pending) applyRef.current(pending);
      const resync = () => {
        if (disposed) return;
        lockElementHeight(instance.element, instance.rows);
        syncViewportRef.current();
        recomputeDesktopTransform();
      };
      if (document.fonts?.addEventListener) {
        document.fonts.addEventListener("loadingdone", resync);
        cleanups.push(() => document.fonts?.removeEventListener("loadingdone", resync));
      }
    })().catch((error: unknown) => {
      if (disposed) return;
      const message = error instanceof Error ? error.message : String(error);
      console.error("wterm failed to start:", error);
      setEngineReady(false);
      setEngineError(`Failed to start terminal engine: ${message}`);
    });

    return () => {
      disposed = true;
      for (const cleanup of cleanups) cleanup();
      setEngineReady(false);
      termRef.current = null;
      handleRef.current = null;
      term?.destroy();
      host.replaceChildren();
    };
  }, [
    surfaceId,
    ctrlLatchRef,
    altLatchRef,
    consumeLatches,
    onSendBytes,
    onSendPaste,
    onSendScroll,
    recomputeDesktopTransform,
  ]);

  const scrollToBottom = useCallback(() => {
    const el = termRef.current?.element;
    if (el) scrollElementTo(el, el.scrollHeight);
    setShowScrollBottomPill(false);
  }, []);

  const focusTerminal = useCallback(() => {
    // Leave an active selection alone: tapping to place the caret would clear it.
    if (holdRef.current) return;
    termRef.current?.element.focus({ preventScroll: true });
  }, []);

  const dismissKeyboard = useCallback(() => {
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
  }, []);

  const releaseSelectionHold = useCallback(() => {
    termRef.current?.clearSelection();
    document.getSelection()?.removeAllRanges();
  }, []);

  const resetLastAppliedKey = useCallback(() => {
    lastAppliedKeyRef.current = "";
  }, []);

  const enableAutoScroll = useCallback(() => {
    // wterm follows output while the viewport is pinned to the bottom.
    const el = termRef.current?.element;
    if (el && !modesRef.current.altScreen) scrollElementTo(el, el.scrollHeight);
  }, []);

  const getApplicationCursorKeysMode = useCallback(
    () => modesRef.current.applicationCursorKeysMode,
    [],
  );

  // The browser scrolls and selects natively; only alt-screen/mouse apps and the scaled
  // "desktop" viewport need the custom touch handling.
  const needsCustomTouch = () =>
    viewportMode === "desktop" ||
    modesRef.current.altScreen ||
    modesRef.current.mouseTrackingMode !== "none";
  const handleTouchStart = (event: React.TouchEvent<HTMLDivElement>) => {
    if (needsCustomTouch()) gestures.handleTouchStart(event);
  };
  const handleTouchMove = (event: React.TouchEvent<HTMLDivElement>) => {
    if (needsCustomTouch()) gestures.handleTouchMove(event);
  };
  const handleTouchEnd = () => {
    if (needsCustomTouch()) gestures.handleTouchEnd();
  };

  return {
    viewportRef,
    surfaceHostRef,
    engineReady,
    engineError,
    gridDims,
    showScrollBottomPill,
    selectionHold,
    releaseSelectionHold,
    fitScale: gestures.fitScale,
    userScale: gestures.userScale,
    panOffset: gestures.panOffset,
    measureMobileGrid: gestures.measureMobileGrid,
    applyReplayPayload,
    resetLastAppliedKey,
    enableAutoScroll,
    getApplicationCursorKeysMode,
    recomputeDesktopTransform: gestures.recomputeDesktopTransform,
    resetDesktopZoom: gestures.resetDesktopZoom,
    scrollToBottom,
    focusTerminal,
    dismissKeyboard,
    handleTouchStart,
    handleTouchMove,
    handleTouchEnd,
  };
}
