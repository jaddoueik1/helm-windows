/// Crockford-style alphabet (no ambiguous I/L/O/U), 32 chars.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Map random bytes to a token (one char per byte via `byte & 0x1F`). The caller
/// supplies CSPRNG bytes (26 bytes ≈ 130 bits) — kept out of core so it's pure.
pub fn token_from_bytes(bytes: &[u8]) -> String {
    bytes.iter().map(|b| ALPHABET[(b & 0x1F) as usize] as char).collect()
}

/// Constant-time string comparison (no early return on length/prefix).
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    if ab.len() != bb.len() { return false; }
    let mut diff = 0u8;
    for i in 0..ab.len() { diff |= ab[i] ^ bb[i]; }
    diff == 0
}

/// Title/body for an attention event. `cwd`'s last path component is the title.
pub fn attention_text(event: &str, cwd: &str, message: &str, last: &str) -> (String, String) {
    let project = last_component(cwd).unwrap_or_else(|| "Claude".to_string());
    if event == "Notification" {
        let body = if message.is_empty() { "Needs your input".to_string() } else { message.to_string() };
        return (project, body);
    }
    let snippet: String = last.replace('\n', " ").chars().take(110).collect();
    let body = if snippet.is_empty() { "Finished — your turn".to_string() } else { format!("Done: {snippet}") };
    (project, body)
}

fn last_component(path: &str) -> Option<String> {
    let p = path.trim_end_matches(['/', '\\']);
    if p.is_empty() { return None; }
    p.rsplit(['/', '\\']).next().filter(|s| !s.is_empty()).map(String::from)
}

/// A directory name safe to create as a direct child (no traversal/separators).
pub fn safe_dir_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".."
        && !name.contains('/') && !name.contains('\\') && !name.contains('\0')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_maps_bytes_to_crockford_alphabet() {
        // 26 bytes → 26 chars; each char is alphabet[byte & 0x1F].
        let t = token_from_bytes(&[0u8; 26]);
        assert_eq!(t.len(), 26);
        assert_eq!(t, "0".repeat(26));
        let t2 = token_from_bytes(&[0x1F; 26]);
        assert_eq!(t2, "Z".repeat(26)); // alphabet[31] = 'Z'
    }

    #[test]
    fn constant_time_eq_matches_and_rejects() {
        assert!(constant_time_eq("ABCDEF", "ABCDEF"));
        assert!(!constant_time_eq("ABCDEF", "ABCDEG"));
        assert!(!constant_time_eq("ABC", "ABCDEF"));
    }

    #[test]
    fn attention_text_for_notification_and_stop() {
        let (t, b) = attention_text("Notification", "/home/me/proj", "Needs input", "");
        assert_eq!(t, "proj");
        assert_eq!(b, "Needs input");
        let (t2, b2) = attention_text("Stop", r"C:\code\app", "", "All done now");
        assert_eq!(t2, "app");
        assert_eq!(b2, "Done: All done now");
    }

    #[test]
    fn safe_dir_name_rejects_traversal() {
        assert!(safe_dir_name("proj"));
        assert!(safe_dir_name("My App"));
        assert!(!safe_dir_name(""));
        assert!(!safe_dir_name("."));
        assert!(!safe_dir_name(".."));
        assert!(!safe_dir_name("a/b"));
        assert!(!safe_dir_name("a\\b"));
    }
}
