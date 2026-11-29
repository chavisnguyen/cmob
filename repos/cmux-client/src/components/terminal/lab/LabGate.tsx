import { lazy, Suspense, type ReactNode } from "react";

const TerminalLab = lazy(() => import("./TerminalLab"));

/** Renders the throwaway terminal-engine page for `/?lab=terminal`, otherwise `children`. */
export function LabGate({ children }: { children: ReactNode }) {
  const showLab =
    typeof window !== "undefined" &&
    new URLSearchParams(window.location.search).get("lab") === "terminal";
  if (!showLab) return children;
  return (
    <Suspense fallback={null}>
      <TerminalLab />
    </Suspense>
  );
}
