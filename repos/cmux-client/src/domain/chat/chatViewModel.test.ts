import { describe, expect, it } from "vite-plus/test";
import type { AgentTurn } from "../../protocol/event";
import { buildChatViewModel, buildTimelineItemForTurn } from "./chatViewModel";
import { computeTurnDigest } from "./turnMerge";

const params = (turn: AgentTurn) => ({
  turn,
  isLastTurn: false,
  isWorking: false,
  activeAwaitingEventIdx: null,
  activeAwaitingRef: null,
});

const userTurn = (events: AgentTurn["events"]): AgentTurn => ({
  id: "t1",
  surface_id: "s",
  role: "user",
  events,
});

describe("user prompt images", () => {
  it("collects transcript image refs and drops the placeholder badge", () => {
    const item = buildTimelineItemForTurn(
      params(
        userTurn([
          { kind: "user", text: "[Image #1]" },
          { kind: "user-image", image_id: "u-1#0", media_type: "image/png" },
        ]),
      ),
    );
    if (item.kind !== "user") throw new Error("expected user item");
    expect(item.images).toEqual([{ id: "u-1#0", mediaType: "image/png" }]);
    expect(item.texts).toEqual([]);
  });

  it("keeps the user's own text next to the images", () => {
    const item = buildTimelineItemForTurn(
      params(
        userTurn([
          { kind: "user", text: "what is wrong here? [Image #1]" },
          { kind: "user-image", image_id: "u-2#0", media_type: "image/jpeg" },
        ]),
      ),
    );
    if (item.kind !== "user") throw new Error("expected user item");
    expect(item.texts).toEqual(["what is wrong here?"]);
    expect(item.images).toHaveLength(1);
  });

  it("keeps the badge when no image bytes are available (older gateways)", () => {
    const item = buildTimelineItemForTurn(params(userTurn([{ kind: "user", text: "[Image #1]" }])));
    if (item.kind !== "user") throw new Error("expected user item");
    expect(item.images).toEqual([]);
    expect(item.texts[0]).toContain("Image");
  });

  it("changes the turn digest when an image is added", () => {
    const base = userTurn([{ kind: "user", text: "hi" }]);
    const withImage = userTurn([
      { kind: "user", text: "hi" },
      { kind: "user-image", image_id: "x#0", media_type: "image/png" },
    ]);
    expect(computeTurnDigest(base)).not.toBe(computeTurnDigest(withImage));
  });
});

describe("settled timeline items", () => {
  it("reuses the item of an unchanged turn across frames, rebuilds only the live tail", () => {
    const settled = userTurn([{ kind: "user", text: "hi" }]);
    const tail: AgentTurn = { ...userTurn([{ kind: "user", text: "next" }]), id: "t2" };
    const a = buildChatViewModel({ turns: [settled, tail], isWorking: true });
    const b = buildChatViewModel({ turns: [settled, tail], isWorking: true });
    expect(b.timeline[0]).toBe(a.timeline[0]);
    expect(b.timeline[1]).not.toBe(a.timeline[1]);
  });
});

describe("effectively working", () => {
  const finishedTurnWithBackgroundShell: AgentTurn = {
    id: "a1",
    surface_id: "s",
    role: "assistant",
    events: [
      {
        kind: "background-tasks",
        tasks: [{ id: "b1", kind: "command", label: "npm run dev", state: "working" }],
      },
      { kind: "assistant", text: "Dev server is up." },
      { kind: "done" },
    ],
  };

  it("is not working once the main turn ended, even with a background shell still running", () => {
    const vm = buildChatViewModel({ turns: [finishedTurnWithBackgroundShell], isWorking: false });
    expect(vm.effectivelyWorking).toBe(false);
    expect(vm.liveActivity.visible).toBe(false);
  });

  it("follows the gateway while the main agent is still working", () => {
    const live: AgentTurn = {
      ...finishedTurnWithBackgroundShell,
      events: [{ kind: "assistant", text: "…" }],
    };
    expect(buildChatViewModel({ turns: [live], isWorking: true }).effectivelyWorking).toBe(true);
  });
});

describe("tool screenshots", () => {
  it("attaches tool-image refs to the tool call that returned them", async () => {
    const { normalizeAssistantTurnSteps } = await import("./toolPairing");
    const steps = normalizeAssistantTurnSteps("a1", [
      { kind: "tool-start", tool_id: "t1", name: "mcp__browser__computer" },
      { kind: "tool-end", tool_id: "t1", ok: true },
      { kind: "tool-image", tool_id: "t1", image_id: "r-1#0", media_type: "image/jpeg" },
    ]);
    const tool = steps.find((s) => s.kind === "tool");
    expect(tool?.kind === "tool" && tool.tool.images).toEqual(["r-1#0"]);
  });
});

describe("Orca chat-working rules", () => {
  const user = (id: string, ts: number): AgentTurn => ({
    id,
    surface_id: "s",
    role: "user",
    timestamp: ts,
    events: [{ kind: "user", text: "go" }],
  });
  const leadDoneWith = (
    agents: { id: string; state: "working" | "completed"; started_at: number }[],
  ): AgentTurn => ({
    id: "a",
    surface_id: "s",
    role: "assistant",
    events: [
      {
        kind: "subagents",
        group_id: "g",
        agents: agents.map((a) => ({ ...a, label: a.id, kind: "agent" })),
      } as AgentTurn["events"][number],
      { kind: "assistant", text: "Spawned helpers." },
      { kind: "done" },
    ],
  });

  it("keeps working for a subagent started in the current turn after the lead finished", () => {
    const vm = buildChatViewModel({
      turns: [user("u", 1_000), leadDoneWith([{ id: "x", state: "working", started_at: 1_500 }])],
      isWorking: false,
    });
    expect(vm.effectivelyWorking).toBe(true);
  });

  it("ignores a stale working subagent from an earlier turn", () => {
    const vm = buildChatViewModel({
      turns: [
        user("u1", 1_000),
        leadDoneWith([{ id: "old", state: "working", started_at: 1_500 }]),
        { ...user("u2", 5_000), id: "u2" },
        {
          id: "a2",
          surface_id: "s",
          role: "assistant",
          events: [{ kind: "assistant", text: "ok" }, { kind: "done" }],
        },
      ],
      isWorking: false,
    });
    expect(vm.effectivelyWorking).toBe(false);
  });

  it("an interrupted turn is not working even if child status still says working", () => {
    const vm = buildChatViewModel({
      turns: [
        user("u", 1_000),
        {
          id: "a",
          surface_id: "s",
          role: "assistant",
          events: [
            {
              kind: "subagents",
              group_id: "g",
              agents: [{ id: "x", label: "x", state: "working", started_at: 1_500 }],
            } as AgentTurn["events"][number],
            { kind: "status", text: "Interrupted" },
          ],
        },
      ],
      isWorking: true,
    });
    expect(vm.effectivelyWorking).toBe(false);
  });
});
