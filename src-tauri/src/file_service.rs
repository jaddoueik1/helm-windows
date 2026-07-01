use helm_core::file_models::{FileBytesResult, FileEntry, FileFormatResult, FileListResult, FileOpResult, FileReadResult, SearchMatch, SearchResult};
use helm_core::model::ClaudeRuntime;
use std::process::Command;

pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_VIEW_BYTES: u64 = 10 * 1024 * 1024;
pub const MAX_LIST: usize = 20_000;
pub const MAX_MATCHES: usize = 1000;
const EXCLUDE_DIRS: &[&str] = &[".git", "node_modules", "target", "build", "dist", ".build"];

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
    FileOpResult { ok: false, mtime: 0, trashed: false, stderr: msg.to_string() }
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
    let (bytes, mtime, read_only) = if let Some(distro) = wsl_distro(&joined, rt) {
        if !wsl_contained(distro, root, &joined) { return read_err("path escapes project root"); }
        let size = wsl_run(distro, &["stat", "-c", "%s", "--", &joined], None)
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().unwrap_or(0))
            .unwrap_or(0);
        if size > MAX_VIEW_BYTES {
            return FileReadResult { too_large: true, ..Default::default() };
        }
        let read_only = size > MAX_FILE_BYTES;
        let Some(o) = wsl_run(distro, &["cat", "--", &joined], None) else { return read_err("cannot read file"); };
        if !o.status.success() { return read_err(&String::from_utf8_lossy(&o.stderr)); }
        let mt = wsl_run(distro, &["stat", "-c", "%Y", "--", &joined], None)
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<i64>().unwrap_or(0))
            .unwrap_or(0);
        (o.stdout, mt, read_only)
    } else {
        if !native_contained(root, &joined) { return read_err("path escapes project root"); }
        let Ok(meta) = std::fs::metadata(&joined) else { return read_err("cannot stat file"); };
        if meta.len() > MAX_VIEW_BYTES {
            return FileReadResult { too_large: true, ..Default::default() };
        }
        let read_only = meta.len() > MAX_FILE_BYTES;
        let Ok(b) = std::fs::read(&joined) else { return read_err("cannot read file"); };
        (b, native_mtime(&joined), read_only)
    };
    if bytes.contains(&0) {
        return FileReadResult { binary: true, ..Default::default() };
    }
    match String::from_utf8(bytes) {
        Ok(content) => FileReadResult { ok: true, content, mtime, read_only, ..Default::default() },
        Err(_) => FileReadResult { binary: true, ..Default::default() },
    }
}

fn mime_for(path: &str) -> String {
    let ext = path.rsplit('.').next().unwrap_or("").to_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        _ => "application/octet-stream",
    }
    .to_string()
}

pub fn read_bytes(root: &str, rel: &str, rt: &ClaudeRuntime) -> FileBytesResult {
    let err = |m: &str| FileBytesResult { stderr: m.to_string(), ..Default::default() };
    let Some(joined) = resolve_in_root(root, rel) else { return err("path escapes project root"); };
    let bytes: Vec<u8> = if let Some(distro) = wsl_distro(&joined, rt) {
        if !wsl_contained(distro, root, &joined) { return err("path escapes project root"); }
        let size = wsl_run(distro, &["stat", "-c", "%s", "--", &joined], None)
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().unwrap_or(0)).unwrap_or(0);
        if size > MAX_VIEW_BYTES { return FileBytesResult { too_large: true, ..Default::default() }; }
        let Some(o) = wsl_run(distro, &["cat", "--", &joined], None) else { return err("cannot read file"); };
        if !o.status.success() { return err(&String::from_utf8_lossy(&o.stderr)); }
        o.stdout
    } else {
        if !native_contained(root, &joined) { return err("path escapes project root"); }
        let Ok(meta) = std::fs::metadata(&joined) else { return err("cannot stat file"); };
        if meta.len() > MAX_VIEW_BYTES { return FileBytesResult { too_large: true, ..Default::default() }; }
        let Ok(b) = std::fs::read(&joined) else { return err("cannot read file"); };
        b
    };
    use base64::Engine;
    FileBytesResult {
        ok: true,
        base64: base64::engine::general_purpose::STANDARD.encode(&bytes),
        mime: mime_for(rel),
        too_large: false,
        stderr: String::new(),
    }
}

