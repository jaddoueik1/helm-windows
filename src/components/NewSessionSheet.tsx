import { useState } from "react";
import { api, PermissionMode } from "../api";
import { useHelm } from "../store";

const MODES: PermissionMode[] = ["default", "acceptEdits", "plan", "bypassPermissions"];

export function NewSessionSheet({ projectId, onStarted, onClose }: {
  projectId: string; onStarted: (sessionId: string) => void; onClose: () => void;
}) {
  const [prompt, setPrompt] = useState("");
  const [model, setModel] = useState("");
  const [mode, setMode] = useState<PermissionMode>("default");
  const { setSession } = useHelm();

  async function start() {
    const res = await api.startSession(projectId, {
      prompt: prompt || undefined, model: model || undefined,
      permissionMode: mode, cols: 80, rows: 24,
    });
    setSession(projectId, res.session_id);
    onStarted(res.session_id);
    onClose();
  }

  return (
    <div className="fixed inset-0 bg-black/50 flex items-center justify-center" onClick={onClose}>
      <div className="bg-[#1c1925] p-5 rounded-xl w-96 space-y-3" onClick={(e) => e.stopPropagation()}>
        <h2 className="font-semibold">New Session</h2>
        <textarea value={prompt} onChange={(e) => setPrompt(e.target.value)}
          placeholder="Optional initial prompt" rows={3}
          className="w-full px-2 py-1 rounded bg-white/10 outline-none" />
        <input value={model} onChange={(e) => setModel(e.target.value)}
          placeholder="Model (optional, e.g. claude-opus-4-8)"
          className="w-full px-2 py-1 rounded bg-white/10 outline-none" />
        <select value={mode} onChange={(e) => setMode(e.target.value as PermissionMode)}
          className="w-full px-2 py-1 rounded bg-white/10 outline-none">
          {MODES.map((m) => <option key={m} value={m} className="bg-[#1c1925]">{m}</option>)}
        </select>
        <div className="flex justify-end gap-2">
          <button className="px-3 py-1 rounded bg-white/10" onClick={onClose}>Cancel</button>
          <button className="px-3 py-1 rounded bg-accent text-white" onClick={start}>Start</button>
        </div>
      </div>
    </div>
  );
}
