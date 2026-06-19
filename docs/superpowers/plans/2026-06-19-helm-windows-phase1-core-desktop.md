# Helm for Windows — Phase 1 (Core Desktop) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A working Windows desktop app (Tauri) that organizes Spaces → Projects, launches interactive `claude` sessions in an embedded ConPTY terminal, and shows live conversation, git diffs, history+resume, and a cross-project dashboard — with native + WSL `claude` runtimes auto-detected.

**Architecture:** Two Rust crates mirror the macOS `HelmCore`/`Helm` split. `helm-core` is pure, side-effect-free logic (models, path/runtime translation, transcript parsing, session-arg building, git-status parsing) developed with strict TDD and fully runnable on macOS. `src-tauri` (`helm`) is the side-effecting app: ConPTY/PTY host (`portable-pty`), transcript watcher (`notify`), runtime probe, git service (shells out), Tauri commands, and Windows toast. A React+TypeScript+Vite+Tailwind frontend renders the UI and drives an xterm.js terminal.

**Tech Stack:** Rust (serde, serde_json, uuid, portable-pty, notify, dirs, anyhow, base64, tauri 2, tauri-plugin-notification), React 18 + TypeScript + Vite + Tailwind + Zustand + xterm.js.

**Spec:** `docs/superpowers/specs/2026-06-19-helm-windows-design.md`.

**Dev/verify note:** Everything here builds and tests on macOS (`portable-pty` uses a real PTY on macOS; `which`/`where` and `notify` are cross-platform). Windows-only behavior (ConPTY specifics, `wsl.exe`, `\\wsl.localhost` watching, toast, MSI) is verified by the GitHub Actions `windows-latest` job added in Task 1 and by manual smoke testing on Windows.

---

## File Structure

```
helm-windows/
├── Cargo.toml                          # workspace: members = crates/helm-core, src-tauri
├── package.json                        # frontend + tauri scripts
├── vite.config.ts
├── tailwind.config.js
├── postcss.config.js
├── index.html
├── tsconfig.json
├── .github/workflows/ci.yml            # macos + windows jobs
├── crates/helm-core/
│   ├── Cargo.toml
│   └── src/
│       ├── lib.rs                      # re-exports
│       ├── model.rs                    # Space, Project, ClaudeRuntime, WorkspaceDocument
│       ├── path_map.rs                 # windows<->wsl translation, encode_project_path
│       ├── transcript_path.rs          # encoding_path + transcript_dir
│       ├── transcript.rs               # ContentBlock, TranscriptEvent, TranscriptSession, parser
│       ├── session.rs                  # PermissionMode, build_new_session_args, build_resume_args
│       ├── git_diff.rs                 # GitStatus, GitFileChange, parse_status
│       └── workspace_store.rs          # load/save + mutations
├── src-tauri/
│   ├── Cargo.toml
│   ├── build.rs
│   ├── tauri.conf.json
│   ├── capabilities/default.json
│   ├── icons/                          # tauri-generated
│   └── src/
│       ├── main.rs
│       ├── lib.rs                      # run(): builder, state, command registration
│       ├── state.rs                    # AppState
│       ├── runtime_probe.rs            # native + WSL detection, transcript roots
│       ├── pty_host.rs                 # portable-pty session host
│       ├── watcher.rs                  # notify transcript watcher (+WSL polling)
│       ├── git_service.rs              # shell out to git (native/wsl)
│       ├── notifier.rs                 # Windows toast
│       └── commands.rs                 # Tauri command surface
└── src/                                # React frontend
    ├── main.tsx
    ├── App.tsx
    ├── theme.css
    ├── api.ts                          # typed invoke wrappers + event listeners
    ├── store.ts                        # Zustand store
    └── components/
        ├── Sidebar.tsx
        ├── Dashboard.tsx
        ├── ProjectDetail.tsx
        ├── TerminalPane.tsx
        ├── ConversationView.tsx
        ├── DiffView.tsx
        ├── HistoryView.tsx
        ├── SettingsView.tsx
        ├── NewSpaceSheet.tsx
        └── NewSessionSheet.tsx
```

---

## Task 1: Workspace scaffold, crates, frontend, CI

**Files:**
- Create: `Cargo.toml`, `crates/helm-core/Cargo.toml`, `crates/helm-core/src/lib.rs`, `src-tauri/*` (via `create-tauri-app`), `package.json`, `tailwind.config.js`, `postcss.config.js`, `src/theme.css`, `.github/workflows/ci.yml`

- [ ] **Step 1: Scaffold the Tauri app (React + TS + Vite)**

Run (non-interactive):
```bash
cd ~/Workspace/personal/helm-windows
npm create tauri-app@latest . -- --template react-ts --manager npm --yes
npm install
```
Expected: creates `src/`, `src-tauri/`, `package.json`, `vite.config.ts`, `index.html`. If the directory-not-empty prompt blocks, scaffold in a temp dir and move files in.

- [ ] **Step 2: Convert to a Cargo workspace with `helm-core`**

Create `Cargo.toml` (repo root):
```toml
[workspace]
resolver = "2"
members = ["crates/helm-core", "src-tauri"]
```

Create `crates/helm-core/Cargo.toml`:
```toml
[package]
name = "helm-core"
version = "0.1.0"
edition = "2021"

[dependencies]
serde = { version = "1", features = ["derive"] }
serde_json = "1"
uuid = { version = "1", features = ["v4", "serde"] }

[dev-dependencies]
tempfile = "3"
```

Create `crates/helm-core/src/lib.rs`:
```rust
pub mod model;
pub mod path_map;
pub mod transcript_path;
pub mod transcript;
pub mod session;
pub mod git_diff;
pub mod workspace_store;
```

Create empty module files so it compiles:
```bash
cd ~/Workspace/personal/helm-windows/crates/helm-core/src
for m in model path_map transcript_path transcript session git_diff workspace_store; do : > "$m.rs"; done
```

- [ ] **Step 3: Set the app-crate name and add dependencies in `src-tauri/Cargo.toml`**

Pin the names so the plan's `cargo … -p helm` and `helm_lib::run()` references resolve:
```toml
[package]
name = "helm"
# ...generated fields...

[lib]
name = "helm_lib"
crate-type = ["staticlib", "cdylib", "rlib"]
```

Add under `[dependencies]` (keep the generated `tauri`, `serde`, `serde_json`):
```toml
helm-core = { path = "../crates/helm-core" }
portable-pty = "0.8"
notify = "6"
dirs = "5"
anyhow = "1"
base64 = "0.22"
uuid = { version = "1", features = ["v4"] }
parking_lot = "0.12"
tauri-plugin-notification = "2"
tauri-plugin-dialog = "2"
```

- [ ] **Step 4: Add Tailwind + Zustand + xterm to the frontend**

Run:
```bash
cd ~/Workspace/personal/helm-windows
npm install zustand @xterm/xterm @xterm/addon-fit @tauri-apps/plugin-dialog
npm install -D tailwindcss@3 postcss autoprefixer
npx tailwindcss init -p
```

Set `tailwind.config.js` `content`:
```js
/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: { extend: {} },
  plugins: [],
};
```

Create `src/theme.css`:
```css
@tailwind base;
@tailwind components;
@tailwind utilities;

:root { color-scheme: dark; }
html, body, #root { height: 100%; margin: 0; }
body { background: #14121a; color: #e8e6ef; font-family: ui-sans-serif, system-ui, sans-serif; }
/* Helm violet accent */
.accent { color: #a78bfa; }
.bg-accent { background: #7c5cff; }
```
Import it at the top of `src/main.tsx`: `import "./theme.css";`

- [ ] **Step 5: Add CI (macOS build/test + Windows bundle)**

Create `.github/workflows/ci.yml`:
```yaml
name: ci
on: [push, pull_request]
jobs:
  core-macos:
    runs-on: macos-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
      - run: cargo test -p helm-core --locked
  app-windows:
    runs-on: windows-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
      - uses: actions/setup-node@v4
        with: { node-version: 20 }
      - run: npm ci
      - run: cargo test -p helm-core --locked
      - run: npm run tauri build -- --no-bundle
```

- [ ] **Step 6: Verify everything compiles**

Run:
```bash
cd ~/Workspace/personal/helm-windows
cargo build --workspace
npm run build
```
Expected: both succeed (empty `helm-core` modules compile; Vite builds the default app).

- [ ] **Step 7: Commit**

```bash
git add -A
git commit -m "chore: scaffold Tauri workspace, helm-core crate, frontend, CI"
```

---

## Task 2: Domain model (`model.rs`)

**Files:**
- Modify: `crates/helm-core/src/model.rs`

- [ ] **Step 1: Write the failing test**

Append to `crates/helm-core/src/model.rs`:
```rust
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClaudeRuntime {
    Native,
    Wsl { distro: String },
}

impl Default for ClaudeRuntime {
    fn default() -> Self { ClaudeRuntime::Native }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub runtime: ClaudeRuntime,
    pub added_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Space {
    pub id: Uuid,
    pub name: String,
    #[serde(default = "default_symbol")]
    pub symbol: String,
    #[serde(default)]
    pub projects: Vec<Project>,
}

fn default_symbol() -> String { "folder".to_string() }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceDocument {
    pub version: u32,
    #[serde(default)]
    pub spaces: Vec<Space>,
}

impl Default for WorkspaceDocument {
    fn default() -> Self { Self { version: 1, spaces: vec![] } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_defaults_runtime_to_native_when_missing() {
        let json = r#"{"id":"00000000-0000-0000-0000-000000000001","name":"p","path":"C:\\p","added_at":"2026-06-19T00:00:00Z"}"#;
        let p: Project = serde_json::from_str(json).unwrap();
        assert_eq!(p.runtime, ClaudeRuntime::Native);
    }

    #[test]
    fn wsl_runtime_round_trips() {
        let r = ClaudeRuntime::Wsl { distro: "Ubuntu".into() };
        let s = serde_json::to_string(&r).unwrap();
        assert_eq!(serde_json::from_str::<ClaudeRuntime>(&s).unwrap(), r);
        assert!(s.contains("\"distro\":\"Ubuntu\""));
    }

    #[test]
    fn document_round_trips() {
        let doc = WorkspaceDocument {
            version: 1,
            spaces: vec![Space {
                id: Uuid::nil(),
                name: "Personal".into(),
                symbol: "folder".into(),
                projects: vec![],
            }],
        };
        let s = serde_json::to_string(&doc).unwrap();
        assert_eq!(serde_json::from_str::<WorkspaceDocument>(&s).unwrap(), doc);
    }
}
```

- [ ] **Step 2: Run tests to verify they pass (model is also the impl)**

