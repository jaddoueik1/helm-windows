import { useEffect, useRef } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import { api, onPtyData, onPtyExit } from "../api";

function toB64(data: string): string {
  return btoa(String.fromCharCode(...new TextEncoder().encode(data)));
}
function fromB64(b64: string): Uint8Array {
  return Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
}

export function TerminalPane({ sessionId, projectName }: { sessionId: string; projectName: string }) {
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!ref.current) return;
    const term = new Terminal({ fontFamily: "ui-monospace, monospace", fontSize: 13, theme: { background: "#14121a" } });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(ref.current);
    fit.fit();

    const decoder = new TextDecoder();
    const unlistenData = onPtyData(sessionId, (b64) => term.write(decoder.decode(fromB64(b64))));
    const unlistenExit = onPtyExit(sessionId, (code) => {
      term.write(`\r\n\x1b[90m[process exited ${code}]\x1b[0m\r\n`);
      api.notifyExit(`${projectName} session ended`, `Exit code ${code}`);
    });

    term.onData((d) => api.writeStdin(sessionId, toB64(d)));

    const ro = new ResizeObserver(() => {
      fit.fit();
      api.resizePty(sessionId, term.cols, term.rows);
    });
    ro.observe(ref.current);
    // initial size sync
    api.resizePty(sessionId, term.cols, term.rows);

    return () => {
      ro.disconnect();
      unlistenData.then((f) => f());
      unlistenExit.then((f) => f());
      term.dispose();
    };
  }, [sessionId, projectName]);

  return <div ref={ref} className="h-full w-full" />;
}
