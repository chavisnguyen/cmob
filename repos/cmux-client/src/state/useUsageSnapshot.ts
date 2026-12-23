import { createContext, useCallback, useEffect, useRef, useState } from "react";
import { RPC_METHODS, type UsageSnapshot } from "../protocol/rpc";
import { wsClient, type ConnectionState } from "../transport/wsClient";

const DEFAULT_POLL_MS = 45_000;
const TICK_MS = 30_000;
/** Re-ask this soon when the gateway answered from a stale cache (its `agy` probe takes ~3.5 s). */
const REFRESHING_RECHECK_MS = 4_000;

/** Latest quota snapshot for the active host, read by the chat composer's 5h / 7d readout. */
export const UsageSnapshotContext = createContext<UsageSnapshot | null>(null);

/** Last snapshot per host, so reopening the Usage view paints at once instead of a spinner. */
const lastSnapshotByHost = new Map<string, UsageSnapshot>();

export interface UseUsageSnapshotResult {
  snapshot: UsageSnapshot | null;
  loading: boolean;
  refreshing: boolean;
  error: string | null;
  unsupported: boolean;
  now: number;
  refresh: () => Promise<void>;
}

/**
 * Fetches and polls real-time provider quota usage only while `enabled` and the tab is visible,
 * matching Orca's background-budget guard (`service-polling.ts:56-69`).
 */
export function useUsageSnapshot({
  enabled,
  connState,
  hostKey,
  pollMs = DEFAULT_POLL_MS,
  trackAgeTick = false,
}: {
  enabled: boolean;
  connState: ConnectionState;
  hostKey: string;
  pollMs?: number;
  trackAgeTick?: boolean;
}): UseUsageSnapshotResult {
  const [snapshot, setSnapshot] = useState<UsageSnapshot | null>(
    () => lastSnapshotByHost.get(hostKey) ?? null,
  );
  const [loading, setLoading] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [unsupported, setUnsupported] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  const inFlightRef = useRef(false);
  const snapshotRef = useRef<UsageSnapshot | null>(snapshot);
  const hostKeyRef = useRef(hostKey);

  useEffect(() => {
    hostKeyRef.current = hostKey;
    const cached = lastSnapshotByHost.get(hostKey) ?? null;
    snapshotRef.current = cached;
    setSnapshot(cached);
    setError(null);
    setUnsupported(false);
  }, [hostKey]);

  const fetchUsage = useCallback(
    async (forceRefresh: boolean) => {
      if (wsClient.getState() !== "connected" || inFlightRef.current) return;
      inFlightRef.current = true;
      if (forceRefresh) setRefreshing(true);
      else if (snapshotRef.current === null) setLoading(true);
      setError((prev) => (prev === null ? prev : null));
      try {
        const res = await wsClient.call<UsageSnapshot>(
          RPC_METHODS.USAGE_GET,
          { refresh: forceRefresh },
          { timeoutMs: 30_000 },
        );
        snapshotRef.current = res;
        setSnapshot(res);
        lastSnapshotByHost.set(hostKeyRef.current, res);
        setUnsupported(false);
        if (trackAgeTick) setNow(Date.now());
      } catch (err) {
        const msg = err instanceof Error ? err.message : "Could not load usage.";
        if (msg.toLowerCase().includes("method not found") || msg.includes("-32601")) {
          setUnsupported(true);
        } else {
          setError(msg);
        }
      } finally {
        inFlightRef.current = false;
        setLoading(false);
        setRefreshing(false);
      }
    },
    [trackAgeTick],
  );

  // The gateway answered from a stale cache and is refreshing: pick up the fresh numbers shortly
  // instead of waiting for the next 45 s poll.
  useEffect(() => {
    if (!enabled || connState !== "connected" || !snapshot?.refreshing) return;
    const timer = setTimeout(() => void fetchUsage(false), REFRESHING_RECHECK_MS);
    return () => clearTimeout(timer);
  }, [snapshot, enabled, connState, fetchUsage]);

  useEffect(() => {
    if (!enabled || connState !== "connected") return;
    void fetchUsage(false);

    const pollTimer = setInterval(() => {
      if (typeof document === "undefined" || document.visibilityState === "visible") {
        void fetchUsage(false);
      }
    }, pollMs);

    const tickTimer = trackAgeTick
      ? setInterval(() => {
          if (typeof document === "undefined" || document.visibilityState === "visible") {
            setNow(Date.now());
          }
        }, TICK_MS)
      : null;

    const onVisibility = () => {
      if (document.visibilityState === "visible") {
        if (trackAgeTick) setNow(Date.now());
        void fetchUsage(false);
      }
    };
    if (typeof document !== "undefined") {
      document.addEventListener("visibilitychange", onVisibility);
    }

    return () => {
      clearInterval(pollTimer);
      if (tickTimer) clearInterval(tickTimer);
      if (typeof document !== "undefined") {
        document.removeEventListener("visibilitychange", onVisibility);
      }
    };
  }, [enabled, connState, hostKey, pollMs, trackAgeTick, fetchUsage]);

  const refresh = useCallback(async () => {
    await fetchUsage(true);
  }, [fetchUsage]);

  return { snapshot, loading, refreshing, error, unsupported, now, refresh };
}
