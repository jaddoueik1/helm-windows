import { useState } from "react";
import { useHelm, ASSISTANT_ID } from "../store";
import { api, Space, Project } from "../api";
import { open } from "@tauri-apps/plugin-dialog";
import { EditEntityModal } from "./EditEntityModal";

export function Sidebar({ onNewSpace, onOpenGraph }: { onNewSpace: () => void; onOpenGraph: (id: string, name: string) => void }) {
  const { spaces, selectProject, selectedProjectId, refresh, sessionByProject, setSession } = useHelm();
  const [editingSpace, setEditingSpace] = useState<Space | null>(null);
  const [editingProject, setEditingProject] = useState<Project | null>(null);

  async function addProject(spaceId: string) {
    const picked = await open({ directory: true });
    if (typeof picked === "string") { await api.addProject(spaceId, picked); await refresh(); }
  }

  async function openAssistant() {
    if (!sessionByProject[ASSISTANT_ID]) {
      const res = await api.startSession(ASSISTANT_ID, { cols: 80, rows: 24 });
      setSession(ASSISTANT_ID, res.session_id);
    }
    selectProject(ASSISTANT_ID);
  }

  return (
    <div className="w-64 shrink-0 h-full overflow-y-auto border-r border-white/10 p-3 space-y-4">
      <div className="flex items-center justify-between">
        <span className="font-semibold accent">Helm</span>
        <button className="text-xs px-2 py-1 rounded bg-white/10" onClick={onNewSpace}>+ Space</button>
      </div>
      <button
        onClick={openAssistant}
        className={`w-full text-left px-2 py-1.5 rounded text-sm flex items-center gap-2 ${selectedProjectId === ASSISTANT_ID ? "bg-accent text-white" : "hover:bg-white/5"}`}
      >
        <span>💬</span> Chat with Oscar
      </button>
      {spaces.map((s) => (
        <div key={s.id} className="group">
          <div className="flex items-center justify-between text-sm text-white/70">
            <span>{s.name}</span>
            <div className="flex items-center gap-2">
              <button className="text-xs opacity-0 group-hover:opacity-100 transition-opacity" onClick={() => setEditingSpace(s)} title="Edit">✎</button>
              <button className="text-xs opacity-60 hover:opacity-100" onClick={() => onOpenGraph(s.id, s.name)}>Graph</button>
              <button className="text-xs opacity-60 hover:opacity-100" onClick={() => addProject(s.id)}>+ Project</button>
            </div>
          </div>
          <div className="mt-1 space-y-0.5">
            {s.projects.map((p) => (
              <div key={p.id} className="group relative flex items-center">
                <button
                  onClick={() => selectProject(p.id)}
                  className={`flex-1 text-left px-2 py-1 pr-6 rounded text-sm ${selectedProjectId === p.id ? "bg-accent text-white" : "hover:bg-white/5"}`}>
                  {p.name}
                  <span className="ml-1 text-[10px] opacity-50">{p.runtime.kind === "wsl" ? "WSL" : ""}</span>
                </button>
                <button
                  onClick={(e) => { e.stopPropagation(); setEditingProject(p); }}
                  className="absolute right-1 text-xs opacity-0 group-hover:opacity-100 transition-opacity px-1"
                  title="Edit">✎</button>
              </div>
            ))}
          </div>
        </div>
      ))}
      {editingSpace && (
        <EditEntityModal
          title="Edit Space"
          initialName={editingSpace.name}
          initialDescription={editingSpace.description}
          onSave={async (name, description) => { await api.updateSpace(editingSpace.id, name, description); await refresh(); }}
          onClose={() => setEditingSpace(null)}
        />
      )}
      {editingProject && (
        <EditEntityModal
          title="Edit Project"
          initialName={editingProject.name}
          initialDescription={editingProject.description}
          onSave={async (name, description) => { await api.updateProject(editingProject.id, name, description); await refresh(); }}
          onClose={() => setEditingProject(null)}
        />
      )}
    </div>
  );
}
