import { describe, expect, it } from "vite-plus/test";
import { computeAppViewportMetrics, isEditableElement } from "./useVisualViewportVars";

describe("computeAppViewportMetrics", () => {
  it("tracks shrunk visualViewport height and positive offsetTop while an editable field is focused", () => {
    expect(
      computeAppViewportMetrics({
        innerHeight: 852,
        visualHeight: 492.4,
        visualOffsetTop: 18.2,
        visualScale: 1,
        editableFocused: true,
      }),
    ).toEqual({ heightPx: 492, topPx: 18 });
  });

  it("clears overrides when no editable field is focused even if visualViewport stays shrunk", () => {
    expect(
      computeAppViewportMetrics({
        innerHeight: 932,
        visualHeight: 613,
        visualOffsetTop: 24,
        visualScale: 1,
        editableFocused: false,
      }),
    ).toEqual({ heightPx: null, topPx: 0 });
  });

  it("clears overrides when visualViewport is pinch-zoomed", () => {
    expect(
      computeAppViewportMetrics({
        innerHeight: 852,
        visualHeight: 426,
        visualOffsetTop: 100,
        visualScale: 2,
        editableFocused: true,
      }),
    ).toEqual({ heightPx: null, topPx: 0 });
  });

  it("clears overrides when visualViewport is invalid or not shrunk with zero offsetTop", () => {
    expect(
      computeAppViewportMetrics({
        innerHeight: 844,
        visualHeight: 0,
        visualOffsetTop: -12,
        editableFocused: true,
      }),
    ).toEqual({ heightPx: null, topPx: 0 });
    expect(
      computeAppViewportMetrics({
        innerHeight: 844,
        visualHeight: 844,
        visualOffsetTop: 0,
        editableFocused: true,
      }),
    ).toEqual({ heightPx: null, topPx: 0 });
  });

  it("keeps topPx and heightPx when visualViewport is offset while focused", () => {
    expect(
      computeAppViewportMetrics({
        innerHeight: 844,
        visualHeight: 844,
        visualOffsetTop: 20,
        editableFocused: true,
      }),
    ).toEqual({ heightPx: 844, topPx: 20 });
  });
});

describe("isEditableElement", () => {
  const fakeEl = (tagName: string, attrs: Record<string, string> = {}, isContentEditable = false) =>
    ({
      tagName,
      isContentEditable,
      hasAttribute: (name: string) => name in attrs,
      getAttribute: (name: string) => attrs[name] ?? null,
    }) as unknown as Element;

  it("recognizes text inputs, textareas, selects, and contenteditable", () => {
    expect(isEditableElement(fakeEl("TEXTAREA"))).toBe(true);
    expect(isEditableElement(fakeEl("INPUT"))).toBe(true);
    expect(isEditableElement(fakeEl("INPUT", { type: "search" }))).toBe(true);
    expect(isEditableElement(fakeEl("SELECT"))).toBe(true);
    expect(isEditableElement(fakeEl("DIV", {}, true))).toBe(true);
  });

  it("rejects non-text inputs, disabled/readonly fields, and non-editable elements", () => {
    expect(isEditableElement(fakeEl("INPUT", { type: "checkbox" }))).toBe(false);
    expect(isEditableElement(fakeEl("INPUT", { type: "file" }))).toBe(false);
    expect(isEditableElement(fakeEl("INPUT", { type: "text", readonly: "" }))).toBe(false);
    expect(isEditableElement(fakeEl("TEXTAREA", { disabled: "" }))).toBe(false);
    expect(isEditableElement(fakeEl("BUTTON"))).toBe(false);
    expect(isEditableElement(null)).toBe(false);
  });
});
