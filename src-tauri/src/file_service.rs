use helm_core::file_models::{FileEntry, FileOpResult, FileReadResult};
use helm_core::model::ClaudeRuntime;
use std::process::Command;

pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Join `rel` onto `root` and confirm the result stays inside `root` by a purely
/// lexical check that works for native and WSL paths alike. Rejects absolute paths,
/// drive letters, and any `..` traversal. Returns the joined path in the root's own
/// separator style, or None if `rel` would escape.
pub fn resolve_in_root(root: &str, rel: &str) -> Option<String> {
    // Deliberately over-broad: rejecting any ':' blocks Windows drive letters and NTFS
    // alternate data streams, at the cost of legit Unix filenames that contain ':'.
    if rel.contains(':') {
        return None; // Windows drive / ADS
    }
    if rel.starts_with('/') || rel.starts_with('\\') {
        return None; // absolute path — the API speaks project-relative paths only
    }
    if rel.contains('\0') {
        return None; // NUL is never valid in a path; avoid truncation ambiguity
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

/// Returns the WSL distro to exec into, if this path is Linux-resident under a WSL runtime.
fn wsl_distro<'a>(path: &str, runtime: &'a ClaudeRuntime) -> Option<&'a str> {
    if let ClaudeRuntime::Wsl { distro } = runtime {
        if path.starts_with('/') && !path.starts_with("/mnt/") {
            return Some(distro);
        }
    }
    None
}

/// Run a command inside the given WSL distro, optionally feeding `stdin`.
fn wsl_run(distro: &str, args: &[&str], stdin: Option<&[u8]>) -> Option<std::process::Output> {
    use std::io::Write;
    let mut cmd = Command::new("wsl");
    cmd.args(["-d", distro, "--"]);
    cmd.args(args);
    if stdin.is_some() {
        cmd.stdin(std::process::Stdio::piped());
        cmd.stdout(std::process::Stdio::null());
    }
    let mut child = cmd.spawn().ok()?;
    if let Some(bytes) = stdin {
        child.stdin.take()?.write_all(bytes).ok()?;
    }
    child.wait_with_output().ok()
}

/// Symlink-escape guard for WSL-resident paths: resolve `joined` and `root` via the distro's
/// `realpath -m` (handles not-yet-existing targets) and confirm `joined` stays inside `root`.
fn wsl_contained(distro: &str, root: &str, joined: &str) -> bool {
    let canon = |p: &str| {
        wsl_run(distro, &["realpath", "-m", "--", p], None)
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let (Some(root_c), Some(join_c)) = (canon(root), canon(joined)) else { return false; };
    join_c == root_c || join_c.starts_with(&format!("{}/", root_c))
}

fn op_err(msg: &str) -> FileOpResult {
    FileOpResult { ok: false, mtime: 0, stderr: msg.to_string() }
}

fn read_err(msg: &str) -> FileReadResult {
    FileReadResult { ok: false, stderr: msg.to_string(), ..Default::default() }
}

/// Mtime (epoch secs) of a native path, or 0.
fn native_mtime(path: &str) -> i64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn list_dir(root: &str, rel: &str, rt: &ClaudeRuntime) -> Vec<FileEntry> {
    let Some(joined) = resolve_in_root(root, rel) else { return vec![]; };
    let rel_prefix = rel.trim_matches('/').trim_matches('\\');
    let mk_path = |name: &str| if rel_prefix.is_empty() { name.to_string() } else { format!("{}/{}", rel_prefix, name) };
    let mut out: Vec<FileEntry> = Vec::new();
    if let Some(distro) = wsl_distro(&joined, rt) {
        if !wsl_contained(distro, root, &joined) { return vec![]; }
        // `ls -1Ap` lists names (hidden too), dirs get a trailing '/'.
        let Some(o) = wsl_run(distro, &["ls", "-1Ap", "--", &joined], None) else { return vec![]; };
        for line in String::from_utf8_lossy(&o.stdout).lines() {
            if line.is_empty() { continue; }
            let is_dir = line.ends_with('/');
            let name = line.trim_end_matches('/').to_string();
            out.push(FileEntry { path: mk_path(&name), name, is_dir });
        }
    } else {
        if !native_contained(root, &joined) { return vec![]; }
        let Ok(rd) = std::fs::read_dir(&joined) else { return vec![]; };
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            out.push(FileEntry { path: mk_path(&name), name, is_dir });
        }
    }
    out.sort_by(|a, b| (b.is_dir, a.name.to_lowercase()).cmp(&(a.is_dir, b.name.to_lowercase())));
    out
}

