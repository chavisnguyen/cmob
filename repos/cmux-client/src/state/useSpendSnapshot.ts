import { useCallback, useEffect, useReducer, useRef, useState } from "react";
import { RPC_METHODS, type SpendPeriod, type SpendSnapshot } from "../protocol/rpc";
import { wsClient, type ConnectionState } from "../transport/wsClient";

const POLL_MS = 90_000;
/** Re-ask this soon when the gateway answered from a stale cache (codeburn takes a few seconds). */
const REFRESHING_RECHECK_MS = 4_000;

/** Last snapshot per host and period, so reopening Spend paints at once instead of a spinner. */
const lastSnapshots = new Map<string, SpendSnapshot>();

export interface UseSpendSnapshotResult {
  snapshot: SpendSnapshot | null;
  loading: boolean;
  refreshing: boolean;
  error: string | null;
  unsupported: boolean;
  refresh: () => Promise<void>;
}

/**
 * Fetches `codeburn`-backed day/month spend for the selected period. Polls only while `enabled`
 * and the page is visible; results are cached per host and period so reopening or switching tabs is instant.
 */
export function useSpendSnapshot({
  enabled,
  connState,
  hostKey,
  period,
}: {
  enabled: boolean;
  connState: ConnectionState;
  hostKey: string;
  period: SpendPeriod;
}): UseSpendSnapshotResult {
  const cacheKey = `${hostKey}|${period}`;
  const [, rerender] = useReducer((n: number) => n + 1, 0);
  const snapshot = lastSnapshots.get(cacheKey) ?? null;
  const [loading, setLoading] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [unsupported, setUnsupported] = useState(false);
  const inFlightRef = useRef<Set<string>>(new Set());
  const hostRef = useRef(hostKey);

  useEffect(() => {
    hostRef.current = hostKey;
    setError(null);
    setUnsupported(false);
  }, [hostKey]);

  const fetchSpend = useCallback(
    async (forceRefresh: boolean) => {
      if (wsClient.getState() !== "connected" || inFlightRef.current.has(cacheKey)) return;
      const startedFor = hostRef.current;
      inFlightRef.current.add(cacheKey);
      if (forceRefresh) setRefreshing(true);
      else if (!lastSnapshots.has(cacheKey)) setLoading(true);
      setError(null);
      try {
        const res = await wsClient.call<SpendSnapshot>(
          RPC_METHODS.USAGE_SPEND,
          { period, refresh: forceRefresh },
          { timeoutMs: 60_000 },
        );
        if (hostRef.current !== startedFor) return;
        lastSnapshots.set(cacheKey, res);
        rerender();
        setUnsupported(false);
      } catch (err) {
        const msg = err instanceof Error ? err.message : "Could not load spend.";
        if (msg.toLowerCase().includes("method not found") || msg.includes("-32601")) {
          setUnsupported(true);
        } else {
          setError(msg);
        }
      } finally {
        inFlightRef.current.delete(cacheKey);
        setLoading(false);
        setRefreshing(false);
      }
    },
    [period, cacheKey],
  );

  useEffect(() => {
    if (!enabled || connState !== "connected") return;
    void fetchSpend(false);
    const timer = setInterval(() => {
      if (typeof document === "undefined" || document.visibilityState === "visible") {
        void fetchSpend(false);
      }
    }, POLL_MS);
    return () => clearInterval(timer);
  }, [enabled, connState, hostKey, fetchSpend]);

  // Stale answer: pick up the fresh numbers shortly instead of waiting for the next poll.
  useEffect(() => {
    if (!enabled || connState !== "connected" || !snapshot?.refreshing) return;
    const timer = setTimeout(() => void fetchSpend(false), REFRESHING_RECHECK_MS);
    return () => clearTimeout(timer);
  }, [snapshot, enabled, connState, fetchSpend]);

  const refresh = useCallback(async () => {
    await fetchSpend(true);
  }, [fetchSpend]);

  return {
    snapshot,
    loading,
    refreshing: refreshing || snapshot?.refreshing === true,
    error,
    unsupported,
    refresh,
  };
}