fn cap_list(mut paths: Vec<String>) -> FileListResult {
    let truncated = paths.len() > MAX_LIST;
    paths.truncate(MAX_LIST);
    FileListResult { paths, truncated }
}

/// `git ls-files` (cached + untracked, honoring .gitignore) for a native root, or None if not a git repo.
/// `-z` (NUL-delimited) keeps special/non-ASCII filenames verbatim instead of octal-quoted.
fn git_ls_files_native(root: &str) -> Option<Vec<String>> {
    let o = Command::new("git")
        .args(["-C", root, "ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .output().ok()?;
    if o.status.success() {
        Some(o.stdout.split(|&b| b == 0).filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).to_string()).collect())
    } else {
        None // not a git repo / git unavailable → caller falls back to the walk
    }
}

/// Bounded recursive walk of a native root, excluding heavy dirs; relative paths.
fn walk_native(root: &str, max: usize) -> (Vec<String>, bool) {
    let mut out: Vec<String> = Vec::new();
    let mut truncated = false;
    let mut stack: Vec<(std::path::PathBuf, String)> = vec![(std::path::PathBuf::from(root), String::new())];
    while let Some((dir, rel)) = stack.pop() {
        if out.len() >= max { truncated = true; break; }
        let Ok(rd) = std::fs::read_dir(&dir) else { continue; };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let child_rel = if rel.is_empty() { name.clone() } else { format!("{}/{}", rel, name) };
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if is_dir {
                if !EXCLUDE_DIRS.contains(&name.as_str()) { stack.push((e.path(), child_rel)); }
            } else if out.len() < max {
                out.push(child_rel);
            } else {
                truncated = true;
            }
        }
    }
    (out, truncated)
}

pub fn list_all(root: &str, rt: &ClaudeRuntime) -> FileListResult {
    if let Some(distro) = wsl_distro(root, rt) {
        // git ls-files inside the distro (honors .gitignore); `-z` keeps special filenames verbatim.
        if let Some(o) = wsl_run(distro, &["git", "-C", root, "ls-files", "-z", "--cached", "--others", "--exclude-standard"], None) {
            if o.status.success() {
                let paths: Vec<String> = o.stdout.split(|&b| b == 0).filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).to_string()).collect();
                return cap_list(paths);
            }
        }
        // fallback: `find` for files, strip the root prefix, drop excluded dirs
        let Some(o) = wsl_run(distro, &["find", root, "-type", "f"], None) else { return FileListResult::default(); };
        let prefix = format!("{}/", root.trim_end_matches('/'));
        let paths: Vec<String> = String::from_utf8_lossy(&o.stdout).lines()
            .filter_map(|p| p.strip_prefix(&prefix).map(String::from))
            .filter(|rel| !rel.split('/').any(|seg| EXCLUDE_DIRS.contains(&seg)))
            .collect();
        cap_list(paths)
    } else {
        if let Some(paths) = git_ls_files_native(root) {
            return cap_list(paths);
        }
        let (paths, truncated) = walk_native(root, MAX_LIST);
        FileListResult { paths, truncated }
    }
}

/// Parse `path:line:text` grep-style output into capped matches; strip `strip_prefix` from paths.
fn parse_grep(out: &str, strip_prefix: &str) -> SearchResult {
    let mut matches: Vec<SearchMatch> = Vec::new();
    let mut truncated = false;
    for line in out.lines() {
        if matches.len() >= MAX_MATCHES { truncated = true; break; }
        let mut it = line.splitn(3, ':');
        let (Some(p), Some(l), Some(t)) = (it.next(), it.next(), it.next()) else { continue; };
        let Ok(ln) = l.parse::<u32>() else { continue; };
        let rel = p.strip_prefix(strip_prefix).unwrap_or(p).to_string();
        matches.push(SearchMatch { path: rel, line: ln, text: t.to_string() });
    }
    SearchResult { matches, truncated }
}

