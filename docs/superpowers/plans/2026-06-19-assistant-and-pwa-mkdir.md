# General Assistant + PWA New-Folder — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development or superpowers:executing-plans. Steps use `- [ ]`.

**Goal:** Add a built-in "Assistant" that one-click launches `claude` in the home folder, and a "New Folder" button in the PWA folder-picker — to **both** Helm for Windows (Rust/React) and Helm for macOS (Swift).

**Architecture:** The Assistant is a virtual project rooted at the home dir (fixed id `a5515700-0000-4000-8000-000000000001`), resolved alongside real projects so it reuses the terminal/conversation/diffs/history machinery. The PWA gets a token-gated `POST /api/mkdir` (name validated to a single path component) and a button that creates a folder in the browsed dir and navigates into it.

**Tech Stack:** Rust/Tauri/axum + React (Windows); SwiftUI + Swifter (macOS).

**Spec:** `docs/superpowers/specs/2026-06-19-assistant-and-pwa-mkdir-design.md`.

**Note:** The macOS repo has pre-existing uncommitted WIP (remote-feature integration) the user asked me to build on top of; macOS commits will bundle it.

---

## Task 1 (Windows): Assistant — backend resolve_project

**Files:** Modify `src-tauri/src/commands.rs`, `src-tauri/src/usage_cmd.rs`.

- [ ] **Step 1: Add the assistant resolver to `commands.rs`** (near `claude_invocation`):
```rust
use helm_core::model::ClaudeRuntime; // already imported

/// Fixed id for the built-in "Assistant" virtual project (home directory).
pub(crate) const ASSISTANT_ID: Uuid = Uuid::from_u128(0xa5515700_0000_4000_8000_000000000001u128);

/// The Assistant project: home dir + best available runtime (native, else first WSL).
pub(crate) fn assistant_project(state: &AppState) -> Project {
    let home = dirs::home_dir().map(|h| h.to_string_lossy().to_string()).unwrap_or_default();
    let rts = state.runtimes.lock();
    let runtime = if rts.native.as_ref().map(|o| o.available).unwrap_or(false) {
        ClaudeRuntime::Native
    } else if let Some(w) = rts.wsl.iter().find(|o| o.available).or_else(|| rts.wsl.first()) {
        w.runtime.clone()
    } else {
        ClaudeRuntime::Native
    };
    Project { id: ASSISTANT_ID, name: "Assistant".into(), path: home, runtime, added_at: "0".into() }
}

/// Resolve a project id to a Project, including the virtual Assistant.
pub(crate) fn resolve_project(state: &AppState, id: Uuid) -> Option<Project> {
    if id == ASSISTANT_ID { return Some(assistant_project(state)); }
    state.store.lock().project(id).cloned()
}
```

- [ ] **Step 2: Route the project lookups through `resolve_project`**

In `commands.rs`, in `start_session`, `read_conversation`, `list_history`, `git_status`, `git_diff`, `resume_session`, replace the `state.store.lock().project(project_id).cloned()` lookup with `resolve_project(&state, project_id)`. Example (`start_session`):
```rust
    let project = resolve_project(&state, project_id).ok_or("project not found")?;
```
(`read_conversation`/`list_history`/`git_status`/`git_diff` use the `let Some(project) = … else { return … };` form — change the RHS to `resolve_project(&state, project_id)`.)

In `src-tauri/src/usage_cmd.rs`, `fetch_usage` and `session_usage` replace `state.store.lock().project(project_id).cloned()` with `crate::commands::resolve_project(&state, project_id)`.

- [ ] **Step 3: Build** — `cargo build -p helm` → compiles.

- [ ] **Step 4: Commit**
```bash
git add src-tauri/src/commands.rs src-tauri/src/usage_cmd.rs
git commit -m "feat(app): resolve a virtual Assistant project at the home dir"
```

---

## Task 2 (Windows): Assistant — frontend sidebar button

**Files:** Modify `src/store.ts`, `src/components/Sidebar.tsx`.

- [ ] **Step 1: `store.ts`** — add the Assistant constant and resolve it in `project()`:
```ts
import { api, Space, Project } from "./api";

export const ASSISTANT_ID = "a5515700-0000-4000-8000-000000000001";
const ASSISTANT: Project = { id: ASSISTANT_ID, name: "Assistant", path: "", runtime: { kind: "native" }, added_at: "" };
```
In the store's `project` selector, return the Assistant for its id:
```ts
  project: (id) => id === ASSISTANT_ID ? ASSISTANT : get().spaces.flatMap((s) => s.projects).find((p) => p.id === id),
```

- [ ] **Step 2: `Sidebar.tsx`** — add an Assistant button at the top + auto-launch

