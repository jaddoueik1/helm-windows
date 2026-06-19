use std::process::Command;
use serde::Serialize;
use tauri::State;
use uuid::Uuid;

use helm_core::usage::{strip_ansi, usage_summary, UsageSummary};
use helm_core::usage_report::UsageReport;
use helm_core::model::ClaudeRuntime;

use crate::state::AppState;

#[derive(Serialize)]
pub struct UsageResult {
    pub report: UsageReport,
    pub succeeded: bool,
}

/// Run `claude -p /usage` headlessly in the project's runtime, strip ANSI, and
/// parse the structured report.
#[tauri::command]
pub fn fetch_usage(state: State<AppState>, project_id: Uuid) -> UsageResult {
    let Some(project) = crate::commands::resolve_project(&state, project_id) else {
        return UsageResult { report: UsageReport::parse(""), succeeded: false };
    };
    let Some((exe, prefix, cwd)) = crate::commands::claude_invocation(&state, &project) else {
        return UsageResult { report: UsageReport::parse(""), succeeded: false };
    };
    let mut cmd = Command::new(exe);
    cmd.args(&prefix).args(["-p", "/usage"]);
    if matches!(project.runtime, ClaudeRuntime::Native) { cmd.current_dir(&cwd); }

    let output = cmd.output();
    let (raw, ok) = match output {
        Ok(o) => {
            let mut text = String::from_utf8_lossy(&o.stdout).to_string();
            if !o.status.success() {
                let err = String::from_utf8_lossy(&o.stderr);
                if !err.trim().is_empty() { text.push('\n'); text.push_str(&err); }
            }
            (text, o.status.success())
        }
        Err(e) => (e.to_string(), false),
    };
    let cleaned = strip_ansi(&raw);
    let cleaned = cleaned.trim();
    UsageResult { report: UsageReport::parse(cleaned), succeeded: ok && !cleaned.is_empty() }
}

/// Per-session token totals from the transcript.
#[tauri::command]
pub fn session_usage(state: State<AppState>, project_id: Uuid, session_id: String) -> UsageSummary {
    let Some(project) = crate::commands::resolve_project(&state, project_id) else { return UsageSummary::default(); };
    let Some(dir) = crate::commands::project_transcript_dir(&state, &project) else { return UsageSummary::default(); };
    let text = std::fs::read_to_string(dir.join(format!("{session_id}.jsonl"))).unwrap_or_default();
    usage_summary(&text)
}
