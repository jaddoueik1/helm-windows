import { useEffect, useRef, useState } from "react";
import { api, KGStatus, VisGraph, onKgLog } from "../api";
import { KnowledgeGraphView } from "./KnowledgeGraphView";

export function KnowledgeGraphSheet({ spaceId, spaceName, onClose }: { spaceId: string; spaceName: string; onClose: () => void; }) {
  const [status, setStatus] = useState<KGStatus | null>(null);
  const [graph, setGraph] = useState<VisGraph | null>(null);
  const [building, setBuilding] = useState(false);
  const [log, setLog] = useState<string[]>([]);
  const logBox = useRef<HTMLDivElement>(null);

  async function loadStatus() { setStatus(await api.graphStatus(spaceId)); }
  async function loadGraph() { setGraph(await api.getGraphViz(spaceId)); }
  useEffect(() => { loadStatus(); loadGraph(); }, [spaceId]);

  async function build() {
    setBuilding(true); setLog([]);
    const un = await onKgLog(spaceId, (line) => {
      setLog((l) => [...l, line]);
      requestAnimationFrame(() => logBox.current?.scrollTo(0, logBox.current.scrollHeight));
    });
    try { await api.buildGraph(spaceId); await loadStatus(); await loadGraph(); }
    finally { setBuilding(false); un(); }
  }

  return (
    <div className="fixed inset-0 bg-black/50 flex items-center justify-center" onClick={onClose}>
      <div className="bg-[#1c1925] rounded-xl w-[80vw] h-[80vh] flex flex-col overflow-hidden" onClick={(e) => e.stopPropagation()}>
        <div className="flex items-center gap-3 px-4 py-2 border-b border-white/10">
          <span className="font-semibold">{spaceName} · Knowledge Graph</span>
          <span className="text-xs text-white/50">{status?.built_at ? `${status.nodes} nodes · ${status.edges} edges` : "not built"}</span>
          <button onClick={build} disabled={building} className="ml-auto text-sm px-3 py-1 rounded bg-accent text-white disabled:opacity-50">{building ? "Building…" : "Build / Rebuild"}</button>
          <button onClick={onClose} className="text-sm px-3 py-1 rounded bg-white/10">Close</button>
        </div>
        <div className="flex-1 min-h-0">
          {graph ? <KnowledgeGraphView graph={graph} /> : <div className="h-full flex items-center justify-center text-white/40 text-sm">No graph yet. Click Build.</div>}
        </div>
        {(building || log.length > 0) && (
          <div ref={logBox} className="h-32 overflow-y-auto border-t border-white/10 p-2 text-[11px] font-mono text-white/60 whitespace-pre-wrap">
            {log.join("\n")}
          </div>
        )}
      </div>
    </div>
  );
}
