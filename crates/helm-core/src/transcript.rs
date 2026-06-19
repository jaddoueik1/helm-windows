use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    Text { text: String },
    Thinking { text: String },
    ToolUse { id: String, name: String, input: String },
    ToolResult { tool_use_id: String, text: String, is_error: bool },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TranscriptEvent {
    pub id: String,
    pub kind: String,
    pub timestamp: Option<String>,
    pub blocks: Vec<ContentBlock>,
    pub raw_type: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TranscriptSession {
    pub id: String,
    pub title: Option<String>,
    pub first_prompt: Option<String>,
    pub cwd: Option<String>,
    pub git_branch: Option<String>,
    pub model: Option<String>,
    pub message_count: u32,
    pub started_at: Option<String>,
    pub last_activity: Option<String>,
}

impl TranscriptSession {
    pub fn display_title(&self) -> String {
        if let Some(t) = self.title.as_ref().filter(|t| !t.is_empty()) { return t.clone(); }
        if let Some(p) = self.first_prompt.as_ref().filter(|p| !p.is_empty()) {
            return p.chars().take(80).collect();
        }
        self.id.chars().take(8).collect()
    }
}

/// Parse a full transcript into renderable events. Tolerant: unknown line
/// types and malformed/partial lines are skipped.
pub fn parse_events(jsonl: &str) -> Vec<TranscriptEvent> {
    let mut events = Vec::new();
    for (i, line) in jsonl.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() { continue; }
        let Ok(obj) = serde_json::from_str::<Value>(trimmed) else { continue; };
        if let Some(ev) = event_from(&obj, i + 1) { events.push(ev); }
    }
    events
}

fn event_from(obj: &Value, line_no: usize) -> Option<TranscriptEvent> {
    let raw_type = obj.get("type").and_then(Value::as_str).unwrap_or("unknown").to_string();
    let timestamp = obj.get("timestamp").and_then(Value::as_str).map(String::from);
    let id = obj.get("uuid").and_then(Value::as_str)
        .or_else(|| obj.get("messageId").and_then(Value::as_str))
        .map(String::from)
        .unwrap_or_else(|| format!("line-{line_no}"));

    match raw_type.as_str() {
        "user" | "assistant" => {
            let blocks = message_blocks(obj.get("message"));
            if blocks.is_empty() { return None; }
            Some(TranscriptEvent { id, kind: raw_type.clone(), timestamp, blocks, raw_type })
        }
        "summary" => {
            let s = obj.get("summary").and_then(Value::as_str).unwrap_or("");
            if s.is_empty() { return None; }
            Some(TranscriptEvent { id, kind: "summary".into(), timestamp, blocks: vec![ContentBlock::Text { text: s.into() }], raw_type })
        }
        "system" => {
            let s = obj.get("content").and_then(Value::as_str).unwrap_or("");
            if s.is_empty() { return None; }
            Some(TranscriptEvent { id, kind: "system".into(), timestamp, blocks: vec![ContentBlock::Text { text: s.into() }], raw_type })
        }
        _ => None,
    }
}

fn message_blocks(message: Option<&Value>) -> Vec<ContentBlock> {
    let Some(message) = message else { return vec![]; };
    if let Some(s) = message.as_str() {
        return if s.is_empty() { vec![] } else { vec![ContentBlock::Text { text: s.into() }] };
    }
    match message.get("content") {
        Some(Value::String(s)) if !s.is_empty() => vec![ContentBlock::Text { text: s.clone() }],
        Some(Value::Array(arr)) => arr.iter().filter_map(content_block).collect(),
        _ => vec![],
    }
}

fn content_block(block: &Value) -> Option<ContentBlock> {
    match block.get("type").and_then(Value::as_str) {
        Some("text") => {
            let t = block.get("text").and_then(Value::as_str).unwrap_or("");
            (!t.is_empty()).then(|| ContentBlock::Text { text: t.into() })
        }
        Some("thinking") => {
            let t = block.get("thinking").and_then(Value::as_str).unwrap_or("");
            (!t.is_empty()).then(|| ContentBlock::Thinking { text: t.into() })
        }
        Some("tool_use") => {
            let id = block.get("id").and_then(Value::as_str).unwrap_or("").to_string();
            let name = block.get("name").and_then(Value::as_str).unwrap_or("tool").to_string();
            Some(ContentBlock::ToolUse { id, name, input: pretty_json(block.get("input")) })
        }
        Some("tool_result") => {
            let tool_use_id = block.get("tool_use_id").and_then(Value::as_str).unwrap_or("").to_string();
            let is_error = block.get("is_error").and_then(Value::as_bool).unwrap_or(false);
            Some(ContentBlock::ToolResult { tool_use_id, text: tool_result_text(block.get("content")), is_error })
        }
        _ => None,
    }
}

