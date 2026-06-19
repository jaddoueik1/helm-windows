import { useEffect, useState } from "react";
import { api, UsageResult, UsageSummary } from "../api";
import { useHelm } from "../store";

export function UsageView({ projectId }: { projectId: string }) {
  const { sessionByProject } = useHelm();
  const sessionId = sessionByProject[projectId];
  const [usage, setUsage] = useState<UsageResult | null>(null);
  const [tokens, setTokens] = useState<UsageSummary | null>(null);
  const [loading, setLoading] = useState(false);

  async function refresh() {
    setLoading(true);
    try { setUsage(await api.fetchUsage(projectId)); } finally { setLoading(false); }
    if (sessionId) setTokens(await api.sessionUsage(projectId, sessionId));
  }
  useEffect(() => { refresh(); /* eslint-disable-next-line */ }, [projectId, sessionId]);

  return (
    <div className="h-full overflow-y-auto p-5 space-y-5">
      <div className="flex items-center justify-between">
        <h2 className="font-semibold">Usage</h2>
        <button onClick={refresh} className="text-xs px-2 py-1 rounded bg-white/10">{loading ? "…" : "Refresh"}</button>
      </div>

      {tokens && !(tokens.turns === 0) && (
        <div className="rounded-lg border border-white/10 p-3 text-sm">
          <div className="text-white/60 mb-2">This session</div>
          <div className="grid grid-cols-3 gap-2">
            <Stat label="Turns" value={tokens.turns} />
            <Stat label="Input" value={tokens.input_tokens} />
            <Stat label="Output" value={tokens.output_tokens} />
            <Stat label="Cache read" value={tokens.cache_read_tokens} />
            <Stat label="Cache write" value={tokens.cache_creation_tokens} />
            <Stat label="Last ctx" value={tokens.last_context_tokens} />
          </div>
        </div>
      )}

      {usage?.report.limits.map((l) => (
        <div key={l.label} className="space-y-1">
          <div className="flex justify-between text-sm"><span>{l.label}</span><span className="text-white/50">{l.percent}%{l.resets ? ` · resets ${l.resets}` : ""}</span></div>
          <div className="h-2 rounded bg-white/10 overflow-hidden"><div className="h-full bg-accent" style={{ width: `${Math.min(l.percent, 100)}%` }} /></div>
        </div>
      ))}

      {usage?.report.sections.map((s) => (
        <div key={s.title} className="rounded-lg border border-white/10 p-3 text-sm">
          <div className="font-medium">{s.title}{s.subtitle ? <span className="text-white/40"> · {s.subtitle}</span> : null}</div>
          <ul className="mt-1 text-white/70 list-disc list-inside">{s.items.map((i, n) => <li key={n}>{i}</li>)}</ul>
        </div>
      ))}

      {usage && !usage.report.limits.length && !usage.report.sections.length && (
        <pre className="text-xs whitespace-pre-wrap text-white/60">{usage.report.raw || "No usage output. Is claude installed for this runtime?"}</pre>
      )}
    </div>
  );
}

function Stat({ label, value }: { label: string; value: number }) {
  return <div><div className="text-white/40 text-[11px]">{label}</div><div className="tabular-nums">{value.toLocaleString()}</div></div>;
}
