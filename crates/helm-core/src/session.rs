use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PermissionMode {
    Default,
    AcceptEdits,
    Auto,
    Plan,
    BypassPermissions,
}

impl PermissionMode {
    /// The string Claude's `--permission-mode` expects.
    pub fn cli_value(self) -> &'static str {
        match self {
            PermissionMode::Default => "default",
            PermissionMode::AcceptEdits => "acceptEdits",
            PermissionMode::Auto => "auto",
            PermissionMode::Plan => "plan",
            PermissionMode::BypassPermissions => "bypassPermissions",
        }
    }
}

/// Arg vector for a brand-new session. The caller supplies the session UUID
/// (kept out of core so this stays pure and testable).
pub fn build_new_session_args(
    session_id: &str,
    prompt: Option<&str>,
    model: Option<&str>,
    permission_mode: PermissionMode,
    settings_path: Option<&str>,
    mcp_config_path: Option<&str>,
) -> Vec<String> {
    let mut args = vec!["--session-id".to_string(), session_id.to_string()];
    if let Some(s) = settings_path { args.push("--settings".into()); args.push(s.into()); }
    if let Some(m) = mcp_config_path { args.push("--mcp-config".into()); args.push(m.into()); }
    if let Some(m) = model.filter(|m| !m.is_empty()) { args.push("--model".into()); args.push(m.into()); }
    if permission_mode != PermissionMode::Default {
        args.push("--permission-mode".into());
        args.push(permission_mode.cli_value().into());
    }
    if let Some(p) = prompt { if !p.trim().is_empty() { args.push(p.to_string()); } }
    args
}

/// Arg vector to resume an existing session by id.
pub fn build_resume_args(session_id: &str, model: Option<&str>, settings_path: Option<&str>) -> Vec<String> {
    let mut args = vec!["--resume".to_string(), session_id.to_string()];
    if let Some(s) = settings_path { args.push("--settings".into()); args.push(s.into()); }
    if let Some(m) = model.filter(|m| !m.is_empty()) { args.push("--model".into()); args.push(m.into()); }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_session_includes_session_id_first() {
        let args = build_new_session_args("sid-1", None, None, PermissionMode::Default, None, None);
        assert_eq!(args, vec!["--session-id", "sid-1"]);
    }

    #[test]
    fn new_session_includes_mcp_config_after_settings() {
        let args = build_new_session_args("sid", None, None, PermissionMode::Default, None, Some(r"C:\mcp.json"));
        assert_eq!(args, vec!["--session-id", "sid", "--mcp-config", r"C:\mcp.json"]);
    }

    #[test]
    fn new_session_appends_model_permission_and_prompt() {
        let args = build_new_session_args(
            "sid-1", Some("do it"), Some("claude-opus-4-8"),
            PermissionMode::AcceptEdits, Some(r"C:\s.json"), None,
        );
        assert_eq!(args, vec![
            "--session-id", "sid-1",
            "--settings", r"C:\s.json",
            "--model", "claude-opus-4-8",
            "--permission-mode", "acceptEdits",
            "do it",
        ]);
    }

    #[test]
    fn blank_prompt_is_omitted() {
        let args = build_new_session_args("sid-1", Some("   "), None, PermissionMode::Default, None, None);
        assert_eq!(args, vec!["--session-id", "sid-1"]);
    }

    #[test]
    fn resume_builds_resume_args() {
        let args = build_resume_args("old-sid", Some("claude-opus-4-8"), None);
        assert_eq!(args, vec!["--resume", "old-sid", "--model", "claude-opus-4-8"]);
    }
}
