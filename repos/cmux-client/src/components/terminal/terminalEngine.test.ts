import { describe, expect, it } from "vite-plus/test";
import { resolveTerminalEngine } from "./terminalEngine";

describe("resolveTerminalEngine", () => {
  it("lets the URL choose and remember an engine", () => {
    expect(resolveTerminalEngine("?term=wterm", null, "xterm")).toEqual({
      engine: "wterm",
      persist: "wterm",
    });
    expect(resolveTerminalEngine("?term=xterm", "wterm", "xterm")).toEqual({
      engine: "xterm",
      persist: "xterm",
    });
  });

  it("falls back to the remembered engine, then the default", () => {
    expect(resolveTerminalEngine("", "wterm", "xterm")).toEqual({ engine: "wterm", persist: null });
    expect(resolveTerminalEngine("?term=bogus", "nope", "xterm")).toEqual({
      engine: "xterm",
      persist: null,
    });
  });
});
