use base64::Engine;
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use uuid::Uuid;

use helm_core::model::{ClaudeRuntime, Project, Space};
use helm_core::session::{build_new_session_args, build_resume_args, PermissionMode};
use helm_core::transcript::{parse_events, summarize, TranscriptEvent, TranscriptSession};
use helm_core::transcript_path::{encoding_path, transcript_dir};
use helm_core::git_diff::{GitStatus, GitBranch, GitCommit, GitStash, GitOpResult};

use crate::pty_host::PtyHost;
use crate::watcher::TranscriptWatcher;
use crate::state::AppState;
use crate::runtime_probe::DetectedRuntimes;
use std::collections::HashMap;
use std::sync::Arc;
use parking_lot::Mutex;
use helm_core::workspace_store::WorkspaceStore;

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
    let space = Space { id: Uuid::new_v4(), name, symbol: symbol.unwrap_or_else(|| "folder".into()), projects: vec![], description: None };
    state.store.lock().add_space(space.clone());
    space
}

#[tauri::command]
pub fn remove_space(state: State<AppState>, space_id: Uuid) {
    state.store.lock().remove_space(space_id);
}

#[tauri::command]
pub fn update_space(state: State<AppState>, space_id: Uuid, name: String, description: Option<String>) {
    state.store.lock().update_space(space_id, name, description);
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
    let project = Project { id: Uuid::new_v4(), name: display, path, runtime, added_at: now_iso(), description: None };
    if state.store.lock().add_project(space_id, project.clone()) { Some(project) } else { None }
}

#[tauri::command]
pub fn remove_project(state: State<AppState>, project_id: Uuid) {
    state.store.lock().remove_project(project_id);
    state.watchers.lock().remove(&project_id.to_string());
}

#[tauri::command]
pub fn update_project(state: State<AppState>, project_id: Uuid, name: String, description: Option<String>) {
    state.store.lock().update_project(project_id, name, description);
}

#[tauri::command]
pub fn detect_runtimes(state: State<AppState>) -> crate::runtime_probe::DetectedRuntimes {
    let detected = crate::runtime_probe::detect();
    *state.runtimes.lock() = detected.clone();
    detected
}