pub fn read_file(root: &str, rel: &str, rt: &ClaudeRuntime) -> FileReadResult {
    let Some(joined) = resolve_in_root(root, rel) else { return read_err("path escapes project root"); };
    let (bytes, mtime) = if let Some(distro) = wsl_distro(&joined, rt) {
        if !wsl_contained(distro, root, &joined) { return read_err("path escapes project root"); }
        let size = wsl_run(distro, &["stat", "-c", "%s", "--", &joined], None)
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().unwrap_or(0))
            .unwrap_or(0);
        if size > MAX_FILE_BYTES {
            return FileReadResult { too_large: true, ..Default::default() };
        }
        let Some(o) = wsl_run(distro, &["cat", "--", &joined], None) else { return read_err("cannot read file"); };
        if !o.status.success() { return read_err(&String::from_utf8_lossy(&o.stderr)); }
        let mt = wsl_run(distro, &["stat", "-c", "%Y", "--", &joined], None)
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<i64>().unwrap_or(0))
            .unwrap_or(0);
        (o.stdout, mt)
    } else {
        if !native_contained(root, &joined) { return read_err("path escapes project root"); }
        let Ok(meta) = std::fs::metadata(&joined) else { return read_err("cannot stat file"); };
        if meta.len() > MAX_FILE_BYTES {
            return FileReadResult { too_large: true, ..Default::default() };
        }
        let Ok(b) = std::fs::read(&joined) else { return read_err("cannot read file"); };
        (b, native_mtime(&joined))
    };
    if bytes.contains(&0) {
        return FileReadResult { binary: true, ..Default::default() };
    }
    match String::from_utf8(bytes) {
        Ok(content) => FileReadResult { ok: true, content, mtime, ..Default::default() },
        Err(_) => FileReadResult { binary: true, ..Default::default() },
    }
}

pub fn write_file(root: &str, rel: &str, content: &str, rt: &ClaudeRuntime) -> FileOpResult {
    let Some(joined) = resolve_in_root(root, rel) else { return op_err("path escapes project root"); };
    if let Some(distro) = wsl_distro(&joined, rt) {
        if !wsl_contained(distro, root, &joined) { return op_err("path escapes project root"); }
        if let Some(parent) = std::path::Path::new(&joined).parent().map(|p| p.to_string_lossy().to_string()) {
            wsl_run(distro, &["mkdir", "-p", "--", &parent], None);
        }
        match wsl_run(distro, &["tee", "--", &joined], Some(content.as_bytes())) {
            Some(o) if o.status.success() => {
                let mt = wsl_run(distro, &["stat", "-c", "%Y", "--", &joined], None)
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<i64>().unwrap_or(0))
                    .unwrap_or(0);
                FileOpResult { ok: true, mtime: mt, stderr: String::new() }
            }
            Some(o) => op_err(&String::from_utf8_lossy(&o.stderr)),
            None => op_err("cannot write file"),
        }
    } else {
        if !native_contained(root, &joined) { return op_err("path escapes project root"); }
        if let Some(parent) = std::path::Path::new(&joined).parent() { let _ = std::fs::create_dir_all(parent); }
        match std::fs::write(&joined, content) {
            Ok(_) => FileOpResult { ok: true, mtime: native_mtime(&joined), stderr: String::new() },
            Err(e) => op_err(&e.to_string()),
        }
    }
}

pub fn create(root: &str, rel: &str, kind: &str, rt: &ClaudeRuntime) -> FileOpResult {
    let Some(joined) = resolve_in_root(root, rel) else { return op_err("path escapes project root"); };
    if let Some(distro) = wsl_distro(&joined, rt) {
        if !wsl_contained(distro, root, &joined) { return op_err("path escapes project root"); }
        let args: Vec<&str> = if kind == "dir" {
            vec!["mkdir", "-p", "--", &joined]
        } else {
            if let Some(parent) = std::path::Path::new(&joined).parent().map(|p| p.to_string_lossy().to_string()) {
                wsl_run(distro, &["mkdir", "-p", "--", &parent], None);
            }
            vec!["touch", "--", &joined]
        };
        return match wsl_run(distro, &args, None) {
            Some(o) if o.status.success() => FileOpResult { ok: true, mtime: 0, stderr: String::new() },
            Some(o) => op_err(&String::from_utf8_lossy(&o.stderr)),
            None => op_err("cannot create"),
        };
    }
    if !native_contained(root, &joined) { return op_err("path escapes project root"); }
    let res = if kind == "dir" {
        std::fs::create_dir_all(&joined)
    } else {
        if let Some(parent) = std::path::Path::new(&joined).parent() { let _ = std::fs::create_dir_all(parent); }
        std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&joined).map(|_| ())
    };
    match res {
        Ok(_) => FileOpResult { ok: true, mtime: 0, stderr: String::new() },
        Err(e) => op_err(&e.to_string()),
    }
}

