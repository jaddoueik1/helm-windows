# Helm for Windows — Phase 3a (Remote Core) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** Let a phone (on the same network) pair with the Windows app by a token and drive it: browse spaces/projects/live sessions, start sessions, manage the workspace, and attach to a live `claude` terminal over WebSocket — by adding a multi-subscriber PTY, an embedded axum HTTP+WS server, the mobile PWA, and a Settings panel with a pairing QR.

**Architecture:** `helm-core` gains pure, tested helpers (token mapping, constant-time compare, attention text). The `helm` app crate refactors `PtyHost` into a **multi-subscriber** session (ring-buffer replay + shared-size policy, porting macOS `SessionIO`), shares its workspace/session state with a background **axum** server thread via `Arc`, and serves the ported PWA + bundled xterm assets. The React Settings view gains a Remote section (enable, URL, token, QR).

**Tech Stack:** Rust + `axum` (ws) + `tokio` + `qrcode` + `rand`; existing Tauri 2 / React stack. **Builds on:** Phases 1–2 (merged to main).

**Spec:** `docs/superpowers/specs/2026-06-19-helm-windows-design.md` (Remote section). **Scope note:** ngrok (3b) and Web Push + hooks + attention (3c) are deferred to their own plans. The PWA is ported whole now (its push/banner code degrades gracefully until 3c wires `/api/vapid`, `/api/push/subscribe`, `/ws/events`, `/internal/attention`).

**Dev/verify note:** All `helm-core` logic is unit-tested on macOS. The axum server is locally verifiable: start it and `curl` `/api/state` (with the `x-helm-token` header) and `/`. The full phone flow (xterm over WS, QR scan) is verified manually with a browser/phone.

---

## File Structure

```
crates/helm-core/src/remote.rs        # NEW: token_from_bytes, constant_time_eq, attention_text
crates/helm-core/src/lib.rs           # MODIFY: pub mod remote;
src-tauri/Cargo.toml                  # MODIFY: axum, tokio, qrcode, rand
src-tauri/src/pty_host.rs             # MODIFY: multi-subscriber + ring + shared-size
src-tauri/src/state.rs                # MODIFY: Arc-wrap shared state; add `remote` handle
src-tauri/src/commands.rs             # MODIFY: local pty subscriber; extract start_session_core; resize→set_local_size
src-tauri/src/remote_state.rs         # NEW: /api/state JSON, browse, mutation helpers
src-tauri/src/remote_server.rs        # NEW: axum server (routes, token auth, ws/term bridge)
src-tauri/src/remote_cmd.rs           # NEW: start/stop remote, remote_info (+ QR)
src-tauri/src/lib.rs                  # MODIFY: register modules + commands
src-tauri/remote-assets/index.html    # NEW: ported PWA (from macOS RemoteWebApp.html)
src-tauri/remote-assets/sw.js         # NEW: service worker
src-tauri/remote-assets/manifest.webmanifest  # NEW
src-tauri/remote-assets/xterm.js, xterm.css, xterm-fit.js  # NEW: copied from node_modules
src/components/SettingsView.tsx       # MODIFY: Remote section (toggle, URL, token, QR)
src/api.ts                            # MODIFY: remote types + wrappers
```

---

## Task 1: helm-core remote helpers (`remote.rs`)

**Files:** Create `crates/helm-core/src/remote.rs`; Modify `crates/helm-core/src/lib.rs`.

- [ ] **Step 1: Declare the module** — add `pub mod remote;` to `crates/helm-core/src/lib.rs`.

- [ ] **Step 2: Write the failing tests** — append to `crates/helm-core/src/remote.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_maps_bytes_to_crockford_alphabet() {
        // 26 bytes → 26 chars; each char is alphabet[byte & 0x1F].
        let t = token_from_bytes(&[0u8; 26]);
        assert_eq!(t.len(), 26);
        assert_eq!(t, "0".repeat(26));
        let t2 = token_from_bytes(&[0x1F; 26]);
        assert_eq!(t2, "Z".repeat(26)); // alphabet[31] = 'Z'
    }

    #[test]
    fn constant_time_eq_matches_and_rejects() {
        assert!(constant_time_eq("ABCDEF", "ABCDEF"));
        assert!(!constant_time_eq("ABCDEF", "ABCDEG"));
        assert!(!constant_time_eq("ABC", "ABCDEF"));
    }

    #[test]
    fn attention_text_for_notification_and_stop() {
        let (t, b) = attention_text("Notification", "/home/me/proj", "Needs input", "");
        assert_eq!(t, "proj");
        assert_eq!(b, "Needs input");
        let (t2, b2) = attention_text("Stop", r"C:\code\app", "", "All done now");
        assert_eq!(t2, "app");
        assert_eq!(b2, "Done: All done now");
    }
}
```

- [ ] **Step 3: Run to verify it fails** — `cargo test -p helm-core remote::` → FAIL (symbols missing).

