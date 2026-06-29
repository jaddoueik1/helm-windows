use helm_core::file_models::{FileEntry, FileOpResult, FileReadResult};
use helm_core::model::ClaudeRuntime;
use std::process::Command;

pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Join `rel` onto `root` and confirm the result stays inside `root` by a purely
/// lexical check that works for native and WSL paths alike. Rejects absolute paths,
/// drive letters, and any `..` traversal. Returns the joined path in the root's own
/// separator style, or None if `rel` would escape.
pub fn resolve_in_root(root: &str, rel: &str) -> Option<String> {
    if rel.contains(':') {
        return None; // Windows drive / ADS
    }
    if rel.starts_with('/') || rel.starts_with('\\') {
        return None; // absolute path — the API speaks project-relative paths only
    }
    let windows_root = matches!(root.as_bytes().get(1), Some(b':')) || (root.contains('\\') && !root.contains('/'));
    let base = root.trim_end_matches(['/', '\\']).to_string();
    let mut parts: Vec<&str> = Vec::new();
    for seg in rel.split(|c| c == '/' || c == '\\') {
        match seg {
            "" | "." => continue,
            ".." => return None,
            s => parts.push(s),
        }
    }
    if parts.is_empty() {
        return Some(base);
    }
    let sep = if windows_root { "\\" } else { "/" };
    Some(format!("{}{}{}", base, sep, parts.join(sep)))
}

/// Defense-in-depth for NATIVE paths: canonicalize the deepest existing ancestor of
/// `joined` and confirm it resolves inside the canonicalized `root` — catching symlinks
/// that escape the project. (WSL-resident paths skip this; they rely on the lexical guard.)
fn native_contained(root: &str, joined: &str) -> bool {
    use std::path::Path;
    let Ok(root_canon) = std::fs::canonicalize(root) else { return false; };
    let mut p = Path::new(joined);
    let existing = loop {
        if p.exists() {
            break Some(p.to_path_buf());
        }
        match p.parent() {
            Some(par) if !par.as_os_str().is_empty() => p = par,
            _ => break None,
        }
    };
    match existing.and_then(|a| std::fs::canonicalize(a).ok()) {
        Some(c) => c.starts_with(&root_canon),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp_root() -> String {
        let dir = std::env::temp_dir().join(format!("helm-fs-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir.to_string_lossy().to_string()
    }

    #[test]
    fn resolve_in_root_contains_paths() {
        let root = "/Users/x/proj";
        assert_eq!(resolve_in_root(root, ""), Some("/Users/x/proj".to_string()));
        assert_eq!(resolve_in_root(root, "src/main.rs"), Some("/Users/x/proj/src/main.rs".to_string()));
        assert_eq!(resolve_in_root(root, "./a/./b"), Some("/Users/x/proj/a/b".to_string()));
        // escapes / absolutes / drive letters are rejected
        assert_eq!(resolve_in_root(root, "../etc/passwd"), None);
        assert_eq!(resolve_in_root(root, "a/../../b"), None);
        assert_eq!(resolve_in_root(root, "/etc/passwd"), None);
        assert_eq!(resolve_in_root(root, "C:\\Windows"), None);
    }

    #[test]
    fn native_contained_blocks_symlink_escape() {
        let root = tmp_root();
        let outside = tmp_root();
        fs::write(format!("{}/secret.txt", outside), "x").unwrap();
        // a symlink inside root pointing outside
        let link = format!("{}/link", root);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        // direct child is fine
        assert!(native_contained(&root, &format!("{}/ok.txt", root)));
        // following the symlink escapes root
        #[cfg(unix)]
        assert!(!native_contained(&root, &format!("{}/link/secret.txt", link)));
        fs::remove_dir_all(&root).ok();
        fs::remove_dir_all(&outside).ok();
    }
}
