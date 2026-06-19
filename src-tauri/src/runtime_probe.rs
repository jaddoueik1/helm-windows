use std::process::Command;
use serde::Serialize;
use helm_core::model::ClaudeRuntime;

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeOption {
    pub runtime: ClaudeRuntime,
    pub claude_path: Option<String>,   // resolved binary (native) or "claude" (wsl)
    pub projects_root: String,         // absolute transcript root for this runtime
    pub available: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct DetectedRuntimes {
    pub native: Option<RuntimeOption>,
    pub wsl: Vec<RuntimeOption>,
}

/// Locate a native `claude`. Uses `where` on Windows, `which` elsewhere (so it
/// also resolves during macOS development).
fn which_claude() -> Option<String> {
    let cmd = if cfg!(windows) { "where" } else { "which" };
    let out = Command::new(cmd).arg("claude").output().ok()?;
    if !out.status.success() { return None; }
    String::from_utf8_lossy(&out.stdout).lines().next().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn native_projects_root() -> Option<String> {
    dirs::home_dir().map(|h| h.join(".claude").join("projects").to_string_lossy().to_string())
}

/// Enumerate WSL distros via `wsl -l -q`. Empty when WSL is absent (e.g. macOS).
fn wsl_distros() -> Vec<String> {
    let Ok(out) = Command::new("wsl").args(["-l", "-q"]).output() else { return vec![]; };
    if !out.status.success() { return vec![]; }
    // `wsl -l -q` emits UTF-16LE on Windows; decode leniently.
    let text = decode_wsl(&out.stdout);
    text.lines().map(|l| l.trim().trim_matches('\0').to_string()).filter(|l| !l.is_empty()).collect()
}

fn decode_wsl(bytes: &[u8]) -> String {
    if bytes.iter().skip(1).step_by(2).take(8).filter(|b| **b == 0).count() >= 4 {
        let u16s: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u16s)
    } else {
        String::from_utf8_lossy(bytes).to_string()
    }
}

fn wsl_home(distro: &str) -> Option<String> {
    let out = Command::new("wsl").args(["-d", distro, "--", "printf", "%s", "$HOME"]).output().ok()?;
    let home = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!home.is_empty()).then_some(home)
}

fn wsl_claude_available(distro: &str) -> bool {
    Command::new("wsl").args(["-d", distro, "--", "which", "claude"]).output()
        .map(|o| o.status.success()).unwrap_or(false)
}

/// `\\wsl.localhost\<distro>\home\<user>\.claude\projects`
fn wsl_projects_root(distro: &str, home: &str) -> String {
    let tail = home.trim_start_matches('/').replace('/', "\\");
    format!(r"\\wsl.localhost\{distro}\{tail}\.claude\projects")
}

pub fn detect() -> DetectedRuntimes {
    let native = match (which_claude(), native_projects_root()) {
        (claude, Some(root)) => Some(RuntimeOption {
            runtime: ClaudeRuntime::Native,
            available: claude.is_some(),
            claude_path: claude,
            projects_root: root,
        }),
        _ => None,
    };

    let mut wsl = Vec::new();
    for distro in wsl_distros() {
        let home = wsl_home(&distro).unwrap_or_else(|| "/root".to_string());
        wsl.push(RuntimeOption {
            runtime: ClaudeRuntime::Wsl { distro: distro.clone() },
            claude_path: Some("claude".into()),
            projects_root: wsl_projects_root(&distro, &home),
            available: wsl_claude_available(&distro),
        });
    }

    DetectedRuntimes { native, wsl }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wsl_projects_root_builds_unc_path() {
        assert_eq!(
            wsl_projects_root("Ubuntu", "/home/me"),
            r"\\wsl.localhost\Ubuntu\home\me\.claude\projects"
        );
    }

    #[test]
    fn detect_does_not_panic() {
        let _ = detect(); // on macOS: native maybe Some, wsl empty.
    }
}
