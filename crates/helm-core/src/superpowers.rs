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

#[cfg(test)]
mod tests {
    use super::*;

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
}