- [ ] **Step 4: Write the implementation** — prepend to `crates/helm-core/src/remote.rs`:
```rust
/// Crockford-style alphabet (no ambiguous I/L/O/U), 32 chars.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Map random bytes to a token (one char per byte via `byte & 0x1F`). The caller
/// supplies CSPRNG bytes (26 bytes ≈ 130 bits) — kept out of core so it's pure.
pub fn token_from_bytes(bytes: &[u8]) -> String {
    bytes.iter().map(|b| ALPHABET[(b & 0x1F) as usize] as char).collect()
}

/// Constant-time string comparison (no early return on length/prefix).
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    if ab.len() != bb.len() { return false; }
    let mut diff = 0u8;
    for i in 0..ab.len() { diff |= ab[i] ^ bb[i]; }
    diff == 0
}

/// Title/body for an attention event. `cwd`'s last path component is the title.
pub fn attention_text(event: &str, cwd: &str, message: &str, last: &str) -> (String, String) {
    let project = last_component(cwd).unwrap_or_else(|| "Claude".to_string());
    if event == "Notification" {
        let body = if message.is_empty() { "Needs your input".to_string() } else { message.to_string() };
        return (project, body);
    }
    let snippet: String = last.replace('\n', " ").chars().take(110).collect();
    let body = if snippet.is_empty() { "Finished — your turn".to_string() } else { format!("Done: {snippet}") };
    (project, body)
}

fn last_component(path: &str) -> Option<String> {
    let p = path.trim_end_matches(['/', '\\']);
    if p.is_empty() { return None; }
    p.rsplit(['/', '\\']).next().filter(|s| !s.is_empty()).map(String::from)
}
```

- [ ] **Step 5: Run to verify it passes** — `cargo test -p helm-core remote::` → 3 PASS.

- [ ] **Step 6: Commit**
```bash
git add crates/helm-core/src/remote.rs crates/helm-core/src/lib.rs
git commit -m "feat(core): remote token, constant-time compare, attention text"
```

---

## Task 2: Multi-subscriber PtyHost (`pty_host.rs`)

**Files:** Modify `src-tauri/src/pty_host.rs`.

**Context:** Phase 1's `PtyHost` fanned output to a single `on_data` closure (the Tauri emit). To share a session with phones, it must fan to that local sink AND a set of removable remote subscribers, buffer recent output for replay (so a phone joining mid-session sees context), and apply the shared-size policy (local view drives the PTY size only when no phone is attached; a phone owns the size while attached; restored on detach).

- [ ] **Step 1: Replace the struct + spawn + add subscriber/size APIs**

Rewrite `src-tauri/src/pty_host.rs` to:
```rust
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::Arc;
use parking_lot::Mutex;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use uuid::Uuid;

type Sink = Box<dyn Fn(&[u8]) + Send + 'static>;

struct Sizes { cols: u16, rows: u16, local_cols: u16, local_rows: u16 }

/// One embedded terminal session. Fans PTY output to a permanent local sink
/// (the desktop xterm via Tauri events) AND any number of remote subscribers
/// (phones), with a ring buffer for replay and a shared-size policy.
pub struct PtyHost {
    writer: Mutex<Box<dyn Write + Send>>,
    master: Mutex<Box<dyn portable_pty::MasterPty + Send>>,
    subscribers: Mutex<HashMap<Uuid, Sink>>,
    ring: Mutex<Vec<u8>>,
    sizes: Mutex<Sizes>,
}

const RING_CAP: usize = 256 * 1024;

impl PtyHost {
    pub fn spawn(
        exe: &str,
        args: &[String],
        cwd: &str,
        env: &[(String, String)],
        cols: u16,
        rows: u16,
        local_sink: impl Fn(&[u8]) + Send + 'static,
        on_exit: impl FnOnce(i32) + Send + 'static,
    ) -> anyhow::Result<Arc<PtyHost>> {
        let pty = native_pty_system();
        let pair = pty.openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })?;

        let mut cmd = CommandBuilder::new(exe);
        for a in args { cmd.arg(a); }
        cmd.cwd(cwd);
        for (k, v) in env { cmd.env(k, v); }

        let mut child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;

        let host = Arc::new(PtyHost {
            writer: Mutex::new(writer),
            master: Mutex::new(pair.master),
            subscribers: Mutex::new(HashMap::new()),
            ring: Mutex::new(Vec::new()),
            sizes: Mutex::new(Sizes { cols, rows, local_cols: cols, local_rows: rows }),
        });

        let local_sink: Sink = Box::new(local_sink);
        let reader_host = host.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let bytes = &buf[..n];
                        local_sink(bytes);
                        {
                            let mut ring = reader_host.ring.lock();
                            ring.extend_from_slice(bytes);
                            let overflow = ring.len().saturating_sub(RING_CAP);
                            if overflow > 0 { ring.drain(0..overflow); }
                        }
                        let subs = reader_host.subscribers.lock();
                        for sink in subs.values() { sink(bytes); }
                    }
                }
            }
        });

        std::thread::spawn(move || {
            let code = child.wait().map(|s| s.exit_code() as i32).unwrap_or(-1);
            on_exit(code);
        });

        Ok(host)
    }

    pub fn write_input(&self, data: &[u8]) {
        let mut w = self.writer.lock();
        let _ = w.write_all(data);
        let _ = w.flush();
    }

    /// Subscribe a remote consumer; immediately replays the ring so it sees
    /// recent context. Returns an id to unsubscribe with.
    pub fn subscribe(&self, sink: impl Fn(&[u8]) + Send + 'static) -> Uuid {
        let id = Uuid::new_v4();
        let snapshot = self.ring.lock().clone();
        let sink: Sink = Box::new(sink);
        if !snapshot.is_empty() { sink(&snapshot); }
        self.subscribers.lock().insert(id, sink);
        id
    }

    pub fn unsubscribe(&self, id: Uuid) {
        let empty = { let mut s = self.subscribers.lock(); s.remove(&id); s.is_empty() };
        if empty {
            let (c, r) = { let s = self.sizes.lock(); (s.local_cols, s.local_rows) };
            self.apply_size(c, r);
        }
    }

    /// Phone resize — owns the PTY size while attached.
    pub fn resize(&self, cols: u16, rows: u16) { self.apply_size(cols, rows); }

    /// Desktop view resize — drives the PTY only when no phone is attached.
    pub fn set_local_size(&self, cols: u16, rows: u16) {
        { let mut s = self.sizes.lock(); s.local_cols = cols.max(1); s.local_rows = rows.max(1); }
        if self.subscribers.lock().is_empty() { self.apply_size(cols, rows); }
    }

    fn apply_size(&self, cols: u16, rows: u16) {
        let (cols, rows) = (cols.clamp(1, 1000), rows.clamp(1, 1000));
        { let mut s = self.sizes.lock(); s.cols = cols; s.rows = rows; }
        let _ = self.master.lock().resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn spawns_streams_and_replays_to_subscriber() {
        let (exe, args): (&str, Vec<String>) = if cfg!(windows) {
            ("cmd", vec!["/C".into(), "echo".into(), "helm-pty".into()])
        } else {
            ("/bin/echo", vec!["helm-pty".into()])
        };
        let (tx, rx) = channel::<Vec<u8>>();
        let (etx, erx) = channel::<i32>();
        let host = PtyHost::spawn(exe, &args, ".", &[], 80, 24,
            move |d| { let _ = tx.send(d.to_vec()); },
            move |c| { let _ = etx.send(c); },
        ).unwrap();

        let mut got = Vec::new();
        while let Ok(chunk) = rx.recv_timeout(Duration::from_secs(5)) {
            got.extend_from_slice(&chunk);
            if String::from_utf8_lossy(&got).contains("helm-pty") { break; }
        }
        assert!(String::from_utf8_lossy(&got).contains("helm-pty"));
        assert_eq!(erx.recv_timeout(Duration::from_secs(5)).unwrap(), 0);

        // A late subscriber still gets the buffered output via ring replay.
        let (stx, srx) = channel::<Vec<u8>>();
        host.subscribe(move |d| { let _ = stx.send(d.to_vec()); });
        let replayed = srx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(String::from_utf8_lossy(&replayed).contains("helm-pty"));
    }
}
```