Run: `cargo test -p helm-core model::`
Expected: 3 tests PASS. (This task's "implementation" is the type definitions above; the tests assert their serde behavior.)

- [ ] **Step 3: Commit**

```bash
git add crates/helm-core/src/model.rs
git commit -m "feat(core): domain model with native/wsl runtime"
```

---

## Task 3: Path translation + folder encoding (`path_map.rs`)

**Files:**
- Modify: `crates/helm-core/src/path_map.rs`

- [ ] **Step 1: Write the failing test**

Append to `crates/helm-core/src/path_map.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_path_maps_to_wsl_mnt() {
        assert_eq!(windows_to_wsl(r"C:\Users\me\proj").unwrap(), "/mnt/c/Users/me/proj");
        assert_eq!(windows_to_wsl("D:/data/x").unwrap(), "/mnt/d/data/x");
    }

    #[test]
    fn already_linux_path_passes_through() {
        assert_eq!(windows_to_wsl("/home/me/proj").unwrap(), "/home/me/proj");
    }

    #[test]
    fn relative_path_has_no_wsl_form() {
        assert_eq!(windows_to_wsl("relative/x"), None);
    }

    #[test]
    fn wsl_mnt_maps_back_to_windows() {
        assert_eq!(wsl_to_windows("/mnt/c/Users/me/proj").unwrap(), r"C:\Users\me\proj");
    }

    #[test]
    fn wsl_home_path_has_no_drive_letter_form() {
        assert_eq!(wsl_to_windows("/home/me/proj"), None);
    }

    #[test]
    fn encode_replaces_separators_with_dash() {
        // macOS-compatible: a POSIX path becomes leading-dash + dashes.
        assert_eq!(encode_project_path("/Users/foo/bar"), "-Users-foo-bar");
        // Windows native: drive colon + backslashes both become dashes.
        assert_eq!(encode_project_path(r"C:\Users\me\proj"), "C--Users-me-proj");
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p helm-core path_map::`
Expected: FAIL — `windows_to_wsl`, `wsl_to_windows`, `encode_project_path` not found.

- [ ] **Step 3: Write the implementation**

Prepend to `crates/helm-core/src/path_map.rs` (above the test module):
```rust
/// Translate a Windows path (`C:\a\b`) to its WSL form (`/mnt/c/a/b`).
/// POSIX paths pass through unchanged. Returns `None` for relative paths.
pub fn windows_to_wsl(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    let is_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    if is_drive {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let rest: String = path[2..].chars().map(|c| if c == '\\' { '/' } else { c }).collect();
        Some(format!("/mnt/{drive}{rest}"))
    } else if path.starts_with('/') {
        Some(path.to_string())
    } else {
        None
    }
}

/// Translate a `/mnt/<drive>/...` WSL path back to Windows (`C:\...`).
/// Linux-only paths (e.g. `/home/...`) have no drive-letter form → `None`.
pub fn wsl_to_windows(path: &str) -> Option<String> {
    let rest = path.strip_prefix("/mnt/")?;
    let mut chars = rest.chars();
    let drive = chars.next()?;
    if !drive.is_ascii_alphabetic() { return None; }
    let after = chars.as_str();
    let tail = after.strip_prefix('/').unwrap_or(after);
    let win_tail: String = tail.chars().map(|c| if c == '/' { '\\' } else { c }).collect();
    Some(format!("{}:\\{win_tail}", drive.to_ascii_uppercase()))
}

/// Encode a path the way Claude Code names its per-project transcript folder:
/// every non-alphanumeric character becomes `-`. (POSIX `/Users/foo` →
/// `-Users-foo`, matching the macOS app; Windows `C:\x` → `C--x`.)
pub fn encode_project_path(path: &str) -> String {
    path.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}
```

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p helm-core path_map::`
Expected: 6 tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/src/path_map.rs
git commit -m "feat(core): windows<->wsl path translation and folder encoding"
```

> **Encoding verification (do once on a Windows machine before shipping):** run `claude` once in a known native dir and once in a WSL dir, then `ls %USERPROFILE%\.claude\projects` and the WSL `~/.claude/projects`. Confirm the folder names equal `encode_project_path(dir)`. If Claude's real rule differs (e.g. collapses repeated dashes), adjust `encode_project_path` and its test. Track as a checklist item; do not assume.

---

## Task 4: Transcript folder resolution (`transcript_path.rs`)

**Files:**
- Modify: `crates/helm-core/src/transcript_path.rs`

- [ ] **Step 1: Write the failing test**

Append to `crates/helm-core/src/transcript_path.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ClaudeRuntime;
    use std::path::Path;

    #[test]
    fn native_encodes_windows_path_as_is() {
        let p = encoding_path(r"C:\Users\me\proj", &ClaudeRuntime::Native).unwrap();
        assert_eq!(p, r"C:\Users\me\proj");
    }

    #[test]
    fn wsl_translates_drive_path_to_mnt() {
        let rt = ClaudeRuntime::Wsl { distro: "Ubuntu".into() };
        assert_eq!(encoding_path(r"C:\code\app", &rt).unwrap(), "/mnt/c/code/app");
    }

    #[test]
    fn wsl_keeps_linux_path() {
        let rt = ClaudeRuntime::Wsl { distro: "Ubuntu".into() };
        assert_eq!(encoding_path("/home/me/app", &rt).unwrap(), "/home/me/app");
    }

    #[test]
    fn transcript_dir_joins_root_and_encoded_name() {
        let dir = transcript_dir(Path::new(r"C:\Users\me\.claude\projects"), r"C:\Users\me\proj");
        assert_eq!(dir, Path::new(r"C:\Users\me\.claude\projects").join("C--Users-me-proj"));
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p helm-core transcript_path::`
Expected: FAIL — `encoding_path`, `transcript_dir` not found.

- [ ] **Step 3: Write the implementation**

Prepend to `crates/helm-core/src/transcript_path.rs`:
```rust
use std::path::{Path, PathBuf};
use crate::model::ClaudeRuntime;
use crate::path_map::{encode_project_path, windows_to_wsl};

/// The path string to feed into folder encoding, in the runtime's own
/// filesystem convention. Native → the Windows path verbatim; WSL → the Linux
/// path (translating a drive path; passing a `/...` path through).
pub fn encoding_path(project_path: &str, runtime: &ClaudeRuntime) -> Option<String> {
    match runtime {
        ClaudeRuntime::Native => Some(project_path.to_string()),
        ClaudeRuntime::Wsl { .. } => {
            if project_path.starts_with('/') {
                Some(project_path.to_string())
            } else {
                windows_to_wsl(project_path)
            }
        }
    }
}

/// `<projects_root>/<encoded path>` — the folder Claude writes JSONL into.
pub fn transcript_dir(projects_root: &Path, path_in_runtime_convention: &str) -> PathBuf {
    projects_root.join(encode_project_path(path_in_runtime_convention))
}
```

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p helm-core transcript_path::`
Expected: 4 tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/src/transcript_path.rs
git commit -m "feat(core): per-runtime transcript folder resolution"
```

---

## Task 5: Transcript parser + events (`transcript.rs`)

**Files:**
- Modify: `crates/helm-core/src/transcript.rs`
- Create: `crates/helm-core/tests/fixtures/sample.jsonl`

- [ ] **Step 1: Add the recorded fixture**

Create `crates/helm-core/tests/fixtures/sample.jsonl` (verbatim — these lines exercise string content, block arrays, thinking, tool_use, tool_result, summary, and ignorable lines):
```
{"type": "ai-title", "aiTitle": "Add phone validation", "sessionId": "abc123"}
{"parentUuid": null, "type": "user", "uuid": "u1", "timestamp": "2026-05-30T21:48:59.501Z", "cwd": "/Users/test/proj", "gitBranch": "main", "sessionId": "abc123", "message": {"role": "user", "content": "Add phone validation to the form."}}
{"parentUuid": "u1", "type": "assistant", "uuid": "a1", "timestamp": "2026-05-30T21:49:10.000Z", "sessionId": "abc123", "message": {"model": "claude-opus-4-8", "role": "assistant", "content": [{"type": "thinking", "thinking": "Let me look at the form."}, {"type": "text", "text": "I'll add validation."}, {"type": "tool_use", "id": "toolu_1", "name": "Glob", "input": {"pattern": "src/**/*.tsx"}}]}}
{"parentUuid": "a1", "type": "user", "uuid": "u2", "timestamp": "2026-05-30T21:49:12.000Z", "sessionId": "abc123", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_1", "content": "src/Form.tsx"}]}}
{"type": "file-history-snapshot", "messageId": "x", "snapshot": {"trackedFileBackups": {}}}
{"parentUuid": "u2", "type": "assistant", "uuid": "a2", "timestamp": "2026-05-30T21:49:20.000Z", "sessionId": "abc123", "message": {"model": "claude-opus-4-8", "role": "assistant", "content": [{"type": "text", "text": "Done. Added isValidE164 check."}]}}
{"type": "summary", "summary": "Phone validation added to Form.tsx", "uuid": "s1", "timestamp": "2026-05-30T21:49:25.000Z"}
```

- [ ] **Step 2: Write the failing tests**

Append to `crates/helm-core/src/transcript.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../tests/fixtures/sample.jsonl");

    #[test]
    fn parses_user_assistant_and_summary_events() {
        let events = parse_events(SAMPLE);
        // ai-title and file-history-snapshot produce nothing renderable.
        let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, ["user", "assistant", "user", "assistant", "summary"]);
    }

    #[test]
    fn string_content_becomes_single_text_block() {
        let events = parse_events(SAMPLE);
        let first = &events[0];
        assert_eq!(first.blocks, vec![ContentBlock::Text { text: "Add phone validation to the form.".into() }]);
    }

    #[test]
    fn assistant_block_array_parses_thinking_text_tooluse() {
        let events = parse_events(SAMPLE);
        let a1 = &events[1];
        assert!(matches!(a1.blocks[0], ContentBlock::Thinking { .. }));
        assert!(matches!(a1.blocks[1], ContentBlock::Text { .. }));
        match &a1.blocks[2] {
            ContentBlock::ToolUse { name, input, .. } => {
                assert_eq!(name, "Glob");
                assert!(input.contains("src/**/*.tsx"));
            }
            other => panic!("expected tool_use, got {other:?}"),
        }
    }

    #[test]
    fn tool_result_text_is_extracted() {
        let events = parse_events(SAMPLE);
        match &events[2].blocks[0] {
            ContentBlock::ToolResult { text, is_error, .. } => {
                assert_eq!(text, "src/Form.tsx");
                assert!(!is_error);
            }
            other => panic!("expected tool_result, got {other:?}"),
        }
    }

    #[test]
    fn malformed_and_partial_lines_are_skipped() {
        let jsonl = "{not json}\n{\"type\":\"summary\",\"summary\":\"ok\",\"uuid\":\"s\"}\n{\"type\":\"assist";
        let events = parse_events(jsonl);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, "summary");
    }

    #[test]
    fn summarize_extracts_metadata() {
        let s = summarize("abc123", SAMPLE);
        assert_eq!(s.id, "abc123");
        assert_eq!(s.title.as_deref(), Some("Add phone validation"));
        assert_eq!(s.first_prompt.as_deref(), Some("Add phone validation to the form."));
        assert_eq!(s.git_branch.as_deref(), Some("main"));
        assert_eq!(s.model.as_deref(), Some("claude-opus-4-8"));
        assert_eq!(s.message_count, 4);
        assert_eq!(s.display_title(), "Add phone validation");
    }
}
```

- [ ] **Step 3: Run tests to verify they fail**

Run: `cargo test -p helm-core transcript::`
Expected: FAIL — `parse_events`, `ContentBlock`, `summarize` not found.

- [ ] **Step 4: Write the implementation**

Prepend to `crates/helm-core/src/transcript.rs`:
```rust
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    Text { text: String },
    Thinking { text: String },
    ToolUse { id: String, name: String, input: String },
    ToolResult { tool_use_id: String, text: String, is_error: bool },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TranscriptEvent {
    pub id: String,
    pub kind: String,
    pub timestamp: Option<String>,
    pub blocks: Vec<ContentBlock>,
    pub raw_type: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TranscriptSession {
    pub id: String,
    pub title: Option<String>,
    pub first_prompt: Option<String>,
    pub cwd: Option<String>,
    pub git_branch: Option<String>,
    pub model: Option<String>,
    pub message_count: u32,
    pub started_at: Option<String>,
    pub last_activity: Option<String>,
}

impl TranscriptSession {
    pub fn display_title(&self) -> String {
        if let Some(t) = self.title.as_ref().filter(|t| !t.is_empty()) { return t.clone(); }
        if let Some(p) = self.first_prompt.as_ref().filter(|p| !p.is_empty()) {
            return p.chars().take(80).collect();
        }
        self.id.chars().take(8).collect()
    }
}

/// Parse a full transcript into renderable events. Tolerant: unknown line
/// types and malformed/partial lines are skipped.
pub fn parse_events(jsonl: &str) -> Vec<TranscriptEvent> {
    let mut events = Vec::new();
    for (i, line) in jsonl.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() { continue; }
        let Ok(obj) = serde_json::from_str::<Value>(trimmed) else { continue; };
        if let Some(ev) = event_from(&obj, i + 1) { events.push(ev); }
    }
    events
}

fn event_from(obj: &Value, line_no: usize) -> Option<TranscriptEvent> {
    let raw_type = obj.get("type").and_then(Value::as_str).unwrap_or("unknown").to_string();
    let timestamp = obj.get("timestamp").and_then(Value::as_str).map(String::from);
    let id = obj.get("uuid").and_then(Value::as_str)
        .or_else(|| obj.get("messageId").and_then(Value::as_str))
        .map(String::from)
        .unwrap_or_else(|| format!("line-{line_no}"));

    match raw_type.as_str() {
        "user" | "assistant" => {
            let blocks = message_blocks(obj.get("message"));
            if blocks.is_empty() { return None; }
            Some(TranscriptEvent { id, kind: raw_type.clone(), timestamp, blocks, raw_type })
        }
        "summary" => {
            let s = obj.get("summary").and_then(Value::as_str).unwrap_or("");
            if s.is_empty() { return None; }
            Some(TranscriptEvent { id, kind: "summary".into(), timestamp, blocks: vec![ContentBlock::Text { text: s.into() }], raw_type })
        }
        "system" => {
            let s = obj.get("content").and_then(Value::as_str).unwrap_or("");
            if s.is_empty() { return None; }
            Some(TranscriptEvent { id, kind: "system".into(), timestamp, blocks: vec![ContentBlock::Text { text: s.into() }], raw_type })
        }
        _ => None,
    }
}

fn message_blocks(message: Option<&Value>) -> Vec<ContentBlock> {
    let Some(message) = message else { return vec![]; };
    if let Some(s) = message.as_str() {
        return if s.is_empty() { vec![] } else { vec![ContentBlock::Text { text: s.into() }] };
    }
    match message.get("content") {
        Some(Value::String(s)) if !s.is_empty() => vec![ContentBlock::Text { text: s.clone() }],
        Some(Value::Array(arr)) => arr.iter().filter_map(content_block).collect(),
        _ => vec![],
    }
}

fn content_block(block: &Value) -> Option<ContentBlock> {
    match block.get("type").and_then(Value::as_str) {
        Some("text") => {
            let t = block.get("text").and_then(Value::as_str).unwrap_or("");
            (!t.is_empty()).then(|| ContentBlock::Text { text: t.into() })
        }
        Some("thinking") => {
            let t = block.get("thinking").and_then(Value::as_str).unwrap_or("");
            (!t.is_empty()).then(|| ContentBlock::Thinking { text: t.into() })
        }
        Some("tool_use") => {
            let id = block.get("id").and_then(Value::as_str).unwrap_or("").to_string();
            let name = block.get("name").and_then(Value::as_str).unwrap_or("tool").to_string();
            Some(ContentBlock::ToolUse { id, name, input: pretty_json(block.get("input")) })
        }
        Some("tool_result") => {
            let tool_use_id = block.get("tool_use_id").and_then(Value::as_str).unwrap_or("").to_string();
            let is_error = block.get("is_error").and_then(Value::as_bool).unwrap_or(false);
            Some(ContentBlock::ToolResult { tool_use_id, text: tool_result_text(block.get("content")), is_error })
        }
        _ => None,
    }
}

fn tool_result_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(arr)) => arr.iter()
            .filter_map(|v| v.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn pretty_json(value: Option<&Value>) -> String {
    match value {
        None => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string()),
    }
}

/// Lightweight metadata scan of one transcript (id = filename stem).
pub fn summarize(id: &str, jsonl: &str) -> TranscriptSession {
    let mut s = TranscriptSession {
        id: id.to_string(), title: None, first_prompt: None, cwd: None,
        git_branch: None, model: None, message_count: 0, started_at: None, last_activity: None,
    };
    for line in jsonl.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() { continue; }
        let Ok(obj) = serde_json::from_str::<Value>(trimmed) else { continue; };

        if let Some(ts) = obj.get("timestamp").and_then(Value::as_str) {
            if s.started_at.is_none() { s.started_at = Some(ts.to_string()); }
            s.last_activity = Some(ts.to_string());
        }
        if s.cwd.is_none() { s.cwd = obj.get("cwd").and_then(Value::as_str).map(String::from); }
        if s.git_branch.is_none() { s.git_branch = obj.get("gitBranch").and_then(Value::as_str).map(String::from); }

        match obj.get("type").and_then(Value::as_str) {
            Some("ai-title") => {
                if let Some(t) = obj.get("aiTitle").and_then(Value::as_str) { s.title = Some(t.to_string()); }
            }
            Some("user") => {
                s.message_count += 1;
                if s.first_prompt.is_none() {
                    let text: String = message_blocks(obj.get("message")).iter()
                        .filter_map(|b| if let ContentBlock::Text { text } = b { Some(text.clone()) } else { None })
                        .collect::<Vec<_>>().join(" ");
                    if !text.is_empty() { s.first_prompt = Some(text); }
                }
            }
            Some("assistant") => {
                s.message_count += 1;
                if s.model.is_none() {
                    s.model = obj.get("message").and_then(|m| m.get("model")).and_then(Value::as_str).map(String::from);
                }
            }
            _ => {}
        }
    }
    s
}
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `cargo test -p helm-core transcript::`
Expected: 6 tests PASS.

- [ ] **Step 6: Commit**

```bash
git add crates/helm-core/src/transcript.rs crates/helm-core/tests/fixtures/sample.jsonl
git commit -m "feat(core): tolerant transcript parser and summary"
```

---

## Task 6: Session argument builder (`session.rs`)

**Files:**
- Modify: `crates/helm-core/src/session.rs`

- [ ] **Step 1: Write the failing tests**

Append to `crates/helm-core/src/session.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_session_includes_session_id_first() {
        let args = build_new_session_args("sid-1", None, None, PermissionMode::Default, None);
        assert_eq!(args, vec!["--session-id", "sid-1"]);
    }

    #[test]
    fn new_session_appends_model_permission_and_prompt() {
        let args = build_new_session_args(
            "sid-1", Some("do it"), Some("claude-opus-4-8"),
            PermissionMode::AcceptEdits, Some(r"C:\s.json"),
        );
        assert_eq!(args, vec![
            "--session-id", "sid-1",
            "--settings", r"C:\s.json",
            "--model", "claude-opus-4-8",
            "--permission-mode", "acceptEdits",
            "do it",
        ]);
    }

    #[test]
    fn blank_prompt_is_omitted() {
        let args = build_new_session_args("sid-1", Some("   "), None, PermissionMode::Default, None);
        assert_eq!(args, vec!["--session-id", "sid-1"]);
    }

    #[test]
    fn resume_builds_resume_args() {
        let args = build_resume_args("old-sid", Some("claude-opus-4-8"), None);
        assert_eq!(args, vec!["--resume", "old-sid", "--model", "claude-opus-4-8"]);
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core session::`
Expected: FAIL — symbols not found.

- [ ] **Step 3: Write the implementation**

Prepend to `crates/helm-core/src/session.rs`:
```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PermissionMode {
    Default,
    AcceptEdits,
    Auto,
    Plan,
    BypassPermissions,
}

impl PermissionMode {
    /// The string Claude's `--permission-mode` expects.
    pub fn cli_value(self) -> &'static str {
        match self {
            PermissionMode::Default => "default",
            PermissionMode::AcceptEdits => "acceptEdits",
            PermissionMode::Auto => "auto",
            PermissionMode::Plan => "plan",
            PermissionMode::BypassPermissions => "bypassPermissions",
        }
    }
}

/// Arg vector for a brand-new session. The caller supplies the session UUID
/// (kept out of core so this stays pure and testable).
pub fn build_new_session_args(
    session_id: &str,
    prompt: Option<&str>,
    model: Option<&str>,
    permission_mode: PermissionMode,
    settings_path: Option<&str>,
) -> Vec<String> {
    let mut args = vec!["--session-id".to_string(), session_id.to_string()];
    if let Some(s) = settings_path { args.push("--settings".into()); args.push(s.into()); }
    if let Some(m) = model.filter(|m| !m.is_empty()) { args.push("--model".into()); args.push(m.into()); }
    if permission_mode != PermissionMode::Default {
        args.push("--permission-mode".into());
        args.push(permission_mode.cli_value().into());
    }
    if let Some(p) = prompt { if !p.trim().is_empty() { args.push(p.to_string()); } }
    args
}

/// Arg vector to resume an existing session by id.
pub fn build_resume_args(session_id: &str, model: Option<&str>, settings_path: Option<&str>) -> Vec<String> {
    let mut args = vec!["--resume".to_string(), session_id.to_string()];
    if let Some(s) = settings_path { args.push("--settings".into()); args.push(s.into()); }
    if let Some(m) = model.filter(|m| !m.is_empty()) { args.push("--model".into()); args.push(m.into()); }
    args
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core session::`
Expected: 4 tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/src/session.rs
git commit -m "feat(core): claude session argument builders"
```

---

## Task 7: Git status parsing (`git_diff.rs`)

**Files:**
- Modify: `crates/helm-core/src/git_diff.rs`

- [ ] **Step 1: Write the failing tests**

Append to `crates/helm-core/src/git_diff.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_branch_ahead_behind() {
        let out = "## main...origin/main [ahead 1, behind 2]\n M src/a.rs\n";
        let s = parse_status(out);
        assert_eq!(s.branch.as_deref(), Some("main"));
        assert_eq!(s.ahead, 1);
        assert_eq!(s.behind, 2);
        assert!(s.is_repository);
    }

    #[test]
    fn parses_changes_with_staged_flag_and_untracked() {
        let out = "## main\nM  staged.rs\n M unstaged.rs\n?? new.rs\n";
        let s = parse_status(out);
        assert_eq!(s.changes.len(), 3);
        assert_eq!(s.changes[0].path, "staged.rs");
        assert!(s.changes[0].staged);
        assert!(!s.changes[1].staged);
        assert_eq!(s.changes[2].status_code, "??");
        assert!(!s.changes[2].staged);
    }

    #[test]
    fn renamed_entry_keeps_new_path() {
        let out = "## main\nR  old.rs -> new.rs\n";
        let s = parse_status(out);
        assert_eq!(s.changes[0].path, "new.rs");
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core git_diff::`
Expected: FAIL — `parse_status` not found.

- [ ] **Step 3: Write the implementation**

Prepend to `crates/helm-core/src/git_diff.rs`:
```rust
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GitFileChange {
    pub path: String,
    pub status_code: String,
    pub staged: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct GitStatus {
    pub is_repository: bool,
    pub branch: Option<String>,
    pub ahead: i32,
    pub behind: i32,
    pub changes: Vec<GitFileChange>,
}

impl GitStatus {
    pub fn not_a_repository() -> Self { GitStatus::default() }
}

/// Parse `git status --porcelain=v1 -b --untracked-files=all` output.
pub fn parse_status(output: &str) -> GitStatus {
    let mut status = GitStatus { is_repository: true, ..Default::default() };
    for line in output.split('\n') {
        if let Some(info) = line.strip_prefix("## ") {
            let name_part = info.split(' ').next().unwrap_or(info);
            status.branch = Some(name_part.split("...").next().unwrap_or(name_part).to_string());
            if let Some(n) = number_after(info, "ahead ") { status.ahead = n; }
            if let Some(n) = number_after(info, "behind ") { status.behind = n; }
        } else if line.len() >= 3 {
            let status_code = line[..2].to_string();
            let mut path = line[3..].to_string();
            if let Some(idx) = path.find(" -> ") { path = path[idx + 4..].to_string(); }
            let staged = !status_code.starts_with(' ') && status_code != "??";
            status.changes.push(GitFileChange { path, status_code, staged });
        }
    }
    status
}

fn number_after(s: &str, marker: &str) -> Option<i32> {
    let idx = s.find(marker)?;
    s[idx + marker.len()..].chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok()
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core git_diff::`
Expected: 3 tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/src/git_diff.rs
git commit -m "feat(core): git status porcelain parser"
```

---

## Task 8: Workspace store (`workspace_store.rs`)

**Files:**
- Modify: `crates/helm-core/src/workspace_store.rs`

- [ ] **Step 1: Write the failing tests**

Append to `crates/helm-core/src/workspace_store.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ClaudeRuntime, Project, Space};
    use uuid::Uuid;

    fn space(name: &str) -> Space {
        Space { id: Uuid::new_v4(), name: name.into(), symbol: "folder".into(), projects: vec![] }
    }
    fn project(path: &str) -> Project {
        Project { id: Uuid::new_v4(), name: "p".into(), path: path.into(),
                  runtime: ClaudeRuntime::Native, added_at: "2026-06-19T00:00:00Z".into() }
    }

    #[test]
    fn add_and_persist_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");

        let mut store = WorkspaceStore::load(path.clone());
        let s = space("Personal");
        let sid = s.id;
        store.add_space(s);
        assert!(store.add_project(sid, project(r"C:\a")));
        store.save().unwrap();

        let reloaded = WorkspaceStore::load(path);
        assert_eq!(reloaded.spaces.len(), 1);
        assert_eq!(reloaded.spaces[0].projects.len(), 1);
        assert_eq!(reloaded.spaces[0].projects[0].path, r"C:\a");
    }

    #[test]
    fn duplicate_project_path_in_same_space_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = WorkspaceStore::load(dir.path().join("w.json"));
        let s = space("S"); let sid = s.id;
        store.add_space(s);
        assert!(store.add_project(sid, project(r"C:\a")));
        assert!(!store.add_project(sid, project(r"C:\a")));
        assert_eq!(store.spaces[0].projects.len(), 1);
    }

    #[test]
    fn remove_project_finds_it_across_spaces() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = WorkspaceStore::load(dir.path().join("w.json"));
        let s = space("S"); let sid = s.id;
        store.add_space(s);
        let p = project(r"C:\a"); let pid = p.id;
        store.add_project(sid, p);
        store.remove_project(pid);
        assert!(store.spaces[0].projects.is_empty());
    }

    #[test]
    fn missing_file_loads_empty() {
        let dir = tempfile::tempdir().unwrap();
        let store = WorkspaceStore::load(dir.path().join("nope.json"));
        assert!(store.spaces.is_empty());
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p helm-core workspace_store::`
Expected: FAIL — `WorkspaceStore` not found.

- [ ] **Step 3: Write the implementation**

Prepend to `crates/helm-core/src/workspace_store.rs`:
```rust
use std::path::PathBuf;
use uuid::Uuid;
use crate::model::{Project, Space, WorkspaceDocument};

/// In-memory spaces/projects with JSON persistence. Mutations take fully-formed
/// values (ids/timestamps supplied by the caller) so the store stays
/// deterministic and testable. Every mutation auto-saves; `save()` is also
/// public for explicit flushes.
pub struct WorkspaceStore {
    pub spaces: Vec<Space>,
    path: PathBuf,
}

impl WorkspaceStore {
    pub fn load(path: PathBuf) -> Self {
        let spaces = std::fs::read(&path).ok()
            .and_then(|d| serde_json::from_slice::<WorkspaceDocument>(&d).ok())
            .map(|doc| doc.spaces)
            .unwrap_or_default();
        Self { spaces, path }
    }

    pub fn save(&self) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() { std::fs::create_dir_all(parent)?; }
        let doc = WorkspaceDocument { version: 1, spaces: self.spaces.clone() };
        let data = serde_json::to_vec_pretty(&doc)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        std::fs::write(&self.path, data)
    }

    pub fn add_space(&mut self, space: Space) {
        self.spaces.push(space);
        let _ = self.save();
    }

    pub fn remove_space(&mut self, id: Uuid) {
        self.spaces.retain(|s| s.id != id);
        let _ = self.save();
    }

    /// Returns false if the space is missing or the path already exists in it.
    pub fn add_project(&mut self, space_id: Uuid, project: Project) -> bool {
        let Some(s) = self.spaces.iter_mut().find(|s| s.id == space_id) else { return false; };
        if s.projects.iter().any(|p| p.path == project.path) { return false; }
        s.projects.push(project);
        let _ = self.save();
        true
    }

    pub fn remove_project(&mut self, id: Uuid) {
        for s in &mut self.spaces { s.projects.retain(|p| p.id != id); }
        let _ = self.save();
    }

    pub fn project(&self, id: Uuid) -> Option<&Project> {
        self.spaces.iter().flat_map(|s| &s.projects).find(|p| p.id == id)
    }

    pub fn all_projects(&self) -> Vec<&Project> {
        self.spaces.iter().flat_map(|s| &s.projects).collect()
    }
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p helm-core`
Expected: ALL helm-core tests PASS (Tasks 2–8).

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/src/workspace_store.rs
git commit -m "feat(core): workspace store with json persistence"
```

---

## Task 9: Runtime probe (`runtime_probe.rs`)

**Files:**
- Create: `src-tauri/src/runtime_probe.rs`

- [ ] **Step 1: Write the implementation (probe + transcript roots)**

Create `src-tauri/src/runtime_probe.rs`:
```rust
use std::path::PathBuf;
use std::process::Command;
use serde::Serialize;
use helm_core::model::ClaudeRuntime;

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeOption {
    pub runtime: ClaudeRuntime,
    pub claude_path: Option<String>,   // resolved binary (native) or "claude" (wsl)
    pub projects_root: String,         // absolute transcript root for this runtime
    pub available: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct DetectedRuntimes {
    pub native: Option<RuntimeOption>,
    pub wsl: Vec<RuntimeOption>,
}

/// Locate a native `claude`. Uses `where` on Windows, `which` elsewhere (so it
/// also resolves during macOS development).
fn which_claude() -> Option<String> {
    let cmd = if cfg!(windows) { "where" } else { "which" };
    let out = Command::new(cmd).arg("claude").output().ok()?;
    if !out.status.success() { return None; }
    String::from_utf8_lossy(&out.stdout).lines().next().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn native_projects_root() -> Option<String> {
    dirs::home_dir().map(|h| h.join(".claude").join("projects").to_string_lossy().to_string())
}

/// Enumerate WSL distros via `wsl -l -q`. Empty when WSL is absent (e.g. macOS).
fn wsl_distros() -> Vec<String> {
    let Ok(out) = Command::new("wsl").args(["-l", "-q"]).output() else { return vec![]; };
    if !out.status.success() { return vec![]; }
    // `wsl -l -q` emits UTF-16LE on Windows; decode leniently.
    let text = decode_wsl(&out.stdout);
    text.lines().map(|l| l.trim().trim_matches('\0').to_string()).filter(|l| !l.is_empty()).collect()
}

fn decode_wsl(bytes: &[u8]) -> String {
    if bytes.iter().skip(1).step_by(2).take(8).filter(|b| **b == 0).count() >= 4 {
        let u16s: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u16s)
    } else {
        String::from_utf8_lossy(bytes).to_string()
    }
}

fn wsl_home(distro: &str) -> Option<String> {
    let out = Command::new("wsl").args(["-d", distro, "--", "printf", "%s", "$HOME"]).output().ok()?;
    let home = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!home.is_empty()).then_some(home)
}

fn wsl_claude_available(distro: &str) -> bool {
    Command::new("wsl").args(["-d", distro, "--", "which", "claude"]).output()
        .map(|o| o.status.success()).unwrap_or(false)
}

/// `\\wsl.localhost\<distro>\home\<user>\.claude\projects`
fn wsl_projects_root(distro: &str, home: &str) -> String {
    let tail = home.trim_start_matches('/').replace('/', "\\");
    format!(r"\\wsl.localhost\{distro}\{tail}\.claude\projects")
}

pub fn detect() -> DetectedRuntimes {
    let native = match (which_claude(), native_projects_root()) {
        (claude, Some(root)) => Some(RuntimeOption {
            runtime: ClaudeRuntime::Native,
            available: claude.is_some(),
            claude_path: claude,
            projects_root: root,
        }),
        _ => None,
    };

    let mut wsl = Vec::new();
    for distro in wsl_distros() {
        let home = wsl_home(&distro).unwrap_or_else(|| "/root".to_string());
        wsl.push(RuntimeOption {
            runtime: ClaudeRuntime::Wsl { distro: distro.clone() },
            claude_path: Some("claude".into()),
            projects_root: wsl_projects_root(&distro, &home),
            available: wsl_claude_available(&distro),
        });
    }

    DetectedRuntimes { native, wsl }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wsl_projects_root_builds_unc_path() {
        assert_eq!(
            wsl_projects_root("Ubuntu", "/home/me"),
            r"\\wsl.localhost\Ubuntu\home\me\.claude\projects"
        );
    }

    #[test]
    fn detect_does_not_panic() {
        let _ = detect(); // on macOS: native maybe Some, wsl empty.
    }
}
```

- [ ] **Step 2: Register the module and run tests**

Add `mod runtime_probe;` to `src-tauri/src/lib.rs` (create the file if `npm create tauri-app` named it `main.rs` only — see Task 13 Step 1 for the canonical `lib.rs`). Run:
```bash
cargo test -p helm --locked
```
Expected: `wsl_projects_root_builds_unc_path` and `detect_does_not_panic` PASS.

- [ ] **Step 3: Commit**

```bash
git add src-tauri/src/runtime_probe.rs src-tauri/src/lib.rs
git commit -m "feat(app): native + WSL runtime detection"
```

---

## Task 10: Git service (`git_service.rs`)

**Files:**
- Create: `src-tauri/src/git_service.rs`

- [ ] **Step 1: Write the implementation**

Create `src-tauri/src/git_service.rs`:
```rust
use std::process::Command;
use helm_core::git_diff::{parse_status, GitStatus};
use helm_core::model::ClaudeRuntime;
use helm_core::path_map::windows_to_wsl;

/// Build a `git` command for a project, running inside WSL only when the repo
/// lives on the Linux filesystem (not a drive path). Native `git.exe` otherwise.
fn git(args: &[&str], path: &str, runtime: &ClaudeRuntime) -> Option<std::process::Output> {
    let linux_resident = matches!(runtime, ClaudeRuntime::Wsl { .. }) && path.starts_with('/') && !path.starts_with("/mnt/");
    if linux_resident {
        if let ClaudeRuntime::Wsl { distro } = runtime {
            let mut cmd = Command::new("wsl");
            cmd.args(["-d", distro, "--", "git", "-C", path]);
            cmd.args(args);
            return cmd.output().ok();
        }
    }
    // Native git against a Windows path (translate a /mnt path back if needed).
    let win_path = if path.starts_with("/mnt/") {
        windows_to_wsl(path).and_then(|_| helm_core::path_map::wsl_to_windows(path)).unwrap_or_else(|| path.to_string())
    } else { path.to_string() };
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(&win_path).args(args);
    cmd.output().ok()
}

pub fn is_repository(path: &str, runtime: &ClaudeRuntime) -> bool {
    match git(&["rev-parse", "--is-inside-work-tree"], path, runtime) {
        Some(out) => out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "true",
        None => false,
    }
}

pub fn status(path: &str, runtime: &ClaudeRuntime) -> GitStatus {
    if !is_repository(path, runtime) { return GitStatus::not_a_repository(); }
    match git(&["status", "--porcelain=v1", "-b", "--untracked-files=all"], path, runtime) {
        Some(out) if out.status.success() => parse_status(&String::from_utf8_lossy(&out.stdout)),
        _ => GitStatus { is_repository: true, ..Default::default() },
    }
}

pub fn diff(path: &str, runtime: &ClaudeRuntime, file: Option<&str>, staged: bool) -> String {
    let mut args: Vec<&str> = vec!["diff", "--no-color"];
    if staged { args.push("--cached"); }
    if let Some(f) = file { args.push("--"); args.push(f); }
    let tracked = git(&args, path, runtime)
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();

    if let Some(f) = file {
        if tracked.is_empty() && !staged {
            let untracked = git(&["diff", "--no-color", "--no-index", "/dev/null", f], path, runtime)
                .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
                .unwrap_or_default();
            if !untracked.is_empty() { return untracked; }
        }
    }
    tracked
}
```

- [ ] **Step 2: Register, build, and smoke-test against this repo**

Add `mod git_service;` to `src-tauri/src/lib.rs`. Run:
```bash
cargo build -p helm --locked
```
Expected: compiles. (Functional check happens in Task 13's app run, against a real repo.)

- [ ] **Step 3: Commit**

```bash
git add src-tauri/src/git_service.rs src-tauri/src/lib.rs
git commit -m "feat(app): git service (native git.exe / wsl git)"
```

---

## Task 11: PTY host (`pty_host.rs`)

**Files:**
- Create: `src-tauri/src/pty_host.rs`

- [ ] **Step 1: Write the implementation**

Create `src-tauri/src/pty_host.rs`:
```rust
use std::io::{Read, Write};
use std::sync::Arc;
use parking_lot::Mutex;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};

/// One embedded terminal session. Owns the PTY pair, a reader thread that
/// fans bytes to `on_data`, and a waiter thread that calls `on_exit`. Writes
/// and resizes are forwarded to the master.
pub struct PtyHost {
    writer: Mutex<Box<dyn Write + Send>>,
    master: Mutex<Box<dyn portable_pty::MasterPty + Send>>,
}

impl PtyHost {
    pub fn spawn(
        exe: &str,
        args: &[String],
        cwd: &str,
        env: &[(String, String)],
        cols: u16,
        rows: u16,
        on_data: impl Fn(Vec<u8>) + Send + 'static,
        on_exit: impl FnOnce(i32) + Send + 'static,
    ) -> anyhow::Result<Arc<PtyHost>> {
        let pty = native_pty_system();
        let pair = pty.openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })?;

        let mut cmd = CommandBuilder::new(exe);
        for a in args { cmd.arg(a); }
        cmd.cwd(cwd);
        for (k, v) in env { cmd.env(k, v); }

        let mut child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave); // close slave in parent so EOF propagates on exit

        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;

        let host = Arc::new(PtyHost {
            writer: Mutex::new(writer),
            master: Mutex::new(pair.master),
        });

        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => on_data(buf[..n].to_vec()),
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

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.master.lock().resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn spawns_and_streams_output() {
        // Cross-platform: `cmd /C echo` on Windows, `/bin/echo` elsewhere.
        let (exe, args): (&str, Vec<String>) = if cfg!(windows) {
            ("cmd", vec!["/C".into(), "echo".into(), "helm-pty".into()])
        } else {
            ("/bin/echo", vec!["helm-pty".into()])
        };
        let (tx, rx) = channel::<Vec<u8>>();
        let (etx, erx) = channel::<i32>();
        let _host = PtyHost::spawn(exe, &args, ".", &[], 80, 24,
            move |d| { let _ = tx.send(d); },
            move |c| { let _ = etx.send(c); },
        ).unwrap();

        let mut got = Vec::new();
        while let Ok(chunk) = rx.recv_timeout(Duration::from_secs(5)) {
            got.extend_from_slice(&chunk);
            if String::from_utf8_lossy(&got).contains("helm-pty") { break; }
        }
        assert!(String::from_utf8_lossy(&got).contains("helm-pty"));
        assert_eq!(erx.recv_timeout(Duration::from_secs(5)).unwrap(), 0);
    }
}
```

- [ ] **Step 2: Register and run the PTY test**

Add `mod pty_host;` to `src-tauri/src/lib.rs`. Run:
```bash
cargo test -p helm pty_host:: --locked
```
Expected: `spawns_and_streams_output` PASS on macOS (and on Windows CI via ConPTY).

- [ ] **Step 3: Commit**

```bash
git add src-tauri/src/pty_host.rs src-tauri/src/lib.rs
git commit -m "feat(app): portable-pty session host with fan-out"
```

---

## Task 12: Transcript watcher (`watcher.rs`)

**Files:**
- Create: `src-tauri/src/watcher.rs`

- [ ] **Step 1: Write the implementation**

Create `src-tauri/src/watcher.rs`:
```rust
use std::path::{Path, PathBuf};
use std::time::Duration;
use notify::{RecommendedWatcher, RecursiveMode, Watcher, Config};

/// Watches a transcript folder and calls `on_change` (debounced by the OS
/// event cadence) whenever a `.jsonl` file changes. For `\\wsl.localhost`
/// paths, change events may not be delivered over the 9P share, so we force a
/// polling watcher there.
pub struct TranscriptWatcher {
    _watcher: RecommendedWatcher,
}

impl TranscriptWatcher {
    pub fn start(dir: PathBuf, on_change: impl Fn() + Send + 'static) -> notify::Result<Self> {
        let is_wsl_share = dir.to_string_lossy().starts_with(r"\\wsl");
        let config = if is_wsl_share {
            Config::default().with_poll_interval(Duration::from_millis(750))
        } else {
            Config::default()
        };
        let mut watcher = RecommendedWatcher::new(
            move |res: notify::Result<notify::Event>| {
                if let Ok(ev) = res {
                    if ev.paths.iter().any(|p| p.extension().map(|e| e == "jsonl").unwrap_or(false)) {
                        on_change();
                    }
                }
            },
            config,
        )?;
        // Create the dir if Claude hasn't yet, so the watch attaches.
        let _ = std::fs::create_dir_all(&dir);
        watcher.watch(Path::new(&dir), RecursiveMode::NonRecursive)?;
        Ok(TranscriptWatcher { _watcher: watcher })
    }
}
```

- [ ] **Step 2: Register and build**

Add `mod watcher;` to `src-tauri/src/lib.rs`. Run:
```bash
cargo build -p helm --locked
```
Expected: compiles.

- [ ] **Step 3: Commit**

```bash
git add src-tauri/src/watcher.rs src-tauri/src/lib.rs
git commit -m "feat(app): transcript watcher with WSL polling fallback"
```

---

## Task 13: App state, commands, and wiring (`state.rs`, `commands.rs`, `lib.rs`)

**Files:**
- Create: `src-tauri/src/state.rs`, `src-tauri/src/commands.rs`
- Modify: `src-tauri/src/lib.rs`, `src-tauri/src/main.rs`, `src-tauri/tauri.conf.json`, `src-tauri/capabilities/default.json`

- [ ] **Step 1: Write `state.rs`**

Create `src-tauri/src/state.rs`:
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
    pub store: Mutex<WorkspaceStore>,
    pub runtimes: Mutex<DetectedRuntimes>,
    pub sessions: Mutex<HashMap<String, Arc<PtyHost>>>,
    pub watchers: Mutex<HashMap<String, TranscriptWatcher>>, // keyed by project id
}

impl AppState {
    pub fn new() -> Self {
        let store_path = workspace_path();
        AppState {
            store: Mutex::new(WorkspaceStore::load(store_path)),
            runtimes: Mutex::new(crate::runtime_probe::detect()),
            sessions: Mutex::new(HashMap::new()),
            watchers: Mutex::new(HashMap::new()),
        }
    }
}

/// `%APPDATA%\Helm\workspace.json` (or the platform config dir during dev).
pub fn workspace_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Helm")
        .join("workspace.json")
}
```

- [ ] **Step 2: Write `commands.rs`**

Create `src-tauri/src/commands.rs`:
```rust
use std::sync::Arc;
use base64::Engine;
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use uuid::Uuid;

