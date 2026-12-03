import type { ReactElement } from "react";

function formatHostVersion(version?: string): string | null {
  const trimmed = version?.trim();
  if (!trimmed) return null;
  return trimmed.startsWith("v") || trimmed.startsWith("V") ? trimmed : `v${trimmed}`;
}

export function HostVersionBadge({ version }: { version?: string }): ReactElement | null {
  const label = formatHostVersion(version);
  if (!label) return null;
  return (
    <span
      title={`cmob server ${label}`}
      className="inline-flex items-center px-1.5 py-0.5 rounded bg-raised border border-line/70 text-[10.5px] font-mono leading-none text-muted shrink-0"
    >
      {label}
    </span>
  );
}
