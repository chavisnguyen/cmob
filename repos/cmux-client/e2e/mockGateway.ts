import type { Page, WebSocketRoute } from "@playwright/test";

/**
 * Scripted stand-in for cmux-gateway at the WebSocket layer: speaks the real wire protocol
 * (`{type:"auth"}` -> `auth_ok`, JSON-RPC `{id, method, params}` -> `{id, result|error}`, pushes `{event, data}`),
 * so tests drive the real transport, reducers and UI. Frame shapes: `repos/cmux-gateway/src/protocol/rpc.rs`
 * (`JsonRpcResponse::result/error/event_value`), `protocol/auth.rs`, `services/session_state.rs`.
 */

export const TOKEN = "e2e-token";

export interface Turn {
  id: string;
  surface_id?: string;
  role: "user" | "assistant" | "system";
  timestamp?: number;
  events: Record<string, unknown>[];
}

export type Lifecycle = "idle" | "working" | "waiting" | "done" | "error";

export interface SessionState {
  lifecycle: Lifecycle;
  turns: Turn[];
  activity?: string | null;
  awaiting_prompt?: string | null;
  active_subagents?: unknown[];
  active_background_tasks?: unknown[];
}

type Handler = (params: Record<string, unknown>) => unknown;

export const SURFACE_ID = "surf-claude";
export const WORKSPACE_ID = "ws-1";

export function workspaceTree(status = "idle") {
  return {
    workspaces: [
      {
        id: WORKSPACE_ID,
        ref: "workspace:1",
        title: "cmob",
        pinned: false,
        selected: true,
        status,
        current_directory: "~/cmob",
        surfaces: [
          {
            id: SURFACE_ID,
            ref: "surface:1",
            title: "Claude Code",
            surface_type: "terminal",
            selected: true,
            focused: true,
            unread_count: 0,
            agent: { session_id: "sess-1", agent_kind: "claude", status },
          },
        ],
      },
    ],
  };
}

export class MockGateway {
  readonly calls: { method: string; params: Record<string, unknown> }[] = [];
  private ws: WebSocketRoute | null = null;
  private readonly handlers = new Map<string, Handler>();
  session: SessionState = { lifecycle: "idle", turns: [] };
  usage: unknown = { providers: [], updated_at: Date.now() };

  constructor() {
    this.on("mobile.workspace.tree", () => workspaceTree(this.surfaceStatus()));
    this.on("mobile.workspace.list", () => workspaceTree(this.surfaceStatus()));
    this.on("mobile.chat.subscribe", (p) => {
      setTimeout(() => this.pushSession(), 30);
      return { subscribed: true, surface_id: p.surface_id, event: "mobile.chat.update" };
    });
    this.on("mobile.chat.unsubscribe", (p) => ({ unsubscribed: true, surface_id: p.surface_id }));
    this.on("mobile.chat.readSession", () => this.sessionFrame());
    this.on("mobile.chat.send", () => ({ ok: true }));
    this.on("mobile.chat.interrupt", () => ({ ok: true }));
    this.on("mobile.usage.get", () => this.usage);
    this.on("mobile.client.viewing", () => ({ ok: true }));
    this.on("mobile.host.status", () => ({ cmux_alive: true }));
    this.on("mobile.push.vapidKey", () => ({ public_key: null }));
    this.on("mobile.agent.options", () => ({ models: [], efforts: [] }));
  }

  on(method: string, handler: Handler): void {
    this.handlers.set(method, handler);
  }

  async install(page: Page): Promise<void> {
    await page.addInitScript((token) => {
      localStorage.setItem("cmux_token", token);
    }, TOKEN);
    await page.routeWebSocket(/\/ws$/, (ws) => {
      this.ws = ws;
      ws.onMessage((raw) => this.handle(ws, String(raw)));
    });
  }

  private surfaceStatus(): string {
    const lc = this.session.lifecycle;
    return lc === "working" ? "running" : lc === "waiting" ? "waiting" : "idle";
  }

  private handle(ws: WebSocketRoute, raw: string): void {
    const msg = JSON.parse(raw) as {
      type?: string;
      id?: unknown;
      method?: string;
      params?: Record<string, unknown>;
    };
    if (msg.type === "auth") {
      ws.send(JSON.stringify({ type: "auth_ok", capabilities: [], gateway_version: "e2e" }));
      return;
    }
    if (!msg.method) return;
    const params = msg.params ?? {};
    this.calls.push({ method: msg.method, params });
    const handler = this.handlers.get(msg.method);
    if (!handler) {
      ws.send(
        JSON.stringify({
          id: msg.id,
          error: { code: -32601, message: `Method not found: ${msg.method}` },
        }),
      );
      return;
    }
    ws.send(JSON.stringify({ id: msg.id, result: handler(params) }));
  }

  sessionFrame(): Record<string, unknown> {
    const s = this.session;
    return {
      update_kind: "snapshot",
      session_id: "sess-1",
      surface_id: SURFACE_ID,
      agent_kind: "claude",
      is_working: s.lifecycle === "working",
      lifecycle_state: s.lifecycle,
      activity: s.activity ?? null,
      last_event: null,
      last_subtitle: null,
      awaiting_prompt: s.awaiting_prompt ?? null,
      has_more: false,
      before_offset: null,
      total_turns: s.turns.length,
      turns: s.turns.map((t) => ({ surface_id: SURFACE_ID, ...t })),
      active_subagents: s.active_subagents ?? [],
      active_background_tasks: s.active_background_tasks ?? [],
      startup_dialog: null,
    };
  }

  /** Replace the session state and push it the way `chat_stream.rs` does on change. */
  setSession(next: Partial<SessionState>): void {
    this.session = { ...this.session, ...next };
    this.pushSession();
  }

  pushSession(): void {
    this.ws?.send(JSON.stringify({ event: "mobile.chat.update", data: this.sessionFrame() }));
  }

  sent(method: string) {
    return this.calls.filter((c) => c.method === method);
  }
}

export const user = (id: string, text: string): Turn => ({
  id,
  role: "user",
  events: [{ kind: "user", text }],
});
export const assistant = (id: string, text: string, done = true): Turn => ({
  id,
  role: "assistant",
  events: [{ kind: "assistant", text }, ...(done ? [{ kind: "done" }] : [])],
});

/** Workspaces -> cmob -> Claude Code chat. */
export async function openChat(page: Page): Promise<void> {
  await page.goto("/");
  await page.getByRole("button", { name: /^cmob 1 tab/ }).click();
  await page.getByText("Claude Code").first().click();
  await page.getByPlaceholder(/Message Claude Code/).waitFor();
}

/** UI signals of "the agent is working": the composer's Stop button and the live activity line. */
export const ui = {
  stop: (page: Page) => page.getByRole("button", { name: "Stop", exact: true }),
  send: (page: Page) => page.getByRole("button", { name: "Send", exact: true }),
  activity: (page: Page) => page.locator("[data-native-chat-turn-activity]"),
  composer: (page: Page) => page.getByPlaceholder(/Message Claude Code/),
};