Pull `sessionByProject`/`setSession` from the store and add the handler + button. After the existing `const { spaces, selectProject, selectedProjectId, refresh } = useHelm();`, change to also destructure `sessionByProject, setSession`. Add:
```tsx
import { useHelm, /* keep existing */ } from "../store";
import { ASSISTANT_ID } from "../store";

async function openAssistant() {
  if (!sessionByProject[ASSISTANT_ID]) {
    const res = await api.startSession(ASSISTANT_ID, { cols: 80, rows: 24 });
    setSession(ASSISTANT_ID, res.session_id);
  }
  selectProject(ASSISTANT_ID);
}
```
Render the button just below the "Helm" header row (above the spaces `map`):
```tsx
<button
  onClick={openAssistant}
  className={`w-full text-left px-2 py-1.5 rounded text-sm flex items-center gap-2 ${selectedProjectId === ASSISTANT_ID ? "bg-accent text-white" : "hover:bg-white/5"}`}
>
  <span>✦</span> Assistant
</button>
```

- [ ] **Step 3: Build + smoke** — `npm run build` → compiles. `npm run tauri dev`: click Assistant → a claude session opens in the home folder; the terminal tab appears; clicking again re-selects without a 2nd launch.

- [ ] **Step 4: Commit**
```bash
git add src/store.ts src/components/Sidebar.tsx
git commit -m "feat(ui): Assistant sidebar entry that launches claude in the home dir"
```

---

## Task 3 (Windows): PWA New Folder

**Files:** Modify `crates/helm-core/src/remote.rs`, `src-tauri/src/remote_server.rs`, `src-tauri/remote-assets/index.html`.

- [ ] **Step 1: helm-core `safe_dir_name` (TDD)** — append to `crates/helm-core/src/remote.rs` test module a test, and the fn above it:
```rust
// impl (add near attention_text):
/// A directory name safe to create as a direct child (no traversal/separators).
pub fn safe_dir_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".."
        && !name.contains('/') && !name.contains('\\') && !name.contains('\0')
}
```
```rust
// test (add inside mod tests):
    #[test]
    fn safe_dir_name_rejects_traversal() {
        assert!(safe_dir_name("proj"));
        assert!(safe_dir_name("My App"));
        assert!(!safe_dir_name(""));
        assert!(!safe_dir_name("."));
        assert!(!safe_dir_name(".."));
        assert!(!safe_dir_name("a/b"));
        assert!(!safe_dir_name("a\\b"));
    }
```
Run `cargo test -p helm-core remote::` → PASS.

- [ ] **Step 2: `remote_server.rs`** — add the route + handler

Add to the router (next to the other `/api/*` mutations): `.route("/api/mkdir", post(api_mkdir))`. Add the handler:
```rust
async fn api_mkdir(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let (Some(path), Some(name)) = (v.get("path").and_then(Value::as_str), v.get("name").and_then(Value::as_str)) else {
        return json(serde_json::json!({ "ok": false }));
    };
    if path.is_empty() || !helm_core::remote::safe_dir_name(name) {
        return json(serde_json::json!({ "ok": false }));
    }
    let dir = std::path::Path::new(path).join(name);
    let ok = std::fs::create_dir_all(&dir).is_ok() && dir.is_dir();
    json(serde_json::json!({ "ok": ok, "path": dir.to_string_lossy() }))
}
```

- [ ] **Step 3: `remote-assets/index.html`** — add the button + JS

In the `#browse-foot` div, add a New Folder button before the existing "Add this folder" button:
```html
<div id="browse-foot">
  <button class="soft" style="margin-bottom:8px" onclick="newFolder()">＋ New Folder</button>
  <button onclick="addHere()">＋ Add this folder as a project</button>
</div>
```
Add the JS function (near `addHere`):
```js
async function newFolder(){
  const n=prompt('New folder name'); if(!n||!n.trim()) return;
  const r=await post('/api/mkdir',{path:browsePath,name:n.trim()});
  const j=await r.json();
  if(!j.ok){ alert('Could not create that folder.'); return; }
  browse(j.path);
}
```

- [ ] **Step 4: Build + commit**
```bash
cargo test -p helm-core remote:: && cargo build -p helm && git add crates/helm-core/src/remote.rs src-tauri/src/remote_server.rs src-tauri/remote-assets/index.html
git commit -m "feat: PWA create-folder (POST /api/mkdir, validated name)"
```

---

## Task 4 (macOS): Assistant + PWA New Folder

**Files:** Modify `Sources/Helm/AppState.swift`, `Sources/Helm/Views/SidebarView.swift`, `Sources/Helm/RemoteServer.swift`, `Sources/Helm/RemoteWebApp.swift`.

- [ ] **Step 1: `AppState.swift` — Assistant**