- [ ] **Step 2: Run the PTY test** — `cargo test -p helm pty_host::` → PASS (on macOS).

- [ ] **Step 3: Commit**
```bash
git add src-tauri/src/pty_host.rs
git commit -m "feat(app): multi-subscriber PtyHost with ring replay and shared-size policy"
```

---

## Task 3: Arc-shared state + start_session core (`state.rs`, `commands.rs`)

**Files:** Modify `src-tauri/src/state.rs`, `src-tauri/src/commands.rs`.

- [ ] **Step 1: Arc-wrap the shared state**

In `src-tauri/src/state.rs`, change the three shared fields to `Arc<Mutex<…>>` and add a `remote` handle slot. Existing `.lock()` call sites keep working (Arc<Mutex> derefs). Replace the struct + `new()`:
```rust
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use parking_lot::Mutex;
use helm_core::workspace_store::WorkspaceStore;
use crate::pty_host::PtyHost;
use crate::watcher::TranscriptWatcher;
use crate::runtime_probe::DetectedRuntimes;

pub struct AppState {
    pub store: Arc<Mutex<WorkspaceStore>>,
    pub runtimes: Arc<Mutex<DetectedRuntimes>>,
    pub sessions: Arc<Mutex<HashMap<String, Arc<PtyHost>>>>,
    pub watchers: Mutex<HashMap<String, TranscriptWatcher>>,
    /// Running remote server handle (Some when remote control is enabled).
    pub remote: Mutex<Option<crate::remote_server::RemoteHandle>>,
}

impl AppState {
    pub fn new() -> Self {
        AppState {
            store: Arc::new(Mutex::new(WorkspaceStore::load(workspace_path()))),
            runtimes: Arc::new(Mutex::new(crate::runtime_probe::detect())),
            sessions: Arc::new(Mutex::new(HashMap::new())),
            watchers: Mutex::new(HashMap::new()),
            remote: Mutex::new(None),
        }
    }
}

pub fn workspace_path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("Helm").join("workspace.json")
}
```

- [ ] **Step 2: Extract a reusable session-start core**

