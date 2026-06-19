# Helm for Windows — Design Spec

**Date:** 2026-06-19
**Platform:** Windows 10/11 · **Tauri (Rust core + web UI)** · developer tool (no sandbox)
**Parent product:** Helm for macOS (`~/Workspace/personal/Helm`, SwiftUI + SwiftTerm).
This is a standalone Windows reimplementation at full feature parity, not a shared codebase.

## Purpose

A native-feeling Windows app to manage all of a developer's projects from one place:
organize project directories into **spaces**, launch and auto-create **Claude Code
sessions** per project in an embedded terminal, and **review everything** — live
conversation and tool calls, git diffs, a cross-project dashboard, session history with
resume, token/cost usage, a knowledge graph, and remote phone control.

It mirrors the macOS app's **observer architecture**: it never intercepts Claude's
protocol. It runs a real interactive `claude` process in an embedded PTY and observes
the artifacts Claude already writes — the per-session JSONL transcripts under
`.claude/projects/<encoded-path>/`.

## Core decisions

- **Stack:** **Tauri 2**. A Rust backend (native Win32 window, ConPTY, file watching,
  HTTP/WS server) and a web frontend. Two Rust crates mirror the macOS
  `HelmCore`/`Helm` split:
  - **`helm-core`** — pure logic + Codable-equivalent domain models. No Tauri, no
    framework I/O. Unit-tested with heavy TDD and **runnable on macOS during dev**.
  - **`helm`** — the Tauri app: commands, the PTY host, the transcript watcher,
    runtime detection, `GitService`, the remote server, notifications.
- **Frontend:** **React + TypeScript + Vite + Tailwind**, **Zustand** for state,
  **xterm.js** for terminals. Dark violet "dev-tool" theme matching macOS Helm.
- **Dual runtime ("both, auto-detect"):** Claude Code may run as a **native Windows**
  process or **inside WSL2**. A `ClaudeRuntime` abstraction owns every runtime-specific
  difference. Detected at startup and per-project; stored on each Project.
- **Non-sandboxed:** required to spawn `claude`/`git`/`wsl.exe` and read arbitrary
  project directories plus the `.claude` tree.
- **Session identity:** on launch the app generates a UUID and passes
  `claude --session-id <uuid>`, so it knows the transcript file immediately.

## Hierarchy

```
Space (e.g. "Freelance", "Personal")
└── Project (a directory, native C:\… or WSL /home/…)
    └── Session(s) (claude processes / transcripts)
```

- A **Space** is a named, ordered group of projects (user-created).
- A **Project** is an added directory belonging to exactly one space, carrying its
  resolved `ClaudeRuntime`.
- A **Session** is one `claude` run inside a project directory (live or historical).

## The dual-runtime abstraction (the crux of "both")

```rust
enum ClaudeRuntime {
    Native,                      // claude.exe / npm-global on Windows Node
    Wsl { distro: String },      // claude inside a WSL2 distro
}
```

`ClaudeRuntime` is the single seam for OS differences. It owns:

| Concern | Native | WSL |
|---|---|---|
| Spawn `claude` | `claude … ` directly via ConPTY | `wsl.exe -d <distro> -- claude …` via ConPTY |
| Binary resolution | `where claude` / Node global / config override | `wsl -d <distro> -- which claude` |
| Env / PATH | inherit Windows env (+ optional overrides) | rely on WSL login shell |
| cwd for spawn | Windows path `C:\Users\me\proj` | translated Linux path `/mnt/c/Users/me/proj` or native `/home/...` |
| Transcript root | `%USERPROFILE%\.claude\projects` | `\\wsl.localhost\<distro>\home\<user>\.claude\projects` |
| Path encoding | encode the **Windows** project path | encode the **Linux** project path (macOS convention) |

**Path translation** (`C:\Users\me\proj` ⇄ `/mnt/c/Users/me/proj`) lives in `helm-core`
and is unit-tested both directions, including drive letters, spaces, and repos that live
on the Linux filesystem (`/home/...`, *not* under `/mnt`).

