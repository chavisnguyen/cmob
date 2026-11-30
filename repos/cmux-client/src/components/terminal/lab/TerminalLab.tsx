import { useCallback, useEffect, useRef, useState } from "react";
import { FitAddon } from "@xterm/addon-fit";
import { Terminal as XTerm } from "@xterm/xterm";
import { WTerm } from "@wterm/dom";
import { GhosttyCore } from "@wterm/ghostty";
import "@wterm/dom/src/terminal.css";
import "@xterm/xterm/css/xterm.css";
import { DEMO_RENDER_GRID } from "../../../demo/demoData";
import type { RenderGridData } from "../../../protocol/rpc";
import { convertRenderGridToAnsi } from "../renderGridToAnsi";

/**
 * Throwaway comparison page (`?lab=terminal`): the same bytes into wterm (libghostty core, DOM
 * text) and into the xterm.js engine used by the app, to judge touch selection, copy, keyboard,
 * scrolling and speed on a real phone. See `.context/terminal_engine_evaluation.md`.
 */

type Engine = "wterm" | "xterm";

const SAMPLE_LINES: string[] = [
  "\x1b[1;36m== selection / copy test ==\x1b[0m",
  "Long soft-wrapped line (should copy as ONE line): " +
    "the quick brown fox jumps over the lazy dog ".repeat(5),
  "Path:  /Users/chavis/Documents/personal/product/cmux-mobile/repos/cmux-client/src/App.tsx:42",
  "Link:  https://github.com/vercel-labs/wterm/issues/297",
  "Vietnamese: Xin chào, tiếng Việt có dấu: ắ ằ ẳ ẵ ặ ễ ợ ữ ỳ đ",
  "Box:   ┌──────┬──────┐ ✓ ✗ ● ○ ▶ λ → 日本語 😀",
  "\x1b[31mred\x1b[0m \x1b[32mgreen\x1b[0m \x1b[33myellow\x1b[0m \x1b[34mblue\x1b[0m \x1b[1;4mbold underline\x1b[0m",
  "\x1b[38;2;255;140;0mtruecolor orange\x1b[0m  \x1b[48;2;40;60;120m bg block \x1b[0m",
  "",
];

function sampleText(extraLines: number): string {
  const parts = SAMPLE_LINES.map((l) => `${l}\r\n`);
  for (let i = 1; i <= extraLines; i++) {
    parts.push(
      `line ${String(i).padStart(4, "0")}  ${"abcdefghij".repeat(3)} \x1b[2m${i}\x1b[0m\r\n`,
    );
  }
  return parts.join("");
}

