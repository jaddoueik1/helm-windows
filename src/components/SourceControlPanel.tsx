import { useCallback, useEffect, useState } from "react";
import { api, GitStatus, GitBranch, GitCommit, GitStash, GitFileChange, GitOpResult } from "../api";
import { useHelm } from "../store";

function diffLineClass(line: string): string {
  if (line.startsWith("+") && !line.startsWith("+++")) return "text-green-300";
  if (line.startsWith("-") && !line.startsWith("---")) return "text-red-300";
  if (line.startsWith("@@")) return "text-cyan-300";
  if (line.startsWith("commit ") || line.startsWith("diff ") || line.startsWith("index ")) return "text-white/40";
  return "text-white/70";
}

type DiffTarget =
  | { kind: "file"; path: string; staged: boolean }
  | { kind: "commit"; sha: string }
  | null;

function glyphClass(code: string): string {
  const c = code.trim();
  if (c === "??" || c[0] === "A") return "text-green-300";
  if (c[0] === "D") return "text-red-300";
  return "text-amber-300";
}

export function SourceControlPanel({ projectId }: { projectId: string }) {
  const sessionByProject = useHelm((s) => s.sessionByProject);
  const [status, setStatus] = useState<GitStatus | null>(null);
  const [branches, setBranches] = useState<GitBranch[]>([]);
  const [commits, setCommits] = useState<GitCommit[]>([]);
  const [stashes, setStashes] = useState<GitStash[]>([]);
  const [target, setTarget] = useState<DiffTarget>(null);
  const [diff, setDiff] = useState("");
  const [message, setMessage] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [rev, setRev] = useState(0);

  const hasLive = !!sessionByProject[projectId];

  const reload = useCallback(async () => {
    const [s, b, c, st] = await Promise.all([
      api.gitStatus(projectId), api.gitBranches(projectId),
      api.gitLog(projectId), api.gitStashes(projectId),
    ]);
    setStatus(s); setBranches(b); setCommits(c); setStashes(st);
    setRev((r) => r + 1);
  }, [projectId]);

  useEffect(() => { reload(); }, [reload]);

  useEffect(() => {
    let ignore = false;
    if (!target) { setDiff(""); return; }
    const load = target.kind === "file"
      ? api.gitDiff(projectId, target.path, target.staged)
      : api.gitCommitDiff(projectId, target.sha);
    load.then((d) => { if (!ignore) setDiff(d); });
    return () => { ignore = true; };
  }, [target, projectId, rev]);

  const run = useCallback(async (op: () => Promise<GitOpResult>): Promise<GitOpResult | null> => {
    if (busy) return null;
    setBusy(true); setError(null);
    let res: GitOpResult | null = null;
    try { res = await op(); if (!res.ok) setError(res.stderr || "Git command failed"); }
    catch (e) { setError(String(e)); }
    await reload(); setBusy(false);
    return res;
  }, [busy, reload]);

  if (status && !status.is_repository) {
    return (
      <div className="h-full flex flex-col items-center justify-center gap-3 text-white/50 text-sm">
        <div>This project is not a git repository.</div>
        <button className="bg-accent text-white px-3 py-1.5 rounded text-sm"
          onClick={() => run(() => api.gitInit(projectId))}>Initialize repository</button>
        {error && <div className="text-red-300 text-xs">{error}</div>}
      </div>
    );
  }

  const staged = (status?.changes ?? []).filter((c) => c.staged);
  const unstaged = (status?.changes ?? []).filter((c) => !c.staged);

  const fileRow = (c: GitFileChange, isStaged: boolean) => (
    <div key={(isStaged ? "s:" : "u:") + c.path}
      className={`flex items-center gap-2 px-2 py-1 rounded ${
        target?.kind === "file" && target.path === c.path && target.staged === isStaged ? "bg-white/10" : "hover:bg-white/5"}`}>
      <span className={`font-mono text-xs w-5 ${glyphClass(c.status_code)}`}>{c.status_code.trim() || "•"}</span>
      <button className="flex-1 text-left text-xs truncate"
        onClick={() => setTarget({ kind: "file", path: c.path, staged: isStaged })}>{c.path}</button>
      {isStaged ? (
        <button className="text-xs px-1 hover:text-white" title="Unstage"
          onClick={() => run(() => api.gitUnstage(projectId, c.path))}>−</button>
      ) : (
        <>
          <button className="text-xs px-1 hover:text-white" title="Stage"
            onClick={() => run(() => api.gitStage(projectId, c.path))}>＋</button>
          <button className="text-xs px-1 text-red-300 hover:text-red-200" title="Discard"
            onClick={() => { if (confirm(`Discard changes to ${c.path}? This cannot be undone.`))
              run(() => api.gitDiscard(projectId, c.path, c.status_code.trim() === "??")); }}>↺</button>
        </>
      )}
    </div>
  );

  const section = (title: string, list: GitFileChange[], isStaged: boolean) =>
    list.length > 0 && (
      <div className="mb-3">
        <div className="flex items-center gap-2 mb-1">
          <span className="text-xs uppercase tracking-wide text-white/50 flex-1">{title} ({list.length})</span>
          <button className="text-xs accent hover:opacity-80"
            onClick={() => run(() => isStaged ? api.gitUnstageAll(projectId) : api.gitStageAll(projectId))}>
            {isStaged ? "Unstage all" : "Stage all"}</button>
          {!isStaged && (
            <button className="text-xs text-red-300 hover:text-red-200"
              onClick={() => { if (confirm("Discard ALL tracked changes? Untracked files are kept. This cannot be undone."))
                run(() => api.gitDiscardAll(projectId)); }}>Discard all</button>
          )}
        </div>
        {list.map((c) => fileRow(c, isStaged))}
      </div>
    );

  return (
    <div className="flex flex-col h-full">
      {/* Branch bar */}
      <div className="flex items-center gap-2 px-3 py-2 border-b border-white/10 flex-wrap">
        <select className="bg-white/5 rounded px-2 py-1 text-sm"
          value={status?.branch ?? ""}
          onChange={(e) => { if (e.target.value && e.target.value !== status?.branch) run(() => api.gitSwitchBranch(projectId, e.target.value)); }}>
          {branches.map((b) => <option key={b.name} value={b.name}>{b.name}</option>)}
          {!branches.length && <option value="">{status?.branch ?? "—"}</option>}
        </select>
        {status && (status.ahead > 0 || status.behind > 0) &&
          <span className="text-xs text-white/50">↑{status.ahead} ↓{status.behind}</span>}
        <div className="flex-1" />
        {busy && <span className="text-xs text-white/40">…</span>}
        <button className="text-xs px-2 py-1 rounded hover:bg-white/5" onClick={() => run(() => api.gitFetch(projectId))}>Fetch</button>
        <button className="text-xs px-2 py-1 rounded hover:bg-white/5" onClick={() => run(() => api.gitPull(projectId))}>Pull</button>
        <button className="text-xs px-2 py-1 rounded hover:bg-white/5" onClick={() => run(() => api.gitPush(projectId))}>Push</button>
        <button className="text-xs px-2 py-1 rounded hover:bg-white/5"
          onClick={() => { if ((status?.changes ?? []).length) run(() => api.gitStashSave(projectId)); }}>Stash</button>
        <button className="text-xs px-2 py-1 rounded hover:bg-white/5"
          onClick={() => { const n = prompt("New branch name"); if (n && n.trim()) run(() => api.gitCreateBranch(projectId, n.trim())); }}>New branch</button>
        <button className="text-xs px-2 py-1 rounded text-red-300 hover:bg-white/5"
          onClick={() => { const n = prompt("Delete which branch?"); if (n && n.trim() && confirm(`Delete branch ${n.trim()}?`)) run(() => api.gitDeleteBranch(projectId, n.trim())); }}>Delete branch</button>
      </div>

      {error && <div className="px-3 py-1 text-xs text-red-300 border-b border-white/10">{error}</div>}

      <div className="flex flex-1 min-h-0">
        {/* Left column */}
        <div className="w-80 border-r border-white/10 overflow-y-auto p-2">
          {section("Staged", staged, true)}
          {section("Changes", unstaged, false)}

          {/* Commit box */}
          <div className="mt-2">
            {hasLive && <div className="text-xs text-amber-300 mb-1">⚠ A session is live in this project — changes may be mid-edit.</div>}
            <textarea className="w-full bg-white/5 rounded p-2 text-sm min-h-[64px]"
              placeholder="Commit message" value={message} onChange={(e) => setMessage(e.target.value)} />
            <div className="flex justify-end mt-1">
              <button className="bg-accent text-white px-3 py-1 rounded text-sm disabled:opacity-50"
                disabled={!status?.changes.some((c) => c.staged) || !message.trim() || busy}
                onClick={async () => { const r = await run(() => api.gitCommit(projectId, message.trim())); if (r && r.ok) setMessage(""); }}>
                Commit</button>
            </div>
          </div>

          {/* History */}
          <div className="mt-4">
            <div className="text-xs uppercase tracking-wide text-white/50 mb-1">Recent commits</div>
            {commits.map((c) => (
              <button key={c.sha} className="block w-full text-left px-2 py-1 rounded hover:bg-white/5"
                onClick={() => setTarget({ kind: "commit", sha: c.sha })}>
                <div className="text-xs truncate">{c.subject}</div>
                <div className="text-[10px] text-white/40">{c.short_sha} · {c.author} · {c.date}</div>
              </button>
            ))}
            {!commits.length && <div className="text-xs text-white/40">No commits.</div>}
          </div>

          {/* Stashes */}
          <div className="mt-4">
            <div className="text-xs uppercase tracking-wide text-white/50 mb-1">Stashes</div>
            {stashes.map((s) => (
              <div key={s.index} className="flex items-center gap-2 px-2 py-1">
                <span className="flex-1 text-xs truncate">{s.message}</span>
                <button className="text-xs accent" onClick={() => run(() => api.gitStashPop(projectId, s.index))}>Pop</button>
                <button className="text-xs text-red-300" onClick={() => { if (confirm("Drop this stash?")) run(() => api.gitStashDrop(projectId, s.index)); }}>Drop</button>
              </div>
            ))}
            {!stashes.length && <div className="text-xs text-white/40">No stashes.</div>}
          </div>
        </div>

        {/* Diff pane */}
        <pre className="flex-1 overflow-auto p-3 text-xs leading-relaxed">
          {target
            ? diff.split("\n").map((l, i) => <div key={i} className={diffLineClass(l)}>{l || " "}</div>)
            : <div className="text-white/40">Select a file or commit to view its diff.</div>}
        </pre>
      </div>
    </div>
  );
}