use helm_core::model::{ClaudeRuntime, Project, Space};
use helm_core::session::{build_new_session_args, build_resume_args, PermissionMode};
use helm_core::transcript::{parse_events, summarize, TranscriptEvent, TranscriptSession};
use helm_core::transcript_path::{encoding_path, transcript_dir};
use helm_core::git_diff::GitStatus;

use crate::pty_host::PtyHost;
use crate::watcher::TranscriptWatcher;
use crate::state::AppState;

#[derive(Serialize)]
pub struct StartedSession { pub session_id: String }

fn now_iso() -> String {
    // RFC3339 without pulling chrono: seconds since epoch is enough for ordering,
    // but we store a readable stamp.
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    format!("{secs}") // opaque, monotonic; UI shows file mtime for activity
}

#[tauri::command]
pub fn load_workspace(state: State<AppState>) -> Vec<Space> {
    state.store.lock().spaces.clone()
}

#[tauri::command]
pub fn add_space(state: State<AppState>, name: String, symbol: Option<String>) -> Space {
    let space = Space { id: Uuid::new_v4(), name, symbol: symbol.unwrap_or_else(|| "folder".into()), projects: vec![] };
    state.store.lock().add_space(space.clone());
    space
}

#[tauri::command]
pub fn remove_space(state: State<AppState>, space_id: Uuid) {
    state.store.lock().remove_space(space_id);
}