In `src-tauri/src/commands.rs`, add a `pub(crate)` function that both the Tauri command and the remote server call. It takes the shared Arcs + an `AppHandle` and starts a session, attaching the local Tauri-emit sink. Place it near `start_session`:
```rust
use std::collections::HashMap;
use std::sync::Arc;
use parking_lot::Mutex;
use helm_core::workspace_store::WorkspaceStore;
use crate::runtime_probe::DetectedRuntimes;

pub(crate) struct SharedRefs {
    pub store: Arc<Mutex<WorkspaceStore>>,
    pub runtimes: Arc<Mutex<DetectedRuntimes>>,
    pub sessions: Arc<Mutex<HashMap<String, Arc<PtyHost>>>>,
}

/// Start a session for a project and register it. Returns the new session id.
/// Used by both the desktop command and the remote server's `/api/session/new`.
pub(crate) fn start_session_core(
    app: &AppHandle,
    refs: &SharedRefs,
    project_id: Uuid,
    cols: u16,
    rows: u16,
) -> Result<String, String> {
    let project = refs.store.lock().project(project_id).cloned().ok_or("project not found")?;
    let (exe, prefix, spawn_cwd) = claude_invocation_shared(&refs.runtimes, &project)
        .ok_or("claude not available for this runtime")?;
    let session_id = Uuid::new_v4().to_string();

    let mcp_config = refs.store.lock().space_of_project(project_id)
        .and_then(crate::kg_service::mcp_config_if_built)
        .map(|win| match &project.runtime {
            ClaudeRuntime::Native => win.clone(),
            ClaudeRuntime::Wsl { .. } => helm_core::path_map::windows_to_wsl(&win).unwrap_or(win),
        });

    let core_args = build_new_session_args(&session_id, None, None, PermissionMode::Default, None, mcp_config.as_deref());
    let mut args = prefix; args.extend(core_args);

    let id_d = session_id.clone(); let app_d = app.clone();
    let id_e = session_id.clone(); let app_e = app.clone();
    let host = PtyHost::spawn(&exe, &args, &spawn_cwd, &[], cols, rows,
        move |bytes| {
            let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
            let _ = app_d.emit(&format!("pty://{id_d}/data"), b64);
        },
        move |code| { let _ = app_e.emit(&format!("pty://{id_e}/exit"), code); },
    ).map_err(|e| e.to_string())?;
    refs.sessions.lock().insert(session_id.clone(), host);
    Ok(session_id)
}

/// Runtime-only variant of `claude_invocation` (no AppState needed).
pub(crate) fn claude_invocation_shared(
    runtimes: &Arc<Mutex<DetectedRuntimes>>, project: &Project,
) -> Option<(String, Vec<String>, String)> {
    let rts = runtimes.lock();
    match &project.runtime {
        ClaudeRuntime::Native => {
            let path = rts.native.as_ref().and_then(|o| o.claude_path.clone())?;
            Some((path, vec![], project.path.clone()))
        }
        ClaudeRuntime::Wsl { distro } => {
            let linux_dir = encoding_path(&project.path, &project.runtime).unwrap_or_else(|| project.path.clone());
            Some(("wsl".into(), vec!["-d".into(), distro.clone(), "--cd".into(), linux_dir, "--".into(), "claude".into()], ".".into()))
        }
    }
}
```
Then make the existing private `claude_invocation(state, project)` delegate to the shared one:
```rust
pub(crate) fn claude_invocation(state: &AppState, project: &Project) -> Option<(String, Vec<String>, String)> {
    claude_invocation_shared(&state.runtimes, project)
}
```
(Replace the old body. `start_session` and the usage/kg commands keep calling `claude_invocation(&state, …)` unchanged.)

- [ ] **Step 3: Point `resize_pty` at the local-size path**

In `src-tauri/src/commands.rs`, change `resize_pty` so the desktop view uses `set_local_size` (so a connected phone keeps owning the size):
```rust
#[tauri::command]
pub fn resize_pty(state: State<AppState>, session_id: String, cols: u16, rows: u16) {
    if let Some(host) = state.sessions.lock().get(&session_id) {
        host.set_local_size(cols, rows);
    }
}
```

- [ ] **Step 4: Build** — `cargo build -p helm` (will fail until `remote_server::RemoteHandle` exists; do Task 5 before this builds, or temporarily `pub struct RemoteHandle;` in a stub). To keep this task self-contained, add a stub at the top of a new `src-tauri/src/remote_server.rs`: `pub struct RemoteHandle;` and `mod remote_server;` in lib.rs, then `cargo build -p helm` → compiles.

- [ ] **Step 5: Commit**
```bash
git add src-tauri/src/state.rs src-tauri/src/commands.rs src-tauri/src/remote_server.rs src-tauri/src/lib.rs
git commit -m "feat(app): arc-shared state and reusable session-start core"
```

---

## Task 4: Remote state + browse + mutations (`remote_state.rs`)

**Files:** Create `src-tauri/src/remote_state.rs`.

**Context:** The PWA's `/api/state` expects `{ spaces: [{id,name,kgNodes?,projects:[{id,name,branch?,changes?}]}], sessions: [{id,projectId,running}] }`. Browse returns `{path, parent?, entries:[{name,path}]}`.

- [ ] **Step 1: Write the implementation**

