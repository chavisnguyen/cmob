/**
 * Model / effort options of an agent (data comes from the gateway: `mobile.agent.options`).
 */

import type { AgentOptionsInfo, EffortChoice, ModelOption } from "../../protocol/rpc";
export type { AgentOptionsInfo, EffortChoice, ModelOption };

const OPTION_AGENTS = new Set([
  "claude",
  "claude-code",
  "openclaude",
  "codex",
  "antigravity",
  "agy",
]);

export function hasAgentOptions(agentKind: string | null | undefined): boolean {
  return OPTION_AGENTS.has((agentKind ?? "").trim().toLowerCase());
}

/** Effort levels offered specifically for `modelId`; an unknown model returns `[]`. */
export function effortsFor(
  info: AgentOptionsInfo,
  modelId: string | null | undefined,
): EffortChoice[] {
  return info.models.find((m) => m.id === modelId)?.efforts ?? [];
}

/** Widest effort set across all models in `info`, used when current model id is unset/unlisted. */
export function widestEfforts(info: AgentOptionsInfo): EffortChoice[] {
  let best: EffortChoice[] = [];
  for (const m of info.models) {
    if (m.efforts.length > best.length) {
      best = m.efforts;
    }
  }
  return best;
}

/** Resolves active model selection: `chosenModel` > transcript `currentModel` match > `info.current_model` > `default_model`. */
export function resolveSelectedModel(
  info: AgentOptionsInfo | null | undefined,
  chosenModel: string | null,
  currentModel?: string | null,
): string | null {
  if (chosenModel) return chosenModel;
  if (!info) return null;
  if (currentModel) {
    const normCurrent = currentModel.toLowerCase();
    const exactOrSub = info.models.find(
      (m) => normCurrent === m.id.toLowerCase() || normCurrent.includes(m.id.toLowerCase()),
    );
    if (exactOrSub) return exactOrSub.id;
  }
  if (info.current_model) {
    const cur = info.models.find((m) => m.id === info.current_model);
    return cur ? cur.id : info.current_model;
  }
  if (info.default_model) {
    const def = info.models.find((m) => m.id === info.default_model);
    return def ? def.id : info.default_model;
  }
  return null;
}

/** Partitions models into visible vs hidden rows, revealing hidden ones when selected or searching. */
export function filterModelOptions(
  models: readonly ModelOption[],
  selectedModel: string | null,
  query: string,
  showHidden: boolean,
): { visible: ModelOption[]; hiddenCount: number } {
  const q = query.trim().toLowerCase();
  let hiddenCount = 0;
  const visible: ModelOption[] = [];
  for (const m of models) {
    const isHidden = Boolean(m.hidden);
    if (isHidden) hiddenCount += 1;
    if (q) {
      const hay = `${m.id} ${m.label} ${m.description ?? ""}`.toLowerCase();
      if (hay.includes(q)) visible.push(m);
    } else if (!isHidden || showHidden || m.id === selectedModel) {
      visible.push(m);
    }
  }
  return { visible, hiddenCount };
}

/**
 * Efforts shown in `AgentOptionsSheet`: uses the selected model's efforts when `selectedModel` is
 * a known catalog entry, or falls back to `widestEfforts(info)` when no catalog model matched yet.
 */
export function resolveDisplayedEfforts(
  info: AgentOptionsInfo,
  selectedModel: string | null | undefined,
): EffortChoice[] {
  if (selectedModel) {
    const matched = info.models.find((m) => m.id === selectedModel);
    if (matched) return matched.efforts;
  }
  return widestEfforts(info);
}

export function effortAfterModelChange(
  info: AgentOptionsInfo,
  newModelId: string,
  currentEffort: string | null,
): string | null {
  if (!currentEffort) return null;
  return effortsFor(info, newModelId).some((e) => e.value === currentEffort) ? currentEffort : null;
}

export interface LaunchChoice {
  agent_kind: string;
  model?: string;
  effort?: string;
}

export function launchChoice(
  agentKind: string,
  model: string | null,
  effort: string | null,
): LaunchChoice | undefined {
  if (!model && !effort) return undefined;
  return { agent_kind: agentKind, ...(model ? { model } : {}), ...(effort ? { effort } : {}) };
}