/// Pick a runtime for a freshly-added path: a `/...` or `\\wsl` path ⇒ the first
/// available WSL distro; a drive path ⇒ Native.
fn runtime_for_path(state: &AppState, path: &str) -> ClaudeRuntime {
    let rts = state.runtimes.lock();
    let looks_linux = path.starts_with('/') || path.starts_with(r"\\wsl");
    if looks_linux {
        if let Some(opt) = rts.wsl.iter().find(|o| o.available).or_else(|| rts.wsl.first()) {
            return opt.runtime.clone();
        }
    }
    ClaudeRuntime::Native
}

#[tauri::command]
pub fn add_project(state: State<AppState>, space_id: Uuid, path: String, name: Option<String>) -> Option<Project> {
    let runtime = runtime_for_path(&state, &path);
    let display = name.unwrap_or_else(|| {
        path.replace('\\', "/").trim_end_matches('/').rsplit('/').next().unwrap_or(&path).to_string()
    });
    let project = Project { id: Uuid::new_v4(), name: display, path, runtime, added_at: now_iso() };
    if state.store.lock().add_project(space_id, project.clone()) { Some(project) } else { None }
}

#[tauri::command]
pub fn remove_project(state: State<AppState>, project_id: Uuid) {
    state.store.lock().remove_project(project_id);
    state.watchers.lock().remove(&project_id.to_string());
}

