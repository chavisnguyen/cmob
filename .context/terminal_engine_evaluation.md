# Terminal engine evaluation (2026-11-29)

Goal: phone terminal where text selection/copy/paste behaves like normal text.

## Evidence (read from source / `gh` on 2026-11-29)
| Engine | Render | Touch selection | Source |
|---|---|---|---|
| xterm.js 6.0.0 (previous default) | canvas/WebGL | none; upstream issue xtermjs/xterm.js#5377 open | goodfirstissue.org/xtermjs/xterm.js/issues/5377 |
| ghostty-web 0.4.0 (coder) | canvas | mouse only: `lib/selection-manager.ts` has `mousedown`/`contextmenu`, no touch/pointer | github.com/coder/ghostty-web |
| hterm (libapps) | DOM `x-row`, native `getSelection()` (`hterm_terminal.js:750,3268`) | likely; npm `hterm` is 2.0.2, GitHub repo archived 2022 | chromium.googlesource.com/apps/libapps |
| **wterm 0.6.1** (vercel-labs, 3.7k stars, Apache-2.0, "Labs experiment") | DOM text rows; pluggable core, `@wterm/ghostty` = libghostty | native selection/copy on mounted rows | github.com/vercel-labs/wterm, `node_modules/@wterm/dom/README.md` |

## Integration
- `src/components/terminal/useWtermInstance.ts` mirrors `useXtermInstance.ts`; `RawTerminalView.tsx` picks the hook once per page load via `terminalEngine.ts` (`?term=wterm|xterm`, remembered in `localStorage.cmob_term_engine`; default is `wterm` since 0.3.5; `?term=xterm` is the escape hatch back to xterm.js).
- `terminalHandle.ts` is the engine-neutral surface used by `useTerminalViewportGestures.ts`.
- wterm clears any selection on every `write` (dom README "Selecting and copying text"), and `convertRenderGridToAnsi` rewrites the whole screen each frame (`\x1b[2J\x1b[3J` + scrollback + viewport). So frames are held while a selection exists (`selectionHold`, pill "Live updates paused · tap to resume").
- Throwaway comparison page: `/?lab=terminal` (`components/terminal/lab/`).

## Verified in desktop Chrome (dev server over LAN IP)
- wterm renders the demo `render_grid` inside the real `RawTerminalView` (24 rows, colours, theme vars applied).
- Triple-click selects a row natively; hold pill appears.
- Demo mode never pushes `mobile.terminal.update`, so any engine shows an empty terminal until "Refresh terminal" is pressed (pre-existing, `useTerminalSubscription.ts`).

## [HYPOTHESIS - UNVERIFIED] — verify on a phone
1. Long-press word select + draggable handles + OS Copy menu on iOS Safari / Android Chrome.
2. Soft keyboard, IME (Vietnamese), key repeat, paste.
3. Performance when the agent prints a lot (whole scrollback is rewritten into the DOM per frame).
4. Scroll position stays put when a frame arrives while scrolled up.
5. PTY grid size derived from measured cell size matches the painted grid.
Recipe: open the app against a real gateway, run `yes | head -2000` in a tab and try 1–4.

## Known limits
- Scrollback is whatever the gateway sends in `render_grid` (500 rows requested); real history needs a raw PTY stream (Orca model, `.context/orca_companion_analysis.md:253`).
- wterm issue #297: copying past mounted rows loses soft-wrap joining.

## Idle frame churn (measured 2026-11-30, throwaway gateway on :18099 against a scratch cmux surface)
- Idle surface, nothing typed: **25 frames / 4 s, 654 KB** (≈26 KB each with 240 scrollback rows). Consecutive frames differ only in `render_grid.render_revision` and `terminal_theme_revision`.
- Cause: `terminal_replay_fingerprint` (`services/terminal_stream.rs`) and the client `computeRenderGridFingerprint` both keyed on `render_revision`. Fix: gateway fingerprints painted content (spans, scrollback spans, styles, modes, theme colours, cursor incl. style/blink); client drops `render_revision`.
- After: **2 frames / 4 s, 52 KB**; echo of typed text 14 ms p50 / 18 ms p95 (20/20 seen).
- Server round trip was never the bottleneck: input RPC ack p50 6 ms, echo visible p50 15 ms (before fix).
- Live frames carry at most 240 scrollback rows (`anchor: viewport`); `anchor: screen` returns the requested 500.