fn tool_result_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(arr)) => arr.iter()
            .filter_map(|v| v.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn pretty_json(value: Option<&Value>) -> String {
    match value {
        None => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string()),
    }
}

/// Lightweight metadata scan of one transcript (id = filename stem).
pub fn summarize(id: &str, jsonl: &str) -> TranscriptSession {
    let mut s = TranscriptSession {
        id: id.to_string(), title: None, first_prompt: None, cwd: None,
        git_branch: None, model: None, message_count: 0, started_at: None, last_activity: None,
    };
    for line in jsonl.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() { continue; }
        let Ok(obj) = serde_json::from_str::<Value>(trimmed) else { continue; };

        if let Some(ts) = obj.get("timestamp").and_then(Value::as_str) {
            if s.started_at.is_none() { s.started_at = Some(ts.to_string()); }
            s.last_activity = Some(ts.to_string());
        }
        if s.cwd.is_none() { s.cwd = obj.get("cwd").and_then(Value::as_str).map(String::from); }
        if s.git_branch.is_none() { s.git_branch = obj.get("gitBranch").and_then(Value::as_str).map(String::from); }

        match obj.get("type").and_then(Value::as_str) {
            Some("ai-title") => {
                if let Some(t) = obj.get("aiTitle").and_then(Value::as_str) { s.title = Some(t.to_string()); }
            }
            Some("user") => {
                s.message_count += 1;
                if s.first_prompt.is_none() {
                    let text: String = message_blocks(obj.get("message")).iter()
                        .filter_map(|b| if let ContentBlock::Text { text } = b { Some(text.clone()) } else { None })
                        .collect::<Vec<_>>().join(" ");
                    if !text.is_empty() { s.first_prompt = Some(text); }
                }
            }
            Some("assistant") => {
                s.message_count += 1;
                if s.model.is_none() {
                    s.model = obj.get("message").and_then(|m| m.get("model")).and_then(Value::as_str).map(String::from);
                }
            }
            _ => {}
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../tests/fixtures/sample.jsonl");

    #[test]
    fn parses_user_assistant_and_summary_events() {
        let events = parse_events(SAMPLE);
        // ai-title and file-history-snapshot produce nothing renderable.
        let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, ["user", "assistant", "user", "assistant", "summary"]);
    }

    #[test]
    fn string_content_becomes_single_text_block() {
        let events = parse_events(SAMPLE);
        let first = &events[0];
        assert_eq!(first.blocks, vec![ContentBlock::Text { text: "Add phone validation to the form.".into() }]);
    }

    #[test]
    fn assistant_block_array_parses_thinking_text_tooluse() {
        let events = parse_events(SAMPLE);
        let a1 = &events[1];
        assert!(matches!(a1.blocks[0], ContentBlock::Thinking { .. }));
        assert!(matches!(a1.blocks[1], ContentBlock::Text { .. }));
        match &a1.blocks[2] {
            ContentBlock::ToolUse { name, input, .. } => {
                assert_eq!(name, "Glob");
                assert!(input.contains("src/**/*.tsx"));
            }
            other => panic!("expected tool_use, got {other:?}"),
        }
    }

    #[test]
    fn tool_result_text_is_extracted() {
        let events = parse_events(SAMPLE);
        match &events[2].blocks[0] {
            ContentBlock::ToolResult { text, is_error, .. } => {
                assert_eq!(text, "src/Form.tsx");
                assert!(!is_error);
            }
            other => panic!("expected tool_result, got {other:?}"),
        }
    }

    #[test]
    fn malformed_and_partial_lines_are_skipped() {
        let jsonl = "{not json}\n{\"type\":\"summary\",\"summary\":\"ok\",\"uuid\":\"s\"}\n{\"type\":\"assist";
        let events = parse_events(jsonl);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, "summary");
    }

    #[test]
    fn summarize_extracts_metadata() {
        let s = summarize("abc123", SAMPLE);
        assert_eq!(s.id, "abc123");
        assert_eq!(s.title.as_deref(), Some("Add phone validation"));
        assert_eq!(s.first_prompt.as_deref(), Some("Add phone validation to the form."));
        assert_eq!(s.git_branch.as_deref(), Some("main"));
        assert_eq!(s.model.as_deref(), Some("claude-opus-4-8"));
        assert_eq!(s.message_count, 4);
        assert_eq!(s.display_title(), "Add phone validation");
    }
}
