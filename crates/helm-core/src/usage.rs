use serde::Serialize;
use serde_json::Value;

/// Token usage aggregated from a transcript's per-assistant-message `usage`
/// fields — the data behind Claude Code's `/usage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct UsageSummary {
    pub turns: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    pub models: Vec<String>,
    /// Approx context size of the most recent turn (input + cache read + cache creation).
    pub last_context_tokens: u64,
}

impl UsageSummary {
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens + self.output_tokens + self.cache_creation_tokens + self.cache_read_tokens
    }
    pub fn is_empty(&self) -> bool {
        self.turns == 0 && self.total_tokens() == 0
    }
}

fn as_u64(v: Option<&Value>) -> u64 {
    match v {
        Some(Value::Number(n)) => n.as_u64().or_else(|| n.as_f64().map(|f| f as u64)).unwrap_or(0),
        _ => 0,
    }
}

/// Aggregate token usage from a transcript (JSONL text).
pub fn usage_summary(jsonl: &str) -> UsageSummary {
    let mut s = UsageSummary::default();
    let mut models: Vec<String> = Vec::new();
    for line in jsonl.lines() {
        let t = line.trim();
        if t.is_empty() { continue; }
        let Ok(obj) = serde_json::from_str::<Value>(t) else { continue; };
        if obj.get("type").and_then(Value::as_str) != Some("assistant") { continue; }
        let Some(message) = obj.get("message") else { continue; };
        let Some(usage) = message.get("usage") else { continue; };

        let input = as_u64(usage.get("input_tokens"));
        let output = as_u64(usage.get("output_tokens"));
        let cache_create = as_u64(usage.get("cache_creation_input_tokens"));
        let cache_read = as_u64(usage.get("cache_read_input_tokens"));

        s.turns += 1;
        s.input_tokens += input;
        s.output_tokens += output;
        s.cache_creation_tokens += cache_create;
        s.cache_read_tokens += cache_read;
        s.last_context_tokens = input + cache_read + cache_create;

        if let Some(m) = message.get("model").and_then(Value::as_str) {
            if !models.iter().any(|x| x == m) { models.push(m.to_string()); }
        }
    }
    s.models = models;
    s
}

/// Remove ANSI CSI and OSC escape sequences from terminal output.
pub fn strip_ansi(s: &str) -> String {
    use regex::Regex;
    let csi = Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]").unwrap();
    let osc = Regex::new(r"\x1b\][^\x07]*\x07").unwrap();
    let once = csi.replace_all(s, "");
    osc.replace_all(&once, "").into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"type":"assistant","message":{"model":"claude-opus-4-8","usage":{"input_tokens":10,"output_tokens":5,"cache_creation_input_tokens":2,"cache_read_input_tokens":100}}}
{"type":"user","message":{"role":"user","content":"hi"}}
{"type":"assistant","message":{"model":"claude-opus-4-8","usage":{"input_tokens":3,"output_tokens":7,"cache_read_input_tokens":120}}}"#;

    #[test]
    fn aggregates_tokens_and_turns() {
        let s = usage_summary(SAMPLE);
        assert_eq!(s.turns, 2);
        assert_eq!(s.input_tokens, 13);
        assert_eq!(s.output_tokens, 12);
        assert_eq!(s.cache_creation_tokens, 2);
        assert_eq!(s.cache_read_tokens, 220);
        assert_eq!(s.models, vec!["claude-opus-4-8".to_string()]);
        // last turn context = input(3) + cache_read(120) + cache_create(0)
        assert_eq!(s.last_context_tokens, 123);
        assert_eq!(s.total_tokens(), 13 + 12 + 2 + 220);
        assert!(!s.is_empty());
    }

    #[test]
    fn empty_when_no_assistant_usage() {
        let s = usage_summary("{\"type\":\"user\",\"message\":{\"content\":\"hi\"}}");
        assert!(s.is_empty());
    }

    #[test]
    fn strips_csi_and_osc_sequences() {
        let raw = "\u{1b}[1;32mGreen\u{1b}[0m \u{1b}]0;title\u{07}plain";
        assert_eq!(strip_ansi(raw), "Green plain");
    }
}
