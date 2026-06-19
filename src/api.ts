import { invoke } from "@tauri-apps/api/core";
import { listen, UnlistenFn } from "@tauri-apps/api/event";

export type ClaudeRuntime = { kind: "native" } | { kind: "wsl"; distro: string };
export interface Project { id: string; name: string; path: string; runtime: ClaudeRuntime; added_at: string; }
export interface Space { id: string; name: string; symbol: string; projects: Project[]; }
export type PermissionMode = "default" | "acceptEdits" | "auto" | "plan" | "bypassPermissions";

export type ContentBlock =
  | { type: "text"; text: string }
  | { type: "thinking"; text: string }
  | { type: "tool_use"; id: string; name: string; input: string }
  | { type: "tool_result"; tool_use_id: string; text: string; is_error: boolean };
export interface TranscriptEvent { id: string; kind: string; timestamp?: string; blocks: ContentBlock[]; raw_type: string; }
export interface TranscriptSession {
  id: string; title?: string; first_prompt?: string; cwd?: string;
  git_branch?: string; model?: string; message_count: number; started_at?: string; last_activity?: string;
}
export interface GitFileChange { path: string; status_code: string; staged: boolean; }
export interface GitStatus { is_repository: boolean; branch?: string; ahead: number; behind: number; changes: GitFileChange[]; }
export interface RuntimeOption { runtime: ClaudeRuntime; claude_path?: string; projects_root: string; available: boolean; }
export interface DetectedRuntimes { native?: RuntimeOption; wsl: RuntimeOption[]; }

export const api = {
  loadWorkspace: () => invoke<Space[]>("load_workspace"),
  addSpace: (name: string, symbol?: string) => invoke<Space>("add_space", { name, symbol }),
  removeSpace: (spaceId: string) => invoke("remove_space", { spaceId }),
  addProject: (spaceId: string, path: string, name?: string) =>
    invoke<Project | null>("add_project", { spaceId, path, name }),
  removeProject: (projectId: string) => invoke("remove_project", { projectId }),
  detectRuntimes: () => invoke<DetectedRuntimes>("detect_runtimes"),
  startSession: (projectId: string, opts: { prompt?: string; model?: string; permissionMode?: PermissionMode; cols: number; rows: number; }) =>
    invoke<{ session_id: string }>("start_session", {
      projectId, prompt: opts.prompt, model: opts.model,
      permissionMode: opts.permissionMode, cols: opts.cols, rows: opts.rows,
    }),
  resumeSession: (projectId: string, sessionId: string, cols: number, rows: number, model?: string) =>
    invoke<{ session_id: string }>("resume_session", { projectId, sessionId, model, cols, rows }),
  writeStdin: (sessionId: string, dataB64: string) => invoke("write_stdin", { sessionId, data: dataB64 }),
  resizePty: (sessionId: string, cols: number, rows: number) => invoke("resize_pty", { sessionId, cols, rows }),
  readConversation: (projectId: string, sessionId: string) =>
    invoke<TranscriptEvent[]>("read_conversation", { projectId, sessionId }),
  listHistory: (projectId: string) => invoke<TranscriptSession[]>("list_history", { projectId }),
  gitStatus: (projectId: string) => invoke<GitStatus>("git_status", { projectId }),
  gitDiff: (projectId: string, file?: string) => invoke<string>("git_diff", { projectId, file }),
  notifyExit: (title: string, body: string) => invoke("notify_session_exit", { title, body }),
};

export function onPtyData(sessionId: string, cb: (b64: string) => void): Promise<UnlistenFn> {
  return listen<string>(`pty://${sessionId}/data`, (e) => cb(e.payload));
}
export function onPtyExit(sessionId: string, cb: (code: number) => void): Promise<UnlistenFn> {
  return listen<number>(`pty://${sessionId}/exit`, (e) => cb(e.payload));
}
export function onTranscriptChanged(projectId: string, cb: () => void): Promise<UnlistenFn> {
  return listen(`transcript://${projectId}/changed`, () => cb());
}
