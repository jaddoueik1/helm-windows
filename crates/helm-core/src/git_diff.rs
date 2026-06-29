use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GitFileChange {
    pub path: String,
    pub status_code: String,
    pub staged: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct GitStatus {
    pub is_repository: bool,
    pub branch: Option<String>,
    pub ahead: i32,
    pub behind: i32,
    pub changes: Vec<GitFileChange>,
}

impl GitStatus {
    pub fn not_a_repository() -> Self { GitStatus::default() }
}

/// Parse `git status --porcelain=v1 -b --untracked-files=all` output.
pub fn parse_status(output: &str) -> GitStatus {
    let mut status = GitStatus { is_repository: true, ..Default::default() };
    for line in output.split('\n') {
        if let Some(info) = line.strip_prefix("## ") {
            let name_part = info.split(' ').next().unwrap_or(info);
            status.branch = Some(name_part.split("...").next().unwrap_or(name_part).to_string());
            if let Some(n) = number_after(info, "ahead ") { status.ahead = n; }
            if let Some(n) = number_after(info, "behind ") { status.behind = n; }
        } else if line.len() >= 3 {
            let status_code = line[..2].to_string();
            let mut path = line[3..].to_string();
            if let Some(idx) = path.find(" -> ") { path = path[idx + 4..].to_string(); }
            let staged = !status_code.starts_with(' ') && status_code != "??";
            status.changes.push(GitFileChange { path, status_code, staged });
        }
    }
    status
}

fn number_after(s: &str, marker: &str) -> Option<i32> {
    let idx = s.find(marker)?;
    s[idx + marker.len()..].chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok()
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct GitOpResult {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GitCommit {
    pub sha: String,
    pub short_sha: String,
    pub author: String,
    pub date: String,
    pub subject: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GitBranch {
    pub name: String,
    pub is_current: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GitStash {
    pub index: i32,
    pub message: String,
}

/// Parse `git branch --format=%(HEAD)%09%(refname:short)`.
pub fn parse_branches(output: &str) -> Vec<GitBranch> {
    output.lines().filter_map(|line| {
        let (head, name) = line.split_once('\t')?;
        let name = name.trim();
        if name.is_empty() { return None; }
        Some(GitBranch { name: name.to_string(), is_current: head == "*" })
    }).collect()
}

/// Parse `git log --format=%H%x1f%h%x1f%an%x1f%ad%x1f%s` (US-separated).
pub fn parse_log(output: &str) -> Vec<GitCommit> {
    output.lines().filter_map(|line| {
        let f: Vec<&str> = line.split('\u{1f}').collect();
        if f.len() != 5 { return None; }
        Some(GitCommit {
            sha: f[0].into(), short_sha: f[1].into(), author: f[2].into(),
            date: f[3].into(), subject: f[4].into(),
        })
    }).collect()
}

/// Parse `git stash list --format=%gd%x1f%s` → "stash@{N}\u{1f}message".
pub fn parse_stashes(output: &str) -> Vec<GitStash> {
    output.lines().filter_map(|line| {
        let (gd, msg) = line.split_once('\u{1f}')?;
        let digits: String = gd.chars().skip_while(|c| !c.is_ascii_digit())
            .take_while(|c| c.is_ascii_digit()).collect();
        Some(GitStash { index: digits.parse().ok()?, message: msg.to_string() })
    }).collect()
}

/// Argument validation guarding against argv flag-smuggling into git — the Rust
/// mirror of the Swift `GitArg.isSafe` (Plan 3). Rejects empty values, a leading
/// `-` (would be parsed as a git flag), and — for paths — absolute paths (unix or
/// Windows) and parent-directory traversal on either separator.
pub fn is_safe_arg(value: &str, is_path: bool) -> bool {
    if value.is_empty() || value.starts_with('-') {
        return false;
    }
    if is_path {
        if value.starts_with('/') || value.starts_with('\\') || value.contains(':') {
            return false;
        }
        if value.split(|c| c == '/' || c == '\\').any(|seg| seg == "..") {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_safe_arg_rejects_flag_smuggling() {
        assert!(is_safe_arg("main", false));
        assert!(is_safe_arg("feature/x", false));
        assert!(!is_safe_arg("-D", false));
        assert!(!is_safe_arg("", false));
        assert!(is_safe_arg("a/b.txt", true));
        assert!(!is_safe_arg("/etc/passwd", true));
        assert!(!is_safe_arg("a/../b", true));
        assert!(!is_safe_arg("C:\\secret", true));
        assert!(!is_safe_arg("..\\x", true));
    }

    #[test]
    fn parses_branches_marks_current() {
        let out = "*\tmain\n \tfeature/x\n";
        let b = parse_branches(out);
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].name, "main");
        assert!(b[0].is_current);
        assert!(!b[1].is_current);
    }

    #[test]
    fn parses_log_fields() {
        let out = "abc123def\u{1f}abc123\u{1f}Ada\u{1f}2026-06-29\u{1f}Add login\n";
        let c = parse_log(out);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].sha, "abc123def");
        assert_eq!(c[0].short_sha, "abc123");
        assert_eq!(c[0].subject, "Add login");
    }

    #[test]
    fn parses_stash_index() {
        let out = "stash@{0}\u{1f}WIP on main: x\nstash@{2}\u{1f}spike\n";
        let s = parse_stashes(out);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].index, 0);
        assert_eq!(s[1].index, 2);
    }

    #[test]
    fn parses_branch_ahead_behind() {
        let out = "## main...origin/main [ahead 1, behind 2]\n M src/a.rs\n";
        let s = parse_status(out);
        assert_eq!(s.branch.as_deref(), Some("main"));
        assert_eq!(s.ahead, 1);
        assert_eq!(s.behind, 2);
        assert!(s.is_repository);
    }

    #[test]
    fn parses_changes_with_staged_flag_and_untracked() {
        let out = "## main\nM  staged.rs\n M unstaged.rs\n?? new.rs\n";
        let s = parse_status(out);
        assert_eq!(s.changes.len(), 3);
        assert_eq!(s.changes[0].path, "staged.rs");
        assert!(s.changes[0].staged);
        assert!(!s.changes[1].staged);
        assert_eq!(s.changes[2].status_code, "??");
        assert!(!s.changes[2].staged);
    }

    #[test]
    fn renamed_entry_keeps_new_path() {
        let out = "## main\nR  old.rs -> new.rs\n";
        let s = parse_status(out);
        assert_eq!(s.changes[0].path, "new.rs");
    }
}
