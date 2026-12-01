import { useEffect } from "react";

export interface ViewportSnapshot {
  innerHeight: number;
  visualHeight?: number;
  visualOffsetTop?: number;
}

export interface AppViewportMetrics {
  heightPx: number;
  topPx: number;
}

const SETTLE_DELAYS_MS = [50, 160, 320, 500] as const;

export function computeAppViewportMetrics(snapshot: ViewportSnapshot): AppViewportMetrics {
  const rawHeight =
    snapshot.visualHeight && Number.isFinite(snapshot.visualHeight) && snapshot.visualHeight > 0
      ? snapshot.visualHeight
      : snapshot.innerHeight;
  const heightPx = Math.max(1, Math.round(rawHeight));
  const rawTop =
    snapshot.visualOffsetTop && Number.isFinite(snapshot.visualOffsetTop)
      ? snapshot.visualOffsetTop
      : 0;
  const topPx = Math.max(0, Math.round(rawTop));
  return { heightPx, topPx };
}

/**
 * Tracks `window.visualViewport` so `--app-height` and `--app-top` keep the fixed `#root`
 * pinned directly above the iOS / Android virtual keyboard. Also polls briefly after `focusin`,
 * `focusout`, `pageshow`, `visibilitychange`, and `orientationchange` because iOS Standalone PWA
 * frequently delays or drops `visualViewport.resize` events across keyboard transitions.
 */
export function useVisualViewportVars(): void {
  useEffect(() => {
    if (typeof window === "undefined") return;

    const rootStyle = document.documentElement.style;
    const timers = new Set<ReturnType<typeof setTimeout>>();
    const rafs = new Set<number>();
    let lastHeight = -1;
    let lastTop = -1;

    const preventDocumentScroll = () => {
      if (window.scrollY !== 0 || window.scrollX !== 0) {
        window.scrollTo(0, 0);
      }
      if (document.documentElement.scrollTop !== 0) {
        document.documentElement.scrollTop = 0;
      }
      if (document.body && document.body.scrollTop !== 0) {
        document.body.scrollTop = 0;
      }
    };

    const syncNow = () => {
      preventDocumentScroll();
      const vv = window.visualViewport;
      const { heightPx, topPx } = computeAppViewportMetrics({
        innerHeight: window.innerHeight,
        visualHeight: vv?.height,
        visualOffsetTop: vv?.offsetTop,
      });
      if (heightPx !== lastHeight) {
        lastHeight = heightPx;
        rootStyle.setProperty("--app-height", `${heightPx}px`);
      }
      if (topPx !== lastTop) {
        lastTop = topPx;
        rootStyle.setProperty("--app-top", `${topPx}px`);
      }
    };

    const clearPending = () => {
      for (const id of timers) clearTimeout(id);
      timers.clear();
      for (const id of rafs) cancelAnimationFrame(id);
      rafs.clear();
    };

    const scheduleSettle = () => {
      clearPending();
      syncNow();
      const raf1 = requestAnimationFrame(() => {
        rafs.delete(raf1);
        syncNow();
        const raf2 = requestAnimationFrame(() => {
          rafs.delete(raf2);
          syncNow();
        });
        rafs.add(raf2);
      });
      rafs.add(raf1);

      for (const delayMs of SETTLE_DELAYS_MS) {
        const timerId = setTimeout(() => {
          timers.delete(timerId);
          syncNow();
        }, delayMs);
        timers.add(timerId);
      }
    };

    const onFocusTransition = () => scheduleSettle();
    const onVisibilityChange = () => {
      if (document.visibilityState === "visible") scheduleSettle();
    };

    const vv = window.visualViewport;
    vv?.addEventListener("resize", syncNow);
    vv?.addEventListener("scroll", syncNow);
    window.addEventListener("resize", syncNow);
    window.addEventListener("orientationchange", scheduleSettle);
    window.addEventListener("pageshow", scheduleSettle);
    window.addEventListener("scroll", preventDocumentScroll, { passive: true });
    document.addEventListener("visibilitychange", onVisibilityChange);
    document.addEventListener("focusin", onFocusTransition);
    document.addEventListener("focusout", onFocusTransition);

    syncNow();

    return () => {
      clearPending();
      vv?.removeEventListener("resize", syncNow);
      vv?.removeEventListener("scroll", syncNow);
      window.removeEventListener("resize", syncNow);
      window.removeEventListener("orientationchange", scheduleSettle);
      window.removeEventListener("pageshow", scheduleSettle);
      window.removeEventListener("scroll", preventDocumentScroll);
      document.removeEventListener("visibilitychange", onVisibilityChange);
      document.removeEventListener("focusin", onFocusTransition);
      document.removeEventListener("focusout", onFocusTransition);
    };
  }, []);
}
