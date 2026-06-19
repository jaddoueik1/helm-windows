import { create } from "zustand";
import { api, Space, Project } from "./api";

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
  project: (id) => get().spaces.flatMap((s) => s.projects).find((p) => p.id === id),
}));
