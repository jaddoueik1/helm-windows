use std::path::PathBuf;
use helm_core::hook_bridge::{hook_script, hook_settings_json};

fn helm_dir() -> PathBuf { dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("Helm") }
pub fn hooks_dir() -> PathBuf { helm_dir().join("hooks") }
fn script_path() -> PathBuf { helm_dir().join("helm-hook.py") }
pub fn settings_path() -> PathBuf { helm_dir().join("helm-hooks-settings.json") }

/// Write the hook script + settings, baking in token + port. Idempotent.
pub fn install(token: &str, port: u16) {
    crate::secure_fs::ensure_private_dir(&hooks_dir()); // creates helm dir + hooks dir (0o700)
    let attention = format!("http://127.0.0.1:{port}/internal/attention");
    let script = hook_script(token, &attention, &hooks_dir().to_string_lossy());
    // The script embeds the pairing token → owner-only (0o600 on Unix).
    crate::secure_fs::write_private(&script_path(), script.as_bytes());
    let cmd = format!("python3 '{}'", script_path().to_string_lossy());
    crate::secure_fs::write_private(&settings_path(), hook_settings_json(&cmd).as_bytes());
}

/// The `--settings` path (Windows) iff installed; None otherwise.
pub fn settings_if_installed() -> Option<String> {
    let p = settings_path();
    p.exists().then(|| p.to_string_lossy().to_string())
}