/// Run a grep-style tool natively; Some(result) if it ran (exit 0 = matches, 1 = none),
/// None if the tool is missing (spawn failed) or errored (so the caller tries the next tool).
fn run_native_grep(args: &[String], strip_prefix: &str) -> Option<SearchResult> {
    let o = Command::new(&args[0]).args(&args[1..]).output().ok()?;
    match o.status.code() {
        Some(0) | Some(1) => Some(parse_grep(&String::from_utf8_lossy(&o.stdout), strip_prefix)),
        _ => None,
    }
}

fn rg_args(query: &str, regex: bool, ci: bool, target: &str) -> Vec<String> {
    let mut a: Vec<String> = vec!["rg".into(), "--line-number".into(), "--no-heading".into(), "--color".into(), "never".into()];
    if !regex { a.push("-F".into()); }
    if ci { a.push("-i".into()); }
    a.push("-e".into()); a.push(query.into());
    a.push("--".into()); a.push(target.into());
    a
}

fn git_grep_args(query: &str, regex: bool, ci: bool, root: &str) -> Vec<String> {
    let mut a: Vec<String> = vec!["git".into(), "-C".into(), root.into(), "grep".into(), "-n".into(), "-I".into()];
    if !regex { a.push("-F".into()); }
    if ci { a.push("-i".into()); }
    a.push("-e".into()); a.push(query.into());
    a
}

/// Built-in literal search: walk (excludes + cap), skip binary, match lines (case-insensitive optional).
pub fn builtin_search(root: &str, query: &str, ci: bool) -> SearchResult {
    let (files, _) = walk_native(root, MAX_LIST);
    let needle = if ci { query.to_lowercase() } else { query.to_string() };
    let mut matches: Vec<SearchMatch> = Vec::new();
    let mut truncated = false;
    'outer: for rel in files {
        let Some(joined) = resolve_in_root(root, &rel) else { continue; };
        let Ok(bytes) = std::fs::read(&joined) else { continue; };
        if bytes.contains(&0) { continue; } // binary
        let Ok(content) = String::from_utf8(bytes) else { continue; };
        for (i, line) in content.lines().enumerate() {
            let hay = if ci { line.to_lowercase() } else { line.to_string() };
            if hay.contains(&needle) {
                if matches.len() >= MAX_MATCHES { truncated = true; break 'outer; }
                matches.push(SearchMatch { path: rel.clone(), line: (i + 1) as u32, text: line.to_string() });
            }
        }
    }
    SearchResult { matches, truncated }
}

pub fn search(root: &str, query: &str, regex: bool, ci: bool, rt: &ClaudeRuntime) -> SearchResult {
    if query.is_empty() { return SearchResult::default(); }
    let prefix = format!("{}/", root.trim_end_matches('/'));
    if let Some(distro) = wsl_distro(root, rt) {
        // ripgrep → git grep → grep -rn (first that runs), via the distro.
        let mut grep: Vec<String> = vec!["grep".into(), "-rnI".into()];
        if !regex { grep.push("-F".into()); }
        if ci { grep.push("-i".into()); }
        grep.push("-e".into()); grep.push(query.into());
        grep.push("--".into()); grep.push(root.into());
        let candidates = vec![rg_args(query, regex, ci, root), git_grep_args(query, regex, ci, root), grep];
        for args in &candidates {
            let argrefs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
            if let Some(o) = wsl_run(distro, &argrefs, None) {
                match o.status.code() {
                    Some(0) | Some(1) => {
                        // git grep paths are repo-relative (no prefix); rg/grep are absolute.
                        let strip = if args.get(0).map(|s| s.as_str()) == Some("git") { "" } else { prefix.as_str() };
                        return parse_grep(&String::from_utf8_lossy(&o.stdout), strip);
                    }
                    _ => {}
                }
            }
        }
        return SearchResult::default();
    }
    // native: ripgrep (abs paths), then git grep (repo-relative), then built-in literal.
    if let Some(r) = run_native_grep(&rg_args(query, regex, ci, root), &prefix) { return r; }
    if let Some(r) = run_native_grep(&git_grep_args(query, regex, ci, root), "") { return r; }
    builtin_search(root, query, ci)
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
                FileOpResult { ok: true, mtime: mt, trashed: false, stderr: String::new() }
            }
            Some(o) => op_err(&String::from_utf8_lossy(&o.stderr)),
            None => op_err("cannot write file"),
        }
    } else {
        if !native_contained(root, &joined) { return op_err("path escapes project root"); }
        if let Some(parent) = std::path::Path::new(&joined).parent() { let _ = std::fs::create_dir_all(parent); }
        match std::fs::write(&joined, content) {
            Ok(_) => FileOpResult { ok: true, mtime: native_mtime(&joined), trashed: false, stderr: String::new() },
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
            Some(o) if o.status.success() => FileOpResult { ok: true, mtime: 0, trashed: false, stderr: String::new() },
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
        Ok(_) => FileOpResult { ok: true, mtime: 0, trashed: false, stderr: String::new() },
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
            Some(o) if o.status.success() => FileOpResult { ok: true, mtime: 0, trashed: false, stderr: String::new() },
            Some(o) => op_err(&String::from_utf8_lossy(&o.stderr)),
            None => op_err("cannot rename"),
        };
    }
    if !native_contained(root, &from) || !native_contained(root, &to) { return op_err("path escapes project root"); }
    match std::fs::rename(&from, &to) {
        Ok(_) => FileOpResult { ok: true, mtime: 0, trashed: false, stderr: String::new() },
        Err(e) => op_err(&e.to_string()),
    }
}

