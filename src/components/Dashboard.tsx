import { useEffect, useState } from "react";
import { useHelm } from "../store";
import { api, GitStatus } from "../api";

export function Dashboard() {
  const { spaces, selectProject, sessionByProject } = useHelm();
  const [statuses, setStatuses] = useState<Record<string, GitStatus>>({});

  useEffect(() => {
    (async () => {
      const next: Record<string, GitStatus> = {};
      for (const p of spaces.flatMap((s) => s.projects)) {
        try { next[p.id] = await api.gitStatus(p.id); } catch { /* non-repo */ }
      }
      setStatuses(next);
    })();
  }, [spaces]);

  return (
    <div className="p-6 overflow-y-auto h-full">
      <h1 className="text-xl font-semibold mb-4">Dashboard</h1>
      <div className="grid grid-cols-2 gap-3">
        {spaces.flatMap((s) => s.projects).map((p) => {
          const st = statuses[p.id];
          const running = !!sessionByProject[p.id];
          return (
            <button key={p.id} onClick={() => selectProject(p.id)}
              className="text-left p-3 rounded-lg border border-white/10 hover:border-accent/60">
              <div className="flex items-center justify-between">
                <span className="font-medium">{p.name}</span>
                <span className={`text-xs px-2 py-0.5 rounded ${running ? "bg-green-500/20 text-green-300" : "bg-white/10 text-white/60"}`}>
                  {running ? "Running" : "Idle"}
                </span>
              </div>
              <div className="text-xs text-white/50 mt-1">{p.path}</div>
              {st?.is_repository && (
                <div className="text-xs text-white/60 mt-1">
                  {st.branch} · {st.changes.length} change{st.changes.length === 1 ? "" : "s"}
                </div>
              )}
            </button>
          );
        })}
      </div>
    </div>
  );
}
