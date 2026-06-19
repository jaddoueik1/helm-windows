use std::path::PathBuf;
use helm_core::hook_bridge::{hook_script, hook_settings_json};

fn helm_dir() -> PathBuf { dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("Helm") }
pub fn hooks_dir() -> PathBuf { helm_dir().join("hooks") }
fn script_path() -> PathBuf { helm_dir().join("helm-hook.py") }
pub fn settings_path() -> PathBuf { helm_dir().join("helm-hooks-settings.json") }

/// Write the hook script + settings, baking in token + port. Idempotent.
pub fn install(token: &str, port: u16) {
    let _ = std::fs::create_dir_all(hooks_dir());
    let attention = format!("http://127.0.0.1:{port}/internal/attention");
    let script = hook_script(token, &attention, &hooks_dir().to_string_lossy());
    let _ = std::fs::write(script_path(), script);
    let cmd = format!("python3 '{}'", script_path().to_string_lossy());
    let _ = std::fs::write(settings_path(), hook_settings_json(&cmd));
}

/// The `--settings` path (Windows) iff installed; None otherwise.
pub fn settings_if_installed() -> Option<String> {
    let p = settings_path();
    p.exists().then(|| p.to_string_lossy().to_string())
}
