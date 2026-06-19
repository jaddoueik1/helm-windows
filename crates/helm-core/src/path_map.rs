/// Translate a Windows path (`C:\a\b`) to its WSL form (`/mnt/c/a/b`).
/// POSIX paths pass through unchanged. Returns `None` for relative paths.
pub fn windows_to_wsl(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    let is_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    if is_drive {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let rest: String = path[2..].chars().map(|c| if c == '\\' { '/' } else { c }).collect();
        Some(format!("/mnt/{drive}{rest}"))
    } else if path.starts_with('/') {
        Some(path.to_string())
    } else {
        None
    }
}

/// Translate a `/mnt/<drive>/...` WSL path back to Windows (`C:\...`).
/// Linux-only paths (e.g. `/home/...`) have no drive-letter form → `None`.
pub fn wsl_to_windows(path: &str) -> Option<String> {
    let rest = path.strip_prefix("/mnt/")?;
    let mut chars = rest.chars();
    let drive = chars.next()?;
    if !drive.is_ascii_alphabetic() { return None; }
    let after = chars.as_str();
    let tail = after.strip_prefix('/').unwrap_or(after);
    let win_tail: String = tail.chars().map(|c| if c == '/' { '\\' } else { c }).collect();
    Some(format!("{}:\\{win_tail}", drive.to_ascii_uppercase()))
}

/// Encode a path the way Claude Code names its per-project transcript folder:
/// every non-alphanumeric character becomes `-`. (POSIX `/Users/foo` →
/// `-Users-foo`, matching the macOS app; Windows `C:\x` → `C--x`.)
pub fn encode_project_path(path: &str) -> String {
    path.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_path_maps_to_wsl_mnt() {
        assert_eq!(windows_to_wsl(r"C:\Users\me\proj").unwrap(), "/mnt/c/Users/me/proj");
        assert_eq!(windows_to_wsl("D:/data/x").unwrap(), "/mnt/d/data/x");
    }

    #[test]
    fn already_linux_path_passes_through() {
        assert_eq!(windows_to_wsl("/home/me/proj").unwrap(), "/home/me/proj");
    }

    #[test]
    fn relative_path_has_no_wsl_form() {
        assert_eq!(windows_to_wsl("relative/x"), None);
    }

    #[test]
    fn wsl_mnt_maps_back_to_windows() {
        assert_eq!(wsl_to_windows("/mnt/c/Users/me/proj").unwrap(), r"C:\Users\me\proj");
    }

    #[test]
    fn wsl_home_path_has_no_drive_letter_form() {
        assert_eq!(wsl_to_windows("/home/me/proj"), None);
    }

    #[test]
    fn encode_replaces_separators_with_dash() {
        // macOS-compatible: a POSIX path becomes leading-dash + dashes.
        assert_eq!(encode_project_path("/Users/foo/bar"), "-Users-foo-bar");
        // Windows native: drive colon + backslashes both become dashes.
        assert_eq!(encode_project_path(r"C:\Users\me\proj"), "C--Users-me-proj");
    }
}