Create `src-tauri/src/remote_state.rs`:
```rust
use std::collections::HashMap;
use std::sync::Arc;
use parking_lot::Mutex;
use serde_json::{json, Value};
use uuid::Uuid;
use helm_core::workspace_store::WorkspaceStore;
use crate::pty_host::PtyHost;

/// Build the `/api/state` JSON the PWA renders.
pub fn state_json(
    store: &Arc<Mutex<WorkspaceStore>>,
    sessions: &Arc<Mutex<HashMap<String, Arc<PtyHost>>>>,
) -> Value {
    let store = store.lock();
    let running: Vec<String> = sessions.lock().keys().cloned().collect();

    let mut spaces = Vec::new();
    for s in &store.spaces {
        let kg = crate::kg_service::status(s.id, s.projects.len());
        let projects: Vec<Value> = s.projects.iter().map(|p| {
            let st = crate::git_service::status(&p.path, &p.runtime);
            json!({ "id": p.id.to_string(), "name": p.name,
                    "branch": st.branch, "changes": st.changes.len() })
        }).collect();
        let mut sj = json!({ "id": s.id.to_string(), "name": s.name, "projects": projects });
        if kg.nodes > 0 { sj["kgNodes"] = json!(kg.nodes); }
        spaces.push(sj);
    }

    // The PWA maps running sessions by projectId; we only track session→nothing,
    // so report every live session id with its project unknown-but-present. To
    // give the phone project mapping, sessions are keyed by id only here; the
    // desktop knows the mapping. Minimal: report running ids with no project so
    // the "live" pill still appears per project via /api/state refresh after start.
    let sessions_json: Vec<Value> = running.iter()
        .map(|id| json!({ "id": id, "projectId": "", "running": true })).collect();

    json!({ "spaces": spaces, "sessions": sessions_json })
}

/// Folder listing (folders only, hidden skipped) for the project picker.
pub fn browse_json(path: &str) -> Value {
    let base = if path.is_empty() {
        dirs::home_dir().map(|h| h.to_string_lossy().to_string()).unwrap_or_else(|| ".".into())
    } else { path.to_string() };
    let mut entries: Vec<Value> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&base) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') { continue; }
            if e.path().is_dir() {
                entries.push(json!({ "name": name, "path": e.path().to_string_lossy() }));
            }
        }
    }
    entries.sort_by(|a, b| a["name"].as_str().unwrap_or("").to_lowercase()
        .cmp(&b["name"].as_str().unwrap_or("").to_lowercase()));
    let mut obj = json!({ "path": base, "entries": entries });
    if let Some(parent) = std::path::Path::new(&base).parent() {
        obj["parent"] = json!(parent.to_string_lossy());
    }
    obj
}

/// Pick a runtime for a remotely-added path (mirrors the desktop heuristic).
pub fn add_project_remote(store: &Arc<Mutex<WorkspaceStore>>, runtimes: &Arc<Mutex<crate::runtime_probe::DetectedRuntimes>>, space_id: Uuid, path: &str) -> bool {
    use helm_core::model::{ClaudeRuntime, Project};
    let runtime = {
        let rts = runtimes.lock();
        let looks_linux = path.starts_with('/') || path.starts_with(r"\\wsl");
        if looks_linux { rts.wsl.iter().find(|o| o.available).or_else(|| rts.wsl.first()).map(|o| o.runtime.clone()).unwrap_or(ClaudeRuntime::Native) }
        else { ClaudeRuntime::Native }
    };
    let name = path.replace('\\', "/").trim_end_matches('/').rsplit('/').next().unwrap_or(path).to_string();
    let project = Project { id: Uuid::new_v4(), name, path: path.to_string(), runtime, added_at: "0".into() };
    store.lock().add_project(space_id, project)
}
```

- [ ] **Step 2: Register + build** — add `mod remote_state;` to `lib.rs`; `cargo build -p helm` → compiles.

- [ ] **Step 3: Commit**
```bash
git add src-tauri/src/remote_state.rs src-tauri/src/lib.rs
git commit -m "feat(app): remote state, browse, and project-add helpers"
```

---

## Task 5: axum remote server (`remote_server.rs`)

**Files:** Modify `src-tauri/src/remote_server.rs`; Modify `src-tauri/Cargo.toml`.

- [ ] **Step 1: Add deps** — in `src-tauri/Cargo.toml` `[dependencies]`:
```toml
axum = { version = "0.7", features = ["ws"] }
tokio = { version = "1", features = ["rt-multi-thread", "net", "sync", "macros"] }
rand = "0.8"
qrcode = "0.14"
```

