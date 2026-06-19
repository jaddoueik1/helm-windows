use std::path::Path;

/// Create a directory for credential storage (0o700 on Unix).
pub fn ensure_private_dir(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir);
    }
    #[cfg(not(unix))]
    {
        let _ = std::fs::create_dir_all(dir);
    }
}

/// Write a sensitive file (VAPID key, push subscriptions, token-bearing hook
/// script) with owner-only permissions (0o600 on Unix). On Windows the parent
/// `%APPDATA%` dir is already per-user.
pub fn write_private(path: &Path, data: &[u8]) {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        match std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path) {
            Ok(mut f) => { let _ = f.write_all(data); }
            Err(_) => { let _ = std::fs::write(path, data); }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = std::fs::write(path, data);
    }
}
