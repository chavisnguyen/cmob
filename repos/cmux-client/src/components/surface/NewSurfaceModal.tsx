import { useEffect, useState } from "react";
import { Loader2, SlidersHorizontal, SquareTerminal, Terminal, X } from "lucide-react";
import { fetchAgentOptions } from "../../state/gatewayActions";
import {
  effortAfterModelChange,
  effortsFor,
  hasAgentOptions,
  launchChoice,
  type AgentOptionsInfo,
  type LaunchChoice,
} from "../chat/agentOptions";
import { AgentIcon } from "../common/AgentIcon";

export interface CreateSurfaceParams {
  workspaceId: string;
  command?: string;
  launch?: LaunchChoice;
}

interface NewSurfaceModalProps {
  isOpen: boolean;
  workspaceId: string;
  workspaceTitle: string;
  onClose: () => void;
  onCreate: (params: CreateSurfaceParams) => Promise<void>;
}

interface AgentPreset {
  id: string;
  name: string;
  desc: string;
  command: string;
  agentKind?: string;
}

const PRESETS: AgentPreset[] = [
  {
    id: "shell",
    name: "Terminal",
    desc: "Login shell",
    command: "",
  },
  {
    id: "claude",
    name: "Claude Code",
    desc: "claude",
    command: "claude",
    agentKind: "claude",
  },
  {
    id: "agy",
    name: "Antigravity",
    desc: "agy",
    command: "agy",
    agentKind: "antigravity",
  },
  {
    id: "codex",
    name: "Codex",
    desc: "codex",
    command: "codex",
    agentKind: "codex",
  },
  {
    id: "opencode",
    name: "OpenCode",
    desc: "opencode",
    command: "opencode",
    agentKind: "opencode",
  },
  {
    id: "kiro",
    name: "Kiro",
    desc: "kiro-cli",
    command: "kiro-cli",
    agentKind: "kiro",
  },
];

/** Mounts the dialog only while open, so every opening starts fresh with no keyboard. */
export function NewSurfaceModal(props: NewSurfaceModalProps) {
  return props.isOpen ? <NewSurfaceDialog {...props} /> : null;
}

const FIELD =
  "w-full h-11 lg:h-9 rounded-lg bg-bg border border-line-strong px-3 text-[16px] lg:text-[13px] text-fg";
const SUBMIT =
  "h-11 px-5 rounded-lg bg-accent hover:bg-accent-strong disabled:opacity-50 text-[14px] font-semibold text-bg shrink-0 transition-colors";

