use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DocKind { Spec, Plan }

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SuperDoc {
    pub kind: DocKind,
    pub file_name: String,
    pub rel_path: String,
    pub title: String,
    pub date: Option<String>,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SuperpowersListing {
    pub available: bool,
    pub specs: Vec<SuperDoc>,
    pub plans: Vec<SuperDoc>,
}

const SPECS_REL: &str = "docs/superpowers/specs";
const PLANS_REL: &str = "docs/superpowers/plans";

impl SuperDoc {
    /// Build a doc from a filename, deriving the title + date per the shared rules.
    pub fn make(kind: DocKind, file_name: &str, dir_rel: &str, size_bytes: u64) -> SuperDoc {
        let stem: &str = if file_name.len() >= 3 && file_name[file_name.len() - 3..].eq_ignore_ascii_case(".md") {
            &file_name[..file_name.len() - 3]
        } else {
            file_name
        };
        let (date, rest0) = date_prefix(stem);
        let mut rest = rest0.to_string();
        if kind == DocKind::Spec {
            if let Some(s) = rest.strip_suffix("-design") { rest = s.to_string(); }
        }
        SuperDoc {
            kind,
            file_name: file_name.to_string(),
            rel_path: format!("{dir_rel}/{file_name}"),
            title: titleize(&rest),
            date,
            size_bytes,
        }
    }
}

/// Match `^YYYY-MM-DD-(.+)$`; return (Some(date), rest) or (None, whole).
fn date_prefix(s: &str) -> (Option<String>, &str) {
    let b = s.as_bytes();
    let ok = b.len() > 11
        && b[0..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7] == b'-'
        && b[8..10].iter().all(u8::is_ascii_digit)
        && b[10] == b'-';
    if ok {
        let rest = &s[11..];
        if !rest.is_empty() { return (Some(s[0..10].to_string()), rest); }
    }
    (None, s)
}

fn titleize(s: &str) -> String {
    let spaced: String = s.chars().map(|c| if c == '-' || c == '_' { ' ' } else { c }).collect();
    let mut chars = spaced.chars();
    match chars.next() {
        Some(f) => f.to_uppercase().collect::<String>() + chars.as_str(),
        None => spaced,
    }
}

/// Sort a group: date descending, dated before undated, then title ascending.
pub fn sort_docs(docs: &mut [SuperDoc]) {
    docs.sort_by(|a, b| match (&a.date, &b.date) {
        (Some(x), Some(y)) => y.cmp(x).then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase())),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
    });
}

/// List a project's specs and plans. Never fails; a missing folder yields `available: false`.
pub fn list(project_path: &Path) -> SuperpowersListing {
    let specs = docs_in(project_path, SPECS_REL, DocKind::Spec);
    let plans = docs_in(project_path, PLANS_REL, DocKind::Plan);
    SuperpowersListing { available: !specs.is_empty() || !plans.is_empty(), specs, plans }
}

fn docs_in(root: &Path, dir_rel: &str, kind: DocKind) -> Vec<SuperDoc> {
    let mut out: Vec<SuperDoc> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(root.join(dir_rel)) {
        for e in entries.flatten() {
            if !e.path().is_file() { continue; }
            let name = e.file_name().to_string_lossy().to_string();
            if !name.to_lowercase().ends_with(".md") { continue; }
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            out.push(SuperDoc::make(kind.clone(), &name, dir_rel, size));
        }
    }
    sort_docs(&mut out);
    out
}

