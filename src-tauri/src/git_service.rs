use std::process::Command;
use helm_core::git_diff::{parse_status, GitStatus};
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