#[tauri::command]
pub fn detect_runtimes(state: State<AppState>) -> crate::runtime_probe::DetectedRuntimes {
    let detected = crate::runtime_probe::detect();
    *state.runtimes.lock() = detected.clone();
    detected
}

/// Resolve the transcript folder for a project from its runtime + detected roots.
fn project_transcript_dir(state: &AppState, project: &Project) -> Option<std::path::PathBuf> {
    let rts = state.runtimes.lock();
    let root = match &project.runtime {
        ClaudeRuntime::Native => rts.native.as_ref().map(|o| o.projects_root.clone()),
        ClaudeRuntime::Wsl { distro } => rts.wsl.iter()
            .find(|o| matches!(&o.runtime, ClaudeRuntime::Wsl { distro: d } if d == distro))
            .map(|o| o.projects_root.clone()),
    }?;
    let enc = encoding_path(&project.path, &project.runtime)?;
    Some(transcript_dir(std::path::Path::new(&root), &enc))
}

/// Build (executable, prefix-args, spawn-cwd) for invoking claude in a project's
/// runtime. Native runs `claude.exe` in the Windows project dir; WSL runs
/// `wsl -d <distro> --cd <linux dir> -- claude` so Claude starts in the project
/// directory *inside* the distro (a bare `wsl.exe` would default to $HOME).
fn claude_invocation(state: &AppState, project: &Project) -> Option<(String, Vec<String>, String)> {
    let rts = state.runtimes.lock();
    match &project.runtime {
        ClaudeRuntime::Native => {
            let path = rts.native.as_ref().and_then(|o| o.claude_path.clone())?;
            Some((path, vec![], project.path.clone()))
        }
        ClaudeRuntime::Wsl { distro } => {
            let linux_dir = encoding_path(&project.path, &project.runtime).unwrap_or_else(|| project.path.clone());
            let prefix = vec!["-d".into(), distro.clone(), "--cd".into(), linux_dir, "--".into(), "claude".into()];
            Some(("wsl".into(), prefix, ".".into()))
        }
    }
}