/// Read a doc's UTF-8 contents. `rel_path` must stay inside `docs/superpowers/` and end in `.md`.
pub fn read(project_path: &Path, rel_path: &str) -> Result<String, String> {
    if !rel_path.ends_with(".md")
        || !rel_path.starts_with("docs/superpowers/")
        || rel_path.contains("..")
        || rel_path.contains('\\')
    {
        return Err("invalid path".to_string());
    }
    std::fs::read_to_string(project_path.join(rel_path)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn unique_tmp(prefix: &str) -> std::path::PathBuf {
        use std::time::{SystemTime, UNIX_EPOCH};
        let n = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir().join(format!("{prefix}-{n}"))
    }

    #[test]
    fn spec_title_date_and_design_suffix() {
        let d = SuperDoc::make(DocKind::Spec, "2026-05-29-owner-portal-edit-pet-ios-design.md",
                               "docs/superpowers/specs", 10);
        assert_eq!(d.kind, DocKind::Spec);
        assert_eq!(d.date.as_deref(), Some("2026-05-29"));
        assert_eq!(d.title, "Owner portal edit pet ios");
        assert_eq!(d.rel_path, "docs/superpowers/specs/2026-05-29-owner-portal-edit-pet-ios-design.md");
    }

    #[test]
    fn plan_keeps_design_word() {
        let d = SuperDoc::make(DocKind::Plan, "2026-05-30-android-parity-07-request-appointment.md",
                               "docs/superpowers/plans", 5);
        assert_eq!(d.date.as_deref(), Some("2026-05-30"));
        assert_eq!(d.title, "Android parity 07 request appointment");
    }

    #[test]
    fn undated_filename() {
        let d = SuperDoc::make(DocKind::Plan, "owner_portal-backend.md", "docs/superpowers/plans", 5);
        assert_eq!(d.date, None);
        assert_eq!(d.title, "Owner portal backend");
    }

    #[test]
    fn sorts_date_desc_then_title_then_undated_last() {
        let mut v = vec![
            SuperDoc::make(DocKind::Spec, "2026-05-01-bbb.md", "x", 0),
            SuperDoc::make(DocKind::Spec, "manual.md", "x", 0),
            SuperDoc::make(DocKind::Spec, "2026-05-10-zzz.md", "x", 0),
            SuperDoc::make(DocKind::Spec, "2026-05-10-aaa.md", "x", 0),
        ];
        sort_docs(&mut v);
        assert_eq!(v.iter().map(|d| d.file_name.as_str()).collect::<Vec<_>>(),
                   vec!["2026-05-10-aaa.md", "2026-05-10-zzz.md", "2026-05-01-bbb.md", "manual.md"]);
    }

    #[test]
    fn lists_groups_and_available() {
        let root = unique_tmp("helm-sp");
        let specs = root.join("docs/superpowers/specs");
        let plans = root.join("docs/superpowers/plans");
        fs::create_dir_all(&specs).unwrap();
        fs::create_dir_all(&plans).unwrap();
        fs::write(specs.join("2026-05-01-alpha-design.md"), "# Alpha").unwrap();
        fs::write(specs.join("2026-05-10-beta-design.md"), "# Beta").unwrap();
        fs::write(plans.join("2026-05-05-gamma.md"), "# Gamma").unwrap();
        fs::write(specs.join("notes.txt"), "ignore").unwrap();

        let listing = list(&root);
        assert!(listing.available);
        assert_eq!(listing.specs.len(), 2);
        assert_eq!(listing.plans.len(), 1);
        assert_eq!(listing.specs[0].date.as_deref(), Some("2026-05-10"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_folder_unavailable() {
        let listing = list(&unique_tmp("helm-sp-missing"));
        assert!(!listing.available);
        assert!(listing.specs.is_empty());
        assert!(listing.plans.is_empty());
    }

    #[test]
    fn read_rejects_traversal_and_non_md() {
        let tmp = std::env::temp_dir();
        assert!(read(&tmp, "docs/superpowers/../secret.md").is_err());
        assert!(read(&tmp, "docs/superpowers/specs/x.txt").is_err());
        assert!(read(&tmp, "README.md").is_err());
    }

    #[test]
    fn read_returns_content() {
        let root = unique_tmp("helm-sp-read");
        let specs = root.join("docs/superpowers/specs");
        fs::create_dir_all(&specs).unwrap();
        fs::write(specs.join("2026-01-01-x-design.md"), "# Hi").unwrap();
        let text = read(&root, "docs/superpowers/specs/2026-01-01-x-design.md").unwrap();
        assert_eq!(text, "# Hi");
        let _ = fs::remove_dir_all(&root);
    }
}