export default function TerminalLab() {
  const [engine, setEngine] = useState<Engine>("wterm");
  const [status, setStatus] = useState("loading…");
  const [selection, setSelection] = useState("");
  const [fps, setFps] = useState<string>("");
  const hostRef = useRef<HTMLDivElement>(null);
  const writeRef = useRef<(s: string) => void>(() => {});
  const selectionRef = useRef<() => string>(() => "");
  const readTextRef = useRef<() => Promise<string>>(() => Promise.resolve(""));

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    host.replaceChildren();
    let disposed = false;
    let cleanup = () => {};
    setStatus("loading…");
    setSelection("");

    const seed = (write: (s: string) => void) => {
      write(convertRenderGridToAnsi(DEMO_RENDER_GRID).ansiPayload);
      write("\r\n" + sampleText(120));
    };

    if (engine === "wterm") {
      void (async () => {
        const core = await GhosttyCore.load({ scrollbackLines: 5000 });
        if (disposed) return;
        const el = document.createElement("div");
        el.style.height = "100%";
        host.appendChild(el);
        const term = new WTerm(el, {
          core,
          cols: 80,
          rows: 24,
          autoResize: true,
          // Local echo so typing, paste and the soft keyboard can be tried without a PTY.
          onData: (d) => term.write(d === "\r" ? "\r\n" : d),
          onResize: (c, r) => setStatus(`wterm · ghostty core · ${c}×${r}`),
        });
        await term.init();
        if (disposed) {
          term.destroy();
          return;
        }
        writeRef.current = (s) => term.write(s);
        selectionRef.current = () => term.getSelectionText() ?? "";
        readTextRef.current = async () => (await term.readText()) ?? "";
        setStatus(`wterm · ghostty core · ${term.cols}×${term.rows}`);
        seed((s) => term.write(s));
        cleanup = () => term.destroy();
      })().catch((e: unknown) => setStatus(`wterm failed: ${String(e)}`));
    } else {
      const term = new XTerm({
        fontSize: 13,
        scrollback: 5000,
        convertEol: false,
        theme: { background: "#1e1e1e", foreground: "#d4d4d4" },
      });
      const fit = new FitAddon();
      term.loadAddon(fit);
      term.open(host);
      fit.fit();
      term.onData((d) => term.write(d === "\r" ? "\r\n" : d));
      writeRef.current = (s) => term.write(s);
      selectionRef.current = () => term.getSelection();
      readTextRef.current = () => {
        const b = term.buffer.active;
        const out: string[] = [];
        for (let i = 0; i < b.length; i++) out.push(b.getLine(i)?.translateToString(true) ?? "");
        return Promise.resolve(out.join("\n"));
      };
      setStatus(`xterm.js · ${term.cols}×${term.rows}`);
      seed((s) => term.write(s));
      cleanup = () => term.dispose();
    }

    return () => {
      disposed = true;
      cleanup();
      host.replaceChildren();
    };
  }, [engine]);

  // What would be copied: poll the engine's own selection text.
  useEffect(() => {
    const update = () => setSelection(selectionRef.current());
    document.addEventListener("selectionchange", update);
    const timer = setInterval(update, 500);
    return () => {
      document.removeEventListener("selectionchange", update);
      clearInterval(timer);
    };
  }, []);

  const flood = useCallback(() => {
    // 2000 colored lines written in 40-line chunks; reports how long the main thread was busy.
    const start = performance.now();
    let n = 0;
    const tick = () => {
      let chunk = "";
      for (let i = 0; i < 40; i++, n++) {
        chunk += `\x1b[3${(n % 6) + 1}mflood ${n} ${"=".repeat(n % 60)}\x1b[0m\r\n`;
      }
      writeRef.current(chunk);
      if (n < 2000) requestAnimationFrame(tick);
      else setFps(`2000 lines in ${Math.round(performance.now() - start)} ms`);
    };
    tick();
  }, []);

  /** Applies full-screen frames the way the app does (clear + rewrite everything) and times them. */
  const benchFrames = useCallback(async (scrollbackRows: number) => {
    const cols = 59;
    const rows = 41;
    const spans = (count: number, offset: number) =>
      Array.from({ length: count }, (_, row) => [
        { row, column: 0, style_id: 1, text: `${offset + row} `.padEnd(8, " ") },
        { row, column: 8, style_id: 0, text: "x".repeat(cols - 10) },
      ]).flat();
    const grid: RenderGridData = {
      ...DEMO_RENDER_GRID,
      columns: cols,
      rows,
      scrollback_rows: scrollbackRows,
      scrollback_spans: spans(scrollbackRows, 0),
      row_spans: spans(rows, scrollbackRows),
      styles: [{ id: 0 }, { id: 1, foreground: "#38bdf8", bold: true }],
    };
    const payload = convertRenderGridToAnsi(grid).ansiPayload;
    const times: number[] = [];
    for (let i = 0; i < 20; i++) {
      const start = performance.now();
      writeRef.current(payload);
      await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
      times.push(performance.now() - start);
    }
    const avg = times.reduce((a, b) => a + b, 0) / times.length;
    setFps(
      `${scrollbackRows}+${rows} rows × ${cols}: avg ${avg.toFixed(1)} ms/frame, max ${Math.max(...times).toFixed(1)} ms`,
    );
  }, []);

  const copyViaApi = useCallback(async () => {
    const text = selectionRef.current();
    try {
      await navigator.clipboard.writeText(text);
      setFps(`clipboard.writeText ok (${text.length} chars)`);
    } catch (e) {
      setFps(`clipboard.writeText failed: ${String(e)}`);
    }
  }, []);

  return (
    <div className="h-dvh flex flex-col bg-bg text-fg text-[12px]">
      <div className="flex items-center gap-1.5 p-2 border-b border-line flex-wrap">
        {(["wterm", "xterm"] as const).map((e) => (
          <button
            key={e}
            type="button"
            onClick={() => setEngine(e)}
            className={`h-7 px-2.5 rounded-md border border-line ${
              engine === e ? "bg-raised text-fg" : "text-muted"
            }`}
          >
            {e === "wterm" ? "wterm (ghostty)" : "xterm.js"}
          </button>
        ))}
        <button type="button" onClick={flood} className="h-7 px-2.5 rounded-md border border-line">
          Flood 2000
        </button>
        <button
          type="button"
          onClick={() => void benchFrames(0)}
          className="h-7 px-2.5 rounded-md border border-line"
        >
          Bench 41 rows
        </button>
        <button
          type="button"
          onClick={() => void benchFrames(500)}
          className="h-7 px-2.5 rounded-md border border-line"
        >
          Bench +500 scrollback
        </button>
        <button
          type="button"
          onClick={() => void copyViaApi()}
          className="h-7 px-2.5 rounded-md border border-line"
        >
          Copy selection
        </button>
        <button
          type="button"
          onClick={() => void readTextRef.current().then((t) => setSelection(t.slice(-600)))}
          className="h-7 px-2.5 rounded-md border border-line"
        >
          Read buffer
        </button>
      </div>
      <div className="px-2 py-1 text-dim font-mono truncate">
        {status}
        {fps ? ` · ${fps}` : ""}
      </div>
      <div ref={hostRef} className="flex-1 min-h-0 overflow-hidden bg-[#1e1e1e]" />
      <div className="border-t border-line p-2 max-h-[22vh] overflow-auto">
        <div className="text-dim mb-1">
          Selection as the engine sees it ({selection.length} chars):
        </div>
        <pre className="whitespace-pre-wrap break-all font-mono text-[11px]">
          {selection || "—"}
        </pre>
      </div>
    </div>
  );
}
