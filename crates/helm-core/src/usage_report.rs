use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UsageLimit {
    pub label: String,
    pub percent: i32,
    pub resets: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UsageSection {
    pub title: String,
    pub subtitle: Option<String>,
    pub items: Vec<String>,
}

/// Structured form of `/usage` text. Falls back to `raw` if nothing structured parsed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UsageReport {
    pub headline: Option<String>,
    pub note: Option<String>,
    pub limits: Vec<UsageLimit>,
    pub sections: Vec<UsageSection>,
    pub raw: String,
}

impl UsageReport {
    pub fn has_structure(&self) -> bool { !self.limits.is_empty() || !self.sections.is_empty() }

    pub fn parse(text: &str) -> UsageReport {
        let mut headline: Option<String> = None;
        let mut note: Option<String> = None;
        let mut limits: Vec<UsageLimit> = Vec::new();
        let mut sections: Vec<UsageSection> = Vec::new();
        let mut current: Option<UsageSection> = None;

        for raw_line in text.split('\n') {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() { continue; }

            if let Some(limit) = Self::parse_limit(trimmed) {
                limits.push(limit);
                continue;
            }

            if trimmed.starts_with("Last ") {
                if let Some(c) = current.take() { sections.push(c); }
                let parts: Vec<&str> = trimmed.split(" · ").collect();
                current = Some(UsageSection {
                    title: parts.first().copied().unwrap_or(trimmed).to_string(),
                    subtitle: if parts.len() > 1 { Some(parts[1..].join(" · ")) } else { None },
                    items: Vec::new(),
                });
                continue;
            }

            let is_indented = raw_line.starts_with(' ') || raw_line.starts_with('\t');
            if is_indented && current.is_some() {
                current.as_mut().unwrap().items.push(trimmed.to_string());
                continue;
            }

            if trimmed.starts_with("Approximate") || trimmed.to_lowercase().contains("does not include") {
                note = Some(trimmed.to_string());
                continue;
            }
            if trimmed.starts_with("What's contributing") {
                if let Some(c) = current.take() { sections.push(c); }
                continue;
            }

            if headline.is_none() && limits.is_empty() && sections.is_empty() && current.is_none() {
                headline = Some(trimmed.to_string());
                continue;
            }
            if let Some(c) = current.as_mut() { c.items.push(trimmed.to_string()); }
        }
        if let Some(c) = current.take() { sections.push(c); }

        UsageReport { headline, note, limits, sections, raw: text.to_string() }
    }

    /// Parse "<label>: <N>% used · resets <when>". Splits on the FIRST colon so
    /// reset times like "5:10am" don't confuse the label split.
    pub fn parse_limit(s: &str) -> Option<UsageLimit> {
        if !s.contains("% used") { return None; }
        let colon = s.find(':')?;
        let label = s[..colon].trim().to_string();
        let rest = s[colon + 1..].trim();
        let pct_end = rest.find("% used")?;
        let percent: i32 = rest[..pct_end].trim().parse().ok()?;
        let resets = rest.find("resets ").map(|i| rest[i + "resets ".len()..].trim().to_string());
        Some(UsageLimit { label, percent, resets })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_limit_line() {
        let l = UsageReport::parse_limit("Current session: 44% used · resets 5:10am").unwrap();
        assert_eq!(l.label, "Current session");
        assert_eq!(l.percent, 44);
        assert_eq!(l.resets.as_deref(), Some("5:10am"));
    }

    #[test]
    fn non_limit_line_is_none() {
        assert!(UsageReport::parse_limit("What's contributing").is_none());
    }

    #[test]
    fn parses_limits_and_sections() {
        let text = "Your usage\nCurrent session: 44% used · resets 5:10am\nCurrent week (all models): 12% used · resets Mon\nWhat's contributing\nLast 24h · 1030 requests · 9 sessions\n  claude-opus-4-8: 800 requests\n  claude-sonnet-4-6: 230 requests\nApproximate — does not include all usage";
        let r = UsageReport::parse(text);
        assert_eq!(r.headline.as_deref(), Some("Your usage"));
        assert_eq!(r.limits.len(), 2);
        assert_eq!(r.limits[1].label, "Current week (all models)");
        assert_eq!(r.sections.len(), 1);
        assert_eq!(r.sections[0].title, "Last 24h");
        assert_eq!(r.sections[0].items.len(), 2);
        assert!(r.note.as_deref().unwrap().starts_with("Approximate"));
        assert!(r.has_structure());
    }
}