#[tauri::command]
pub fn start_session(
    app: AppHandle,
    state: State<AppState>,
    project_id: Uuid,
    prompt: Option<String>,
    model: Option<String>,
    permission_mode: Option<PermissionMode>,
    cols: u16,
    rows: u16,
) -> Result<StartedSession, String> {
    let project = state.store.lock().project(project_id).cloned().ok_or("project not found")?;
    let (exe, prefix, spawn_cwd) = claude_invocation(&state, &project).ok_or("claude not available for this runtime")?;
    let session_id = Uuid::new_v4().to_string();

    let core_args = build_new_session_args(
        &session_id,
        prompt.as_deref(),
        model.as_deref(),
        permission_mode.unwrap_or(PermissionMode::Default),
        None,
    );
    let mut args = prefix;
    args.extend(core_args);

    let id_for_data = session_id.clone();
    let app_data = app.clone();
    let id_for_exit = session_id.clone();
    let app_exit = app.clone();

    let host = PtyHost::spawn(
        &exe, &args, &spawn_cwd, &[], cols, rows,
        move |bytes| {
            let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
            let _ = app_data.emit(&format!("pty://{id_for_data}/data"), b64);
        },
        move |code| {
            let _ = app_exit.emit(&format!("pty://{id_for_exit}/exit"), code);
        },
    ).map_err(|e| e.to_string())?;

    state.sessions.lock().insert(session_id.clone(), host);

    // Start (or refresh) the transcript watcher for this project.
    if let Some(dir) = project_transcript_dir(&state, &project) {
        let app_w = app.clone();
        let pid = project_id.to_string();
        if let Ok(watcher) = TranscriptWatcher::start(dir, move || {
            let _ = app_w.emit(&format!("transcript://{pid}/changed"), ());
        }) {
            state.watchers.lock().insert(project_id.to_string(), watcher);
        }
    }

    Ok(StartedSession { session_id })
}

#[tauri::command]
pub fn write_stdin(state: State<AppState>, session_id: String, data: String) {
    if let Some(host) = state.sessions.lock().get(&session_id) {
        let bytes = base64::engine::general_purpose::STANDARD.decode(data.as_bytes()).unwrap_or_default();
        host.write_input(&bytes);
    }
}

#[tauri::command]
pub fn resize_pty(state: State<AppState>, session_id: String, cols: u16, rows: u16) {
    if let Some(host) = state.sessions.lock().get(&session_id) {
        host.resize(cols, rows);
    }
}

#[tauri::command]
pub fn read_conversation(state: State<AppState>, project_id: Uuid, session_id: String) -> Vec<TranscriptEvent> {
    let Some(project) = state.store.lock().project(project_id).cloned() else { return vec![]; };
    let Some(dir) = project_transcript_dir(&state, &project) else { return vec![]; };
    let file = dir.join(format!("{session_id}.jsonl"));
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    parse_events(&text)
}

#[tauri::command]
pub fn list_history(state: State<AppState>, project_id: Uuid) -> Vec<TranscriptSession> {
    let Some(project) = state.store.lock().project(project_id).cloned() else { return vec![]; };
    let Some(dir) = project_transcript_dir(&state, &project) else { return vec![]; };
    let Ok(entries) = std::fs::read_dir(&dir) else { return vec![]; };
    let mut out: Vec<(std::time::SystemTime, TranscriptSession)> = vec![];
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().map(|x| x == "jsonl").unwrap_or(false) {
            let id = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
            let text = std::fs::read_to_string(&p).unwrap_or_default();
            let mtime = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            out.push((mtime, summarize(&id, &text)));
        }
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out.into_iter().map(|(_, s)| s).collect()
}

#[tauri::command]
pub fn resume_session(
    app: AppHandle, state: State<AppState>,
    project_id: Uuid, session_id: String, model: Option<String>, cols: u16, rows: u16,
) -> Result<StartedSession, String> {
    let project = state.store.lock().project(project_id).cloned().ok_or("project not found")?;
    let (exe, prefix, spawn_cwd) = claude_invocation(&state, &project).ok_or("claude not available")?;
    let core_args = build_resume_args(&session_id, model.as_deref(), None);
    let mut args = prefix; args.extend(core_args);

    let id_d = session_id.clone(); let app_d = app.clone();
    let id_e = session_id.clone(); let app_e = app.clone();
    let host = PtyHost::spawn(&exe, &args, &spawn_cwd, &[], cols, rows,
        move |bytes| { let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
            let _ = app_d.emit(&format!("pty://{id_d}/data"), b64); },
        move |code| { let _ = app_e.emit(&format!("pty://{id_e}/exit"), code); },
    ).map_err(|e| e.to_string())?;
    state.sessions.lock().insert(session_id.clone(), host);
    Ok(StartedSession { session_id })
}

#[tauri::command]
pub fn git_status(state: State<AppState>, project_id: Uuid) -> GitStatus {
    let Some(project) = state.store.lock().project(project_id).cloned() else { return GitStatus::not_a_repository(); };
    crate::git_service::status(&project.path, &project.runtime)
}

#[tauri::command]
pub fn git_diff(state: State<AppState>, project_id: Uuid, file: Option<String>) -> String {
    let Some(project) = state.store.lock().project(project_id).cloned() else { return String::new(); };
    crate::git_service::diff(&project.path, &project.runtime, file.as_deref(), false)
}
```

- [ ] **Step 3: Write the canonical `lib.rs` registering everything**

Replace `src-tauri/src/lib.rs` with:
```rust
mod state;
mod runtime_probe;
mod git_service;
mod pty_host;
mod watcher;
mod commands;
mod notifier;

