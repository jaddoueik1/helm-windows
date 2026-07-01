import { useState, useEffect } from "react";
import { useHelm } from "../store";
import { TerminalPane } from "./TerminalPane";
import { ConversationView } from "./ConversationView";
import { SourceControlPanel } from "./SourceControlPanel";
import { HistoryView } from "./HistoryView";
import { NewSessionSheet } from "./NewSessionSheet";
import { UsageView } from "./UsageView";
import { SuperpowersView } from "./SuperpowersView";

type Tab = "terminal" | "conversation" | "diffs" | "history" | "usage" | "superpowers" | "editor";

function editorOrigin(): string {
  return navigator.userAgent.includes("Windows") ? "http://helmeditor.localhost" : "helmeditor://localhost";
}

export function ProjectDetail({ projectId }: { projectId: string }) {
  const { project, sessionByProject } = useHelm();
  const [tab, setTab] = useState<Tab>("terminal");
  const [showNew, setShowNew] = useState(false);
  const [editorOpened, setEditorOpened] = useState(false);
  useEffect(() => { if (tab === "editor") setEditorOpened(true); }, [tab]);
  useEffect(() => { setEditorOpened(false); }, [projectId]);
  const p = project(projectId);
  const sessionId = sessionByProject[projectId];
  if (!p) return null;

  const tabs: Tab[] = ["terminal", "conversation", "diffs", "history", "usage", "superpowers", "editor"];
  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center gap-2 px-4 py-2 border-b border-white/10">
        <span className="font-medium">{p.name}</span>
        <div className="flex gap-1 ml-4">
          {tabs.map((t) => (
            <button key={t} onClick={() => setTab(t)}
              className={`px-3 py-1 rounded text-sm capitalize ${tab === t ? "bg-white/10" : "opacity-60 hover:opacity-100"}`}>
              {t === "diffs" ? "Source Control" : t}
            </button>
          ))}
        </div>
        <button onClick={() => setShowNew(true)} className="ml-auto px-3 py-1 rounded bg-accent text-white text-sm">
          New Session
        </button>
      </div>
      <div className="flex-1 min-h-0">
        {tab === "terminal" && (sessionId
          ? <TerminalPane sessionId={sessionId} projectName={p.name} />
          : <Empty label="No active session. Click New Session." />)}
        {tab === "conversation" && (sessionId
          ? <ConversationView projectId={projectId} sessionId={sessionId} />
          : <Empty label="Start a session to see its conversation." />)}
        {tab === "diffs" && <SourceControlPanel projectId={projectId} />}
        {tab === "history" && <HistoryView projectId={projectId} />}
        {tab === "usage" && <UsageView projectId={projectId} />}
        {tab === "superpowers" && <SuperpowersView projectId={projectId} />}
        {(editorOpened || tab === "editor") && (
          <iframe
            title="editor"
            src={`${editorOrigin()}/editor?projectId=${encodeURIComponent(projectId)}`}
            style={{ flex: 1, width: "100%", height: "100%", border: "none", display: tab === "editor" ? "block" : "none" }}
          />
        )}
      </div>
      {showNew && <NewSessionSheet projectId={projectId} onStarted={() => setTab("terminal")} onClose={() => setShowNew(false)} />}
    </div>
  );
}

function Empty({ label }: { label: string }) {
  return <div className="h-full flex items-center justify-center text-white/40 text-sm">{label}</div>;
}
