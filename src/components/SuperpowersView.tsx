import { useEffect, useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import rehypeHighlight from "rehype-highlight";
import "highlight.js/styles/github-dark.css";
import { api, SuperDoc, SuperpowersListing } from "../api";

const EMPTY: SuperpowersListing = { available: false, specs: [], plans: [] };

export function SuperpowersView({ projectId }: { projectId: string }) {
  const [listing, setListing] = useState<SuperpowersListing>(EMPTY);
  const [selected, setSelected] = useState<SuperDoc | undefined>();
  const [content, setContent] = useState("");
  const [error, setError] = useState<string | undefined>();

  async function open(doc: SuperDoc) {
    setSelected(doc);
    setError(undefined);
    try {
      setContent(await api.readSuperpowersDoc(projectId, doc.rel_path));
    } catch (e) {
      setContent("");
      setError(String(e));
    }
  }

  async function load() {
    const l = await api.listSuperpowers(projectId);
    setListing(l);
    const all = [...l.specs, ...l.plans];
    const keep = selected && all.find((d) => d.rel_path === selected.rel_path);
    const next = keep ?? l.specs[0] ?? l.plans[0];
    if (next) void open(next);
    else { setSelected(undefined); setContent(""); }
  }

  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => { void load(); }, [projectId]);

  if (!listing.available) {
    return (
      <div className="h-full flex items-center justify-center text-white/40 text-sm text-center px-6">
        No specs or plans found. Add documents under docs/superpowers/specs or docs/superpowers/plans.
      </div>
    );
  }

  return (
    <div className="flex h-full">
      <div className="w-72 border-r border-white/10 overflow-y-auto shrink-0">
        <button onClick={() => void load()} className="w-full text-left px-3 py-2 text-xs text-white/50 hover:text-white/80">
          ↻ Refresh
        </button>
        <Group title="Specs" docs={listing.specs} selected={selected} onPick={open} />
        <Group title="Plans" docs={listing.plans} selected={selected} onPick={open} />
      </div>
      <div className="flex-1 overflow-y-auto">
        {error ? (
          <div className="p-6 text-red-300 text-sm">{error}</div>
        ) : selected ? (
          <div className="markdown-body p-6 max-w-3xl mx-auto">
            <ReactMarkdown remarkPlugins={[remarkGfm]} rehypePlugins={[rehypeHighlight]}>{content}</ReactMarkdown>
          </div>
        ) : (
          <div className="h-full flex items-center justify-center text-white/40 text-sm">Select a document.</div>
        )}
      </div>
    </div>
  );
}

function Group({ title, docs, selected, onPick }: {
  title: string; docs: SuperDoc[]; selected?: SuperDoc; onPick: (d: SuperDoc) => void;
}) {
  if (docs.length === 0) return null;
  return (
    <div className="mb-2">
      <div className="px-3 pt-2 pb-1 text-[11px] uppercase tracking-wide text-white/40">{title} ({docs.length})</div>
      {docs.map((d) => (
        <div key={d.rel_path} onClick={() => onPick(d)}
          className={`px-3 py-1.5 cursor-pointer border-l-2 ${
            selected?.rel_path === d.rel_path ? "border-[#7c5cff] bg-white/5" : "border-transparent hover:bg-white/5"
          }`}>
          <div className="text-sm truncate">{d.title}</div>
          <div className="text-[11px] text-white/40">{d.date ?? "—"} · {sizeText(d.size_bytes)}</div>
        </div>
      ))}
    </div>
  );
}

function sizeText(bytes: number): string {
  if (bytes >= 1048576) return (bytes / 1048576).toFixed(1) + " MB";
  if (bytes >= 1024) return Math.round(bytes / 1024) + " KB";
  return bytes + " B";
}