pub fn rename(root: &str, from_rel: &str, to_rel: &str, rt: &ClaudeRuntime) -> FileOpResult {
    let (Some(from), Some(to)) = (resolve_in_root(root, from_rel), resolve_in_root(root, to_rel)) else {
        return op_err("path escapes project root");
    };
    if let Some(distro) = wsl_distro(&from, rt) {
        if !wsl_contained(distro, root, &from) || !wsl_contained(distro, root, &to) { return op_err("path escapes project root"); }
        return match wsl_run(distro, &["mv", "--", &from, &to], None) {
            Some(o) if o.status.success() => FileOpResult { ok: true, mtime: 0, stderr: String::new() },
            Some(o) => op_err(&String::from_utf8_lossy(&o.stderr)),
            None => op_err("cannot rename"),
        };
    }
    if !native_contained(root, &from) || !native_contained(root, &to) { return op_err("path escapes project root"); }
    match std::fs::rename(&from, &to) {
        Ok(_) => FileOpResult { ok: true, mtime: 0, stderr: String::new() },
        Err(e) => op_err(&e.to_string()),
    }
}

pub fn delete(root: &str, rel: &str, rt: &ClaudeRuntime) -> FileOpResult {
    let Some(joined) = resolve_in_root(root, rel) else { return op_err("path escapes project root"); };
    // Never allow deleting the project root itself.
    if resolve_in_root(root, rel) == resolve_in_root(root, "") { return op_err("refusing to delete project root"); }
    if let Some(distro) = wsl_distro(&joined, rt) {
        if !wsl_contained(distro, root, &joined) { return op_err("path escapes project root"); }
        return match wsl_run(distro, &["rm", "-rf", "--", &joined], None) {
            Some(o) if o.status.success() => FileOpResult { ok: true, mtime: 0, stderr: String::new() },
            Some(o) => op_err(&String::from_utf8_lossy(&o.stderr)),
            None => op_err("cannot delete"),
        };
    }
    if !native_contained(root, &joined) { return op_err("path escapes project root"); }
    let path = std::path::Path::new(&joined);
    let res = if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
    match res {
        Ok(_) => FileOpResult { ok: true, mtime: 0, stderr: String::new() },
        Err(e) => op_err(&e.to_string()),
    }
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
        assert_eq!(resolve_in_root(root, "a\0b"), None);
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

    #[test]
    fn write_read_roundtrip_and_listing() {
        let root = tmp_root();
        let rt = ClaudeRuntime::Native;
        // write then read
        let w = write_file(&root, "dir/a.txt", "hello", &rt);
        assert!(w.ok, "{}", w.stderr);
        let r = read_file(&root, "dir/a.txt", &rt);
        assert!(r.ok && !r.binary && !r.too_large);
        assert_eq!(r.content, "hello");
        assert!(r.mtime > 0);
        // listing the root shows the new dir
        let entries = list_dir(&root, "", &rt);
        assert!(entries.iter().any(|e| e.name == "dir" && e.is_dir && e.path == "dir"));
        // listing the subdir shows the file with a relative path
        let sub = list_dir(&root, "dir", &rt);
        assert!(sub.iter().any(|e| e.name == "a.txt" && !e.is_dir && e.path == "dir/a.txt"));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn read_refuses_binary_and_oversize() {
        let root = tmp_root();
        let rt = ClaudeRuntime::Native;
        fs::write(format!("{}/bin", root), [0u8, 1, 2, 3]).unwrap();
        let b = read_file(&root, "bin", &rt);
        assert!(b.binary && !b.ok && b.content.is_empty());
        fs::write(format!("{}/big", root), vec![b'a'; (MAX_FILE_BYTES + 1) as usize]).unwrap();
        let big = read_file(&root, "big", &rt);
        assert!(big.too_large && !big.ok && big.content.is_empty());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn create_rename_delete_and_escape_blocked() {
        let root = tmp_root();
        let rt = ClaudeRuntime::Native;
        assert!(create(&root, "newdir", "dir", &rt).ok);
        assert!(create(&root, "newdir/f.txt", "file", &rt).ok);
        assert!(rename(&root, "newdir/f.txt", "newdir/g.txt", &rt).ok);
        assert!(read_file(&root, "newdir/g.txt", &rt).ok);
        assert!(delete(&root, "newdir/g.txt", &rt).ok);
        assert!(!read_file(&root, "newdir/g.txt", &rt).ok);
        // escape is refused at every op
        assert!(!read_file(&root, "../escape", &rt).ok);
        assert!(!write_file(&root, "../escape", "x", &rt).ok);
        assert!(!delete(&root, "/etc/passwd", &rt).ok);
        fs::remove_dir_all(&root).ok();
    }
}