/** One tap on a row opens the tab. Model/effort and a custom command are one step further, for when needed. */
function NewSurfaceDialog({
  workspaceId,
  workspaceTitle,
  onClose,
  onCreate,
}: NewSurfaceModalProps) {
  /** Row whose extra fields are open: a preset id (model/effort) or "custom". */
  const [expanded, setExpanded] = useState<string | null>(null);
  const [customCommand, setCustomCommand] = useState("");
  const [creating, setCreating] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [optionsInfo, setOptionsInfo] = useState<AgentOptionsInfo | null>(null);
  const [model, setModel] = useState<string | null>(null);
  const [effort, setEffort] = useState<string | null>(null);

  const optionKind = PRESETS.find((p) => p.id === expanded)?.agentKind ?? null;
  const efforts = optionsInfo && model ? effortsFor(optionsInfo, model) : [];

  useEffect(() => {
    setOptionsInfo(null);
    setModel(null);
    setEffort(null);
    if (!optionKind) return;
    let cancelled = false;
    fetchAgentOptions(optionKind)
      .then((r) => !cancelled && setOptionsInfo(r))
      .catch(
        () => !cancelled && setError("Couldn't load models. You can still open with defaults."),
      );
    return () => {
      cancelled = true;
    };
  }, [optionKind]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !creating) onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [creating, onClose]);

  const create = async (id: string, command: string, launch?: LaunchChoice) => {
    if (creating) return;
    setCreating(id);
    setError(null);
    try {
      await onCreate({ workspaceId, command: command || undefined, launch });
      onClose();
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : "Failed to create tab");
    } finally {
      setCreating(null);
    }
  };

  const toggle = (id: string) => {
    setError(null);
    setExpanded((cur) => (cur === id ? null : id));
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-end md:items-center justify-center md:p-4 bg-black/65 animate-fade-in"
      onClick={() => {
        if (!creating) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="New tab"
        onClick={(e) => e.stopPropagation()}
        className="w-full md:max-w-sm rounded-t-2xl md:rounded-2xl bg-surface text-fg shadow-2xl overflow-hidden flex flex-col max-h-full"
      >
        <div className="flex items-center justify-between pl-4 pr-2 h-13 shrink-0">
          <div className="min-w-0 flex items-baseline gap-2">
            <h2 className="text-[15px] font-semibold text-fg shrink-0">New tab</h2>
            <p className="text-[12.5px] text-muted truncate">{workspaceTitle}</p>
          </div>
          <button
            type="button"
            onClick={onClose}
            disabled={creating !== null}
            aria-label="Close"
            className="w-10 h-10 rounded-lg text-muted hover:text-fg hover:bg-raised flex items-center justify-center transition-colors"
          >
            <X className="w-5 h-5" />
          </button>
        </div>

        <div className="overflow-y-auto scrollbar-sleek pb-[max(env(safe-area-inset-bottom,0px),8px)]">
          {error && (
            <div
              role="alert"
              className="mx-4 mb-2 px-3 py-2 rounded-lg bg-status-err/10 text-status-err text-[13px]"
            >
              {error}
            </div>
          )}

          {PRESETS.map((preset) => (
            <div key={preset.id}>
              <div className="flex items-center pr-2">
                <button
                  type="button"
                  disabled={creating !== null}
                  onClick={() => void create(preset.id, preset.command)}
                  aria-label={preset.name}
                  className="flex-1 min-w-0 flex items-center gap-3 pl-4 min-h-[50px] text-left hover:bg-raised active:bg-raised disabled:opacity-50 transition-colors"
                >
                  {preset.agentKind ? (
                    <AgentIcon kind={preset.agentKind} size={20} className="shrink-0" />
                  ) : (
                    <Terminal className="w-5 h-5 text-muted shrink-0" />
                  )}
                  <span className="text-[15px] font-medium text-fg">{preset.name}</span>
                  {!preset.agentKind && (
                    <span className="text-[12.5px] text-dim truncate">{preset.desc}</span>
                  )}
                  {creating === preset.id && (
                    <Loader2 className="w-4 h-4 animate-spin text-muted ml-auto mr-2" />
                  )}
                </button>
                {preset.agentKind && hasAgentOptions(preset.agentKind) && (
                  <button
                    type="button"
                    disabled={creating !== null}
                    onClick={() => toggle(preset.id)}
                    aria-expanded={expanded === preset.id}
                    aria-label={`Choose model for ${preset.name}`}
                    title="Choose model"
                    className={`w-11 h-11 rounded-lg flex items-center justify-center shrink-0 hover:bg-raised transition-colors ${
                      expanded === preset.id ? "text-fg bg-raised" : "text-muted"
                    }`}
                  >
                    <SlidersHorizontal className="w-[18px] h-[18px]" />
                  </button>
                )}
              </div>

              {expanded === preset.id && (
                <form
                  onSubmit={(e) => {
                    e.preventDefault();
                    void create(
                      preset.id,
                      preset.command,
                      optionKind ? launchChoice(optionKind, model, effort) : undefined,
                    );
                  }}
                  className="px-4 pt-1 pb-3 space-y-2"
                >
                  <select
                    aria-label="Model"
                    value={model ?? ""}
                    disabled={!optionsInfo}
                    onChange={(e) => {
                      const next = e.target.value || null;
                      setModel(next);
                      setEffort((cur) =>
                        next && optionsInfo ? effortAfterModelChange(optionsInfo, next, cur) : cur,
                      );
                    }}
                    className={FIELD}
                  >
                    <option value="">Default model</option>
                    {optionsInfo?.models
                      .filter((m) => !m.hidden)
                      .map((m) => (
                        <option key={m.id} value={m.id}>
                          {m.label}
                        </option>
                      ))}
                  </select>
                  {efforts.length > 0 && (
                    <select
                      aria-label="Effort"
                      value={effort ?? ""}
                      onChange={(e) => setEffort(e.target.value || null)}
                      className={FIELD}
                    >
                      <option value="">Default effort</option>
                      {efforts.map((e) => (
                        <option key={e.value} value={e.value}>
                          {e.label}
                        </option>
                      ))}
                    </select>
                  )}
                  <button type="submit" disabled={creating !== null} className={`${SUBMIT} w-full`}>
                    Open {preset.name}
                  </button>
                </form>
              )}
            </div>
          ))}

          <button
            type="button"
            disabled={creating !== null}
            onClick={() => toggle("custom")}
            aria-expanded={expanded === "custom"}
            className="w-full flex items-center gap-3 px-4 min-h-[50px] text-left hover:bg-raised active:bg-raised transition-colors"
          >
            <SquareTerminal className="w-5 h-5 text-muted shrink-0" />
            <span className="text-[15px] font-medium text-fg">Run a command…</span>
          </button>
          {expanded === "custom" && (
            <form
              onSubmit={(e) => {
                e.preventDefault();
                void create("custom", customCommand.trim());
              }}
              className="px-4 pb-3 flex gap-2"
            >
              <input
                type="text"
                value={customCommand}
                onChange={(event) => setCustomCommand(event.target.value)}
                placeholder="e.g. htop, python3 main.py"
                aria-label="Command"
                autoFocus
                autoCapitalize="off"
                autoCorrect="off"
                spellCheck={false}
                // Once the keyboard has settled, keep the field visible above it.
                onFocus={(e) => {
                  const el = e.currentTarget;
                  setTimeout(() => el.scrollIntoView({ block: "nearest" }), 350);
                }}
                className={`${FIELD} font-mono min-w-0 flex-1 placeholder-dim`}
              />
              <button
                type="submit"
                disabled={creating !== null || !customCommand.trim()}
                className={SUBMIT}
              >
                Run
              </button>
            </form>
          )}
        </div>
      </div>
    </div>
  );
}
