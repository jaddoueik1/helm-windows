import { useState } from "react";
import { api } from "../api";
import { useHelm } from "../store";

export function NewSpaceSheet({ onClose }: { onClose: () => void }) {
  const [name, setName] = useState("");
  const { refresh } = useHelm();
  async function create() {
    if (!name.trim()) return;
    await api.addSpace(name.trim());
    await refresh();
    onClose();
  }
  return (
    <div className="fixed inset-0 bg-black/50 flex items-center justify-center" onClick={onClose}>
      <div className="bg-[#1c1925] p-5 rounded-xl w-80 space-y-3" onClick={(e) => e.stopPropagation()}>
        <h2 className="font-semibold">New Space</h2>
        <input autoFocus value={name} onChange={(e) => setName(e.target.value)}
          placeholder="e.g. Personal" className="w-full px-2 py-1 rounded bg-white/10 outline-none"
          onKeyDown={(e) => e.key === "Enter" && create()} />
        <div className="flex justify-end gap-2">
          <button className="px-3 py-1 rounded bg-white/10" onClick={onClose}>Cancel</button>
          <button className="px-3 py-1 rounded bg-accent text-white" onClick={create}>Create</button>
        </div>
      </div>
    </div>
  );
}
