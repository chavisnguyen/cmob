import { createContext, useContext } from "react";

/** Opens a workspace/plan file path mentioned in chat (null when no viewer is available). */
export type OpenChatFile = (path: string, line?: number) => void;

export const ChatFileLinkContext = createContext<OpenChatFile | null>(null);

export function useOpenChatFile(): OpenChatFile | null {
  return useContext(ChatFileLinkContext);
}