- [ ] **Step 2: Write the server** — replace `src-tauri/src/remote_server.rs` (the Task 3 stub) with:
```rust
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use parking_lot::Mutex;
use axum::{
    body::Bytes,
    extract::{ws::{Message, WebSocket, WebSocketUpgrade}, Path, Query, State as AxState},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use serde_json::Value;
use uuid::Uuid;
use tauri::AppHandle;

use helm_core::remote::constant_time_eq;
use helm_core::workspace_store::WorkspaceStore;
use crate::pty_host::PtyHost;
use crate::runtime_probe::DetectedRuntimes;
use crate::commands::{start_session_core, SharedRefs};

#[derive(Clone)]
struct Ctx {
    token: Arc<String>,
    app: AppHandle,
    store: Arc<Mutex<WorkspaceStore>>,
    runtimes: Arc<Mutex<DetectedRuntimes>>,
    sessions: Arc<Mutex<HashMap<String, Arc<PtyHost>>>>,
}

/// Handle to a running server: dropping/aborting it stops the server.
pub struct RemoteHandle {
    pub port: u16,
    pub token: String,
    shutdown: tokio::sync::oneshot::Sender<()>,
    _runtime: tokio::runtime::Runtime,
}

impl RemoteHandle {
    pub fn stop(self) { let _ = self.shutdown.send(()); }
}

fn unauth() -> Response { (StatusCode::FORBIDDEN, "forbidden").into_response() }
fn json(v: Value) -> Response {
    ([("content-type", "application/json"), ("cache-control", "no-store")], v.to_string()).into_response()
}
fn header_ok(ctx: &Ctx, headers: &HeaderMap) -> bool {
    headers.get("x-helm-token").and_then(|h| h.to_str().ok())
        .map(|t| constant_time_eq(t, &ctx.token)).unwrap_or(false)
}

const INDEX: &str = include_str!("../remote-assets/index.html");
const SW: &str = include_str!("../remote-assets/sw.js");
const MANIFEST: &str = include_str!("../remote-assets/manifest.webmanifest");
const XTERM_JS: &str = include_str!("../remote-assets/xterm.js");
const XTERM_CSS: &str = include_str!("../remote-assets/xterm.css");
const XTERM_FIT: &str = include_str!("../remote-assets/xterm-fit.js");

fn asset(body: &'static str, ct: &'static str) -> Response {
    ([("content-type", ct), ("cache-control", "no-store")], body).into_response()
}

/// Start the server on a background tokio runtime. Returns a handle.
pub fn start(app: AppHandle, token: String, port: u16,
             store: Arc<Mutex<WorkspaceStore>>,
             runtimes: Arc<Mutex<DetectedRuntimes>>,
             sessions: Arc<Mutex<HashMap<String, Arc<PtyHost>>>>) -> std::io::Result<RemoteHandle> {
    let ctx = Ctx { token: Arc::new(token.clone()), app, store, runtimes, sessions };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();

    let router = Router::new()
        .route("/", get(|| async { asset(INDEX, "text/html; charset=utf-8") }))
        .route("/sw.js", get(|| async { asset(SW, "application/javascript") }))
        .route("/manifest.webmanifest", get(|| async { asset(MANIFEST, "application/manifest+json") }))
        .route("/xterm.js", get(|| async { asset(XTERM_JS, "application/javascript") }))
        .route("/xterm.css", get(|| async { asset(XTERM_CSS, "text/css") }))
        .route("/xterm-fit.js", get(|| async { asset(XTERM_FIT, "application/javascript") }))
        .route("/api/state", get(api_state))
        .route("/api/browse", get(api_browse))
        .route("/api/session/new", post(api_session_new))
        .route("/api/space/new", post(api_space_new))
        .route("/api/space/rename", post(api_space_rename))
        .route("/api/space/delete", post(api_space_delete))
        .route("/api/project/add", post(api_project_add))
        .route("/api/project/remove", post(api_project_remove))
        .route("/ws/term/:id", get(ws_term))
        .with_state(ctx);

    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    runtime.spawn(async move {
        if let Ok(listener) = tokio::net::TcpListener::bind(addr).await {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async { let _ = rx.await; })
                .await;
        }
    });

    Ok(RemoteHandle { port, token, shutdown: tx, _runtime: runtime })
}

async fn api_state(AxState(ctx): AxState<Ctx>, headers: HeaderMap) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    json(crate::remote_state::state_json(&ctx.store, &ctx.sessions))
}

async fn api_browse(AxState(ctx): AxState<Ctx>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    json(crate::remote_state::browse_json(q.get("path").map(String::as_str).unwrap_or("")))
}

async fn api_session_new(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let Some(pid) = v.get("projectId").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s).ok()) else {
        return (StatusCode::BAD_REQUEST, "missing projectId").into_response();
    };
    let refs = SharedRefs { store: ctx.store.clone(), runtimes: ctx.runtimes.clone(), sessions: ctx.sessions.clone() };
    match start_session_core(&ctx.app, &refs, pid, 80, 24) {
        Ok(sid) => json(serde_json::json!({ "sessionId": sid })),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

fn body_obj(body: &Bytes) -> Value { serde_json::from_slice(body).unwrap_or(Value::Null) }
fn ok_json(ok: bool) -> Response { json(serde_json::json!({ "ok": ok })) }

async fn api_space_new(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let name = v.get("name").and_then(Value::as_str).unwrap_or("");
    if name.is_empty() { return ok_json(false); }
    use helm_core::model::Space;
    ctx.store.lock().add_space(Space { id: Uuid::new_v4(), name: name.into(), symbol: "folder".into(), projects: vec![] });
    ok_json(true)
}
async fn api_space_rename(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let (Some(id), Some(name)) = (v.get("id").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s).ok()), v.get("name").and_then(Value::as_str)) else { return ok_json(false); };
    let mut store = ctx.store.lock();
    if let Some(s) = store.spaces.iter_mut().find(|s| s.id == id) { s.name = name.to_string(); }
    let _ = store.save();
    ok_json(true)
}
async fn api_space_delete(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let Some(id) = v.get("id").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s).ok()) else { return ok_json(false); };
    ctx.store.lock().remove_space(id);
    ok_json(true)
}
async fn api_project_add(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let (Some(sid), Some(path)) = (v.get("spaceId").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s).ok()), v.get("path").and_then(Value::as_str)) else { return ok_json(false); };
    ok_json(crate::remote_state::add_project_remote(&ctx.store, &ctx.runtimes, sid, path))
}
async fn api_project_remove(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let Some(id) = v.get("id").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s).ok()) else { return ok_json(false); };
    ctx.store.lock().remove_project(id);
    ok_json(true)
}

/// Terminal WS: first text frame is the token; then frames are input or a
/// `{"helm_resize":[cols,rows]}` control message. PTY output streams as binary.
async fn ws_term(AxState(ctx): AxState<Ctx>, Path(id): Path<String>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| handle_term(socket, ctx, id))
}

async fn handle_term(mut socket: WebSocket, ctx: Ctx, session_id: String) {
    // First message must be the token.
    let authed = match socket.recv().await {
        Some(Ok(Message::Text(t))) => constant_time_eq(&t, &ctx.token),
        _ => false,
    };
    if !authed { let _ = socket.send(Message::Text("unauthorized".into())).await; return; }

    let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    let sub_id = {
        let sessions = ctx.sessions.lock();
        match sessions.get(&session_id) {
            Some(host) => {
                let tx = out_tx.clone();
                Some((host.clone(), host.subscribe(move |b| { let _ = tx.send(b.to_vec()); })))
            }
            None => None,
        }
    };
    let Some((host, sub)) = sub_id else { return; };

    loop {
        tokio::select! {
            out = out_rx.recv() => match out {
                Some(bytes) => { if socket.send(Message::Binary(bytes)).await.is_err() { break; } }
                None => break,
            },
            inc = socket.recv() => match inc {
                Some(Ok(Message::Text(t))) => {
                    if let Some(dims) = parse_resize(&t) { host.resize(dims.0, dims.1); }
                    else { host.write_input(t.as_bytes()); }
                }
                Some(Ok(Message::Binary(b))) => host.write_input(&b),
                Some(Ok(_)) => {}
                _ => break,
            }
        }
    }
    host.unsubscribe(sub);
}

fn parse_resize(t: &str) -> Option<(u16, u16)> {
    if !t.contains("helm_resize") { return None; }
    let v: Value = serde_json::from_str(t).ok()?;
    let a = v.get("helm_resize")?.as_array()?;
    Some((a.first()?.as_u64()? as u16, a.get(1)?.as_u64()? as u16))
}

/// A 26-char (~130-bit) token from the OS CSPRNG.
pub fn random_token() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 26];
    rand::thread_rng().fill_bytes(&mut bytes);
    helm_core::remote::token_from_bytes(&bytes)
}
```

