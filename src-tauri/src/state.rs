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
