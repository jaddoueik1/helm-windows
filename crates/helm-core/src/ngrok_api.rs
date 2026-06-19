use serde_json::Value;

/// Extract the public URL from ngrok's `GET /api/tunnels` JSON, preferring an
/// `https://` tunnel, else the first one.
pub fn public_url_from_tunnels(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    let tunnels = v.get("tunnels")?.as_array()?;
    let url_of = |t: &Value| t.get("public_url").and_then(Value::as_str).map(String::from);
    if let Some(https) = tunnels.iter().find(|t| {
        t.get("public_url").and_then(Value::as_str).map(|u| u.starts_with("https")).unwrap_or(false)
    }) {
        return url_of(https);
    }
    tunnels.first().and_then(url_of)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_https_public_url() {
        let json = r#"{"tunnels":[
          {"public_url":"http://abc.ngrok.io"},
          {"public_url":"https://abc.ngrok.io"}]}"#;
        assert_eq!(public_url_from_tunnels(json).as_deref(), Some("https://abc.ngrok.io"));
    }

    #[test]
    fn falls_back_to_first_when_no_https() {
        let json = r#"{"tunnels":[{"public_url":"http://only.ngrok.io"}]}"#;
        assert_eq!(public_url_from_tunnels(json).as_deref(), Some("http://only.ngrok.io"));
    }

    #[test]
    fn none_when_empty_or_garbage() {
        assert_eq!(public_url_from_tunnels(r#"{"tunnels":[]}"#), None);
        assert_eq!(public_url_from_tunnels("not json"), None);
    }
}
