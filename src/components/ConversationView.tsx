import { useEffect, useState } from "react";
import { api, TranscriptEvent, onTranscriptChanged } from "../api";

export function ConversationView({ projectId, sessionId }: { projectId: string; sessionId: string }) {
  const [events, setEvents] = useState<TranscriptEvent[]>([]);

  useEffect(() => {
    let alive = true;
    const load = async () => { const e = await api.readConversation(projectId, sessionId); if (alive) setEvents(e); };
    load();
    const un = onTranscriptChanged(projectId, load);
    return () => { alive = false; un.then((f) => f()); };
  }, [projectId, sessionId]);

  return (
    <div className="h-full overflow-y-auto p-4 space-y-3">
      {events.map((e) => (
        <div key={e.id} className="rounded-lg border border-white/10 p-3">
          <div className="text-[11px] uppercase tracking-wide text-white/40 mb-1">{e.kind}</div>
          {e.blocks.map((b, i) => {
            if (b.type === "text") return <p key={i} className="whitespace-pre-wrap text-sm">{b.text}</p>;
            if (b.type === "thinking") return <p key={i} className="whitespace-pre-wrap text-sm italic text-white/50">{b.text}</p>;
            if (b.type === "tool_use") return (
              <pre key={i} className="text-xs bg-black/30 rounded p-2 overflow-x-auto">
                <span className="accent">⚙ {b.name}</span>{"\n"}{b.input}
              </pre>
            );
            return (
              <pre key={i} className={`text-xs rounded p-2 overflow-x-auto ${b.is_error ? "bg-red-500/10 text-red-300" : "bg-black/30"}`}>
                {b.text}
              </pre>
            );
          })}
        </div>
      ))}
      {events.length === 0 && <div className="text-white/40 text-sm">Waiting for transcript…</div>}
    </div>
  );
}
