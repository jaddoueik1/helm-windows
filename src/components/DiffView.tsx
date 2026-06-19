import { useEffect, useState } from "react";
import { api, GitStatus } from "../api";

function diffLineClass(line: string): string {
  if (line.startsWith("+") && !line.startsWith("+++")) return "text-green-300";
  if (line.startsWith("-") && !line.startsWith("---")) return "text-red-300";
  if (line.startsWith("@@")) return "text-cyan-300";
  return "text-white/70";
}

export function DiffView({ projectId }: { projectId: string }) {
  const [status, setStatus] = useState<GitStatus | null>(null);
  const [selected, setSelected] = useState<string | undefined>();
  const [diff, setDiff] = useState("");

  useEffect(() => { api.gitStatus(projectId).then(setStatus); }, [projectId]);
  useEffect(() => { api.gitDiff(projectId, selected).then(setDiff); }, [projectId, selected]);

  if (status && !status.is_repository) {
    return <div className="h-full flex items-center justify-center text-white/40 text-sm">Not a git repository.</div>;
  }

  return (
    <div className="flex h-full">
      <div className="w-64 border-r border-white/10 overflow-y-auto p-2">
        <button onClick={() => setSelected(undefined)}
          className={`block w-full text-left px-2 py-1 rounded text-sm ${!selected ? "bg-white/10" : "hover:bg-white/5"}`}>
          All changes
        </button>
        {status?.changes.map((c) => (
          <button key={c.path} onClick={() => setSelected(c.path)}
            className={`block w-full text-left px-2 py-1 rounded text-xs ${selected === c.path ? "bg-white/10" : "hover:bg-white/5"}`}>
            <span className="accent mr-1">{c.status_code.trim() || "•"}</span>{c.path}
          </button>
        ))}
      </div>
      <pre className="flex-1 overflow-auto p-3 text-xs leading-relaxed">
        {diff.split("\n").map((l, i) => <div key={i} className={diffLineClass(l)}>{l || " "}</div>)}
      </pre>
    </div>
  );
}