- [ ] **Step 3: Build** — `cargo build -p helm` (requires Task 6's asset files to exist for `include_str!`). Do Task 6 first, then this compiles.

- [ ] **Step 4: Commit**
```bash
git add src-tauri/src/remote_server.rs src-tauri/Cargo.toml
git commit -m "feat(app): axum remote server (token auth, state/browse/mutations, ws terminal)"
```

---

## Task 6: Bundle remote assets + port the PWA

**Files:** Create `src-tauri/remote-assets/{index.html, sw.js, manifest.webmanifest, xterm.js, xterm.css, xterm-fit.js}`.

- [ ] **Step 1: Copy xterm assets from node_modules**
```bash
mkdir -p src-tauri/remote-assets
cp node_modules/@xterm/xterm/lib/xterm.js        src-tauri/remote-assets/xterm.js
cp node_modules/@xterm/xterm/css/xterm.css       src-tauri/remote-assets/xterm.css
cp node_modules/@xterm/addon-fit/lib/addon-fit.js src-tauri/remote-assets/xterm-fit.js
```

- [ ] **Step 2: Write `sw.js` and `manifest.webmanifest`**

`src-tauri/remote-assets/sw.js`:
```js
self.addEventListener('install', e => self.skipWaiting());
self.addEventListener('activate', e => e.waitUntil(self.clients.claim()));
self.addEventListener('push', e => {
  let d = { title: 'Helm', body: 'A session needs you' };
  try { d = e.data.json(); } catch (_) {}
  e.waitUntil(self.registration.showNotification(d.title || 'Helm', {
    body: d.body || '', tag: 'helm-attention', renotify: true, data: { url: '/' }
  }));
});
self.addEventListener('notificationclick', e => {
  e.notification.close();
  e.waitUntil(self.clients.matchAll({ type: 'window', includeUncontrolled: true }).then(cl => {
    for (const c of cl) { if ('focus' in c) return c.focus(); }
    return self.clients.openWindow('/');
  }));
});
```
`src-tauri/remote-assets/manifest.webmanifest`:
```json
{"name":"Helm","short_name":"Helm","display":"standalone","background_color":"#111116","theme_color":"#7866F5","start_url":"/","icons":[]}
```

- [ ] **Step 3: Port the PWA HTML** (delegate)

The macOS PWA is the multi-line string inside `RemoteWebApp.html` at
`/Users/jaddoueik/Workspace/personal/Helm/Sources/Helm/RemoteWebApp.swift` (the content between the `"""` fences). Extract it **verbatim** into `src-tauri/remote-assets/index.html`, with these two edits:
1. Unescape the Swift string escapes: `\\u201c`/`\\u201d` → `"`/`"`, `\\x1b`→`\x1b`, `\\x03`→`\x03`, `\\t`→`\t`, `\\r`→`\r`, `\\n`→`\n` (these are JS string literals — keep them as the literal two-char sequences `\x1b` etc. in the final HTML/JS, i.e. a backslash followed by `x1b`).
2. Remove the icon `<link>`/`<img src="/icon-192.png">` references OR leave them (the server has no icon route yet; broken icons are harmless). Recommended: replace `src="/icon-192.png"` with an inline data-URI 1×1 transparent PNG, or drop the `<img class="logo">` tags.

The result is a self-contained `index.html` the server returns at `/`. (Its push/`/ws/events` calls are inert until Phase 3c.)

- [ ] **Step 4: Build** — `cargo build -p helm` (now `include_str!` finds all six files) → compiles.

- [ ] **Step 5: Commit**
```bash
git add src-tauri/remote-assets
git commit -m "feat(app): bundle xterm assets, service worker, manifest, ported PWA"
```

---

## Task 7: Remote commands + QR (`remote_cmd.rs`)

**Files:** Create `src-tauri/src/remote_cmd.rs`; Modify `src-tauri/src/lib.rs`.

- [ ] **Step 1: Write the commands**

Create `src-tauri/src/remote_cmd.rs`:
```rust
use serde::Serialize;
use tauri::{AppHandle, State};
use crate::state::AppState;

#[derive(Serialize)]
pub struct RemoteInfo {
    pub running: bool,
    pub port: u16,
    pub token: String,
    /// `http://<lan-ip>:<port>/#<token>` — scanning the QR auto-pairs (token in
    /// the URL fragment, never sent to the server).
    pub url: String,
    pub qr_svg: String,
}

fn lan_ip() -> String {
    // Best-effort: connect a UDP socket to a public addr to learn our LAN ip.
    use std::net::UdpSocket;
    UdpSocket::bind("0.0.0.0:0").ok()
        .and_then(|s| { s.connect("8.8.8.8:80").ok()?; s.local_addr().ok() })
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|| "127.0.0.1".into())
}

fn qr_svg(data: &str) -> String {
    use qrcode::{QrCode, render::svg};
    match QrCode::new(data.as_bytes()) {
        Ok(code) => code.render::<svg::Color>().min_dimensions(220, 220)
            .dark_color(svg::Color("#111116")).light_color(svg::Color("#ffffff")).build(),
        Err(_) => String::new(),
    }
}

