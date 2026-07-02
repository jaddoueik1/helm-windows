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
    let project = Project { id: Uuid::new_v4(), name, path: path.to_string(), runtime, added_at: "0".into(), description: None };
    store.lock().add_project(space_id, project)
}
