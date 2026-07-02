import { invoke } from "@tauri-apps/api/core";
import { listen, UnlistenFn } from "@tauri-apps/api/event";

export type ClaudeRuntime = { kind: "native" } | { kind: "wsl"; distro: string };
export interface Project { id: string; name: string; path: string; runtime: ClaudeRuntime; added_at: string; description?: string; }
export interface Space { id: string; name: string; symbol: string; projects: Project[]; description?: string; }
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
export interface GitOpResult { ok: boolean; stdout: string; stderr: string; }
export interface GitCommit { sha: string; short_sha: string; author: string; date: string; subject: string; }
export interface GitBranch { name: string; is_current: boolean; }
export interface GitStash { index: number; message: string; }
export interface RuntimeOption { runtime: ClaudeRuntime; claude_path?: string; projects_root: string; available: boolean; }
export interface DetectedRuntimes { native?: RuntimeOption; wsl: RuntimeOption[]; }

export interface UsageSummary {
  turns: number; input_tokens: number; output_tokens: number;
  cache_creation_tokens: number; cache_read_tokens: number; models: string[]; last_context_tokens: number;
}
export interface UsageLimit { label: string; percent: number; resets?: string; }
export interface UsageSection { title: string; subtitle?: string; items: string[]; }
export interface UsageReport { headline?: string; note?: string; limits: UsageLimit[]; sections: UsageSection[]; raw: string; }
export interface UsageResult { report: UsageReport; succeeded: boolean; }

export interface KGStatus { nodes: number; edges: number; project_count: number; built_at?: string; }
export interface KGBuildResult { success: boolean; status: KGStatus; message: string; }
export interface VisNode { id: string; label: string; group?: unknown; title?: string; }
export interface VisEdge { from: string; to: string; label?: string; title?: string; }
export interface VisGraph { nodes: VisNode[]; edges: VisEdge[]; total_nodes: number; shown_nodes: number; truncated: boolean; directed: boolean; }

export interface RemoteInfo { running: boolean; port: number; token: string; url: string; qr_svg: string; public: boolean; }

export type DocKind = "spec" | "plan";
export interface SuperDoc { kind: DocKind; file_name: string; rel_path: string; title: string; date?: string; size_bytes: number; }
export interface SuperpowersListing { available: boolean; specs: SuperDoc[]; plans: SuperDoc[]; }

export const api = {
  loadWorkspace: () => invoke<Space[]>("load_workspace"),
  addSpace: (name: string, symbol?: string) => invoke<Space>("add_space", { name, symbol }),
  removeSpace: (spaceId: string) => invoke("remove_space", { spaceId }),
  updateSpace: (spaceId: string, name: string, description?: string) =>
    invoke<void>("update_space", { spaceId, name, description }),
  addProject: (spaceId: string, path: string, name?: string) =>
    invoke<Project | null>("add_project", { spaceId, path, name }),
  removeProject: (projectId: string) => invoke("remove_project", { projectId }),
  updateProject: (projectId: string, name: string, description?: string) =>
    invoke<void>("update_project", { projectId, name, description }),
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
  listSuperpowers: (projectId: string) => invoke<SuperpowersListing>("list_superpowers", { projectId }),
  readSuperpowersDoc: (projectId: string, relPath: string) =>
    invoke<string>("read_superpowers_doc", { projectId, relPath }),
  gitStatus: (projectId: string) => invoke<GitStatus>("git_status", { projectId }),
  gitDiff: (projectId: string, file?: string, staged?: boolean) =>
    invoke<string>("git_diff", { projectId, file, staged }),
  gitCommitDiff: (projectId: string, sha: string) => invoke<string>("git_commit_diff", { projectId, sha }),
  gitBranches: (projectId: string) => invoke<GitBranch[]>("git_branches", { projectId }),
  gitLog: (projectId: string) => invoke<GitCommit[]>("git_log", { projectId }),
  gitStashes: (projectId: string) => invoke<GitStash[]>("git_stashes", { projectId }),
  gitStage: (projectId: string, file: string) => invoke<GitOpResult>("git_stage", { projectId, file }),
  gitUnstage: (projectId: string, file: string) => invoke<GitOpResult>("git_unstage", { projectId, file }),
  gitStageAll: (projectId: string) => invoke<GitOpResult>("git_stage_all", { projectId }),
  gitUnstageAll: (projectId: string) => invoke<GitOpResult>("git_unstage_all", { projectId }),
  gitCommit: (projectId: string, message: string) => invoke<GitOpResult>("git_commit", { projectId, message }),
  gitFetch: (projectId: string) => invoke<GitOpResult>("git_fetch", { projectId }),
  gitPull: (projectId: string) => invoke<GitOpResult>("git_pull", { projectId }),
  gitPush: (projectId: string) => invoke<GitOpResult>("git_push", { projectId }),
  gitCreateBranch: (projectId: string, name: string) => invoke<GitOpResult>("git_create_branch", { projectId, name }),
  gitSwitchBranch: (projectId: string, name: string) => invoke<GitOpResult>("git_switch_branch", { projectId, name }),
  gitDeleteBranch: (projectId: string, name: string) => invoke<GitOpResult>("git_delete_branch", { projectId, name }),
  gitStashSave: (projectId: string, message?: string) => invoke<GitOpResult>("git_stash_save", { projectId, message }),
  gitStashPop: (projectId: string, index: number) => invoke<GitOpResult>("git_stash_pop", { projectId, index }),
  gitStashDrop: (projectId: string, index: number) => invoke<GitOpResult>("git_stash_drop", { projectId, index }),
  gitDiscard: (projectId: string, file: string, untracked: boolean) => invoke<GitOpResult>("git_discard", { projectId, file, untracked }),
  gitDiscardAll: (projectId: string) => invoke<GitOpResult>("git_discard_all", { projectId }),
  gitInit: (projectId: string) => invoke<GitOpResult>("git_init", { projectId }),
  notifyExit: (title: string, body: string) => invoke("notify_session_exit", { title, body }),
  fetchUsage: (projectId: string) => invoke<UsageResult>("fetch_usage", { projectId }),
  sessionUsage: (projectId: string, sessionId: string) => invoke<UsageSummary>("session_usage", { projectId, sessionId }),
  graphStatus: (spaceId: string) => invoke<KGStatus>("graph_status", { spaceId }),
  getGraphViz: (spaceId: string, nodeLimit?: number) => invoke<VisGraph | null>("get_graph_viz", { spaceId, nodeLimit }),
  buildGraph: (spaceId: string) => invoke<KGBuildResult>("build_graph", { spaceId }),
  startRemote: (port?: number) => invoke<RemoteInfo>("start_remote", { port }),
  stopRemote: () => invoke("stop_remote"),
  remoteInfo: () => invoke<RemoteInfo>("remote_info"),
  startTunnel: () => invoke<RemoteInfo>("start_tunnel"),
  stopTunnel: () => invoke("stop_tunnel"),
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
export function onKgLog(spaceId: string, cb: (line: string) => void): Promise<UnlistenFn> {
  return listen<string>(`kg://${spaceId}/log`, (e) => cb(e.payload));
}
