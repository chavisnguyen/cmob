export type TerminalEngine = "xterm" | "wterm";

export const TERMINAL_ENGINE_STORAGE_KEY = "cmob_term_engine";

function asEngine(value: string | null | undefined): TerminalEngine | null {
  return value === "xterm" || value === "wterm" ? value : null;
}

/**
 * Picks the terminal engine: `?term=wterm|xterm` in the URL wins (and is remembered), then the
 * remembered choice, then `fallback`.
 */
export function resolveTerminalEngine(
  search: string,
  stored: string | null,
  fallback: TerminalEngine,
): { engine: TerminalEngine; persist: TerminalEngine | null } {
  const fromUrl = asEngine(new URLSearchParams(search).get("term"));
  if (fromUrl) return { engine: fromUrl, persist: fromUrl };
  return { engine: asEngine(stored) ?? fallback, persist: null };
}

export const DEFAULT_TERMINAL_ENGINE: TerminalEngine = "xterm";

/** Reads the engine once per page load (the hook choice in `RawTerminalView` must not change). */
export function loadTerminalEngine(): TerminalEngine {
  if (typeof window === "undefined") return DEFAULT_TERMINAL_ENGINE;
  let stored: string | null = null;
  try {
    stored = window.localStorage.getItem(TERMINAL_ENGINE_STORAGE_KEY);
  } catch {
    stored = null;
  }
  const { engine, persist } = resolveTerminalEngine(
    window.location.search,
    stored,
    DEFAULT_TERMINAL_ENGINE,
  );
  if (persist) {
    try {
      window.localStorage.setItem(TERMINAL_ENGINE_STORAGE_KEY, persist);
    } catch {
      // Private mode: the URL choice still applies for this page load.
    }
  }
  return engine;
}