pub fn delete(root: &str, rel: &str, rt: &ClaudeRuntime) -> FileOpResult {
    let Some(joined) = resolve_in_root(root, rel) else { return op_err("path escapes project root"); };
    // Never allow deleting the project root itself.
    if resolve_in_root(root, rel) == resolve_in_root(root, "") { return op_err("refusing to delete project root"); }
    if let Some(distro) = wsl_distro(&joined, rt) {
        if !wsl_contained(distro, root, &joined) { return op_err("path escapes project root"); }
        // No Recycle Bin inside WSL — hard delete.
        return match wsl_run(distro, &["rm", "-rf", "--", &joined], None) {
            Some(o) if o.status.success() => FileOpResult { ok: true, mtime: 0, trashed: false, stderr: String::new() },
            Some(o) => op_err(&String::from_utf8_lossy(&o.stderr)),
            None => op_err("cannot delete"),
        };
    }
    if !native_contained(root, &joined) { return op_err("path escapes project root"); }
    // Native (Windows Recycle Bin / macOS Trash): recoverable delete.
    match trash::delete(&joined) {
        Ok(_) => FileOpResult { ok: true, mtime: 0, trashed: true, stderr: String::new() },
        Err(e) => op_err(&format!("could not move to Trash: {e}")),
    }
}

/// Lower-cased extension of a relative path, or "" if none.
fn ext_of(rel: &str) -> String {
    std::path::Path::new(rel).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Built-in extension → formatter argv allowlist (program first). `abs` is the sandbox-validated
/// absolute path, used only as a filename hint where the formatter needs it for config/parser inference.
/// Returns None for unknown extensions (the caller keeps the original text).
fn formatter_argv(ext: &str, abs: &str) -> Option<Vec<String>> {
    let owned = |parts: &[&str]| -> Option<Vec<String>> { Some(parts.iter().map(|s| s.to_string()).collect()) };
    match ext {
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "json" | "css" | "scss" | "less"
        | "html" | "vue" | "md" | "markdown" | "yaml" | "yml" =>
            Some(vec!["prettier".to_string(), "--stdin-filepath".to_string(), abs.to_string()]),
        "py" => owned(&["black", "-q", "-"]),
        "rs" => owned(&["rustfmt", "--emit", "stdout"]),
        "go" => owned(&["gofmt"]),
        "c" | "cc" | "cpp" | "cxx" | "h" | "hpp" | "hh" =>
            Some(vec!["clang-format".to_string(), format!("--assume-filename={abs}")]),
        _ => None,
    }
}

fn fmt_err(msg: &str) -> FileFormatResult {
    FileFormatResult { ok: false, formatted: String::new(), stderr: msg.to_string() }
}

/// Run a native filter command feeding `stdin` and capturing stdout/stderr.
/// Returns None if the program could not be spawned (formatter not installed).
/// stdin is written on a background thread so a large buffer can't deadlock against stdout.
fn run_filter(argv: &[String], stdin: &[u8], cwd: &str, extra_bin: &str) -> Option<std::process::Output> {
    use std::io::Write;
    use std::process::Stdio;
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]).current_dir(cwd)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Ok(path) = std::env::var("PATH") {
        let sep = if cfg!(windows) { ";" } else { ":" };
        cmd.env("PATH", format!("{extra_bin}{sep}{path}"));
    }
    let mut child = cmd.spawn().ok()?;
    let mut si = child.stdin.take()?;
    let buf = stdin.to_vec();
    let writer = std::thread::spawn(move || { let _ = si.write_all(&buf); });
    let out = child.wait_with_output().ok()?;
    let _ = writer.join();
    Some(out)
}

