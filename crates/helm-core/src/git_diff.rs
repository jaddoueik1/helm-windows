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

#[cfg(test)]
mod tests {
    use super::*;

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
