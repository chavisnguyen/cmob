import { useEffect, useRef } from "react";

export interface ViewportSnapshot {
  innerHeight: number;
  visualHeight?: number;
  visualOffsetTop?: number;
  visualScale?: number;
  editableFocused: boolean;
}

export interface AppViewportMetrics {
  /** Pixel height to pin `#root` above an open soft keyboard, or `null` to let CSS fill the viewport. */
  heightPx: number | null;
  topPx: number;
}

const SETTLE_DELAYS_MS = [50, 160, 320, 500, 800, 1200] as const;

const NON_TEXT_INPUT_TYPES = new Set([
  "button",
  "checkbox",
  "color",
  "file",
  "hidden",
  "image",
  "radio",
  "range",
  "reset",
  "submit",
]);

export function isEditableElement(target: EventTarget | null): boolean {
  if (!target || typeof target !== "object" || !("tagName" in target)) return false;
  const el = target as HTMLElement;
  if (el.isContentEditable) return true;
  const tag = el.tagName.toUpperCase();
  if (tag === "SELECT") return !el.hasAttribute("disabled");
  if (tag === "TEXTAREA") return !el.hasAttribute("disabled") && !el.hasAttribute("readonly");
  if (tag === "INPUT") {
    if (el.hasAttribute("disabled") || el.hasAttribute("readonly")) return false;
    const type = (el.getAttribute("type") ?? "text").toLowerCase();
    return !NON_TEXT_INPUT_TYPES.has(type);
  }
  return false;
}

export function computeAppViewportMetrics(snapshot: ViewportSnapshot): AppViewportMetrics {
  const isZoomed =
    snapshot.visualScale !== undefined &&
    Number.isFinite(snapshot.visualScale) &&
    snapshot.visualScale > 1.05;
  if (!snapshot.editableFocused || isZoomed) {
    return { heightPx: null, topPx: 0 };
  }

  const hasValidVisualHeight =
    snapshot.visualHeight !== undefined &&
    Number.isFinite(snapshot.visualHeight) &&
    snapshot.visualHeight > 0;
  const rawTop =
    snapshot.visualOffsetTop !== undefined && Number.isFinite(snapshot.visualOffsetTop)
      ? snapshot.visualOffsetTop
      : 0;
  const topPx = Math.max(0, Math.round(rawTop));
  const isShrunk =
    hasValidVisualHeight && snapshot.visualHeight! < Math.max(1, snapshot.innerHeight) - 1;
  if (!isShrunk && topPx === 0) {
    return { heightPx: null, topPx: 0 };
  }

  const rawHeight = hasValidVisualHeight ? snapshot.visualHeight! : snapshot.innerHeight;
  return { heightPx: Math.max(1, Math.round(rawHeight)), topPx };
}

/**
 * Tracks `window.visualViewport` so `--app-height` and `--app-top` keep the fixed `#root`
 * pinned directly above the iOS / Android virtual keyboard while an editable field is focused.
 * When no editable field is focused (or the viewport is pinch-zoomed), clears both vars so CSS
 * anchors `#root` to the full viewport even if iOS Standalone PWA leaves `visualViewport.height`
 * stuck at the closed keyboard height after app switching or unmounting a focused composer.
 */
export function useVisualViewportVars(settleKey?: string): void {
  const settleRef = useRef<() => void>(() => {});

  useEffect(() => {
    if (typeof window === "undefined") return;

    const rootStyle = document.documentElement.style;
    const timers = new Set<ReturnType<typeof setTimeout>>();
    const rafs = new Set<number>();
    let lastHeight: number | null | undefined = undefined;
    let lastTop: number | undefined = undefined;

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

    const syncNow = (pendingEditable = false) => {
      preventDocumentScroll();
      const vv = window.visualViewport;
      const { heightPx, topPx } = computeAppViewportMetrics({
        innerHeight: window.innerHeight,
        visualHeight: vv?.height,
        visualOffsetTop: vv?.offsetTop,
        visualScale: vv?.scale,
        editableFocused: pendingEditable || isEditableElement(document.activeElement),
      });
      if (heightPx !== lastHeight) {
        lastHeight = heightPx;
        if (heightPx === null) {
          rootStyle.removeProperty("--app-height");
        } else {
          rootStyle.setProperty("--app-height", `${heightPx}px`);
        }
      }
      if (topPx !== lastTop) {
        lastTop = topPx;
        if (topPx === 0) {
          rootStyle.removeProperty("--app-top");
        } else {
          rootStyle.setProperty("--app-top", `${topPx}px`);
        }
      }
    };

    const clearPending = () => {
      for (const id of timers) clearTimeout(id);
      timers.clear();
      for (const id of rafs) cancelAnimationFrame(id);
      rafs.clear();
    };

    const scheduleSettle = (pendingEditable = false) => {
      clearPending();
      syncNow(pendingEditable);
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

    settleRef.current = () => scheduleSettle();

    const onViewportChange = () => syncNow();
    const onSettleEvent = () => scheduleSettle();
    const onFocusIn = (e: FocusEvent) => scheduleSettle(isEditableElement(e.target));
    const onFocusOut = (e: FocusEvent) => scheduleSettle(isEditableElement(e.relatedTarget));
    const onVisibilityChange = () => {
      if (document.visibilityState === "visible") scheduleSettle();
    };

    const vv = window.visualViewport;
    vv?.addEventListener("resize", onViewportChange);
    vv?.addEventListener("scroll", onViewportChange);
    window.addEventListener("resize", onViewportChange);
    window.addEventListener("focus", onSettleEvent);
    window.addEventListener("popstate", onSettleEvent);
    window.addEventListener("orientationchange", onSettleEvent);
    window.addEventListener("pageshow", onSettleEvent);
    window.addEventListener("scroll", preventDocumentScroll, { passive: true });
    document.addEventListener("visibilitychange", onVisibilityChange);
    document.addEventListener("focusin", onFocusIn);
    document.addEventListener("focusout", onFocusOut);

    syncNow();

    return () => {
      settleRef.current = () => {};
      clearPending();
      vv?.removeEventListener("resize", onViewportChange);
      vv?.removeEventListener("scroll", onViewportChange);
      window.removeEventListener("resize", onViewportChange);
      window.removeEventListener("focus", onSettleEvent);
      window.removeEventListener("popstate", onSettleEvent);
      window.removeEventListener("orientationchange", onSettleEvent);
      window.removeEventListener("pageshow", onSettleEvent);
      window.removeEventListener("scroll", preventDocumentScroll);
      document.removeEventListener("visibilitychange", onVisibilityChange);
      document.removeEventListener("focusin", onFocusIn);
      document.removeEventListener("focusout", onFocusOut);
    };
  }, []);

  useEffect(() => {
    if (settleKey !== undefined) settleRef.current();
  }, [settleKey]);
}
