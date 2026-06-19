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
