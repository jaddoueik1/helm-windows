import { useState } from "react";

export function EditEntityModal({
  title, initialName, initialDescription, onSave, onClose,
}: {
  title: string;
  initialName: string;
  initialDescription?: string;
  onSave: (name: string, description?: string) => void | Promise<void>;
  onClose: () => void;
}) {
  const [name, setName] = useState(initialName);
  const [description, setDescription] = useState(initialDescription ?? "");

  async function save() {
    if (!name.trim()) return;
    await onSave(name.trim(), description.trim() ? description.trim() : undefined);
    onClose();
  }

  return (
    <div className="fixed inset-0 bg-black/50 flex items-center justify-center" onClick={onClose}>
      <div className="bg-[#1c1925] p-5 rounded-xl w-96 space-y-3" onClick={(e) => e.stopPropagation()}>
        <h2 className="font-semibold">{title}</h2>
        <input autoFocus value={name} onChange={(e) => setName(e.target.value)}
          placeholder="Name" className="w-full px-2 py-1 rounded bg-white/10 outline-none" />
        <textarea value={description} onChange={(e) => setDescription(e.target.value)}
          placeholder="Description" rows={4}
          className="w-full px-2 py-1 rounded bg-white/10 outline-none resize-none" />
        <div className="flex justify-end gap-2">
          <button className="px-3 py-1 rounded bg-white/10" onClick={onClose}>Cancel</button>
          <button className="px-3 py-1 rounded bg-accent text-white" onClick={save}>Save</button>
        </div>
      </div>
    </div>
  );
}
