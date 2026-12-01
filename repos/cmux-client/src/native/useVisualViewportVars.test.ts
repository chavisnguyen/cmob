import { describe, expect, it } from "vite-plus/test";
import { computeAppViewportMetrics } from "./useVisualViewportVars";

describe("computeAppViewportMetrics", () => {
  it("tracks shrunk visualViewport height and positive offsetTop", () => {
    expect(
      computeAppViewportMetrics({
        innerHeight: 852,
        visualHeight: 492.4,
        visualOffsetTop: 18.2,
      }),
    ).toEqual({ heightPx: 492, topPx: 18 });
  });

  it("clamps negative offsetTop to 0 and falls back to innerHeight", () => {
    expect(
      computeAppViewportMetrics({
        innerHeight: 844,
        visualHeight: 0,
        visualOffsetTop: -12,
      }),
    ).toEqual({ heightPx: 844, topPx: 0 });
  });
});
