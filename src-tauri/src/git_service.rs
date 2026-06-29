use std::process::Command;
use helm_core::git_diff::{parse_status, GitStatus, parse_branches, parse_log, parse_stashes, GitBranch, GitCommit, GitOpResult, GitStash};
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

/// Unified diff (with the commit header) for a single commit, via `git show`.
/// Mirrors the Swift engine's `commitDiff`. Routes through the WSL-aware `git()` helper.
pub fn commit_diff(path: &str, sha: &str, runtime: &ClaudeRuntime) -> String {
    git(&["show", "--no-color", sha], path, runtime)
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default()
}

fn run_op(args: &[&str], path: &str, runtime: &ClaudeRuntime) -> GitOpResult {
    match git(args, path, runtime) {
        Some(out) => GitOpResult {
            ok: out.status.success(),
            stdout: String::from_utf8_lossy(&out.stdout).to_string(),
            stderr: String::from_utf8_lossy(&out.stderr).to_string(),
        },
        None => GitOpResult { ok: false, stdout: String::new(), stderr: "failed to run git".into() },
    }
}

pub fn stage(path: &str, file: &str, rt: &ClaudeRuntime) -> GitOpResult { run_op(&["add", "--", file], path, rt) }
pub fn unstage(path: &str, file: &str, rt: &ClaudeRuntime) -> GitOpResult { run_op(&["restore", "--staged", "--", file], path, rt) }
pub fn stage_all(path: &str, rt: &ClaudeRuntime) -> GitOpResult { run_op(&["add", "-A"], path, rt) }
pub fn unstage_all(path: &str, rt: &ClaudeRuntime) -> GitOpResult { run_op(&["reset", "-q"], path, rt) }
pub fn commit(path: &str, message: &str, rt: &ClaudeRuntime) -> GitOpResult { run_op(&["commit", "-m", message], path, rt) }
pub fn fetch(path: &str, rt: &ClaudeRuntime) -> GitOpResult { run_op(&["fetch"], path, rt) }
pub fn pull(path: &str, rt: &ClaudeRuntime) -> GitOpResult { run_op(&["pull"], path, rt) }
pub fn push(path: &str, rt: &ClaudeRuntime) -> GitOpResult { run_op(&["push"], path, rt) }
pub fn create_branch(path: &str, name: &str, rt: &ClaudeRuntime) -> GitOpResult { run_op(&["switch", "-c", name], path, rt) }
pub fn switch_branch(path: &str, name: &str, rt: &ClaudeRuntime) -> GitOpResult { run_op(&["switch", name], path, rt) }
pub fn delete_branch(path: &str, name: &str, rt: &ClaudeRuntime) -> GitOpResult { run_op(&["branch", "-d", name], path, rt) }
pub fn stash_save(path: &str, message: Option<&str>, rt: &ClaudeRuntime) -> GitOpResult {
    let mut args = vec!["stash", "push"];
    if let Some(m) = message { if !m.is_empty() { args.push("-m"); args.push(m); } }
    run_op(&args, path, rt)
}
pub fn stash_pop(path: &str, index: i32, rt: &ClaudeRuntime) -> GitOpResult { run_op(&["stash", "pop", &format!("stash@{{{index}}}")], path, rt) }
pub fn stash_drop(path: &str, index: i32, rt: &ClaudeRuntime) -> GitOpResult { run_op(&["stash", "drop", &format!("stash@{{{index}}}")], path, rt) }
pub fn discard(path: &str, file: &str, untracked: bool, rt: &ClaudeRuntime) -> GitOpResult {
    // Untracked files are removed via `git clean` (NOT std::fs) so the op routes
    // through the runtime-aware git() helper and works for WSL-resident repos.
    if untracked { return run_op(&["clean", "-f", "--", file], path, rt); }
    run_op(&["restore", "--staged", "--worktree", "--", file], path, rt)
}
pub fn discard_all(path: &str, rt: &ClaudeRuntime) -> GitOpResult { run_op(&["reset", "--hard", "HEAD"], path, rt) }
pub fn init_repo(path: &str, rt: &ClaudeRuntime) -> GitOpResult { run_op(&["init"], path, rt) }
/// Returns an empty Vec on error or empty result.
pub fn branches(path: &str, rt: &ClaudeRuntime) -> Vec<GitBranch> {
    parse_branches(&run_op(&["branch", "--format=%(HEAD)%09%(refname:short)"], path, rt).stdout)
}
/// Returns an empty Vec on error or empty result.
pub fn log(path: &str, limit: i32, rt: &ClaudeRuntime) -> Vec<GitCommit> {
    parse_log(&run_op(&["log", "-n", &limit.to_string(), "--date=short",
                        "--format=%H%x1f%h%x1f%an%x1f%ad%x1f%s"], path, rt).stdout)
}
/// Returns an empty Vec on error or empty result.
pub fn stashes(path: &str, rt: &ClaudeRuntime) -> Vec<GitStash> {
    parse_stashes(&run_op(&["stash", "list", "--format=%gd%x1f%s"], path, rt).stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;

    /// Create a throwaway repo with one committed file "a.txt" = "seed".
    fn seeded_repo() -> String {
        let dir = std::env::temp_dir().join(format!("helm-git-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.to_string_lossy().to_string();
        let g = |args: &[&str]| { Command::new("git").arg("-C").arg(&p).args(args).output().unwrap(); };
        g(&["init"]); g(&["config", "user.email", "t@t.dev"]); g(&["config", "user.name", "Test"]);
        fs::write(dir.join("a.txt"), "seed").unwrap();
        g(&["add", "-A"]); g(&["commit", "-m", "seed"]);
        p
    }

    #[test]
    fn stage_commit_and_branches() {
        let p = seeded_repo();
        let rt = ClaudeRuntime::Native;
        fs::write(format!("{p}/b.txt"), "x").unwrap();
        assert!(stage_all(&p, &rt).ok);
        assert!(commit(&p, "add b", &rt).ok);
        assert!(create_branch(&p, "feature/x", &rt).ok);
        let names: Vec<String> = branches(&p, &rt).into_iter().map(|b| b.name).collect();
        assert!(names.iter().any(|n| n == "feature/x"));
        fs::remove_dir_all(&p).ok();
    }

    #[test]
    fn discard_restores_tracked_file() {
        let p = seeded_repo();
        let rt = ClaudeRuntime::Native;
        fs::write(format!("{p}/a.txt"), "changed").unwrap();
        assert!(discard(&p, "a.txt", false, &rt).ok);
        assert_eq!(fs::read_to_string(format!("{p}/a.txt")).unwrap(), "seed");
        fs::remove_dir_all(&p).ok();
    }

    #[test]
    fn discard_removes_untracked_file() {
        let p = seeded_repo();
        let rt = ClaudeRuntime::Native;
        fs::write(format!("{p}/untracked.txt"), "x").unwrap();
        assert!(discard(&p, "untracked.txt", true, &rt).ok);
        assert!(!std::path::Path::new(&format!("{p}/untracked.txt")).exists());
        fs::remove_dir_all(&p).ok();
    }

    #[test]
    fn commit_diff_shows_commit() {
        let p = seeded_repo();
        let rt = ClaudeRuntime::Native;
        let commits = log(&p, 5, &rt);
        let sha = commits[0].sha.clone();
        let d = commit_diff(&p, &sha, &rt);
        assert!(d.contains("a.txt"));
        assert!(d.contains("seed"));
        fs::remove_dir_all(&p).ok();
    }

    #[test]
    fn stash_save_and_pop_round_trip() {
        let p = seeded_repo();
        let rt = ClaudeRuntime::Native;
        fs::write(format!("{p}/a.txt"), "changed").unwrap();
        assert!(stash_save(&p, Some("wip"), &rt).ok);
        assert!(status(&p, &rt).changes.is_empty());
        assert_eq!(stashes(&p, &rt).len(), 1);
        assert!(stash_pop(&p, 0, &rt).ok);
        assert_eq!(fs::read_to_string(format!("{p}/a.txt")).unwrap(), "changed");
        fs::remove_dir_all(&p).ok();
    }
}