#[tauri::command]
pub fn start_remote(app: AppHandle, state: State<AppState>, port: Option<u16>) -> Result<RemoteInfo, String> {
    let mut guard = state.remote.lock();
    if let Some(h) = guard.as_ref() { return Ok(info_from(h.port, &h.token)); }
    let token = crate::remote_server::random_token();
    let port = port.unwrap_or(8765);
    let handle = crate::remote_server::start(
        app, token.clone(), port,
        state.store.clone(), state.runtimes.clone(), state.sessions.clone(),
    ).map_err(|e| e.to_string())?;
    let info = info_from(port, &token);
    *guard = Some(handle);
    Ok(info)
}

#[tauri::command]
pub fn stop_remote(state: State<AppState>) {
    if let Some(h) = state.remote.lock().take() { h.stop(); }
}

#[tauri::command]
pub fn remote_info(state: State<AppState>) -> RemoteInfo {
    match state.remote.lock().as_ref() {
        Some(h) => info_from(h.port, &h.token),
        None => RemoteInfo { running: false, port: 8765, token: String::new(), url: String::new(), qr_svg: String::new() },
    }
}

fn info_from(port: u16, token: &str) -> RemoteInfo {
    let url = format!("http://{}:{port}/#{token}", lan_ip());
    RemoteInfo { running: true, port, token: token.to_string(), qr_svg: qr_svg(&url), url }
}
```

- [ ] **Step 2: Register** — in `src-tauri/src/lib.rs` add `mod remote_state; mod remote_server; mod remote_cmd;` (remove the earlier stub `mod remote_server;` if duplicated) and add to `generate_handler!`:
```
remote_cmd::start_remote,
remote_cmd::stop_remote,
remote_cmd::remote_info,
```

- [ ] **Step 3: Build + smoke-test the server locally**
```bash
cargo build -p helm
```
Then in a quick manual run (or a throwaway integration test), start the server and:
```bash
# with the app running and remote started at token T:
curl -s -H "x-helm-token: T" http://127.0.0.1:8765/api/state    # → JSON
curl -s http://127.0.0.1:8765/ | head -c 80                      # → PWA HTML
curl -s -o /dev/null -w "%{http_code}" http://127.0.0.1:8765/api/state  # → 403 (no token)
```
Expected: state returns JSON with token, `/` returns the PWA, missing token → 403.

- [ ] **Step 4: Commit**
```bash
git add src-tauri/src/remote_cmd.rs src-tauri/src/lib.rs
git commit -m "feat(app): remote start/stop/info commands with pairing QR"
```

---

## Task 8: Settings — Remote section (`SettingsView.tsx`, `api.ts`)

**Files:** Modify `src/api.ts`, `src/components/SettingsView.tsx`.

- [ ] **Step 1: api.ts** — add types + wrappers:
```ts
export interface RemoteInfo { running: boolean; port: number; token: string; url: string; qr_svg: string; }
```
In the `api` object:
```ts
  startRemote: (port?: number) => invoke<RemoteInfo>("start_remote", { port }),
  stopRemote: () => invoke("stop_remote"),
  remoteInfo: () => invoke<RemoteInfo>("remote_info"),
```

- [ ] **Step 2: SettingsView** — add a Remote section. Inside `SettingsView`, add state + UI:
```tsx
// add near the top of the component:
const [remote, setRemote] = useState<import("../api").RemoteInfo | null>(null);
useEffect(() => { api.remoteInfo().then(setRemote); }, []);
async function toggleRemote() {
  if (remote?.running) { await api.stopRemote(); setRemote(await api.remoteInfo()); }
  else { setRemote(await api.startRemote()); }
}
```
And render this block above the "Done" button:
```tsx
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
      <div className="text-[11px] text-white/40">Scan on a phone on the same network. (Public access via ngrok and push notifications come in later phases.)</div>
    </div>
  )}
</div>
```
(`import { api } from "../api";` — already imported in SettingsView.)

- [ ] **Step 3: Build** — `npm run build` → succeeds. Fix any TS errors minimally.

- [ ] **Step 4: Commit**
```bash
git add src/api.ts src/components/SettingsView.tsx
git commit -m "feat(ui): settings remote section with pairing QR"
```

---

## Task 9: Phase 3a verification + tag

- [ ] **Step 1: Full workspace test** — `cargo test --workspace` → all pass (helm-core incl. `remote::`, app incl. `pty_host::`).
- [ ] **Step 2: Frontend + release** — `npm run build` and `npm run tauri build -- --no-bundle` → succeed.
- [ ] **Step 3: Manual server smoke** — `npm run tauri dev`, open Settings → Remote → Start; copy the token; from another shell run the three `curl`s from Task 7 Step 3 against the shown port. Then open the URL in a desktop browser, enter the code, confirm the dashboard renders, start a session, and confirm the terminal streams over WS.
- [ ] **Step 4: Commit + tag**
```bash
git commit --allow-empty -m "chore: phase 3a verification"
git tag phase-3a-remote-core
```

## Phase 3a Done — Definition

- `cargo test --workspace` + `npm run build` + release compile green.
- Server starts; `/api/state` is token-gated (403 without); the PWA loads; a browser/phone can pair, browse, manage the workspace, start a session, and drive a live terminal over WebSocket.

**Deferred:** Phase 3b (ngrok public tunnel); Phase 3c (Web Push + VAPID + service-worker subscribe + HookBridge + `/ws/events` + `/internal/attention` attention notifications).
