/// The Python hook script: records each session's hook payload to `hooks_dir`,
/// and POSTs `attention_url` (with the pairing token) on Notification/Stop.
pub fn hook_script(token: &str, attention_url: &str, hooks_dir: &str) -> String {
    // Emit each interpolated value as a JSON string literal (valid Python literal
    // with correct quoting/escaping) so arbitrary path/token/url content can never
    // break out of the surrounding string — no code injection via format!.
    let token = serde_json::to_string(token).unwrap_or_else(|_| "\"\"".into());
    let attention_url = serde_json::to_string(attention_url).unwrap_or_else(|_| "\"\"".into());
    let hooks_dir = serde_json::to_string(hooks_dir).unwrap_or_else(|_| "\"\"".into());
    format!(r#"#!/usr/bin/env python3
import sys, json, os, urllib.request
try:
    obj = json.loads(sys.stdin.read())
except Exception:
    sys.exit(0)
cwd = obj.get("cwd")
event = obj.get("hook_event_name", "")
if cwd:
    hooks_dir = {hooks_dir}
    try:
        os.makedirs(hooks_dir, exist_ok=True)
        name = "".join(c if c.isalnum() else "-" for c in cwd) + ".json"
        with open(os.path.join(hooks_dir, name), "w") as f:
            json.dump(obj, f)
    except Exception:
        pass
if event in ("Notification", "Stop"):
    try:
        body = json.dumps({{
            "event": event,
            "session_id": obj.get("session_id", ""),
            "cwd": cwd or "",
            "message": obj.get("message", ""),
            "last": obj.get("last_assistant_message", ""),
        }}).encode()
        req = urllib.request.Request({attention_url}, data=body,
            headers={{"Content-Type": "application/json", "x-helm-token": {token}}})
        urllib.request.urlopen(req, timeout=3)
    except Exception:
        pass
sys.exit(0)
"#)
}

/// The `--settings` JSON wiring the hook command on the relevant events.
pub fn hook_settings_json(command: &str) -> String {
    let hook = format!(r#"[{{ "hooks": [{{ "type": "command", "command": "{command}" }}] }}]"#);
    format!(r#"{{
  "hooks": {{
    "SessionStart": {hook},
    "UserPromptSubmit": {hook},
    "Notification": {hook},
    "Stop": {hook}
  }}
}}"#)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_bakes_token_url_and_hooks_dir() {
        let s = hook_script("TKN123", "http://127.0.0.1:8765/internal/attention", "/tmp/hooks");
        assert!(s.contains("TKN123"));
        assert!(s.contains("http://127.0.0.1:8765/internal/attention"));
        assert!(s.contains("/tmp/hooks"));
        assert!(s.contains("Notification") && s.contains("Stop"));
    }

    #[test]
    fn settings_references_the_command_on_all_events() {
        let s = hook_settings_json("python3 '/x/helm-hook.py'");
        assert!(s.contains("SessionStart") && s.contains("UserPromptSubmit")
            && s.contains("Notification") && s.contains("Stop"));
        assert!(s.contains("python3 '/x/helm-hook.py'"));
        let _: serde_json::Value = serde_json::from_str(&s).unwrap();
    }
}
