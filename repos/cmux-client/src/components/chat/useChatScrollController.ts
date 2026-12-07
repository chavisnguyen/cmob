import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { elementScroll, useVirtualizer } from "@tanstack/react-virtual";
import { TURN_LIST_GAP_PX, estimateTimelineItemHeight } from "../../domain/chat/heightEstimator";
import {
  SCROLLED_UP_PX,
  decideFollow,
  gestureReachesTranscript,
  isUpwardGesture,
  type ScrollNode,
} from "../../domain/chat/scrollFollow";
import type { ChatTimelineItem } from "../../domain/chat/types";

function nowMs(): number {
  return typeof performance !== "undefined" ? performance.now() : Date.now();
}

export function useChatScrollController({
  timeline,
  surfaceId,
  hasEarlier,
  isLoading,
  isLoadingOlder,
  onLoadOlder,
  isWorking,
  isSubmitting,
  isDesktop,
  onFollowingChange,
}: {
  timeline: readonly ChatTimelineItem[];
  surfaceId?: string;
  hasEarlier: boolean;
  isLoading: boolean;
  isLoadingOlder: boolean;
  onLoadOlder?: () => Promise<void>;
  isWorking: boolean;
  isSubmitting: boolean;
  isDesktop: boolean;
  onFollowingChange?: (following: boolean) => void;
}) {
  const [isScrolledUp, setIsScrolledUp] = useState(false);
  const [scrollMargin, setScrollMargin] = useState(0);
  const [isKeyboardVisible, setIsKeyboardVisible] = useState(false);

  const scrollContainerRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const sizerRef = useRef<HTMLDivElement>(null);
  const bottomAnchorRef = useRef<HTMLDivElement>(null);
  const isFollowingRef = useRef(true);
  const onFollowingChangeRef = useRef(onFollowingChange);
  const timelineRef = useRef(timeline);
  const programmaticUntilRef = useRef(0);
  const userGestureUntilRef = useRef(0);
  const pendingAnchorRef = useRef<number | null>(null);
  const lastScrollTopRef = useRef(0);
  const isDesktopRef = useRef(isDesktop);

  useEffect(() => {
    timelineRef.current = timeline;
  }, [timeline]);

  useEffect(() => {
    onFollowingChangeRef.current = onFollowingChange;
  }, [onFollowingChange]);

  useEffect(() => {
    isDesktopRef.current = isDesktop;
    if (isDesktop) setIsKeyboardVisible(false);
  }, [isDesktop]);

  const updateFollowing = useCallback((next: boolean) => {
    if (isFollowingRef.current === next) return;
    isFollowingRef.current = next;
    onFollowingChangeRef.current?.(next);
  }, []);

  const markProgrammaticScroll = useCallback((durationMs = 200) => {
    programmaticUntilRef.current = Math.max(programmaticUntilRef.current, nowMs() + durationMs);
  }, []);

  // Stable per timeline: virtual-core memoises its measurement pass on `getItemKey`, so a fresh closure
  // each render re-estimates every unmeasured turn on every scroll event.
  const estimateSize = useCallback(
    (index: number) => {
      const item = timeline[index];
      return item ? estimateTimelineItemHeight(item, surfaceId) : 80;
    },
    [timeline, surfaceId],
  );
  const getItemKey = useCallback(
    (index: number) => timeline[index]?.id || `turn-${index}`,
    [timeline],
  );

  // oxlint-disable-next-line react/incompatible-library
  const virtualizer = useVirtualizer({
    count: timeline.length,
    getScrollElement: () => scrollContainerRef.current,
    estimateSize,
    getItemKey,
    overscan: 6,
    gap: TURN_LIST_GAP_PX,
    scrollMargin,
    anchorTo: "end",
    followOnAppend: false,
    scrollEndThreshold: -1,
    scrollToFn: (offset, options, instance) => {
      markProgrammaticScroll();
      elementScroll(offset, options, instance);
    },
  });

  const updateScrollMargin = useCallback(() => {
    const scrollEl = scrollContainerRef.current;
    const sizerEl = sizerRef.current;
    if (!scrollEl || !sizerEl) {
      setScrollMargin((prev) => (prev === 0 ? prev : 0));
      return;
    }
    const next = Math.max(
      0,
      Math.round(
        sizerEl.getBoundingClientRect().top -
          scrollEl.getBoundingClientRect().top +
          scrollEl.scrollTop,
      ),
    );
    setScrollMargin((prev) => (prev === next ? prev : next));
  }, []);

  useLayoutEffect(() => {
    updateScrollMargin();
  }, [updateScrollMargin, hasEarlier, timeline.length]);

  const scrollToTail = useCallback(
    (behavior: ScrollBehavior = "instant") => {
      const container = scrollContainerRef.current;
      if (container) {
        markProgrammaticScroll(behavior === "smooth" ? 500 : 220);
        if (behavior !== "smooth" && timelineRef.current.length > 0) {
          virtualizer.scrollToEnd({ behavior: "auto" });
        }
        if (behavior === "smooth") {
          container.scrollTo({ top: container.scrollHeight, behavior: "smooth" });
        } else {
          container.scrollTop = container.scrollHeight;
        }
        return;
      }
      bottomAnchorRef.current?.scrollIntoView({ behavior, block: "end" });
    },
    [markProgrammaticScroll, virtualizer],
  );

  // Track explicit user scroll gestures so layout shifts / item re-measurements never detach `isFollowing`,
  // and so an upward gesture releases the tail immediately: while the agent streams, the app re-pins the
  // list every few frames, which used to swallow the user's scroll and snap it back down.
  useEffect(() => {
    const el = scrollContainerRef.current;
    if (!el) return;
    let lastTouchY: number | null = null;
    const markUserGesture = () => {
      userGestureUntilRef.current = nowMs() + 900;
    };
    const releaseTail = () => {
      // Nothing to scroll (content shorter than the viewport): keep following.
      if (el.scrollHeight - el.clientHeight <= 1) return;
      programmaticUntilRef.current = 0;
      updateFollowing(false);
    };
    // Nested scrollers (tool output, code) own a gesture until they run out of room in its direction.
    const owns = (target: EventTarget | null, direction: -1 | 1) =>
      gestureReachesTranscript(
        target instanceof Element ? (target as unknown as ScrollNode) : null,
        el as unknown as ScrollNode,
        direction,
        (n) => getComputedStyle(n as unknown as Element),
      );
    const onWheel = (e: WheelEvent) => {
      if (e.deltaY === 0 || !owns(e.target, e.deltaY < 0 ? -1 : 1)) return;
      markUserGesture();
      if (isUpwardGesture("wheel", e.deltaY)) releaseTail();
    };
    const onTouchStart = (e: TouchEvent) => {
      lastTouchY = e.touches[0]?.clientY ?? null;
    };
    const onTouchMove = (e: TouchEvent) => {
      const y = e.touches[0]?.clientY;
      if (y === undefined) return;
      const dy = lastTouchY === null ? 0 : y - lastTouchY;
      lastTouchY = y;
      if (dy !== 0 && !owns(e.target, dy > 0 ? -1 : 1)) return;
      markUserGesture();
      if (isUpwardGesture("touch", dy)) releaseTail();
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (
        e.key === "PageUp" ||
        e.key === "PageDown" ||
        e.key === "Home" ||
        e.key === "End" ||
        e.key === "ArrowUp" ||
        e.key === "ArrowDown" ||
        e.key === " "
      ) {
        markUserGesture();
        if (e.key === "PageUp" || e.key === "Home" || e.key === "ArrowUp") releaseTail();
      }
    };
    el.addEventListener("wheel", onWheel, { passive: true });
    el.addEventListener("touchstart", onTouchStart, { passive: true });
    el.addEventListener("touchmove", onTouchMove, { passive: true });
    el.addEventListener("pointerdown", markUserGesture, { passive: true });
    window.addEventListener("keydown", onKeyDown, { passive: true });
    return () => {
      el.removeEventListener("wheel", onWheel);
      el.removeEventListener("touchstart", onTouchStart);
      el.removeEventListener("touchmove", onTouchMove);
      el.removeEventListener("pointerdown", markUserGesture);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [updateFollowing]);

  useLayoutEffect(() => {
    if (!isFollowingRef.current) return;
    scrollToTail("instant");
    let r2 = 0;
    const r1 = requestAnimationFrame(() => {
      if (!isFollowingRef.current) return;
      scrollToTail("instant");
      r2 = requestAnimationFrame(() => {
        if (isFollowingRef.current) scrollToTail("instant");
      });
    });
    return () => {
      cancelAnimationFrame(r1);
      if (r2) cancelAnimationFrame(r2);
    };
  }, [timeline.length, isWorking, isSubmitting, scrollToTail]);

  useEffect(() => {
    const contentEl = contentRef.current;
    const scrollEl = scrollContainerRef.current;
    if (!contentEl && !scrollEl) return;
    const observer = new ResizeObserver(() => {
      updateScrollMargin();
      // Never fight an in-progress user gesture with a re-pin.
      if (isFollowingRef.current && nowMs() > userGestureUntilRef.current) scrollToTail("instant");
    });
    if (contentEl) observer.observe(contentEl);
    if (scrollEl) observer.observe(scrollEl);
    return () => observer.disconnect();
  }, [scrollToTail, updateScrollMargin]);

  const handleLoadEarlier = useCallback(() => {
    const container = scrollContainerRef.current;
    if (
      !container ||
      !hasEarlier ||
      isLoadingOlder ||
      pendingAnchorRef.current !== null ||
      !onLoadOlder
    ) {
      return;
    }
    pendingAnchorRef.current = container.scrollHeight - container.scrollTop;
    void onLoadOlder().finally(() => {
      requestAnimationFrame(() => {
        pendingAnchorRef.current = null;
      });
    });
  }, [hasEarlier, isLoadingOlder, onLoadOlder]);

  useLayoutEffect(() => {
    const container = scrollContainerRef.current;
    const anchor = pendingAnchorRef.current;
    if (!container || anchor === null) return;
    if (!isFollowingRef.current) {
      markProgrammaticScroll();
      container.scrollTop = Math.max(0, container.scrollHeight - anchor);
    }
    pendingAnchorRef.current = null;
  }, [timeline.length, markProgrammaticScroll]);

  useEffect(() => {
    const container = scrollContainerRef.current;
    if (!container || isLoading || isLoadingOlder || !hasEarlier) return;
    const id = requestAnimationFrame(() => {
      if (container.scrollHeight <= container.clientHeight + 60) handleLoadEarlier();
    });
    return () => cancelAnimationFrame(id);
  }, [timeline.length, hasEarlier, isLoading, isLoadingOlder, handleLoadEarlier]);

  // iOS Safari virtual keyboard tracking: strictly height-delta based, NEVER hijacking user scroll!
  useEffect(() => {
    if (typeof window === "undefined" || !window.visualViewport) return;
    const timers = new Set<ReturnType<typeof setTimeout>>();
    let lastWidth = window.innerWidth;
    let maxObservedHeight = Math.max(window.innerHeight, window.visualViewport.height);

    const onViewportChange = () => {
      const vv = window.visualViewport;
      if (!vv) return;
      if (isDesktopRef.current) {
        setIsKeyboardVisible(false);
        return;
      }
      if (window.innerWidth !== lastWidth) {
        lastWidth = window.innerWidth;
        maxObservedHeight = Math.max(window.innerHeight, vv.height);
      } else {
        maxObservedHeight = Math.max(maxObservedHeight, window.innerHeight, vv.height);
      }
      const keyboardOpen =
        window.innerHeight - vv.height > 100 || maxObservedHeight - vv.height > 100;
      setIsKeyboardVisible((prev) => (prev === keyboardOpen ? prev : keyboardOpen));
      if (keyboardOpen) {
        if (window.scrollY !== 0) window.scrollTo(0, 0);
        if (isFollowingRef.current) scrollToTail("instant");
      }
    };

    const scheduleCheck = () => {
      for (const id of timers) clearTimeout(id);
      timers.clear();
      onViewportChange();
      for (const delayMs of [60, 180, 350]) {
        const id = setTimeout(() => {
          timers.delete(id);
          onViewportChange();
        }, delayMs);
        timers.add(id);
      }
    };

    const vv = window.visualViewport;
    vv.addEventListener("resize", onViewportChange);
    vv.addEventListener("scroll", onViewportChange);
    window.addEventListener("resize", onViewportChange);
    document.addEventListener("focusin", scheduleCheck);
    document.addEventListener("focusout", scheduleCheck);
    onViewportChange();
    return () => {
      for (const id of timers) clearTimeout(id);
      timers.clear();
      vv.removeEventListener("resize", onViewportChange);
      vv.removeEventListener("scroll", onViewportChange);
      window.removeEventListener("resize", onViewportChange);
      document.removeEventListener("focusin", scheduleCheck);
      document.removeEventListener("focusout", scheduleCheck);
    };
  }, [scrollToTail]);

  const handleScroll = useCallback(() => {
    const container = scrollContainerRef.current;
    if (!container) return;
    const now = nowMs();
    const { scrollTop, scrollHeight, clientHeight } = container;
    const distanceToBottom = scrollHeight - (scrollTop + clientHeight);
    const lastScrollTop = lastScrollTopRef.current;
    lastScrollTopRef.current = scrollTop;
    const userInteracted = now <= userGestureUntilRef.current;

    const decision = decideFollow({
      now,
      programmaticUntil: programmaticUntilRef.current,
      userGestureUntil: userGestureUntilRef.current,
      scrollTop,
      lastScrollTop,
      distanceToBottom,
      isFollowing: isFollowingRef.current,
    });
    if (decision === "ignore") return;

    if (decision === "follow") {
      updateFollowing(true);
      setIsScrolledUp((prev) => (prev ? false : prev));
    } else if (decision === "detach") {
      updateFollowing(false);
      if (distanceToBottom > SCROLLED_UP_PX) setIsScrolledUp((prev) => (prev ? prev : true));
    }

    if (
      scrollTop < 60 &&
      hasEarlier &&
      !isLoadingOlder &&
      (userInteracted || !isFollowingRef.current)
    ) {
      handleLoadEarlier();
    }
  }, [hasEarlier, isLoadingOlder, handleLoadEarlier, updateFollowing]);

  const handleJumpToTail = useCallback(() => {
    updateFollowing(true);
    setIsScrolledUp(false);
    scrollToTail("instant");
  }, [scrollToTail, updateFollowing]);

  return {
    virtualizer,
    scrollContainerRef,
    contentRef,
    sizerRef,
    bottomAnchorRef,
    scrollMargin,
    isScrolledUp,
    isKeyboardVisible,
    handleScroll,
    handleLoadEarlier,
    handleJumpToTail,
    scrollToTail,
  };
}