**Detection:** at startup, probe for a native `claude` and enumerate WSL distros
(`wsl -l -q`), probing each for `claude`. When a project is added, pick its runtime by
where its directory lives (a `\\wsl.localhost\…` or `/…` path ⇒ WSL; a drive-letter path
⇒ Native), defaulting to the user's available runtime and overridable in project settings.

## Modules (each independently testable)

### `helm-core` (pure, TDD)

| Module | Responsibility |
|---|---|
| `Workspace`/`Space`/`Project` | Serde domain model (Project carries its `ClaudeRuntime`). |
| `WorkspaceStore` | Load/save spaces+projects to `%APPDATA%\Helm\workspace.json`. Add/remove/reorder; flag missing dirs. |
| `ClaudeRuntime` + `PathMap` | Runtime enum; Windows⇄WSL path translation; transcript-root resolution. |
| `TranscriptPath` | Project dir + runtime → encoded `.claude/projects/<encoded>` folder. |
| `TranscriptParser` | Decode JSONL → typed events (user/assistant/thinking/tool_use/tool_result/summary). Tolerant of unknown fields and partial trailing lines; incremental. |
| `SessionManager` | Build launch arg vectors (`--session-id`/`--model`/`--permission-mode`/prompt/`--resume`). Track session records + alive/exited status. |
| `UsageService` | Aggregate token/cost usage from transcripts (ports macOS `UsageService`/`UsageReport`). |
| `KnowledgeGraph` models | Graph node/edge model for the graph view. |
| `GitDiff` parsing | Parse `git status`/`git diff` text into a structured diff model. |

### `helm` (Tauri app, integration-tested)

| Module | Responsibility |
|---|---|
| `PtyHost` | One per session. Owns the `portable-pty` pair (ConPTY on Windows), reader thread, and **multi-consumer fan-out** (local UI + remote phone). Handles resize. |
| `TranscriptWatcher` | `notify`-watches the resolved transcript folder; **polling fallback** for `\\wsl.localhost` paths. Emits updates to the UI. |
| `RuntimeProbe` | Native/WSL detection + binary resolution (wraps `helm-core::ClaudeRuntime`). |
| `GitService` | Shell out to `git`. **Native `git.exe`** against the translated Windows path by default; runs **inside WSL** only when the repo lives on the Linux filesystem. |
| `RemoteServer` | `axum` HTTP+WS server: serves the mobile PWA, token pairing, terminal-over-WS, `/ws/events`, `/internal/attention`, `/usage`. |
| `NgrokTunnel` | Shell out to the `ngrok` binary (kills stray agents; free tier = 1 session). |
| `WebPush` | RFC 8291 aes128gcm + VAPID via the `web-push` crate; service worker on the PWA. |
| `HookBridge` | Install/remove Claude `Notification`/`Stop` hooks (POST `/internal/attention`), with Windows/WSL-aware paths. |
| `Notifier` | `tauri-plugin-notification` → Windows toast on session exit / attention. |
| Tauri commands | The IPC surface bridging the React UI to all of the above. |

### Frontend (React)

`Sidebar` (spaces → projects) · `Dashboard` (all projects + live status) ·
`ProjectDetail` (tabs: Terminal · Conversation · Diffs · History · Usage) ·
`TerminalPane` (xterm.js bound to `PtyHost`) · `ConversationView` ·
`DiffView` · `HistoryView` · `UsageView` · `KnowledgeGraphView` ·
`NewSessionSheet` · `NewSpaceSheet` · `SettingsView` (runtime config, `claude` path,
remote toggle, QR).

## Data flow

1. Add Space → Add Project (folder picker; runtime auto-detected) → `WorkspaceStore` persists.
2. New Session → `SessionManager` makes a UUID; `ClaudeRuntime` resolves binary+env+cwd;
   `PtyHost` spawns `claude --session-id … [prompt]` via ConPTY; bytes stream to xterm.js
   over Tauri events (`pty://<id>/data`); keystrokes return over a command.
3. Claude appends `<uuid>.jsonl` → `TranscriptWatcher` tails it → `ConversationView` and
   dashboard status update live.
4. Diffs tab → `GitService` runs `git diff` → `DiffView`.
5. History tab lists transcripts for the project → read-only `ConversationView`;
   **Resume** spawns `claude --resume <id>` in a new terminal tab.
