import { useEffect, useState } from "react";
import { api, DetectedRuntimes, RemoteInfo } from "../api";

export function SettingsView({ onClose }: { onClose: () => void }) {
  const [rt, setRt] = useState<DetectedRuntimes | null>(null);
  const [remote, setRemote] = useState<RemoteInfo | null>(null);
  useEffect(() => { api.detectRuntimes().then(setRt); api.remoteInfo().then(setRemote); }, []);

  async function toggleRemote() {
    if (remote?.running) { await api.stopRemote(); setRemote(await api.remoteInfo()); }
    else { setRemote(await api.startRemote()); }
  }

  return (
    <div className="fixed inset-0 bg-black/50 flex items-center justify-center" onClick={onClose}>
      <div className="bg-[#1c1925] p-5 rounded-xl w-[28rem] max-h-[88vh] overflow-y-auto space-y-4" onClick={(e) => e.stopPropagation()}>
        <div className="flex items-center justify-between">
          <h2 className="font-semibold">Settings · Runtimes</h2>
          <button onClick={() => api.detectRuntimes().then(setRt)} className="text-xs px-2 py-1 rounded bg-white/10">Re-detect</button>
        </div>
        <div className="space-y-2 text-sm">
          <div className="rounded border border-white/10 p-2">
            <div className="flex justify-between">
              <span>Native</span>
              <span className={rt?.native?.available ? "text-green-300" : "text-red-300"}>
                {rt?.native?.available ? "available" : "not found"}
              </span>
            </div>
            <div className="text-xs text-white/40">{rt?.native?.claude_path ?? "claude not on PATH"}</div>
          </div>
          {rt?.wsl.map((w, i) => (
            <div key={i} className="rounded border border-white/10 p-2">
              <div className="flex justify-between">
                <span>WSL · {w.runtime.kind === "wsl" ? w.runtime.distro : ""}</span>
                <span className={w.available ? "text-green-300" : "text-red-300"}>{w.available ? "available" : "no claude"}</span>
              </div>
              <div className="text-xs text-white/40">{w.projects_root}</div>
            </div>
          ))}
          {rt && !rt.native && rt.wsl.length === 0 && <div className="text-white/50 text-xs">No runtimes detected. Install Claude Code natively or in WSL.</div>}
        </div>

        <div className="rounded border border-white/10 p-3 space-y-2">
          <div className="flex items-center justify-between">
            <span className="font-medium">Remote (phone control)</span>
            <button onClick={toggleRemote} className={`text-xs px-2 py-1 rounded ${remote?.running ? "bg-red-500/20 text-red-300" : "bg-accent text-white"}`}>
              {remote?.running ? "Stop" : "Start"}
            </button>
          </div>
          {remote?.running && (
            <div className="space-y-2 text-sm">
              <div className="text-white/60 break-all">{remote.url}</div>
              <div className="text-xs">Pairing code: <span className="font-mono accent">{remote.token}</span></div>
              <div className="bg-white rounded p-2 w-fit" dangerouslySetInnerHTML={{ __html: remote.qr_svg }} />
              <div className="text-[11px] text-white/40">{remote.public ? "Public HTTPS tunnel — pair from anywhere." : "Scan on a phone on the same network. (Push notifications come in a later phase.)"}</div>
              <button
                onClick={async () => { if (remote.public) { await api.stopTunnel(); setRemote(await api.remoteInfo()); } else { setRemote(await api.startTunnel()); } }}
                className={`text-xs px-2 py-1 rounded ${remote.public ? "bg-red-500/20 text-red-300" : "bg-white/10"}`}
              >
                {remote.public ? "Disable public (ngrok)" : "Expose publicly (ngrok)"}
              </button>
            </div>
          )}
        </div>

        <div className="flex justify-end">
          <button className="px-3 py-1 rounded bg-accent text-white" onClick={onClose}>Done</button>
        </div>
      </div>
    </div>
  );
}
