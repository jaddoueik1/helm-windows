# General Assistant + PWA "New Folder" — Design Spec

**Date:** 2026-06-19
**Applies to BOTH apps:** Helm for macOS (`~/Workspace/personal/Helm`, SwiftUI) and Helm for Windows (`~/Workspace/personal/helm-windows`, Tauri/Rust/React).

Two small, cohesive features sharing one spec:
1. **General Assistant** — a built-in, pinned sidebar entry that launches a `claude` session in the home folder, untied to any project.
2. **PWA "New Folder"** — create a directory from the phone while adding a project, so a new project can be started from the phone.

---

## Feature 1 — General Assistant

### Behavior
- A built-in **Assistant** entry is pinned at the top of the sidebar (next to Dashboard, above spaces). It is not user-added, not removable, not persisted.
- It behaves like a **virtual project rooted at the home directory** (`~` on macOS, `%USERPROFILE%` on Windows). It therefore reuses all existing project machinery: embedded terminal, live conversation, git diffs, history.
- **Clicking it auto-launches a `claude` session** in the home folder *if one isn't already running for it*, and shows the terminal. Clicking again with a live session just re-selects it (no duplicate launch).
- **Runtime:** macOS — the normal resolved `claude`. Windows — native if `claude` is available there, else the first available WSL distro (`claude_invocation` translates `%USERPROFILE%`→`/mnt/c/...` for WSL).

### macOS Helm (Swift)
- `AppState`: a constant `assistantProject` — fixed UUID (`Self.assistantID`), name "Assistant", `path` = `FileManager.default.homeDirectoryForCurrentUser.path`. Not in `workspace`.
- `selectedProject` returns `assistantProject` when `selection == .project(assistantID)` (checked before/after the workspace lookup).
- `selectAssistant()`: set `selection = .project(assistantID)`; if no running session exists for `assistantID`, call `startNewSession(project: assistantProject)`.
- `SidebarView`: a `navRow("Assistant", systemImage: "sparkles")` directly under the Dashboard row → `app.selectAssistant()`. Selected highlight when `selection == .project(assistantID)`.
- `ProjectDetailView(project: assistantProject)` and `TranscriptWatcher`/`TranscriptPath` for the home dir work unchanged.

### Helm for Windows (Rust/React)
- Backend (`commands.rs`): a fixed `ASSISTANT_ID` (a constant UUID) + `assistant_project(state) -> Project` (path = `dirs::home_dir()`, runtime = native-if-available-else-first-WSL, name "Assistant"). A `resolve_project(state, id) -> Option<Project>` returns the assistant for `ASSISTANT_ID`, else `store.project(id)`. The session/conversation/diff/history/usage commands call `resolve_project` instead of `store.project` so the virtual id resolves everywhere with no store entry. `space_of_project(assistant)` is `None` → no MCP injection (fine).
- Frontend: a constant `ASSISTANT` project in `api.ts`/`store.ts` (fixed id, name "Assistant"); `store.project(id)` returns it for the fixed id. `Sidebar.tsx` gains an **Assistant** button at the top (below the "Helm" header). Its click: if no live session for `ASSISTANT_ID`, `api.startSession(ASSISTANT_ID, {cols:80,rows:24})` then `setSession`; then `selectProject(ASSISTANT_ID)`. `ProjectDetail` renders as usual (header shows "Assistant").

---

## Feature 2 — PWA "New Folder"

### Behavior
- In the PWA folder-browser screen (opened via **+ Proj**), add a **＋ New Folder** button next to "Add this folder as a project."
- Tapping it prompts for a name, creates that folder inside the **currently-browsed directory**, then **navigates into the new folder** — so the next tap can be "Add this folder as a project." Two-tap new-project-from-phone flow.

### Server route (both apps)
- `POST /api/mkdir` (token-authed, like the other mutations), body `{ path, name }` → creates `<path>/<name>`, returns `{ ok: bool, path: string }` (the new folder's path on success).

### Validation (required)
- Reject the request (`{ok:false}`) if `name` is empty, equals `.` or `..`, or contains a path separator (`/` or `\`) or a NUL — so it can only create a **direct child** of the browsed folder, never a traversal. (The paired phone is already fully trusted — terminal access — so this is about preventing surprising paths, not a privilege boundary.)
- `path` must be an existing directory; on success create the child only if it doesn't already exist (an existing dir of that name returns `ok:true` with its path so the flow still proceeds).

### macOS Helm
- `RemoteServer.swift`: a `server["/api/mkdir"]` token-gated POST handler that parses `{path,name}`, validates the name, `FileManager.createDirectory`, returns the JSON.
- `RemoteWebApp.html`: a `＋ New Folder` button in `#browse-foot`; a `newFolder()` JS fn that `prompt()`s, POSTs `/api/mkdir`, then `browse(newPath)`.

### Helm for Windows
- `remote_server.rs`: an `/api/mkdir` route + `api_mkdir` handler (validate name in Rust — reject separators/`..`/empty — then `std::fs::create_dir_all` the child, return JSON). Name validation lives in a tiny pure helper in `helm-core` (`safe_dir_name(name) -> bool`) so it's unit-tested.
- `remote-assets/index.html`: the same `＋ New Folder` button + `newFolder()` JS in the browse screen.

---

## Error handling
- Assistant: `claude` not found → existing guided-Settings / "claude not found" path (no session starts), identical to projects. Non-git home dir → Diffs shows "not a git repository."
- mkdir: invalid name or unwritable path → `{ok:false}`; the PWA shows an alert and stays on the browse screen.

## Testing
- **Windows (automated):** `helm-core::remote::safe_dir_name` unit tests (accepts "proj", rejects "", "..", "a/b", "a\\b"); `resolve_project` returns the assistant for `ASSISTANT_ID`; `cargo test --workspace` + `npm run build` green.
- **macOS:** build + launch smoke.
- **Manual (both):** click Assistant → `claude` opens in home; from the PWA folder picker, New Folder → create → navigate in → Add as project → appears in the space.

## Scope
Both features reuse existing patterns and add no new subsystems. One implementation plan per app (macOS, Windows), each covering its half of both features.
