/**
 * Distance (px) from the bottom within which a detached reader re-attaches to the tail. Tight on
 * purpose (Orca: `NATIVE_CHAT_FOLLOW_REARM_PX`, ref/orca/.../native-chat-autoscroll.ts:50): a reader
 * who moved up a line must not be pulled back down.
 */
export const FOLLOW_REATTACH_PX = 4;
/** Distance (px) beyond which a detached reader is offered "jump to latest" (Orca: 48). */
export const SCROLLED_UP_PX = 48;

export type FollowDecision = "ignore" | "follow" | "detach" | "keep";

/**
 * Decides what a `scroll` event means for tail-following.
 *
 * `programmaticUntil` is extended every time the app pins the timeline to the bottom, and while the
 * agent streams that happens continuously. Ignoring *all* events in that window made it impossible
 * to scroll up: the user's first scroll events were swallowed, `isFollowing` stayed true and the
 * next resize snapped the list back down. A user gesture that moves the list upwards therefore
 * always wins over the programmatic window, and detaches immediately (no 80px hysteresis), because
 * any re-pin after even a small upward scroll is what the user perceives as a "snap back".
 */
export function decideFollow(input: {
  now: number;
  programmaticUntil: number;
  userGestureUntil: number;
  scrollTop: number;
  lastScrollTop: number;
  distanceToBottom: number;
  isFollowing: boolean;
}): FollowDecision {
  const userInteracted = input.now <= input.userGestureUntil;
  const movedUp = input.scrollTop < input.lastScrollTop - 1;
  const userScrollingUp = userInteracted && movedUp;

  if (input.now <= input.programmaticUntil && !userScrollingUp) return "ignore";
  if (userScrollingUp) return "detach";
  if (input.distanceToBottom <= FOLLOW_REATTACH_PX) return "follow";
  if (input.distanceToBottom > SCROLLED_UP_PX && (userInteracted || !input.isFollowing)) {
    return "detach";
  }
  return "keep";
}

/** True when a wheel/touch movement means "scroll towards earlier messages". */
export function isUpwardGesture(kind: "wheel" | "touch", delta: number): boolean {
  // wheel: negative deltaY scrolls up; touch: the finger moving down drags earlier content into view.
  return kind === "wheel" ? delta < -1 : delta > 4;
}

/** The slice of a DOM element that gesture ownership needs (kept structural so it is unit-testable). */
export interface ScrollNode {
  parentElement: ScrollNode | null;
  scrollTop: number;
  scrollHeight: number;
  clientHeight: number;
}

export interface ScrollNodeStyle {
  overflowY: string;
  overscrollBehaviorY: string;
}

/**
 * Whether a wheel/touch gesture that started on `target` belongs to the transcript. Nested scroll
 * areas (tool output, code blocks) own the gesture until they run out of room in that direction,
 * unless they contain overscroll (Orca: `gestureReachesTranscript`).
 */
export function gestureReachesTranscript(
  target: ScrollNode | null,
  transcript: ScrollNode,
  direction: -1 | 1,
  getStyle: (node: ScrollNode) => ScrollNodeStyle,
): boolean {
  for (let node = target; node && node !== transcript; node = node.parentElement) {
    const style = getStyle(node);
    if (style.overflowY !== "auto" && style.overflowY !== "scroll") continue;
    const canMove =
      direction < 0 ? node.scrollTop > 0 : node.scrollTop < node.scrollHeight - node.clientHeight;
    if (
      canMove ||
      style.overscrollBehaviorY === "contain" ||
      style.overscrollBehaviorY === "none"
    ) {
      return false;
    }
  }
  return true;
}
