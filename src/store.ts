import { create } from "zustand";
import { api, Space, Project } from "./api";

/// The built-in assistant "Oscar" — a virtual project at the home directory.
export const ASSISTANT_ID = "a5515700-0000-4000-8000-000000000001";
const ASSISTANT: Project = { id: ASSISTANT_ID, name: "Oscar", path: "", runtime: { kind: "native" }, added_at: "" };

interface HelmState {
  spaces: Space[];
  selectedProjectId?: string;
  sessionByProject: Record<string, string>; // projectId -> live sessionId
  refresh: () => Promise<void>;
  selectProject: (id?: string) => void;
  setSession: (projectId: string, sessionId: string) => void;
  project: (id: string) => Project | undefined;
}

export const useHelm = create<HelmState>((set, get) => ({
  spaces: [],
  sessionByProject: {},
  refresh: async () => set({ spaces: await api.loadWorkspace() }),
  selectProject: (id) => set({ selectedProjectId: id }),
  setSession: (projectId, sessionId) =>
    set((s) => ({ sessionByProject: { ...s.sessionByProject, [projectId]: sessionId } })),
  project: (id) => id === ASSISTANT_ID ? ASSISTANT : get().spaces.flatMap((s) => s.projects).find((p) => p.id === id),
}));