Add the id + project + selection handling + selector. Near the top of `AppState` (after the `Selection` enum or with other constants):
```swift
    static let assistantID = UUID(uuidString: "a5515700-0000-4000-8000-000000000001")!
    var assistantProject: Project {
        Project(id: Self.assistantID, name: "Assistant",
                path: FileManager.default.homeDirectoryForCurrentUser.path)
    }
```
Change `selectedProject` to resolve the assistant:
```swift
    var selectedProject: Project? {
        if case .project(let id) = selection {
            if id == Self.assistantID { return assistantProject }
            return workspace.project(withID: id)
        }
        return nil
    }
```
Add the select+auto-launch method (near `select(project:)`):
```swift
    func selectAssistant() {
        let p = assistantProject
        select(project: p)
        let live = sessions.runningSessions(forProject: Self.assistantID).contains { $0.state == .running }
        if !live { startNewSession(project: p) }
    }
```
(`startNewSession` calls `kgMCPConfigPath(forProjectID: assistantID)` which returns nil for a non-space project — fine.)

- [ ] **Step 2: `SidebarView.swift` — Assistant row**

Add an Assistant `navRow` directly under the Dashboard `navRow` (inside the `VStack` in `body`, right after the Dashboard row):
```swift
                    navRow(title: "Assistant", systemImage: "sparkles",
                           selected: app.selection == .project(AppState.assistantID)) {
                        app.selectAssistant()
                    }
```

- [ ] **Step 3: `RemoteServer.swift` — /api/mkdir**

Add a static validator + route. Static fn (near `browseJSON`):
```swift
    static func isSafeDirName(_ s: String) -> Bool {
        !s.isEmpty && s != "." && s != ".." && !s.contains("/") && !s.contains("\\") && !s.contains("\0")
    }
```
Route (in `routes()`, near `/api/project/add`):
```swift
        server["/api/mkdir"] = { [weak self] request in
            guard let self, self.authorized(request) else {
                return RemoteServer.http(Data("forbidden".utf8), "text/plain", status: 403, reason: "Forbidden")
            }
            let d = ((try? JSONSerialization.jsonObject(with: Data(request.body))) as? [String: Any]) ?? [:]
            let path = d["path"] as? String ?? ""
            let name = d["name"] as? String ?? ""
            guard !path.isEmpty, RemoteServer.isSafeDirName(name) else {
                return RemoteServer.http(Data("{\"ok\":false}".utf8), "application/json")
            }
            let url = URL(fileURLWithPath: path).appendingPathComponent(name)
            try? FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
            var isDir: ObjCBool = false
            let ok = FileManager.default.fileExists(atPath: url.path, isDirectory: &isDir) && isDir.boolValue
            let body = "{\"ok\":\(ok),\"path\":\(RemoteServer.jsonEncode(url.path))}"
            return RemoteServer.http(Data(body.utf8), "application/json")
        }
```
Add a tiny JSON-string encoder helper (near `jsonString`) so the path is safely quoted:
```swift
    static func jsonEncode(_ s: String) -> String {
        (try? String(data: JSONSerialization.data(withJSONObject: [s]), encoding: .utf8))?
            .dropFirst().dropLast().description ?? "\"\""
    }
```

- [ ] **Step 4: `RemoteWebApp.swift` — New Folder button + JS**

In the `#browse-foot` div, add the New Folder button:
```html
    <div id="browse-foot">
      <button class="soft" style="margin-bottom:8px" onclick="newFolder()">＋ New Folder</button>
      <button onclick="addHere()">＋ Add this folder as a project</button>
    </div>
```
Add the JS (near `addHere`):
```js
    async function newFolder(){ const n=prompt('New folder name'); if(!n||!n.trim()) return;
      const r=await post('/api/mkdir',{path:browsePath,name:n.trim()}); const j=await r.json();
      if(!j.ok){ alert('Could not create that folder.'); return; } browse(j.path); }
```

- [ ] **Step 5: Build + smoke** — `cd ~/Workspace/personal/Helm && swift build` (or `./scripts/bundle.sh release`). Launch: Assistant row opens claude in `~`; PWA folder picker → New Folder works.

- [ ] **Step 6: Commit** (bundles the user's pre-existing WIP — noted in message)
```bash
git add Sources/Helm/AppState.swift Sources/Helm/Views/SidebarView.swift Sources/Helm/RemoteServer.swift Sources/Helm/RemoteWebApp.swift
git commit -m "feat(macos): General Assistant + PWA new-folder (bundles prior uncommitted remote WIP)"
```

---

## Done — Definition
- Windows: `cargo test --workspace` + `npm run build` green; Assistant launches claude in home; PWA New Folder creates + navigates.
- macOS: `swift build` succeeds; Assistant row + PWA New Folder work.
