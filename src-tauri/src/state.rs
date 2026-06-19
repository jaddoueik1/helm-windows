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
    pub watchers: Mutex<HashMap<String, TranscriptWatcher>>, // keyed by project id
    /// Running remote server handle (Some when remote control is enabled).
    pub remote: Mutex<Option<crate::remote_server::RemoteHandle>>,
    /// Running ngrok tunnel (Some when public exposure is enabled).
    pub tunnel: Mutex<Option<crate::ngrok::NgrokTunnel>>,
    /// Persisted Web Push subscriptions.
    pub push: Arc<crate::push::PushStore>,
}

impl AppState {
    pub fn new() -> Self {
        AppState {
            store: Arc::new(Mutex::new(WorkspaceStore::load(workspace_path()))),
            runtimes: Arc::new(Mutex::new(crate::runtime_probe::detect())),
            sessions: Arc::new(Mutex::new(HashMap::new())),
            watchers: Mutex::new(HashMap::new()),
            remote: Mutex::new(None),
            tunnel: Mutex::new(None),
            push: Arc::new(crate::push::PushStore::load()),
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