6. Tracked process exits → status flips to Exited → Windows toast.
7. (Remote) phone pairs by token → attaches to the session's `PtyHost` fan-out over WS;
   `{"helm_resize":[cols,rows]}` drives `PtyPair::resize`; attention hooks → banner
   (foreground) or Web Push (background).

## Terminal & shared-size policy

The local view drives the PTY size when no phone is attached; the phone owns it while
connected; on phone detach the PTY is restored to the local view's size — identical to
macOS `SessionIO`. The mobile PWA keeps its on-screen key bar (esc/⌃C/digits/arrows/tab/⏎)
and message input for Claude's interactive prompts.

## Dashboard status (kept honest)

`No session` / `Running` (process alive) / `Exited`, plus last-activity time (transcript
mtime) and an uncommitted-changes badge (git). "Waiting for input" stays a clearly-labeled
best-effort heuristic (process alive + last transcript event is an assistant message).

## Error handling

- `claude` not found (native and every WSL distro) → guided Settings prompt to set the path / pick a runtime.
- No WSL installed but a WSL path added → clear message; offer native runtime or remove.
- Project dir missing/moved → marked in UI; offer relocate or remove.
- Non-git directory → Diffs tab shows "not a git repository"; sessions still work.
- Malformed/partial JSONL → parser skips the bad/partial line and re-reads on next change.
- `\\wsl.localhost` change events not delivered → polling watcher already engaged.
- Large transcripts → incremental parse + virtualized list.

## Testing

- **TDD in `helm-core`** (runs on macOS): `PathMap` translation both directions,
  `TranscriptPath` encoding per runtime, `TranscriptParser` against recorded JSONL
  fixtures, `WorkspaceStore` persistence, `GitDiff` parsing, `UsageService` aggregation,
  `SessionManager` arg-vector construction.
- **Cross-platform integration on macOS:** `portable-pty` round-trip, transcript
  watcher, axum remote server + WS pairing.
- **Windows-only verification** (CI + manual): ConPTY spawn of native and `wsl.exe`,
  `\\wsl.localhost` watching, Windows toast, MSI/NSIS install smoke test.

## Build, dev & verification

- **Authoring host is macOS; target is Windows.** Anything cross-platform
  (`helm-core`, `portable-pty`, the React UI, axum) is developed and tested on the Mac.
- **Windows verification path:** a **GitHub Actions `windows-latest`** runner builds the
  MSI/NSIS bundle and runs the Windows-only test set on every push; manual smoke testing
  on a real Windows machine when available.
- **Packaging:** Tauri produces an **MSI + NSIS installer**; `tauri-plugin-updater` is a
  later, optional add-on.
- **Storage:** `%APPDATA%\Helm\workspace.json` (via the `dirs` crate).

## Phased build order

Each phase ships its own implementation plan; one shared architecture so the pieces fit.

**Phase 1 — Core desktop**
1. Tauri scaffold (`helm-core` + `helm` crates, React/Vite/Tailwind frontend, CI windows-latest job).
2. Domain model + `WorkspaceStore` + tests.
3. `ClaudeRuntime` + `PathMap` + `TranscriptPath` + `RuntimeProbe` + tests.
4. `TranscriptParser` + `TranscriptWatcher` (+ WSL polling fallback) + tests.
5. `SessionManager` + `PtyHost` (portable-pty, fan-out-ready) + xterm.js `TerminalPane`.
6. `GitService` + `DiffView` + tests.
7. UI: sidebar, dashboard, project detail (Terminal/Conversation/Diffs/History), sheets, settings.
8. `Notifier` (Windows toast). Bundle + launch smoke test on Windows CI.

**Phase 2 — Usage + Knowledge graph**
9. `UsageService` + `UsageView`.
10. `KnowledgeGraph` model + graph view.

**Phase 3 — Remote phone control**
11. `RemoteServer` (axum HTTP+WS) + token pairing + serve ported mobile PWA.
12. Terminal-over-WS attaching to `PtyHost` fan-out + `helm_resize` + shared-size policy.
13. `NgrokTunnel` (shell out) + QR auto-pair.
14. `WebPush` (VAPID) + service worker + `HookBridge` + `/internal/attention` + `/ws/events`.
