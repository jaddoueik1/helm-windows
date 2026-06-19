import { useEffect, useState } from "react";
import { useHelm } from "./store";
import { Sidebar } from "./components/Sidebar";
import { Dashboard } from "./components/Dashboard";
import { ProjectDetail } from "./components/ProjectDetail";
import { NewSpaceSheet } from "./components/NewSpaceSheet";
import { SettingsView } from "./components/SettingsView";
import { KnowledgeGraphSheet } from "./components/KnowledgeGraphSheet";

export default function App() {
  const { refresh, selectedProjectId } = useHelm();
  const [newSpace, setNewSpace] = useState(false);
  const [settings, setSettings] = useState(false);
  const [graphSpace, setGraphSpace] = useState<{ id: string; name: string } | null>(null);
  useEffect(() => { refresh(); }, [refresh]);
  return (
    <div className="flex h-full">
      <Sidebar onNewSpace={() => setNewSpace(true)} onOpenGraph={(id, name) => setGraphSpace({ id, name })} />
      <div className="flex-1 min-w-0">
        {selectedProjectId ? <ProjectDetail projectId={selectedProjectId} /> : <Dashboard />}
      </div>
      {newSpace && <NewSpaceSheet onClose={() => setNewSpace(false)} />}
      <button
        onClick={() => setSettings(true)}
        className="fixed bottom-3 left-3 text-xs px-2 py-1 rounded bg-white/10"
      >
        Settings
      </button>
      {settings && <SettingsView onClose={() => setSettings(false)} />}
      {graphSpace && <KnowledgeGraphSheet spaceId={graphSpace.id} spaceName={graphSpace.name} onClose={() => setGraphSpace(null)} />}
    </div>
  );
}