use state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::new())
        .invoke_handler(tauri::generate_handler![
            commands::load_workspace,
            commands::add_space,
            commands::remove_space,
            commands::add_project,
            commands::remove_project,
            commands::detect_runtimes,
            commands::start_session,
            commands::write_stdin,
            commands::resize_pty,
            commands::read_conversation,
            commands::list_history,
            commands::resume_session,
            commands::git_status,
            commands::git_diff,
            notifier::notify_session_exit,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
```

> `lib.rs` references `mod notifier;` and `notifier::notify_session_exit` (Task 14). Before building, create `src-tauri/src/notifier.rs` with the Task 14 content (6 lines) so the module resolves — Tasks 13 and 14 are paired.

Ensure `src-tauri/src/main.rs` is:
```rust
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
fn main() { helm_lib::run() }
```
(Match the lib name in `src-tauri/Cargo.toml` — the generated `[lib] name`. If it's `helm_lib`, the call is `helm_lib::run()`.)

- [ ] **Step 4: Grant the notification capability**

In `src-tauri/capabilities/default.json`, add both `"notification:default"` and `"dialog:default"` to the `permissions` array.

- [ ] **Step 5: Build the app crate**

Run:
```bash
cargo build -p helm --locked
```
Expected: compiles (notifier from Task 14 must exist — do Task 14 first if registering `notifier::notify_session_exit` fails to resolve; the two tasks are paired).

- [ ] **Step 6: Commit**

```bash
git add src-tauri/src/state.rs src-tauri/src/commands.rs src-tauri/src/lib.rs src-tauri/src/main.rs src-tauri/capabilities/default.json
git commit -m "feat(app): app state and tauri command surface"
```

---

## Task 14: Notifier (`notifier.rs`)

**Files:**
- Create: `src-tauri/src/notifier.rs`

- [ ] **Step 1: Write the implementation**

Create `src-tauri/src/notifier.rs`:
```rust
use tauri::AppHandle;
use tauri_plugin_notification::NotificationExt;

/// Fire a Windows toast when a tracked session ends. Invoked from the frontend
/// on a `pty://<id>/exit` event (the frontend knows the human title).
#[tauri::command]
pub fn notify_session_exit(app: AppHandle, title: String, body: String) {
    let _ = app.notification().builder().title(title).body(body).show();
}
```

- [ ] **Step 2: Build**

Run: `cargo build -p helm --locked`
Expected: compiles; `notifier::notify_session_exit` now resolves in `lib.rs`.

- [ ] **Step 3: Commit**

```bash
git add src-tauri/src/notifier.rs
git commit -m "feat(app): windows toast on session exit"
```

---

## Task 15: Frontend API + store (`api.ts`, `store.ts`)

**Files:**
- Create: `src/api.ts`, `src/store.ts`

- [ ] **Step 1: Write `api.ts` (typed invoke wrappers + event helpers)**

Create `src/api.ts`:
```ts
import { invoke } from "@tauri-apps/api/core";
import { listen, UnlistenFn } from "@tauri-apps/api/event";

export type ClaudeRuntime = { kind: "native" } | { kind: "wsl"; distro: string };
export interface Project { id: string; name: string; path: string; runtime: ClaudeRuntime; added_at: string; }
export interface Space { id: string; name: string; symbol: string; projects: Project[]; }
export type PermissionMode = "default" | "acceptEdits" | "auto" | "plan" | "bypassPermissions";

export type ContentBlock =
  | { type: "text"; text: string }
  | { type: "thinking"; text: string }
  | { type: "tool_use"; id: string; name: string; input: string }
  | { type: "tool_result"; tool_use_id: string; text: string; is_error: boolean };
export interface TranscriptEvent { id: string; kind: string; timestamp?: string; blocks: ContentBlock[]; raw_type: string; }
export interface TranscriptSession {
  id: string; title?: string; first_prompt?: string; cwd?: string;
  git_branch?: string; model?: string; message_count: number; started_at?: string; last_activity?: string;
}
export interface GitFileChange { path: string; status_code: string; staged: boolean; }
export interface GitStatus { is_repository: boolean; branch?: string; ahead: number; behind: number; changes: GitFileChange[]; }
export interface RuntimeOption { runtime: ClaudeRuntime; claude_path?: string; projects_root: string; available: boolean; }
export interface DetectedRuntimes { native?: RuntimeOption; wsl: RuntimeOption[]; }

export const api = {
  loadWorkspace: () => invoke<Space[]>("load_workspace"),
  addSpace: (name: string, symbol?: string) => invoke<Space>("add_space", { name, symbol }),
  removeSpace: (spaceId: string) => invoke("remove_space", { spaceId }),
  addProject: (spaceId: string, path: string, name?: string) =>
    invoke<Project | null>("add_project", { spaceId, path, name }),
  removeProject: (projectId: string) => invoke("remove_project", { projectId }),
  detectRuntimes: () => invoke<DetectedRuntimes>("detect_runtimes"),
  startSession: (projectId: string, opts: { prompt?: string; model?: string; permissionMode?: PermissionMode; cols: number; rows: number; }) =>
    invoke<{ session_id: string }>("start_session", {
      projectId, prompt: opts.prompt, model: opts.model,
      permissionMode: opts.permissionMode, cols: opts.cols, rows: opts.rows,
    }),
  resumeSession: (projectId: string, sessionId: string, cols: number, rows: number, model?: string) =>
    invoke<{ session_id: string }>("resume_session", { projectId, sessionId, model, cols, rows }),
  writeStdin: (sessionId: string, dataB64: string) => invoke("write_stdin", { sessionId, data: dataB64 }),
  resizePty: (sessionId: string, cols: number, rows: number) => invoke("resize_pty", { sessionId, cols, rows }),
  readConversation: (projectId: string, sessionId: string) =>
    invoke<TranscriptEvent[]>("read_conversation", { projectId, sessionId }),
  listHistory: (projectId: string) => invoke<TranscriptSession[]>("list_history", { projectId }),
  gitStatus: (projectId: string) => invoke<GitStatus>("git_status", { projectId }),
  gitDiff: (projectId: string, file?: string) => invoke<string>("git_diff", { projectId, file }),
  notifyExit: (title: string, body: string) => invoke("notify_session_exit", { title, body }),
};

export function onPtyData(sessionId: string, cb: (b64: string) => void): Promise<UnlistenFn> {
  return listen<string>(`pty://${sessionId}/data`, (e) => cb(e.payload));
}
export function onPtyExit(sessionId: string, cb: (code: number) => void): Promise<UnlistenFn> {
  return listen<number>(`pty://${sessionId}/exit`, (e) => cb(e.payload));
}
export function onTranscriptChanged(projectId: string, cb: () => void): Promise<UnlistenFn> {
  return listen(`transcript://${projectId}/changed`, () => cb());
}
```

- [ ] **Step 2: Write `store.ts` (Zustand)**

Create `src/store.ts`:
```ts
import { create } from "zustand";
import { api, Space, Project } from "./api";

interface HelmState {
  spaces: Space[];
  selectedProjectId?: string;
  sessionByProject: Record<string, string>; // projectId -> live sessionId
  refresh: () => Promise<void>;
  selectProject: (id?: string) => void;
  setSession: (projectId: string, sessionId: string) => void;
  project: (id: string) => Project | undefined;
}

export const useHelm = create<HelmState>((set, get) => ({
  spaces: [],
  sessionByProject: {},
  refresh: async () => set({ spaces: await api.loadWorkspace() }),
  selectProject: (id) => set({ selectedProjectId: id }),
  setSession: (projectId, sessionId) =>
    set((s) => ({ sessionByProject: { ...s.sessionByProject, [projectId]: sessionId } })),
  project: (id) => get().spaces.flatMap((s) => s.projects).find((p) => p.id === id),
}));
```

- [ ] **Step 3: Build to typecheck**

Run: `npm run build`
Expected: TypeScript compiles (App still default; we wire it next).

- [ ] **Step 4: Commit**

```bash
git add src/api.ts src/store.ts
git commit -m "feat(ui): typed tauri api wrappers and zustand store"
```

---

## Task 16: App shell, Sidebar, Dashboard

**Files:**
- Modify: `src/App.tsx`
- Create: `src/components/Sidebar.tsx`, `src/components/Dashboard.tsx`, `src/components/NewSpaceSheet.tsx`

- [ ] **Step 1: Write `Sidebar.tsx`**

Create `src/components/Sidebar.tsx`:
```tsx
import { useHelm } from "../store";
import { api } from "../api";
import { open } from "@tauri-apps/plugin-dialog";

export function Sidebar({ onNewSpace }: { onNewSpace: () => void }) {
  const { spaces, selectProject, selectedProjectId, refresh } = useHelm();

  async function addProject(spaceId: string) {
    const picked = await open({ directory: true });
    if (typeof picked === "string") { await api.addProject(spaceId, picked); await refresh(); }
  }

  return (
    <div className="w-64 shrink-0 h-full overflow-y-auto border-r border-white/10 p-3 space-y-4">
      <div className="flex items-center justify-between">
        <span className="font-semibold accent">Helm</span>
        <button className="text-xs px-2 py-1 rounded bg-white/10" onClick={onNewSpace}>+ Space</button>
      </div>
      {spaces.map((s) => (
        <div key={s.id}>
          <div className="flex items-center justify-between text-sm text-white/70">
            <span>{s.name}</span>
            <button className="text-xs opacity-60 hover:opacity-100" onClick={() => addProject(s.id)}>+ Project</button>
          </div>
          <div className="mt-1 space-y-0.5">
            {s.projects.map((p) => (
              <button key={p.id}
                onClick={() => selectProject(p.id)}
                className={`block w-full text-left px-2 py-1 rounded text-sm ${selectedProjectId === p.id ? "bg-accent text-white" : "hover:bg-white/5"}`}>
                {p.name}
                <span className="ml-1 text-[10px] opacity-50">{p.runtime.kind === "wsl" ? "WSL" : ""}</span>
              </button>
            ))}
          </div>
        </div>
      ))}
    </div>
  );
}
```

- [ ] **Step 2: Write `Dashboard.tsx`**

Create `src/components/Dashboard.tsx`:
```tsx
import { useEffect, useState } from "react";
import { useHelm } from "../store";
import { api, GitStatus } from "../api";

export function Dashboard() {
  const { spaces, selectProject, sessionByProject } = useHelm();
  const [statuses, setStatuses] = useState<Record<string, GitStatus>>({});

  useEffect(() => {
    (async () => {
      const next: Record<string, GitStatus> = {};
      for (const p of spaces.flatMap((s) => s.projects)) {
        try { next[p.id] = await api.gitStatus(p.id); } catch { /* non-repo */ }
      }
      setStatuses(next);
    })();
  }, [spaces]);

  return (
    <div className="p-6 overflow-y-auto h-full">
      <h1 className="text-xl font-semibold mb-4">Dashboard</h1>
      <div className="grid grid-cols-2 gap-3">
        {spaces.flatMap((s) => s.projects).map((p) => {
          const st = statuses[p.id];
          const running = !!sessionByProject[p.id];
          return (
            <button key={p.id} onClick={() => selectProject(p.id)}
              className="text-left p-3 rounded-lg border border-white/10 hover:border-accent/60">
              <div className="flex items-center justify-between">
                <span className="font-medium">{p.name}</span>
                <span className={`text-xs px-2 py-0.5 rounded ${running ? "bg-green-500/20 text-green-300" : "bg-white/10 text-white/60"}`}>
                  {running ? "Running" : "Idle"}
                </span>
              </div>
              <div className="text-xs text-white/50 mt-1">{p.path}</div>
              {st?.is_repository && (
                <div className="text-xs text-white/60 mt-1">
                  {st.branch} · {st.changes.length} change{st.changes.length === 1 ? "" : "s"}
                </div>
              )}
            </button>
          );
        })}
      </div>
    </div>
  );
}
```

- [ ] **Step 3: Write `NewSpaceSheet.tsx`**

Create `src/components/NewSpaceSheet.tsx`:
```tsx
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
```

- [ ] **Step 4: Wire `App.tsx`**

Replace `src/App.tsx`:
```tsx
import { useEffect, useState } from "react";
import { useHelm } from "./store";
import { Sidebar } from "./components/Sidebar";
import { Dashboard } from "./components/Dashboard";
import { ProjectDetail } from "./components/ProjectDetail";
import { NewSpaceSheet } from "./components/NewSpaceSheet";

export default function App() {
  const { refresh, selectedProjectId } = useHelm();
  const [newSpace, setNewSpace] = useState(false);
  useEffect(() => { refresh(); }, [refresh]);
  return (
    <div className="flex h-full">
      <Sidebar onNewSpace={() => setNewSpace(true)} />
      <div className="flex-1 min-w-0">
        {selectedProjectId ? <ProjectDetail projectId={selectedProjectId} /> : <Dashboard />}
      </div>
      {newSpace && <NewSpaceSheet onClose={() => setNewSpace(false)} />}
    </div>
  );
}
```

- [ ] **Step 5: Run the app and verify sidebar + dashboard**

Run: `npm run tauri dev`
Expected: app launches; "+ Space" creates a space; "+ Project" opens the native folder picker (via `@tauri-apps/plugin-dialog`, wired in Tasks 1 & 13) and adds a project; dashboard shows project cards with git branch/change counts.

- [ ] **Step 6: Commit**

```bash
git add src/App.tsx src/components/Sidebar.tsx src/components/Dashboard.tsx src/components/NewSpaceSheet.tsx
git commit -m "feat(ui): app shell, sidebar, dashboard, new-space sheet"
```

---

## Task 17: ProjectDetail tabs + Terminal pane

**Files:**
- Create: `src/components/ProjectDetail.tsx`, `src/components/TerminalPane.tsx`, `src/components/NewSessionSheet.tsx`

- [ ] **Step 1: Write `TerminalPane.tsx` (xterm.js ↔ PtyHost)**

Create `src/components/TerminalPane.tsx`:
```tsx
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
```

- [ ] **Step 2: Write `NewSessionSheet.tsx`**

Create `src/components/NewSessionSheet.tsx`:
```tsx
import { useState } from "react";
import { api, PermissionMode } from "../api";
import { useHelm } from "../store";

const MODES: PermissionMode[] = ["default", "acceptEdits", "plan", "bypassPermissions"];

export function NewSessionSheet({ projectId, onStarted, onClose }: {
  projectId: string; onStarted: (sessionId: string) => void; onClose: () => void;
}) {
  const [prompt, setPrompt] = useState("");
  const [model, setModel] = useState("");
  const [mode, setMode] = useState<PermissionMode>("default");
  const { setSession } = useHelm();

  async function start() {
    const res = await api.startSession(projectId, {
      prompt: prompt || undefined, model: model || undefined,
      permissionMode: mode, cols: 80, rows: 24,
    });
    setSession(projectId, res.session_id);
    onStarted(res.session_id);
    onClose();
  }

  return (
    <div className="fixed inset-0 bg-black/50 flex items-center justify-center" onClick={onClose}>
      <div className="bg-[#1c1925] p-5 rounded-xl w-96 space-y-3" onClick={(e) => e.stopPropagation()}>
        <h2 className="font-semibold">New Session</h2>
        <textarea value={prompt} onChange={(e) => setPrompt(e.target.value)}
          placeholder="Optional initial prompt" rows={3}
          className="w-full px-2 py-1 rounded bg-white/10 outline-none" />
        <input value={model} onChange={(e) => setModel(e.target.value)}
          placeholder="Model (optional, e.g. claude-opus-4-8)"
          className="w-full px-2 py-1 rounded bg-white/10 outline-none" />
        <select value={mode} onChange={(e) => setMode(e.target.value as PermissionMode)}
          className="w-full px-2 py-1 rounded bg-white/10 outline-none">
          {MODES.map((m) => <option key={m} value={m} className="bg-[#1c1925]">{m}</option>)}
        </select>
        <div className="flex justify-end gap-2">
          <button className="px-3 py-1 rounded bg-white/10" onClick={onClose}>Cancel</button>
          <button className="px-3 py-1 rounded bg-accent text-white" onClick={start}>Start</button>
        </div>
      </div>
    </div>
  );
}
```

- [ ] **Step 3: Write `ProjectDetail.tsx` (tab host)**

Create `src/components/ProjectDetail.tsx`:
```tsx
import { useState } from "react";
import { useHelm } from "../store";
import { TerminalPane } from "./TerminalPane";
import { ConversationView } from "./ConversationView";
import { DiffView } from "./DiffView";
import { HistoryView } from "./HistoryView";
import { NewSessionSheet } from "./NewSessionSheet";

type Tab = "terminal" | "conversation" | "diffs" | "history";

export function ProjectDetail({ projectId }: { projectId: string }) {
  const { project, sessionByProject } = useHelm();
  const [tab, setTab] = useState<Tab>("terminal");
  const [showNew, setShowNew] = useState(false);
  const p = project(projectId);
  const sessionId = sessionByProject[projectId];
  if (!p) return null;

  const tabs: Tab[] = ["terminal", "conversation", "diffs", "history"];
  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center gap-2 px-4 py-2 border-b border-white/10">
        <span className="font-medium">{p.name}</span>
        <div className="flex gap-1 ml-4">
          {tabs.map((t) => (
            <button key={t} onClick={() => setTab(t)}
              className={`px-3 py-1 rounded text-sm capitalize ${tab === t ? "bg-white/10" : "opacity-60 hover:opacity-100"}`}>
              {t}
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
        {tab === "diffs" && <DiffView projectId={projectId} />}
        {tab === "history" && <HistoryView projectId={projectId} />}
      </div>
      {showNew && <NewSessionSheet projectId={projectId} onStarted={() => setTab("terminal")} onClose={() => setShowNew(false)} />}
    </div>
  );
}

function Empty({ label }: { label: string }) {
  return <div className="h-full flex items-center justify-center text-white/40 text-sm">{label}</div>;
}
```

- [ ] **Step 4: Run and verify a live terminal**

Run: `npm run tauri dev`
Expected: select a project → New Session → an embedded terminal launches `claude` (native or WSL per the project's runtime); typing reaches Claude; output renders; resizing the window reflows the terminal. If `claude` isn't found, the terminal shows the spawn error — fix via Settings (Task 21).

- [ ] **Step 5: Commit**

```bash
git add src/components/ProjectDetail.tsx src/components/TerminalPane.tsx src/components/NewSessionSheet.tsx
git commit -m "feat(ui): project detail tabs and live xterm terminal"
```

---

## Task 18: Conversation view

**Files:**
- Create: `src/components/ConversationView.tsx`

- [ ] **Step 1: Write `ConversationView.tsx`**

Create `src/components/ConversationView.tsx`:
```tsx
import { useEffect, useState } from "react";
import { api, TranscriptEvent, onTranscriptChanged } from "../api";

export function ConversationView({ projectId, sessionId }: { projectId: string; sessionId: string }) {
  const [events, setEvents] = useState<TranscriptEvent[]>([]);

  useEffect(() => {
    let alive = true;
    const load = async () => { const e = await api.readConversation(projectId, sessionId); if (alive) setEvents(e); };
    load();
    const un = onTranscriptChanged(projectId, load);
    return () => { alive = false; un.then((f) => f()); };
  }, [projectId, sessionId]);

  return (
    <div className="h-full overflow-y-auto p-4 space-y-3">
      {events.map((e) => (
        <div key={e.id} className="rounded-lg border border-white/10 p-3">
          <div className="text-[11px] uppercase tracking-wide text-white/40 mb-1">{e.kind}</div>
          {e.blocks.map((b, i) => {
            if (b.type === "text") return <p key={i} className="whitespace-pre-wrap text-sm">{b.text}</p>;
            if (b.type === "thinking") return <p key={i} className="whitespace-pre-wrap text-sm italic text-white/50">{b.text}</p>;
            if (b.type === "tool_use") return (
              <pre key={i} className="text-xs bg-black/30 rounded p-2 overflow-x-auto">
                <span className="accent">⚙ {b.name}</span>{"\n"}{b.input}
              </pre>
            );
            return (
              <pre key={i} className={`text-xs rounded p-2 overflow-x-auto ${b.is_error ? "bg-red-500/10 text-red-300" : "bg-black/30"}`}>
                {b.text}
              </pre>
            );
          })}
        </div>
      ))}
      {events.length === 0 && <div className="text-white/40 text-sm">Waiting for transcript…</div>}
    </div>
  );
}
```

- [ ] **Step 2: Run and verify live conversation**

Run: `npm run tauri dev`
Expected: with a session running, the Conversation tab tails the transcript — user/assistant/thinking/tool calls/results appear and update live as Claude writes.

- [ ] **Step 3: Commit**

```bash
git add src/components/ConversationView.tsx
git commit -m "feat(ui): live conversation view"
```

---

## Task 19: Diff view

**Files:**
- Create: `src/components/DiffView.tsx`

- [ ] **Step 1: Write `DiffView.tsx`**

Create `src/components/DiffView.tsx`:
```tsx
import { useEffect, useState } from "react";
import { api, GitStatus } from "../api";

function diffLineClass(line: string): string {
  if (line.startsWith("+") && !line.startsWith("+++")) return "text-green-300";
  if (line.startsWith("-") && !line.startsWith("---")) return "text-red-300";
  if (line.startsWith("@@")) return "text-cyan-300";
  return "text-white/70";
}

export function DiffView({ projectId }: { projectId: string }) {
  const [status, setStatus] = useState<GitStatus | null>(null);
  const [selected, setSelected] = useState<string | undefined>();
  const [diff, setDiff] = useState("");

  useEffect(() => { api.gitStatus(projectId).then(setStatus); }, [projectId]);
  useEffect(() => { api.gitDiff(projectId, selected).then(setDiff); }, [projectId, selected]);

  if (status && !status.is_repository) {
    return <div className="h-full flex items-center justify-center text-white/40 text-sm">Not a git repository.</div>;
  }

  return (
    <div className="flex h-full">
      <div className="w-64 border-r border-white/10 overflow-y-auto p-2">
        <button onClick={() => setSelected(undefined)}
          className={`block w-full text-left px-2 py-1 rounded text-sm ${!selected ? "bg-white/10" : "hover:bg-white/5"}`}>
          All changes
        </button>
        {status?.changes.map((c) => (
          <button key={c.path} onClick={() => setSelected(c.path)}
            className={`block w-full text-left px-2 py-1 rounded text-xs ${selected === c.path ? "bg-white/10" : "hover:bg-white/5"}`}>
            <span className="accent mr-1">{c.status_code.trim() || "•"}</span>{c.path}
          </button>
        ))}
      </div>
      <pre className="flex-1 overflow-auto p-3 text-xs leading-relaxed">
        {diff.split("\n").map((l, i) => <div key={i} className={diffLineClass(l)}>{l || " "}</div>)}
      </pre>
    </div>
  );
}
```

- [ ] **Step 2: Run and verify diffs**

Run: `npm run tauri dev`
Expected: Diffs tab lists changed files for a git project and shows a colorized unified diff; selecting a file filters to it; a non-git project shows "Not a git repository."

- [ ] **Step 3: Commit**

```bash
git add src/components/DiffView.tsx
git commit -m "feat(ui): git diff view"
```

---

## Task 20: History view + resume

**Files:**
- Create: `src/components/HistoryView.tsx`

- [ ] **Step 1: Write `HistoryView.tsx`**

Create `src/components/HistoryView.tsx`:
```tsx
import { useEffect, useState } from "react";
import { api, TranscriptSession, TranscriptEvent } from "../api";
import { useHelm } from "../store";

export function HistoryView({ projectId }: { projectId: string }) {
  const [sessions, setSessions] = useState<TranscriptSession[]>([]);
  const [openId, setOpenId] = useState<string | undefined>();
  const [events, setEvents] = useState<TranscriptEvent[]>([]);
  const { setSession } = useHelm();

  useEffect(() => { api.listHistory(projectId).then(setSessions); }, [projectId]);
  useEffect(() => { if (openId) api.readConversation(projectId, openId).then(setEvents); }, [projectId, openId]);

  async function resume(id: string) {
    const res = await api.resumeSession(projectId, id, 80, 24);
    setSession(projectId, res.session_id);
  }

  return (
    <div className="flex h-full">
      <div className="w-72 border-r border-white/10 overflow-y-auto">
        {sessions.map((s) => (
          <div key={s.id} className={`p-3 border-b border-white/5 cursor-pointer ${openId === s.id ? "bg-white/5" : ""}`}
            onClick={() => setOpenId(s.id)}>
            <div className="text-sm font-medium truncate">{s.title || s.first_prompt || s.id.slice(0, 8)}</div>
            <div className="text-[11px] text-white/40 mt-0.5">{s.message_count} msgs · {s.model ?? "?"}</div>
            <button onClick={(e) => { e.stopPropagation(); resume(s.id); }}
              className="mt-2 text-xs px-2 py-0.5 rounded bg-accent text-white">Resume</button>
          </div>
        ))}
        {sessions.length === 0 && <div className="p-3 text-white/40 text-sm">No past sessions.</div>}
      </div>
      <div className="flex-1 overflow-y-auto p-4 space-y-2">
        {events.map((e) => (
          <div key={e.id} className="rounded border border-white/10 p-2">
            <div className="text-[11px] uppercase text-white/40">{e.kind}</div>
            {e.blocks.map((b, i) => "text" in b
              ? <p key={i} className="text-sm whitespace-pre-wrap">{b.text}</p>
              : <pre key={i} className="text-xs text-white/60">{"name" in b ? b.name : ""}</pre>)}
          </div>
        ))}
      </div>
    </div>
  );
}
```

- [ ] **Step 2: Run and verify history + resume**

Run: `npm run tauri dev`
Expected: History lists past transcripts (newest first) with title/model/msg counts; clicking shows the read-only conversation; Resume spawns `claude --resume <id>` and switches the live session.

- [ ] **Step 3: Commit**

```bash
git add src/components/HistoryView.tsx
git commit -m "feat(ui): history list with resume"
```

---

## Task 21: Settings (runtimes + claude path)

**Files:**
- Create: `src/components/SettingsView.tsx`
- Modify: `src/App.tsx` (add a Settings toggle)

- [ ] **Step 1: Write `SettingsView.tsx`**

Create `src/components/SettingsView.tsx`:
```tsx
import { useEffect, useState } from "react";
import { api, DetectedRuntimes } from "../api";

export function SettingsView({ onClose }: { onClose: () => void }) {
  const [rt, setRt] = useState<DetectedRuntimes | null>(null);
  useEffect(() => { api.detectRuntimes().then(setRt); }, []);

  return (
    <div className="fixed inset-0 bg-black/50 flex items-center justify-center" onClick={onClose}>
      <div className="bg-[#1c1925] p-5 rounded-xl w-[28rem] space-y-4" onClick={(e) => e.stopPropagation()}>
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
        <div className="flex justify-end">
          <button className="px-3 py-1 rounded bg-accent text-white" onClick={onClose}>Done</button>
        </div>
      </div>
    </div>
  );
}
```

- [ ] **Step 2: Add a Settings button to `App.tsx`**

In `src/App.tsx`, add to the imports and state:
```tsx
import { SettingsView } from "./components/SettingsView";
```
Add `const [settings, setSettings] = useState(false);` and render a gear button in the sidebar header by passing an `onSettings` prop, or add a floating button:
```tsx
<button onClick={() => setSettings(true)} className="fixed bottom-3 left-3 text-xs px-2 py-1 rounded bg-white/10">Settings</button>
{settings && <SettingsView onClose={() => setSettings(false)} />}
```

- [ ] **Step 3: Run and verify runtime detection UI**

Run: `npm run tauri dev`
Expected: Settings shows Native availability + each WSL distro and its transcript root, with a working Re-detect.

- [ ] **Step 4: Commit**

```bash
git add src/components/SettingsView.tsx src/App.tsx
git commit -m "feat(ui): settings with runtime detection"
```

---

## Task 22: Phase 1 verification + Windows bundle

**Files:**
- Modify: `src-tauri/tauri.conf.json` (product name, identifier)

- [ ] **Step 1: Set product metadata**

In `src-tauri/tauri.conf.json` set `"productName": "Helm"` and `"identifier": "dev.helm.windows"`, and confirm `"frontendDist": "../dist"` and `"devUrl"` match the Vite port.

- [ ] **Step 2: Full core test pass (macOS)**

Run: `cargo test --workspace --locked`
Expected: all `helm-core` tests and the app-crate unit tests (`runtime_probe`, `pty_host`) PASS.

- [ ] **Step 3: Manual end-to-end smoke (macOS dev, native runtime)**

Run: `npm run tauri dev`, then exercise: create Space → add this repo as a Project → New Session with prompt "say hi" → confirm terminal shows Claude, Conversation tails, Diffs render, History lists the session and Resume works.
Expected: all five behaviors work. Record any failure as a bug task before proceeding.

- [ ] **Step 4: Windows bundle via CI**

Push the branch and confirm the `app-windows` CI job is green (`cargo test -p helm-core` + `npm run tauri build --no-bundle`). Then locally on a Windows machine (or by enabling bundling in CI) run:
```bash
npm run tauri build
```
Expected: produces `src-tauri/target/release/bundle/msi/*.msi` and `.../nsis/*.exe`. Install and smoke-test native + WSL sessions on Windows, including the encoding-verification checklist item from Task 3.

- [ ] **Step 5: Commit + tag Phase 1**

```bash
git add src-tauri/tauri.conf.json
git commit -m "chore: phase 1 product metadata and bundle config"
git tag phase-1-core-desktop
```

---

## Phase 1 Done — Definition

- `cargo test --workspace` green on macOS CI; `app-windows` job green.
- Manual smoke (macOS native runtime) passes all five core behaviors.
- A Windows MSI/NSIS installs and runs; native + WSL sessions both launch, tail transcripts, and show diffs/history.
- Folder-encoding rule verified against a real `claude` run on Windows (native + WSL).

**Deferred to later plans:** Usage view + knowledge graph (Phase 2); remote phone-control server, ngrok, Web Push, QR pairing, hook bridge (Phase 3).
