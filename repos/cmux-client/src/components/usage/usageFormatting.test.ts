import { describe, expect, it } from "vite-plus/test";
import type { ProviderUsage } from "../../protocol/rpc";
import {
  groupUsageBuckets,
  formatResetCountdown,
  formatUpdatedAgo,
  headlineUsageForProvider,
  quotaWindowsForAgent,
  tightestHeadlineAcrossProviders,
  usageTone,
  windowLabel,
} from "./usageFormatting";

describe("usageFormatting", () => {
  it("maps consumption thresholds to emerald/amber/rose", () => {
    expect(usageTone(0)).toBe("emerald");
    expect(usageTone(59)).toBe("emerald");
    expect(usageTone(60)).toBe("amber");
    expect(usageTone(79)).toBe("amber");
    expect(usageTone(80)).toBe("rose");
    expect(usageTone(120)).toBe("rose");
  });

  it("formats reset countdowns across minutes, hours, and days", () => {
    const now = 1_700_000_000_000;
    expect(formatResetCountdown(undefined, now)).toBeNull();
    expect(formatResetCountdown(now - 1000, now)).toBe("Resets now");
    expect(formatResetCountdown(now + 47 * 60_000, now)).toBe("Resets in 47m");
    expect(formatResetCountdown(now + (3 * 60 + 54) * 60_000, now)).toBe("Resets in 3h 54m");
    expect(formatResetCountdown(now + (6 * 24 + 7) * 3600_000, now)).toBe("Resets in 6d 7h");
    expect(formatUpdatedAgo(now - 30_000, now)).toBe("Updated just now");
    expect(formatUpdatedAgo(now - 5 * 60_000, now)).toBe("Updated 5m ago");
    expect(windowLabel(300)).toBe("5h");
    expect(windowLabel(10_080)).toBe("7d");
  });

  it("picks tightest window or bucket for status pill", () => {
    const agy: ProviderUsage = {
      provider: "antigravity",
      display_name: "Antigravity",
      status: "ok",
      updated_at: 1000,
      buckets: [
        {
          id: "g-5h",
          name: "Gemini · 5h",
          group: "Gemini",
          used_percent: 21,
          window_minutes: 300,
        },
        {
          id: "g-w",
          name: "Gemini · Weekly",
          group: "Gemini",
          used_percent: 6,
          window_minutes: 10_080,
        },
      ],
    };
    const codex: ProviderUsage = {
      provider: "codex",
      display_name: "Codex",
      status: "ok",
      updated_at: 1000,
      session: { used_percent: 14, window_minutes: 300 },
      weekly: { used_percent: 82, window_minutes: 10_080 },
    };

    expect(headlineUsageForProvider(agy)).toEqual({
      provider: "antigravity",
      shortName: "AGY",
      usedPercent: 21,
      tone: "emerald",
      windowLabel: "5h",
    });
    expect(tightestHeadlineAcrossProviders([agy, codex])).toEqual({
      provider: "codex",
      shortName: "Codex",
      usedPercent: 82,
      tone: "rose",
      windowLabel: "7d",
    });
  });
});

describe("quotaWindowsForAgent", () => {
  const claude = {
    provider: "claude",
    display_name: "Claude Code",
    status: "ok" as const,
    session: { used_percent: 42.4, window_minutes: 300 },
    weekly: { used_percent: 81, window_minutes: 10_080 },
    updated_at: 0,
  };

  it("returns the 5h and 7d windows of the chat's own provider", () => {
    expect(quotaWindowsForAgent([claude], "claude")).toEqual([
      { label: "5h", usedPercent: 42, tone: "emerald" },
      { label: "7d", usedPercent: 81, tone: "rose" },
    ]);
  });

  it("shows nothing for other agents or unavailable providers", () => {
    expect(quotaWindowsForAgent([claude], "kiro")).toEqual([]);
    expect(quotaWindowsForAgent([{ ...claude, status: "unavailable" }], "claude")).toEqual([]);
    expect(quotaWindowsForAgent(undefined, "claude")).toEqual([]);
  });
});

describe("groupUsageBuckets", () => {
  it("groups by model family in provider order; rows are labelled by window, not agy's 'Remaining'", () => {
    const bucket = (id: string, group: string, window_minutes: number) => ({
      id,
      group,
      name: `${group} · Five Hour Limit Remaining`,
      window_minutes,
      used_percent: 21,
    });
    const groups = groupUsageBuckets([
      bucket("a", "Gemini", 300),
      bucket("b", "Claude", 300),
      bucket("c", "Gemini", 10_080),
    ]);
    expect(groups.map((g) => [g.name, g.buckets.map((b) => b.id)])).toEqual([
      ["Gemini", ["a", "c"]],
      ["Claude", ["b"]],
    ]);
  });
});
