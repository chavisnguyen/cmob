import { describe, expect, it } from "vite-plus/test";
import {
  effortAfterModelChange,
  effortsFor,
  filterModelOptions,
  hasAgentOptions,
  launchChoice,
  resolveSelectedModel,
  type AgentOptionsInfo,
} from "./agentOptions";

const E = (...v: string[]) => v.map((value) => ({ value, label: value }));
const info: AgentOptionsInfo = {
  agent_kind: "claude",
  mid_session: "command",
  models: [
    { id: "opus", label: "Opus", efforts: E("low", "medium", "high", "xhigh", "max"), fast: true },
    { id: "haiku", label: "Haiku", efforts: [], fast: false },
  ],
};

describe("agent options", () => {
  it("knows which agents have a catalog", () => {
    expect(hasAgentOptions("claude")).toBe(true);
    expect(hasAgentOptions("Codex")).toBe(true);
    expect(hasAgentOptions("kiro")).toBe(false);
    expect(hasAgentOptions(undefined)).toBe(false);
  });

  it("offers efforts per model only", () => {
    expect(effortsFor(info, "opus").map((e) => e.value)).toContain("max");
    expect(effortsFor(info, "haiku")).toEqual([]);
    expect(effortsFor(info, "unknown-model")).toEqual([]);
  });

  it("keeps a compatible effort across a model change and drops an unsupported one", () => {
    expect(effortAfterModelChange(info, "opus", "high")).toBe("high");
    expect(effortAfterModelChange(info, "haiku", "high")).toBeNull();
    expect(effortAfterModelChange(info, "opus", null)).toBeNull();
  });

  it("falls back to info.current_model when transcript model is absent", () => {
    const agyInfo: AgentOptionsInfo = {
      agent_kind: "antigravity",
      mid_session: "command",
      current_model: "gemini-helium-high",
      models: [
        { id: "gemini-helium-high", label: "Gemini Helium (High)", efforts: [], fast: false },
      ],
    };
    expect(resolveSelectedModel(agyInfo, null, undefined)).toBe("gemini-helium-high");
  });

  it("hides legacy/hidden models until toggled, selected, or searched", () => {
    const models = [
      { id: "gpt-6.3-astra", label: "GPT-6.3-Astra", efforts: [], fast: false },
      { id: "gpt-5.6-sol", label: "GPT-5.6-Sol", efforts: [], fast: false, hidden: true },
    ];
    expect(filterModelOptions(models, null, "", false)).toEqual({
      visible: [models[0]],
      hiddenCount: 1,
    });
    expect(filterModelOptions(models, "gpt-5.6-sol", "", false).visible).toHaveLength(2);
    expect(filterModelOptions(models, null, "5.6", false).visible).toEqual([models[1]]);
    expect(filterModelOptions(models, null, "", true).visible).toHaveLength(2);
  });

  it("builds the launch payload only when something was chosen", () => {
    expect(launchChoice("claude", null, null)).toBeUndefined();
    expect(launchChoice("claude", "sonnet", null)).toEqual({
      agent_kind: "claude",
      model: "sonnet",
    });
    expect(launchChoice("codex", "gpt-5.5", "high")).toEqual({
      agent_kind: "codex",
      model: "gpt-5.5",
      effort: "high",
    });
  });
});