/// Run a filter inside a WSL distro, feeding `stdin` and capturing stdout (unlike `wsl_run`,
/// which nulls stdout). stdin is written on a background thread to avoid a pipe deadlock.
fn wsl_filter(distro: &str, args: &[&str], stdin: &[u8]) -> Option<std::process::Output> {
    use std::io::Write;
    use std::process::Stdio;
    let mut cmd = Command::new("wsl");
    cmd.args(["-d", distro, "--"]).args(args)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().ok()?;
    let mut si = child.stdin.take()?;
    let buf = stdin.to_vec();
    let writer = std::thread::spawn(move || { let _ = si.write_all(&buf); });
    let out = child.wait_with_output().ok()?;
    let _ = writer.join();
    Some(out)
}

/// Format `content` with the language's formatter (chosen from the extension allowlist), feeding the
/// buffer on stdin and returning the formatted text. Never reads or writes the file on disk; the
/// sandbox-validated path is passed only as the formatter's filename hint where it needs one.
pub fn format(root: &str, rel: &str, content: &str, rt: &ClaudeRuntime) -> FileFormatResult {
    let Some(joined) = resolve_in_root(root, rel) else { return fmt_err("path escapes project root"); };
    if content.len() > MAX_FILE_BYTES as usize { return fmt_err("file too large to format"); }
    let ext = ext_of(rel);
    let Some(argv) = formatter_argv(&ext, &joined) else {
        return fmt_err(&format!("no formatter for .{ext}"));
    };
    let take_output = |o: std::process::Output, content: &str| -> FileFormatResult {
        // Guard against a formatter that exits 0 but emits nothing on non-empty input (would blank the file).
        if o.status.success() && (!o.stdout.is_empty() || content.is_empty()) {
            FileFormatResult { ok: true, formatted: String::from_utf8_lossy(&o.stdout).to_string(), stderr: String::new() }
        } else {
            let err = String::from_utf8_lossy(&o.stderr).to_string();
            fmt_err(if err.is_empty() { "formatter failed" } else { &err })
        }
    };
    if let Some(distro) = wsl_distro(&joined, rt) {
        if !wsl_contained(distro, root, &joined) { return fmt_err("path escapes project root"); }
        let refs: Vec<&str> = argv.iter().map(|s| s.as_str()).collect();
        match wsl_filter(distro, &refs, content.as_bytes()) {
            Some(o) => take_output(o, content),
            None => fmt_err("formatter not available"),
        }
    } else {
        if !native_contained(root, &joined) { return fmt_err("path escapes project root"); }
        let extra_bin = format!("{root}/node_modules/.bin");
        match run_filter(&argv, content.as_bytes(), root, &extra_bin) {
            Some(o) => take_output(o, content),
            None => fmt_err("formatter not available"),
        }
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
        // Over the view cap (10 MiB) → too_large; between edit cap and view cap → read_only (tested separately)
        fs::write(format!("{}/big", root), vec![b'a'; (MAX_VIEW_BYTES + 1) as usize]).unwrap();
        let big = read_file(&root, "big", &rt);
        assert!(big.too_large && !big.ok && big.content.is_empty());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn list_all_walks_and_excludes() {
        let root = tmp_root();
        let rt = ClaudeRuntime::Native;
        fs::create_dir_all(format!("{}/src", root)).unwrap();
        fs::create_dir_all(format!("{}/node_modules/pkg", root)).unwrap();
        fs::write(format!("{}/src/main.rs", root), "x").unwrap();
        fs::write(format!("{}/README.md", root), "x").unwrap();
        fs::write(format!("{}/node_modules/pkg/index.js", root), "x").unwrap();
        // (tmp_root is not a git repo, so this exercises the built-in walk fallback)
        let r = list_all(&root, &rt);
        assert!(r.paths.contains(&"src/main.rs".to_string()));
        assert!(r.paths.contains(&"README.md".to_string()));
        assert!(!r.paths.iter().any(|p| p.contains("node_modules")));
        assert!(!r.truncated);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn list_all_does_not_follow_symlinked_dirs() {
        let root = tmp_root();
        let rt = ClaudeRuntime::Native;
        fs::create_dir_all(format!("{}/a", root)).unwrap();
        fs::write(format!("{}/a/f.txt", root), "x").unwrap();
        // self-referential symlink: a/loop -> a. If followed, the walk recurses/duplicates.
        #[cfg(unix)]
        std::os::unix::fs::symlink(format!("{}/a", root), format!("{}/a/loop", root)).unwrap();
        let r = list_all(&root, &rt);
        assert!(r.paths.contains(&"a/f.txt".to_string()));
        // a symlinked dir is treated as a non-dir → not descended into.
        assert!(!r.paths.iter().any(|p| p.contains("loop/loop")));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn list_all_git_preserves_unicode_filenames() {
        let root = tmp_root();
        let rt = ClaudeRuntime::Native;
        let git = |args: &[&str]| Command::new("git").args(["-C", &root]).args(args).output();
        if git(&["init"]).map(|o| o.status.success()).unwrap_or(false) {
            let _ = git(&["config", "user.email", "t@example.com"]);
            let _ = git(&["config", "user.name", "Test"]);
            fs::write(format!("{}/café.txt", root), "x").unwrap();
            let _ = git(&["add", "-A"]);
            let r = list_all(&root, &rt);
            assert!(r.paths.contains(&"café.txt".to_string()), "paths = {:?}", r.paths);
        }
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn read_marks_large_files_read_only() {
        let root = tmp_root();
        let rt = ClaudeRuntime::Native;
        // 3 MiB: over the 2 MiB edit cap, under the 10 MiB view cap → read-only, content returned
        fs::write(format!("{}/big.txt", root), vec![b'a'; 3 * 1024 * 1024]).unwrap();
        let r = read_file(&root, "big.txt", &rt);
        assert!(r.ok && r.read_only && !r.too_large);
        assert_eq!(r.content.len(), 3 * 1024 * 1024);
        // over the view cap → too_large, no content
        fs::write(format!("{}/huge.txt", root), vec![b'a'; (MAX_VIEW_BYTES + 1) as usize]).unwrap();
        let h = read_file(&root, "huge.txt", &rt);
        assert!(h.too_large && !h.ok && h.content.is_empty());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn read_bytes_returns_base64_and_caps() {
        let root = tmp_root();
        let rt = ClaudeRuntime::Native;
        fs::write(format!("{}/p.png", root), [0u8, 1, 2, 3]).unwrap();
        let r = read_bytes(&root, "p.png", &rt);
        assert!(r.ok && !r.too_large);
        assert_eq!(r.mime, "image/png");
        use base64::Engine;
        assert_eq!(base64::engine::general_purpose::STANDARD.decode(&r.base64).unwrap(), vec![0u8, 1, 2, 3]);
        // escape blocked
        assert!(!read_bytes(&root, "../escape", &rt).ok);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn builtin_search_finds_literal_matches() {
        let root = tmp_root();
        fs::write(format!("{}/a.txt", root), "hello world\nsecond HELLO line\n").unwrap();
        fs::write(format!("{}/bin", root), [0u8, b'h', b'e']).unwrap(); // binary, skipped
        // case-sensitive: only the first line
        let r = builtin_search(root.as_str(), "hello", false);
        assert_eq!(r.matches.len(), 1);
        assert_eq!(r.matches[0].path, "a.txt");
        assert_eq!(r.matches[0].line, 1);
        assert!(r.matches[0].text.contains("hello world"));
        // case-insensitive: both lines
        let ci = builtin_search(root.as_str(), "hello", true);
        assert_eq!(ci.matches.len(), 2);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn search_finds_matches_end_to_end() {
        let root = tmp_root();
        let rt = ClaudeRuntime::Native;
        fs::write(format!("{}/x.txt", root), "needle here\n").unwrap();
        // exercises whichever tool is available (ripgrep / git grep / built-in)
        let r = search(&root, "needle", false, false, &rt);
        assert!(r.matches.iter().any(|m| m.path == "x.txt" && m.line == 1 && m.text.contains("needle")));
        // empty query → no matches
        assert!(search(&root, "", false, false, &rt).matches.is_empty());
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

    #[test]
    fn formatter_argv_allowlist() {
        assert_eq!(formatter_argv("js", "/p/a.js"), Some(vec!["prettier".to_string(), "--stdin-filepath".to_string(), "/p/a.js".to_string()]));
        assert_eq!(formatter_argv("ts", "/p/a.ts"), Some(vec!["prettier".to_string(), "--stdin-filepath".to_string(), "/p/a.ts".to_string()]));
        assert_eq!(formatter_argv("py", "/p/a.py"), Some(vec!["black".to_string(), "-q".to_string(), "-".to_string()]));
        assert_eq!(formatter_argv("rs", "/p/a.rs"), Some(vec!["rustfmt".to_string(), "--emit".to_string(), "stdout".to_string()]));
        assert_eq!(formatter_argv("go", "/p/a.go"), Some(vec!["gofmt".to_string()]));
        assert_eq!(formatter_argv("cpp", "/p/a.cpp"), Some(vec!["clang-format".to_string(), "--assume-filename=/p/a.cpp".to_string()]));
        // unknown / no extension → no formatter
        assert_eq!(formatter_argv("txt", "/p/a.txt"), None);
        assert_eq!(formatter_argv("", "/p/a"), None);
    }

    #[test]
    fn format_unknown_extension_is_not_ok() {
        let root = tmp_root();
        let r = format(&root, "notes.txt", "hello", &ClaudeRuntime::Native);
        assert!(!r.ok);
        assert!(r.formatted.is_empty());
        assert!(!r.stderr.is_empty());
        // escape is refused
        assert!(!format(&root, "../escape.rs", "fn x(){}", &ClaudeRuntime::Native).ok);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn format_runs_rustfmt_when_available() {
        // rustfmt ships with the Rust toolchain used to run these tests.
        if Command::new("rustfmt").arg("--version").output().map(|o| !o.status.success()).unwrap_or(true) { return; }
        let root = tmp_root();
        let r = format(&root, "a.rs", "fn  main( ){let x=1;}", &ClaudeRuntime::Native);
        assert!(r.ok, "stderr: {}", r.stderr);
        assert!(r.formatted.contains("fn main()"));
        assert_ne!(r.formatted, "fn  main( ){let x=1;}");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn delete_moves_native_file_to_trash() {
        let root = tmp_root();
        let rt = ClaudeRuntime::Native;
        let p = format!("{}/gone-{}.txt", root, uuid::Uuid::new_v4());
        let rel = std::path::Path::new(&p).file_name().unwrap().to_string_lossy().to_string();
        fs::write(&p, "bye").unwrap();
        let r = delete(&root, &rel, &rt);
        assert!(r.ok, "stderr: {}", r.stderr);
        assert!(r.trashed);
        assert!(!std::path::Path::new(&p).exists());
        // root + escape still refused
        assert!(!delete(&root, "/etc/passwd", &rt).ok);
        assert!(!delete(&root, "", &rt).ok);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn format_refuses_oversize_content() {
        let root = tmp_root();
        let big = "a".repeat(MAX_FILE_BYTES as usize + 1);
        let r = format(&root, "a.rs", &big, &ClaudeRuntime::Native);
        assert!(!r.ok);
        assert!(r.stderr.contains("too large"), "stderr: {}", r.stderr);
        fs::remove_dir_all(&root).ok();
    }
}
