import { FileText, Globe, Terminal } from "lucide-react";
import type { SurfaceNode } from "../../protocol/rpc";
import { AgentIcon } from "./AgentIcon";

/** Icon for a tab: the agent's brand mark, or its type. Only agents carry colour. */
export function SurfaceGlyph({ surface, size = 17 }: { surface: SurfaceNode; size?: number }) {
  if (surface.surface_type !== "markdown" && surface.surface_type !== "browser" && surface.agent) {
    return <AgentIcon kind={surface.agent.agent_kind} size={size} className="shrink-0" />;
  }
  const Icon =
    surface.surface_type === "markdown"
      ? FileText
      : surface.surface_type === "browser"
        ? Globe
        : Terminal;
  return <Icon width={size} height={size} className="text-muted shrink-0" aria-hidden="true" />;
}