/// Resolve the transcript folder for a project from its runtime + detected roots.
pub(crate) fn project_transcript_dir(state: &AppState, project: &Project) -> Option<std::path::PathBuf> {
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

/// Shared references the remote server and desktop both use to start sessions.
pub(crate) struct SharedRefs {
    pub store: Arc<Mutex<WorkspaceStore>>,
    pub runtimes: Arc<Mutex<DetectedRuntimes>>,
    pub sessions: Arc<Mutex<HashMap<String, Arc<PtyHost>>>>,
}

/// Start a session for a project and register it; returns the new session id.
/// Used by both the desktop command and the remote server's `/api/session/new`.
/// (Defaults — no prompt/model/permission — since the phone only sends a project.)
pub(crate) fn start_session_core(
    app: &AppHandle,
    refs: &SharedRefs,
    project_id: Uuid,
    cols: u16,
    rows: u16,
) -> Result<String, String> {
    let project = if project_id == ASSISTANT_ID {
        assistant_project_shared(refs)
    } else {
        refs.store.lock().project(project_id).cloned().ok_or("project not found")?
    };
    let (exe, prefix, spawn_cwd) = claude_invocation_shared(&refs.runtimes, &project)
        .ok_or("claude not available for this runtime")?;
    let session_id = Uuid::new_v4().to_string();

    let mcp_config = refs.store.lock().space_of_project(project_id)
        .and_then(crate::kg_service::mcp_config_if_built)
        .map(|win| match &project.runtime {
            ClaudeRuntime::Native => win.clone(),
            ClaudeRuntime::Wsl { .. } => helm_core::path_map::windows_to_wsl(&win).unwrap_or(win),
        });

    let settings = crate::hooks::settings_if_installed().map(|win| match &project.runtime {
        ClaudeRuntime::Native => win.clone(),
        ClaudeRuntime::Wsl { .. } => helm_core::path_map::windows_to_wsl(&win).unwrap_or(win),
    });
    let core_args = build_new_session_args(&session_id, None, None, PermissionMode::Default, settings.as_deref(), mcp_config.as_deref());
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

/// Build (executable, prefix-args, spawn-cwd) for invoking claude in a project's
/// runtime. Native runs `claude.exe` in the Windows project dir; WSL runs
/// `wsl -d <distro> --cd <linux dir> -- claude`. Runtime-only (no AppState).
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

pub(crate) fn claude_invocation(state: &AppState, project: &Project) -> Option<(String, Vec<String>, String)> {
    claude_invocation_shared(&state.runtimes, project)
}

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
    Project { id: ASSISTANT_ID, name: "Oscar".into(), path: home, runtime, added_at: "0".into(), description: None }
}

/// Like `assistant_project` but from the remote server's `SharedRefs` (no full
/// `AppState`), so the phone's "Chat with Oscar" can start the session too.
pub(crate) fn assistant_project_shared(refs: &SharedRefs) -> Project {
    let home = dirs::home_dir().map(|h| h.to_string_lossy().to_string()).unwrap_or_default();
    let rts = refs.runtimes.lock();
    let runtime = if rts.native.as_ref().map(|o| o.available).unwrap_or(false) {
        ClaudeRuntime::Native
    } else if let Some(w) = rts.wsl.iter().find(|o| o.available).or_else(|| rts.wsl.first()) {
        w.runtime.clone()
    } else {
        ClaudeRuntime::Native
    };
    Project { id: ASSISTANT_ID, name: "Oscar".into(), path: home, runtime, added_at: "0".into(), description: None }
}

/// Resolve a project id to a Project, including the virtual Assistant (which is
/// not stored in the workspace).
pub(crate) fn resolve_project(state: &AppState, id: Uuid) -> Option<Project> {
    if id == ASSISTANT_ID { return Some(assistant_project(state)); }
    state.store.lock().project(id).cloned()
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
    let project = resolve_project(&state, project_id).ok_or("project not found")?;
    let (exe, prefix, spawn_cwd) = claude_invocation(&state, &project).ok_or("claude not available for this runtime")?;
    let session_id = Uuid::new_v4().to_string();

    // If the project's space has a built knowledge graph, inject its MCP config
    // (path-translated to the runtime where claude runs).
    let mcp_config = state.store.lock().space_of_project(project_id)
        .and_then(crate::kg_service::mcp_config_if_built)
        .map(|win_path| match &project.runtime {
            ClaudeRuntime::Native => win_path.clone(),
            ClaudeRuntime::Wsl { .. } => helm_core::path_map::windows_to_wsl(&win_path).unwrap_or(win_path),
        });

    // If remote hooks are installed, launch with their --settings (path-translated).
    let settings = crate::hooks::settings_if_installed().map(|win| match &project.runtime {
        ClaudeRuntime::Native => win.clone(),
        ClaudeRuntime::Wsl { .. } => helm_core::path_map::windows_to_wsl(&win).unwrap_or(win),
    });

    let core_args = build_new_session_args(
        &session_id,
        prompt.as_deref(),
        model.as_deref(),
        permission_mode.unwrap_or(PermissionMode::Default),
        settings.as_deref(),
        mcp_config.as_deref(),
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
        host.set_local_size(cols, rows);
    }
}

#[tauri::command]
pub fn read_conversation(state: State<AppState>, project_id: Uuid, session_id: String) -> Vec<TranscriptEvent> {
    let Some(project) = resolve_project(&state, project_id) else { return vec![]; };
    let Some(dir) = project_transcript_dir(&state, &project) else { return vec![]; };
    let file = dir.join(format!("{session_id}.jsonl"));
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    parse_events(&text)
}

#[tauri::command]
pub fn list_history(state: State<AppState>, project_id: Uuid) -> Vec<TranscriptSession> {
    let Some(project) = resolve_project(&state, project_id) else { return vec![]; };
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
    let project = resolve_project(&state, project_id).ok_or("project not found")?;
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
    let Some(project) = resolve_project(&state, project_id) else { return GitStatus::not_a_repository(); };
    crate::git_service::status(&project.path, &project.runtime)
}

#[tauri::command]
pub fn git_diff(state: State<AppState>, project_id: Uuid, file: Option<String>, staged: Option<bool>) -> String {
    let Some(project) = resolve_project(&state, project_id) else { return String::new(); };
    crate::git_service::diff(&project.path, &project.runtime, file.as_deref(), staged.unwrap_or(false))
}

fn no_project() -> GitOpResult {
    GitOpResult { ok: false, stdout: String::new(), stderr: "project not found".into() }
}

#[tauri::command]
pub fn git_commit_diff(state: State<AppState>, project_id: Uuid, sha: String) -> String {
    let Some(p) = resolve_project(&state, project_id) else { return String::new(); };
    crate::git_service::commit_diff(&p.path, &sha, &p.runtime)
}

#[tauri::command]
pub fn git_branches(state: State<AppState>, project_id: Uuid) -> Vec<GitBranch> {
    let Some(p) = resolve_project(&state, project_id) else { return vec![]; };
    crate::git_service::branches(&p.path, &p.runtime)
}

#[tauri::command]
pub fn git_log(state: State<AppState>, project_id: Uuid) -> Vec<GitCommit> {
    let Some(p) = resolve_project(&state, project_id) else { return vec![]; };
    crate::git_service::log(&p.path, 50, &p.runtime)
}

#[tauri::command]
pub fn git_stashes(state: State<AppState>, project_id: Uuid) -> Vec<GitStash> {
    let Some(p) = resolve_project(&state, project_id) else { return vec![]; };
    crate::git_service::stashes(&p.path, &p.runtime)
}

#[tauri::command]
pub fn git_stage(state: State<AppState>, project_id: Uuid, file: String) -> GitOpResult {
    let Some(p) = resolve_project(&state, project_id) else { return no_project(); };
    crate::git_service::stage(&p.path, &file, &p.runtime)
}

#[tauri::command]
pub fn git_unstage(state: State<AppState>, project_id: Uuid, file: String) -> GitOpResult {
    let Some(p) = resolve_project(&state, project_id) else { return no_project(); };
    crate::git_service::unstage(&p.path, &file, &p.runtime)
}

#[tauri::command]
pub fn git_stage_all(state: State<AppState>, project_id: Uuid) -> GitOpResult {
    let Some(p) = resolve_project(&state, project_id) else { return no_project(); };
    crate::git_service::stage_all(&p.path, &p.runtime)
}

#[tauri::command]
pub fn git_unstage_all(state: State<AppState>, project_id: Uuid) -> GitOpResult {
    let Some(p) = resolve_project(&state, project_id) else { return no_project(); };
    crate::git_service::unstage_all(&p.path, &p.runtime)
}

#[tauri::command]
pub fn git_commit(state: State<AppState>, project_id: Uuid, message: String) -> GitOpResult {
    let Some(p) = resolve_project(&state, project_id) else { return no_project(); };
    crate::git_service::commit(&p.path, &message, &p.runtime)
}

#[tauri::command]
pub fn git_fetch(state: State<AppState>, project_id: Uuid) -> GitOpResult {
    let Some(p) = resolve_project(&state, project_id) else { return no_project(); };
    crate::git_service::fetch(&p.path, &p.runtime)
}

#[tauri::command]
pub fn git_pull(state: State<AppState>, project_id: Uuid) -> GitOpResult {
    let Some(p) = resolve_project(&state, project_id) else { return no_project(); };
    crate::git_service::pull(&p.path, &p.runtime)
}

#[tauri::command]
pub fn git_push(state: State<AppState>, project_id: Uuid) -> GitOpResult {
    let Some(p) = resolve_project(&state, project_id) else { return no_project(); };
    crate::git_service::push(&p.path, &p.runtime)
}

#[tauri::command]
pub fn git_create_branch(state: State<AppState>, project_id: Uuid, name: String) -> GitOpResult {
    let Some(p) = resolve_project(&state, project_id) else { return no_project(); };
    crate::git_service::create_branch(&p.path, &name, &p.runtime)
}

#[tauri::command]
pub fn git_switch_branch(state: State<AppState>, project_id: Uuid, name: String) -> GitOpResult {
    let Some(p) = resolve_project(&state, project_id) else { return no_project(); };
    crate::git_service::switch_branch(&p.path, &name, &p.runtime)
}

#[tauri::command]
pub fn git_delete_branch(state: State<AppState>, project_id: Uuid, name: String) -> GitOpResult {
    let Some(p) = resolve_project(&state, project_id) else { return no_project(); };
    crate::git_service::delete_branch(&p.path, &name, &p.runtime)
}

#[tauri::command]
pub fn git_stash_save(state: State<AppState>, project_id: Uuid, message: Option<String>) -> GitOpResult {
    let Some(p) = resolve_project(&state, project_id) else { return no_project(); };
    crate::git_service::stash_save(&p.path, message.as_deref(), &p.runtime)
}

#[tauri::command]
pub fn git_stash_pop(state: State<AppState>, project_id: Uuid, index: i32) -> GitOpResult {
    let Some(p) = resolve_project(&state, project_id) else { return no_project(); };
    crate::git_service::stash_pop(&p.path, index, &p.runtime)
}

#[tauri::command]
pub fn git_stash_drop(state: State<AppState>, project_id: Uuid, index: i32) -> GitOpResult {
    let Some(p) = resolve_project(&state, project_id) else { return no_project(); };
    crate::git_service::stash_drop(&p.path, index, &p.runtime)
}

#[tauri::command]
pub fn git_discard(state: State<AppState>, project_id: Uuid, file: String, untracked: bool) -> GitOpResult {
    let Some(p) = resolve_project(&state, project_id) else { return no_project(); };
    crate::git_service::discard(&p.path, &file, untracked, &p.runtime)
}

#[tauri::command]
pub fn git_discard_all(state: State<AppState>, project_id: Uuid) -> GitOpResult {
    let Some(p) = resolve_project(&state, project_id) else { return no_project(); };
    crate::git_service::discard_all(&p.path, &p.runtime)
}

#[tauri::command]
pub fn git_init(state: State<AppState>, project_id: Uuid) -> GitOpResult {
    let Some(p) = resolve_project(&state, project_id) else { return no_project(); };
    crate::git_service::init_repo(&p.path, &p.runtime)
}

#[tauri::command]
pub fn list_superpowers(state: State<AppState>, project_id: Uuid) -> helm_core::superpowers::SuperpowersListing {
    let Some(project) = resolve_project(&state, project_id) else {
        return helm_core::superpowers::SuperpowersListing { available: false, specs: vec![], plans: vec![] };
    };
    helm_core::superpowers::list(std::path::Path::new(&project.path))
}

#[tauri::command]
pub fn read_superpowers_doc(state: State<AppState>, project_id: Uuid, rel_path: String) -> Result<String, String> {
    let project = resolve_project(&state, project_id).ok_or_else(|| "unknown project".to_string())?;
    helm_core::superpowers::read(std::path::Path::new(&project.path), &rel_path)
}
