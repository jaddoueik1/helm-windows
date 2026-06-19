import { useEffect, useState } from "react";
import { api, TranscriptSession, TranscriptEvent } from "../api";
import { useHelm } from "../store";

export function HistoryView({ projectId }: { projectId: string }) {
  const [sessions, setSessions] = useState<TranscriptSession[]>([]);
  const [openId, setOpenId] = useState<string | undefined>();
  const [events, setEvents] = useState<TranscriptEvent[]>([]);
  const { setSession } = useHelm();

  useEffect(() => { api.listHistory(projectId).then(setSessions); }, [projectId]);
  useEffect(() => { if (openId) api.readConversation(projectId, openId).then(setEvents); }, [projectId, openId]);

  async function resume(id: string) {
    const res = await api.resumeSession(projectId, id, 80, 24);
    setSession(projectId, res.session_id);
  }

  return (
    <div className="flex h-full">
      <div className="w-72 border-r border-white/10 overflow-y-auto">
        {sessions.map((s) => (
          <div key={s.id} className={`p-3 border-b border-white/5 cursor-pointer ${openId === s.id ? "bg-white/5" : ""}`}
            onClick={() => setOpenId(s.id)}>
            <div className="text-sm font-medium truncate">{s.title || s.first_prompt || s.id.slice(0, 8)}</div>
            <div className="text-[11px] text-white/40 mt-0.5">{s.message_count} msgs · {s.model ?? "?"}</div>
            <button onClick={(e) => { e.stopPropagation(); resume(s.id); }}
              className="mt-2 text-xs px-2 py-0.5 rounded bg-accent text-white">Resume</button>
          </div>
        ))}
        {sessions.length === 0 && <div className="p-3 text-white/40 text-sm">No past sessions.</div>}
      </div>
      <div className="flex-1 overflow-y-auto p-4 space-y-2">
        {events.map((e) => (
          <div key={e.id} className="rounded border border-white/10 p-2">
            <div className="text-[11px] uppercase text-white/40">{e.kind}</div>
            {e.blocks.map((b, i) => "text" in b
              ? <p key={i} className="text-sm whitespace-pre-wrap">{b.text}</p>
              : <pre key={i} className="text-xs text-white/60">{"name" in b ? b.name : ""}</pre>)}
          </div>
        ))}
      </div>
    </div>
  );
}
