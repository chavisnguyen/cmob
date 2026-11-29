import { describe, expect, it } from "vite-plus/test";
import {
  decideFollow,
  gestureReachesTranscript,
  isUpwardGesture,
  type ScrollNode,
  type ScrollNodeStyle,
} from "./scrollFollow";

const base = {
  now: 1000,
  programmaticUntil: 0,
  userGestureUntil: 0,
  scrollTop: 500,
  lastScrollTop: 500,
  distanceToBottom: 0,
  isFollowing: true,
};

describe("decideFollow", () => {
  it("ignores programmatic tail-pinning scrolls", () => {
    expect(
      decideFollow({ ...base, programmaticUntil: 1200, scrollTop: 520, lastScrollTop: 500 }),
    ).toBe("ignore");
  });

  it("lets an upward user scroll through even while pinning is in progress (streaming)", () => {
    // programmatic window is open because the agent is streaming; the user drags up 40px.
    expect(
      decideFollow({
        ...base,
        programmaticUntil: 1200,
        userGestureUntil: 1800,
        scrollTop: 460,
        lastScrollTop: 500,
        distanceToBottom: 40,
      }),
    ).toBe("detach");
  });

  it("detaches on a small upward scroll instead of waiting for the 80px hysteresis", () => {
    expect(
      decideFollow({
        ...base,
        userGestureUntil: 1800,
        scrollTop: 480,
        lastScrollTop: 500,
        distanceToBottom: 20,
      }),
    ).toBe("detach");
  });

  it("does not re-follow while the user keeps scrolling up near the bottom", () => {
    expect(
      decideFollow({
        ...base,
        isFollowing: false,
        userGestureUntil: 1800,
        scrollTop: 470,
        lastScrollTop: 480,
        distanceToBottom: 30,
      }),
    ).toBe("detach");
  });

  it("re-follows once the user scrolls back down to the bottom", () => {
    expect(
      decideFollow({
        ...base,
        isFollowing: false,
        userGestureUntil: 1800,
        scrollTop: 497,
        lastScrollTop: 470,
        distanceToBottom: 3,
      }),
    ).toBe("follow");
  });

  it("detaches when far from the bottom after a gesture, and keeps in the dead zone", () => {
    expect(
      decideFollow({
        ...base,
        userGestureUntil: 1800,
        scrollTop: 900,
        lastScrollTop: 880,
        distanceToBottom: 200,
      }),
    ).toBe("detach");
    expect(
      decideFollow({ ...base, distanceToBottom: 70, scrollTop: 600, lastScrollTop: 600 }),
    ).toBe("keep");
  });

  it("stays detached while the reader is still more than 4px from the tail", () => {
    expect(
      decideFollow({
        ...base,
        isFollowing: false,
        userGestureUntil: 1800,
        scrollTop: 480,
        lastScrollTop: 460,
        distanceToBottom: 20,
      }),
    ).toBe("keep");
  });

  it("ignores layout-driven scroll movement (no user gesture) while following", () => {
    expect(
      decideFollow({ ...base, scrollTop: 300, lastScrollTop: 500, distanceToBottom: 200 }),
    ).toBe("keep");
  });
});

describe("isUpwardGesture", () => {
  it("maps wheel and touch directions to scrolling up", () => {
    expect(isUpwardGesture("wheel", -40)).toBe(true);
    expect(isUpwardGesture("wheel", 40)).toBe(false);
    expect(isUpwardGesture("touch", 12)).toBe(true);
    expect(isUpwardGesture("touch", -12)).toBe(false);
    expect(isUpwardGesture("touch", 2)).toBe(false);
  });
});

describe("gestureReachesTranscript", () => {
  const node = (over: Partial<ScrollNode> & { style?: Partial<ScrollNodeStyle> } = {}) => {
    const { style, ...rest } = over;
    const n: ScrollNode & { _style: ScrollNodeStyle } = {
      parentElement: null,
      scrollTop: 0,
      scrollHeight: 100,
      clientHeight: 100,
      _style: { overflowY: "visible", overscrollBehaviorY: "auto", ...style },
      ...rest,
    };
    return n;
  };
  const styleOf = (n: ScrollNode) => (n as unknown as { _style: ScrollNodeStyle })._style;

  it("belongs to the transcript when no nested scroller is involved", () => {
    const transcript = node();
    const child = node({ parentElement: transcript });
    expect(gestureReachesTranscript(child, transcript, -1, styleOf)).toBe(true);
  });

  it("belongs to a nested scroller that can still move in that direction", () => {
    const transcript = node();
    const output = node({
      parentElement: transcript,
      scrollTop: 50,
      scrollHeight: 400,
      clientHeight: 100,
      style: { overflowY: "auto" },
    });
    const line = node({ parentElement: output });
    expect(gestureReachesTranscript(line, transcript, -1, styleOf)).toBe(false);
    expect(gestureReachesTranscript(line, transcript, 1, styleOf)).toBe(false);
  });

  it("chains to the transcript once the nested scroller is at its edge", () => {
    const transcript = node();
    const output = node({
      parentElement: transcript,
      scrollTop: 0,
      scrollHeight: 400,
      clientHeight: 100,
      style: { overflowY: "auto" },
    });
    expect(gestureReachesTranscript(output, transcript, -1, styleOf)).toBe(true);
    expect(gestureReachesTranscript(output, transcript, 1, styleOf)).toBe(false);
  });

  it("never chains out of a scroller that contains overscroll", () => {
    const transcript = node();
    const output = node({
      parentElement: transcript,
      style: { overflowY: "auto", overscrollBehaviorY: "contain" },
    });
    expect(gestureReachesTranscript(output, transcript, -1, styleOf)).toBe(false);
  });
});
