import { useCallback, useEffect, useRef, useState } from "react";
import { getOrCreateTerminalClientId, type TerminalViewportMode } from "../domain/terminalState";
import { RPC_EVENTS, RPC_METHODS, type TerminalReplayPayload } from "../protocol/rpc";
import { wsClient, type ConnectionState } from "../transport/wsClient";

function formatError(err: unknown, fallback: string): string {
  if (err instanceof Error && err.message.trim()) return err.message.trim();
  if (typeof err === "string" && err.trim()) return err.trim();
  return fallback;
}

export function useTerminalSubscription({
  connState,
  surfaceId,
  engineReady,
  getViewportMode,
  measureMobileGrid,
  onReplayPayload,
}: {
  connState: ConnectionState;
  surfaceId: string;
  engineReady: boolean;
  getViewportMode: () => TerminalViewportMode;
  measureMobileGrid: () => { cols: number; rows: number } | null;
  onReplayPayload: (payload: TerminalReplayPayload | undefined) => void;
}) {
  const [subscribed, setSubscribed] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const clientIdRef = useRef<string>(getOrCreateTerminalClientId());
  const lastSentViewportRef = useRef("");
  const inFlightReplayRef = useRef(false);
  const isMountedRef = useRef(true);
  const mountedEndpointRef = useRef(wsClient.getEndpoint());
  const pendingMobileSubscribeRef = useRef(false);
  const startMobileSubscribeRef = useRef<
    ((dims: { cols: number; rows: number }) => Promise<void>) | null
  >(null);

  const syncViewportToGateway = useCallback(
    async (targetMode: TerminalViewportMode, force = false) => {
      if (
        !isMountedRef.current ||
        !surfaceId ||
        !engineReady ||
        wsClient.getState() !== "connected" ||
        wsClient.getEndpoint() !== mountedEndpointRef.current
      ) {
        return;
      }
      if (force) lastSentViewportRef.current = "";
      if (targetMode === "desktop") {
        if (!force && lastSentViewportRef.current === "desktop") return;
        try {
          await wsClient.call(RPC_METHODS.TERMINAL_VIEWPORT, {
            surface_id: surfaceId,
            client_id: clientIdRef.current,
            mode: "desktop",
            clear: true,
          });
          if (!isMountedRef.current) return;
          lastSentViewportRef.current = "desktop";
          setError(null);
        } catch (err) {
          lastSentViewportRef.current = "";
          if (isMountedRef.current) setError(formatError(err, "Failed to set desktop viewport"));
        }
        return;
      }

      let dims: { cols: number; rows: number } | null = null;
      try {
        dims = measureMobileGrid();
      } catch (err) {
        if (isMountedRef.current) {
          setError(formatError(err, "Failed to measure mobile terminal viewport"));
        }
        return;
      }
      if (!dims) return;

      if (pendingMobileSubscribeRef.current && startMobileSubscribeRef.current) {
        pendingMobileSubscribeRef.current = false;
        await startMobileSubscribeRef.current(dims);
        return;
      }

      const sig = `mobile:${dims.cols}x${dims.rows}`;
      if (!force && lastSentViewportRef.current === sig) return;

      try {
        await wsClient.call(RPC_METHODS.TERMINAL_VIEWPORT, {
          surface_id: surfaceId,
          client_id: clientIdRef.current,
          mode: "mobile",
          columns: dims.cols,
          rows: dims.rows,
        });
        if (!isMountedRef.current) return;
        lastSentViewportRef.current = sig;
        setError(null);
      } catch (err) {
        lastSentViewportRef.current = "";
        if (isMountedRef.current) setError(formatError(err, "Failed to resize mobile viewport"));
      }
    },
    [surfaceId, engineReady, measureMobileGrid],
  );

  const fetchReplay = useCallback(async () => {
    if (
      !surfaceId ||
      !engineReady ||
      wsClient.getState() !== "connected" ||
      inFlightReplayRef.current
    ) {
      return;
    }
    inFlightReplayRef.current = true;
    try {
      let params: Record<string, unknown> = {
        surface_id: surfaceId,
        max_scrollback_rows: 500,
      };
      if (getViewportMode() === "mobile") {
        const dims = measureMobileGrid();
        if (!dims) {
          throw new Error("Terminal viewport has no layout size");
        }
        params = {
          ...params,
          columns: dims.cols,
          rows: dims.rows,
          viewport_columns: dims.cols,
          viewport_rows: dims.rows,
          client_id: clientIdRef.current,
        };
      }
      const res = await wsClient.call<TerminalReplayPayload>(RPC_METHODS.TERMINAL_REPLAY, params);
      if (!isMountedRef.current) return;
      if (res?.error) {
        setError(res.error);
        return;
      }
      setError(null);
      onReplayPayload(res);
    } catch (err) {
      if (isMountedRef.current) setError(formatError(err, "Failed to refresh terminal"));
    } finally {
      inFlightReplayRef.current = false;
    }
  }, [surfaceId, engineReady, getViewportMode, measureMobileGrid, onReplayPayload]);

  // Subscribe once the terminal engine is initialized and mobile viewport metrics are measurable.
  useEffect(() => {
    isMountedRef.current = true;
    const mountedEndpoint = wsClient.getEndpoint();
    mountedEndpointRef.current = mountedEndpoint;
    lastSentViewportRef.current = "";
    pendingMobileSubscribeRef.current = false;
    startMobileSubscribeRef.current = null;

    if (connState !== "connected" || !surfaceId || !engineReady) {
      setSubscribed(false);
      return;
    }

    setError(null);
    const controller = new AbortController();
    let layoutTimer: ReturnType<typeof setTimeout> | null = null;
    let didSendSubscribe = false;

    const offEvent = wsClient.onEvent((eventName, data) => {
      if (eventName !== RPC_EVENTS.TERMINAL_UPDATE) return;
      const payload = data as TerminalReplayPayload | undefined;
      if (!payload || (payload.surface_id && payload.surface_id !== surfaceId)) return;
      if (payload.error) {
        setError(payload.error);
        return;
      }
      setError(null);
      onReplayPayload(payload);
    });

    const subscribeNow = async (
      mode: TerminalViewportMode,
      mobileDims: { cols: number; rows: number } | null,
    ) => {
      if (controller.signal.aborted || didSendSubscribe) return;
      didSendSubscribe = true;
      if (layoutTimer) {
        clearTimeout(layoutTimer);
        layoutTimer = null;
      }
      try {
        await wsClient.call(RPC_METHODS.TERMINAL_SUBSCRIBE, {
          surface_id: surfaceId,
          client_id: clientIdRef.current,
          mode,
          columns: mode === "mobile" ? mobileDims?.cols : undefined,
          rows: mode === "mobile" ? mobileDims?.rows : undefined,
          max_scrollback_rows: 500,
        });
        if (controller.signal.aborted) return;
        lastSentViewportRef.current =
          mode === "mobile" && mobileDims
            ? `mobile:${mobileDims.cols}x${mobileDims.rows}`
            : mode === "desktop"
              ? "desktop"
              : "";
        setSubscribed(true);
        setError(null);
      } catch (err) {
        if (controller.signal.aborted) return;
        didSendSubscribe = false;
        lastSentViewportRef.current = "";
        setSubscribed(false);
        setError(formatError(err, "Failed to subscribe to terminal"));
      }
    };

    const initialMode = getViewportMode();
    if (initialMode === "mobile") {
      startMobileSubscribeRef.current = (dims) => subscribeNow("mobile", dims);
      let initialDims: { cols: number; rows: number } | null = null;
      try {
        initialDims = measureMobileGrid();
      } catch (err) {
        setError(formatError(err, "Failed to measure mobile terminal viewport"));
      }
      if (initialDims) {
        void subscribeNow("mobile", initialDims);
      } else {
        // Container layout is not non-zero yet; wait for ResizeObserver instead of using 45x24.
        pendingMobileSubscribeRef.current = true;
        layoutTimer = setTimeout(() => {
          if (!controller.signal.aborted && pendingMobileSubscribeRef.current) {
            setError("Terminal viewport failed to lay out with non-zero dimensions");
          }
        }, 2000);
      }
    } else {
      void subscribeNow("desktop", null);
    }

    const clientId = clientIdRef.current;
    return () => {
      isMountedRef.current = false;
      pendingMobileSubscribeRef.current = false;
      startMobileSubscribeRef.current = null;
      if (layoutTimer) clearTimeout(layoutTimer);
      controller.abort();
      offEvent();
      setSubscribed(false);
      if (wsClient.getState() === "connected" && wsClient.getEndpoint() === mountedEndpoint) {
        if (getViewportMode() === "mobile") {
          void wsClient
            .call(RPC_METHODS.TERMINAL_VIEWPORT, {
              surface_id: surfaceId,
              client_id: clientId,
              mode: "desktop",
              clear: true,
            })
            .catch(() => {});
        }
        void wsClient
          .call(RPC_METHODS.TERMINAL_UNSUBSCRIBE, { surface_id: surfaceId })
          .catch(() => {});
      }
    };
  }, [connState, surfaceId, engineReady, getViewportMode, measureMobileGrid, onReplayPayload]);

  return {
    subscribed,
    error,
    setError,
    isMountedRef,
    syncViewportToGateway,
    fetchReplay,
  };
}
