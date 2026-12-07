import { useCallback, useEffect, useRef, useState } from "react";
import { AlertCircle, ChevronDown, RefreshCw, TextSelect } from "lucide-react";
import type { TerminalReplayPayload } from "../../protocol/rpc";
import { useTerminalController } from "../../state/useTerminalController";
import { TerminalAccessoryBar } from "./TerminalAccessoryBar";
import { TerminalToolbar } from "./TerminalToolbar";
import { loadTerminalEngine } from "./terminalEngine";
import { useWtermInstance } from "./useWtermInstance";
import { useXtermInstance } from "./useXtermInstance";

// Chosen once per page load, so the hook below is the same on every render.
const TERMINAL_ENGINE = loadTerminalEngine();
const useTerminalInstance = TERMINAL_ENGINE === "wterm" ? useWtermInstance : useXtermInstance;
const IS_WTERM = TERMINAL_ENGINE === "wterm";

interface RawTerminalViewProps {
  surfaceId: string;
  surfaceTitle: string;
  tty?: string;
  isDesktop?: boolean;
}

export function RawTerminalView({
  surfaceId,
  surfaceTitle,
  tty,
  isDesktop = false,
}: RawTerminalViewProps) {
  const [engineReady, setEngineReady] = useState(false);
  const measureGridBridgeRef = useRef<() => { cols: number; rows: number } | null>(() => null);
  const applyReplayBridgeRef = useRef<(payload: TerminalReplayPayload | undefined) => void>(
    () => {},
  );
  const resetFpBridgeRef = useRef<() => void>(() => {});
  const getAppCursorBridgeRef = useRef<() => boolean>(() => false);

  const measureMobileGridBridge = useCallback(() => measureGridBridgeRef.current(), []);
  const handleReplayPayloadBridge = useCallback(
    (payload: TerminalReplayPayload | undefined) => applyReplayBridgeRef.current(payload),
    [],
  );
  const handleResetFingerprintBridge = useCallback(() => resetFpBridgeRef.current(), []);
  const getApplicationCursorKeysModeBridge = useCallback(() => getAppCursorBridgeRef.current(), []);

  const controller = useTerminalController({
    surfaceId,
    isDesktop,
    engineReady,
    measureMobileGrid: measureMobileGridBridge,
    onReplayPayload: handleReplayPayloadBridge,
    onResetFingerprint: handleResetFingerprintBridge,
    getApplicationCursorKeysMode: getApplicationCursorKeysModeBridge,
  });
  const { syncViewportToGateway } = controller;
  // Stable: an inline callback tore down and rebuilt the viewport ResizeObserver on every render.
  const syncMobileViewport = useCallback(
    () => void syncViewportToGateway("mobile"),
    [syncViewportToGateway],
  );

  const {
    viewportRef,
    surfaceHostRef,
    engineReady: instanceEngineReady,
    engineError,
    gridDims,
    showScrollBottomPill,
    selectionHold,
    releaseSelectionHold,
    fitScale,
    userScale,
    panOffset,
    measureMobileGrid,
    applyReplayPayload,
    resetLastAppliedKey,
    enableAutoScroll,
    getApplicationCursorKeysMode,
    recomputeDesktopTransform,
    resetDesktopZoom,
    scrollToBottom,
    focusTerminal,
    dismissKeyboard,
    handleTouchStart,
    handleTouchMove,
    handleTouchEnd,
  } = useTerminalInstance({
    surfaceId,
    viewportMode: controller.viewportMode,
    viewportModeRef: controller.viewportModeRef,
    ctrlLatchRef: controller.ctrlLatchRef,
    altLatchRef: controller.altLatchRef,
    consumeLatches: controller.consumeLatches,
    onSendBytes: controller.sendTerminalBytes,
    onSendPaste: controller.sendTerminalPaste,
    onSendScroll: controller.sendTerminalScroll,
    onSyncMobileViewport: syncMobileViewport,
  });

  useEffect(() => {
    measureGridBridgeRef.current = measureMobileGrid;
    applyReplayBridgeRef.current = applyReplayPayload;
    resetFpBridgeRef.current = resetLastAppliedKey;
    getAppCursorBridgeRef.current = getApplicationCursorKeysMode;
    setEngineReady(instanceEngineReady);
  }, [
    measureMobileGrid,
    applyReplayPayload,
    resetLastAppliedKey,
    getApplicationCursorKeysMode,
    instanceEngineReady,
  ]);

  const terminalError = engineError ?? controller.error;

  const handleToggleMode = async () => {
    resetDesktopZoom();
    await controller.handleToggleViewportMode();
    recomputeDesktopTransform();
  };

  const handlePasteClipboard = async () => {
    try {
      let text = "";
      if (navigator.clipboard?.readText) {
        text = await navigator.clipboard.readText();
      }
      if (!text) {
        const prompted = window.prompt("Paste text into terminal:");
        if (prompted !== null) text = prompted;
      }
      if (text) await controller.sendTerminalPaste(text);
    } catch {
      const prompted = window.prompt("Paste text into terminal:");
      if (prompted) await controller.sendTerminalPaste(prompted);
    }
  };

  const totalScale = controller.viewportMode === "desktop" ? fitScale * userScale : 1;

  const statusToolbar = (
    <TerminalToolbar
      connState={controller.connState}
      subscribed={controller.subscribed}
      gridDims={gridDims}
      tty={tty}
      viewportMode={controller.viewportMode}
      userScale={userScale}
      showKeyBar={controller.showKeyBar}
      isRefreshing={controller.isRefreshing}
      bottomBar={isDesktop}
      onResetZoom={resetDesktopZoom}
      onToggleKeyBar={() => controller.setShowKeyBar((v) => !v)}
      onToggleViewportMode={() => void handleToggleMode()}
      onRefresh={() => void controller.handleManualRefresh()}
    />
  );

  return (
    <div
      className={`flex flex-col h-full bg-bg text-fg font-mono overflow-hidden ${
        IS_WTERM ? "select-text" : "select-none"
      }`}
      aria-label={surfaceTitle}
    >
      {!isDesktop && statusToolbar}

      <div
        ref={viewportRef}
        onClick={focusTerminal}
        onTouchStart={handleTouchStart}
        onTouchMove={handleTouchMove}
        onTouchEnd={handleTouchEnd}
        className={`flex-1 relative min-h-0 bg-bg overflow-hidden ${
          isDesktop
            ? "select-text"
            : IS_WTERM && controller.viewportMode === "mobile"
              ? ""
              : "touch-none"
        }`}
      >
        <div
          ref={surfaceHostRef}
          style={
            controller.viewportMode === "desktop"
              ? {
                  transform: `translate(${panOffset.x}px, ${panOffset.y}px) scale(${totalScale})`,
                  transformOrigin: "top left",
                }
              : undefined
          }
          className={
            controller.viewportMode === "mobile"
              ? `w-full h-full ${IS_WTERM ? "cmux-wterm-host" : "cmux-xterm-host"}`
              : `inline-block min-w-full min-h-full ${IS_WTERM ? "cmux-wterm-host" : "cmux-xterm-host"}`
          }
        />

        {terminalError && (
          <div
            role="alert"
            onTouchStart={(event) => event.stopPropagation()}
            onTouchEnd={(event) => event.stopPropagation()}
            onPointerDown={(event) => event.stopPropagation()}
            onClick={(event) => event.stopPropagation()}
            className="absolute top-2 left-3 right-3 z-20 flex items-center justify-between gap-2 rounded-lg bg-surface/95 border border-status-err/50 px-3 py-2 text-[12px] font-sans text-fg shadow-lg"
          >
            <span className="flex items-center gap-2 min-w-0">
              <AlertCircle className="w-4 h-4 shrink-0 text-status-err" />
              <span className="truncate">{terminalError}</span>
            </span>
            <button
              type="button"
              onClick={() => void controller.handleManualRefresh()}
              className="shrink-0 inline-flex items-center gap-1 rounded px-2 py-1 text-[11.5px] font-medium bg-raised hover:bg-line-strong text-fg"
            >
              <RefreshCw className="w-3 h-3" />
              <span>Retry</span>
            </button>
          </div>
        )}

        {controller.pasteNotice && (
          <div className="absolute top-2 right-3 px-2 py-0.5 rounded bg-surface border border-line-strong text-fg text-[11px] font-sans font-medium shadow">
            {controller.pasteNotice}
          </div>
        )}

        {selectionHold && (
          <button
            type="button"
            onTouchStart={(event) => event.stopPropagation()}
            onTouchEnd={(event) => event.stopPropagation()}
            onPointerDown={(event) => event.stopPropagation()}
            onClick={(event) => {
              event.stopPropagation();
              releaseSelectionHold();
            }}
            className="absolute top-2 left-1/2 -translate-x-1/2 h-7 px-3 flex items-center gap-1.5 rounded-full bg-surface text-fg text-[11.5px] font-medium shadow-lg border border-line-strong z-10 font-sans"
          >
            <TextSelect className="w-3.5 h-3.5" />
            <span>Live updates paused · tap to resume</span>
          </button>
        )}

        {showScrollBottomPill && (
          <button
            type="button"
            onTouchStart={(event) => event.stopPropagation()}
            onTouchEnd={(event) => event.stopPropagation()}
            onPointerDown={(event) => event.stopPropagation()}
            onClick={(event) => {
              event.stopPropagation();
              scrollToBottom();
            }}
            className="absolute bottom-3 right-3 h-8 px-3 flex items-center gap-1 rounded-full bg-surface hover:bg-raised text-fg text-[12px] font-medium shadow-lg border border-line-strong transition-all z-10 font-sans"
          >
            <ChevronDown className="w-3.5 h-3.5" />
            <span>Bottom</span>
          </button>
        )}
      </div>

      {controller.showKeyBar && (
        <TerminalAccessoryBar
          ctrlLatch={controller.ctrlLatch}
          altLatch={controller.altLatch}
          activeKey={controller.activeKey}
          onPasteClipboard={() => void handlePasteClipboard()}
          onCtrlTap={controller.handleCtrlTap}
          onAltTap={controller.handleAltTap}
          onKeyPress={(item) => {
            enableAutoScroll();
            void controller.handleKeyPress(item);
          }}
          onDismissKeyboard={dismissKeyboard}
        />
      )}

      {isDesktop && statusToolbar}
    </div>
  );
}
