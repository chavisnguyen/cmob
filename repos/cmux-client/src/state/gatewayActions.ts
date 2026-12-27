import type { PairingOffer } from "../protocol/pairing";
import {
  RPC_METHODS,
  type AgentOptionsInfo,
  type ChatImageResult,
  type FileReadResult,
  type GitDiffResult,
  type GitStatus,
} from "../protocol/rpc";
import { wsClient, type ConnectionState } from "../transport/wsClient";

export type { ConnectionState };

export interface PushPreferencesResponse {
  categories: string[];
  muted_categories: string[];
}

export type GitWriteOp = "stage" | "unstage" | "discard";

export function isGatewayConnected(): boolean {
  return wsClient.getState() === "connected";
}

export function reconnectGateway(): void {
  wsClient.connect();
}

export function proposeHostPairing(offer: PairingOffer): boolean {
  return wsClient.proposePairing(offer);
}

export function fetchAgentOptions(
  agentKind: string,
  surfaceId?: string,
): Promise<AgentOptionsInfo> {
  return wsClient.call<AgentOptionsInfo>(RPC_METHODS.AGENT_OPTIONS, {
    agent_kind: agentKind,
    ...(surfaceId ? { surface_id: surfaceId } : {}),
  });
}

export function setAgentOption(params: {
  surfaceId: string;
  agentKind: string;
  option: "model" | "effort" | "fast" | "picker";
  value?: string;
}): Promise<{ status: string; session_id?: string }> {
  return wsClient.call<{ status: string; session_id?: string }>(
    RPC_METHODS.CHAT_SET_OPTION,
    {
      surface_id: params.surfaceId,
      agent_kind: params.agentKind,
      option: params.option,
      value: params.value,
    },
    { timeoutMs: 30_000 },
  );
}

export async function fetchChatImageDataUrl(params: {
  surfaceId: string;
  sessionId?: string;
  imageId: string;
}): Promise<string> {
  const img = await wsClient.call<ChatImageResult>(RPC_METHODS.CHAT_READ_IMAGE, {
    surface_id: params.surfaceId,
    session_id: params.sessionId,
    image_id: params.imageId,
  });
  return `data:${img.media_type};base64,${img.data}`;
}

export function readWorkspaceOrMarkdownFile(params: {
  surfaceId?: string;
  workspaceId?: string;
  /** Agent session whose cwd relative chat paths are resolved against first. */
  sessionId?: string;
  path?: string;
  sinceMtimeMs: number | null;
}): Promise<FileReadResult> {
  const since = params.sinceMtimeMs === null ? {} : { since_mtime_ms: params.sinceMtimeMs };
  if (params.surfaceId) {
    return wsClient.call<FileReadResult>(RPC_METHODS.MARKDOWN_READ, {
      surface_id: params.surfaceId,
      ...(params.path ? { path: params.path } : {}),
      ...since,
    });
  }
  return wsClient.call<FileReadResult>(RPC_METHODS.FILE_READ, {
    workspace_id: params.workspaceId,
    ...(params.sessionId ? { session_id: params.sessionId } : {}),
    path: params.path,
    ...since,
  });
}

export function readWorkspaceCodeFile(params: {
  workspaceId: string;
  path: string;
}): Promise<FileReadResult> {
  return wsClient.call<FileReadResult>(RPC_METHODS.FILE_READ, {
    workspace_id: params.workspaceId,
    path: params.path,
  });
}

export function listAuthorizedDevices(): Promise<{ devices?: unknown }> {
  return wsClient.call<{ devices?: unknown }>(RPC_METHODS.DEVICE_LIST);
}

export function revokeAuthorizedDevice(deviceId: string): Promise<unknown> {
  return wsClient.call(RPC_METHODS.DEVICE_REVOKE, { device_id: deviceId });
}

export function fetchPushPreferences(endpoint: string): Promise<PushPreferencesResponse> {
  return wsClient.call<PushPreferencesResponse>(RPC_METHODS.PUSH_PREFERENCES, { endpoint });
}

export function savePushPreferences(
  endpoint: string,
  mutedCategories: string[],
): Promise<PushPreferencesResponse> {
  return wsClient.call<PushPreferencesResponse>(RPC_METHODS.PUSH_PREFERENCES, {
    endpoint,
    muted_categories: mutedCategories,
  });
}

export function fetchGitStatus(workspaceId: string): Promise<{ status: GitStatus }> {
  return wsClient.call<{ status: GitStatus }>(RPC_METHODS.GIT_STATUS, {
    workspace_id: workspaceId,
  });
}

export function fetchGitDiff(params: {
  workspaceId: string;
  path: string;
  staged: boolean;
  untracked?: boolean;
}): Promise<GitDiffResult> {
  return wsClient.call<GitDiffResult>(RPC_METHODS.GIT_DIFF, {
    workspace_id: params.workspaceId,
    path: params.path,
    staged: params.staged,
    ...(params.untracked !== undefined ? { untracked: params.untracked } : {}),
  });
}

export function mutateGitFile(params: {
  workspaceId: string;
  op: GitWriteOp;
  path?: string;
  all?: boolean;
}): Promise<{ status: GitStatus }> {
  const method =
    params.op === "stage"
      ? RPC_METHODS.GIT_STAGE
      : params.op === "unstage"
        ? RPC_METHODS.GIT_UNSTAGE
        : RPC_METHODS.GIT_DISCARD;
  return wsClient.call<{ status: GitStatus }>(method, {
    workspace_id: params.workspaceId,
    ...(params.all ? { all: true } : { path: params.path }),
  });
}
