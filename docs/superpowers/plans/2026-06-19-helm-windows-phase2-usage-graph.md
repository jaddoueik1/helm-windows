# Helm for Windows — Phase 2 (Usage + Knowledge Graph) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add the `/usage` view (live plan limits + per-session token aggregation) and the per-space **knowledge graph** (graphify build → space `graph.json` + MCP config injected into sessions → vis-network visualization) to Helm for Windows, with native + WSL runtimes.

**Architecture:** New pure logic goes in `helm-core` (TDD): usage-summary aggregation, ANSI stripping, `/usage` text parsing, and the graph transform (counts, top-N-by-degree node selection → vis nodes/edges, MCP config JSON, python-shebang resolution). The `helm` app crate adds headless `claude -p /usage` capture and a `kg_service` that shells out to `graphify` in the project's runtime, writes the space graph + MCP config under `%APPDATA%\Helm\spaces\<id>\`, and streams build logs. Sessions launched in a space with a built graph get `--mcp-config` (runtime-path-translated). The React UI adds a Usage tab and a vis-network graph view + build panel.

**Tech Stack:** Rust (+ `regex` in helm-core), `vis-network` + `vis-data` (npm), existing Tauri 2 / React / Zustand stack.

**Spec:** `docs/superpowers/specs/2026-06-19-helm-windows-design.md`. **Builds on:** Phase 1 (`feat/phase-1-core-desktop`, merged to main).

**Dev/verify note:** All `helm-core` logic and the React build are verified on macOS. The headless `claude -p /usage` capture and the `graphify` build are **best-effort and only smoke-testable where `claude`/`graphify` are actually installed** — Phase 2's automated gate is `cargo test --workspace` (pure logic) + `npm run build`; the live `/usage` fetch and graphify build are verified manually on a machine that has them.

---

## File Structure

```
crates/helm-core/src/
  usage.rs            # NEW: UsageSummary + usage_summary(jsonl) + strip_ansi
  usage_report.rs     # NEW: UsageReport/UsageLimit/UsageSection + parse
  knowledge_graph.rs  # NEW: KGStatus/KGBuildResult, read_graph_counts, mcp_config_json,
                      #      resolve_python_from_shebang, VisGraph/VisNode/VisEdge, build_vis_graph
  session.rs          # MODIFY: add mcp_config_path to build_new_session_args
  lib.rs              # MODIFY: pub mod usage; pub mod usage_report; pub mod knowledge_graph;
crates/helm-core/Cargo.toml   # MODIFY: add regex
src-tauri/src/
  usage_cmd.rs        # NEW: fetch_usage + session_usage commands
  kg_service.rs       # NEW: paths, runtime-aware graphify build, counts, mcp config write
  kg_cmd.rs           # NEW: build_graph / graph_status / get_graph_viz commands
  commands.rs         # MODIFY: start_session passes --mcp-config when the space graph is built
  state.rs            # MODIFY: add kg build-lock map (optional) — see Task 8
  lib.rs              # MODIFY: register new commands
src/
  api.ts              # MODIFY: usage + graph types and wrappers
  components/UsageView.tsx          # NEW
  components/KnowledgeGraphView.tsx # NEW (vis-network)
  components/KnowledgeGraphSheet.tsx# NEW (build panel + status, streams log)
  components/ProjectDetail.tsx      # MODIFY: add "Usage" tab
  components/Sidebar.tsx            # MODIFY: per-space "Graph" action
  App.tsx                           # MODIFY: host the KG sheet
package.json          # MODIFY: add vis-network, vis-data
```

---

## Task 1: helm-core usage aggregation + ANSI strip (`usage.rs`)

**Files:** Create `crates/helm-core/src/usage.rs`; Modify `crates/helm-core/src/lib.rs`, `crates/helm-core/Cargo.toml`.

- [ ] **Step 1: Add `regex` and declare the module**

In `crates/helm-core/Cargo.toml` under `[dependencies]` add:
```toml
regex = "1"
```
In `crates/helm-core/src/lib.rs` add:
```rust
pub mod usage;
```

- [ ] **Step 2: Write the failing tests**

Append to `crates/helm-core/src/usage.rs`:
```rust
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
```

- [ ] **Step 3: Run tests to verify they fail**

Run: `cargo test -p helm-core usage::`
Expected: FAIL — `usage_summary`, `strip_ansi`, `UsageSummary` not found.

- [ ] **Step 4: Write the implementation**

Prepend to `crates/helm-core/src/usage.rs`:
```rust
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
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `cargo test -p helm-core usage::`
Expected: 3 tests PASS.

- [ ] **Step 6: Commit**

```bash
git add crates/helm-core/src/usage.rs crates/helm-core/src/lib.rs crates/helm-core/Cargo.toml
git commit -m "feat(core): usage-summary aggregation and ANSI stripping"
```

---

## Task 2: helm-core `/usage` text parser (`usage_report.rs`)

**Files:** Create `crates/helm-core/src/usage_report.rs`; Modify `crates/helm-core/src/lib.rs`.

- [ ] **Step 1: Declare the module**

In `crates/helm-core/src/lib.rs` add:
```rust
pub mod usage_report;
```

- [ ] **Step 2: Write the failing tests**

Append to `crates/helm-core/src/usage_report.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_limit_line() {
        let l = UsageReport::parse_limit("Current session: 44% used · resets 5:10am").unwrap();
        assert_eq!(l.label, "Current session");
        assert_eq!(l.percent, 44);
        assert_eq!(l.resets.as_deref(), Some("5:10am"));
    }

    #[test]
    fn non_limit_line_is_none() {
        assert!(UsageReport::parse_limit("What's contributing").is_none());
    }

    #[test]
    fn parses_limits_and_sections() {
        let text = "Your usage\nCurrent session: 44% used · resets 5:10am\nCurrent week (all models): 12% used · resets Mon\nWhat's contributing\nLast 24h · 1030 requests · 9 sessions\n  claude-opus-4-8: 800 requests\n  claude-sonnet-4-6: 230 requests\nApproximate — does not include all usage";
        let r = UsageReport::parse(text);
        assert_eq!(r.headline.as_deref(), Some("Your usage"));
        assert_eq!(r.limits.len(), 2);
        assert_eq!(r.limits[1].label, "Current week (all models)");
        assert_eq!(r.sections.len(), 1);
        assert_eq!(r.sections[0].title, "Last 24h");
        assert_eq!(r.sections[0].items.len(), 2);
        assert!(r.note.as_deref().unwrap().starts_with("Approximate"));
        assert!(r.has_structure());
    }
}
```

- [ ] **Step 3: Run tests to verify they fail**

Run: `cargo test -p helm-core usage_report::`
Expected: FAIL — symbols not found.

- [ ] **Step 4: Write the implementation**

Prepend to `crates/helm-core/src/usage_report.rs`:
```rust
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UsageLimit {
    pub label: String,
    pub percent: i32,
    pub resets: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UsageSection {
    pub title: String,
    pub subtitle: Option<String>,
    pub items: Vec<String>,
}

/// Structured form of `/usage` text. Falls back to `raw` if nothing structured parsed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UsageReport {
    pub headline: Option<String>,
    pub note: Option<String>,
    pub limits: Vec<UsageLimit>,
    pub sections: Vec<UsageSection>,
    pub raw: String,
}

impl UsageReport {
    pub fn has_structure(&self) -> bool { !self.limits.is_empty() || !self.sections.is_empty() }

    pub fn parse(text: &str) -> UsageReport {
        let mut headline: Option<String> = None;
        let mut note: Option<String> = None;
        let mut limits: Vec<UsageLimit> = Vec::new();
        let mut sections: Vec<UsageSection> = Vec::new();
        let mut current: Option<UsageSection> = None;

        for raw_line in text.split('\n') {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() { continue; }

            if let Some(limit) = Self::parse_limit(trimmed) {
                limits.push(limit);
                continue;
            }

            if trimmed.starts_with("Last ") {
                if let Some(c) = current.take() { sections.push(c); }
                let parts: Vec<&str> = trimmed.split(" · ").collect();
                current = Some(UsageSection {
                    title: parts.first().copied().unwrap_or(trimmed).to_string(),
                    subtitle: if parts.len() > 1 { Some(parts[1..].join(" · ")) } else { None },
                    items: Vec::new(),
                });
                continue;
            }

            let is_indented = raw_line.starts_with(' ') || raw_line.starts_with('\t');
            if is_indented && current.is_some() {
                current.as_mut().unwrap().items.push(trimmed.to_string());
                continue;
            }

            if trimmed.starts_with("Approximate") || trimmed.to_lowercase().contains("does not include") {
                note = Some(trimmed.to_string());
                continue;
            }
            if trimmed.starts_with("What's contributing") {
                if let Some(c) = current.take() { sections.push(c); }
                continue;
            }

            if headline.is_none() && limits.is_empty() && sections.is_empty() && current.is_none() {
                headline = Some(trimmed.to_string());
                continue;
            }
            if let Some(c) = current.as_mut() { c.items.push(trimmed.to_string()); }
        }
        if let Some(c) = current.take() { sections.push(c); }

        UsageReport { headline, note, limits, sections, raw: text.to_string() }
    }

    /// Parse "<label>: <N>% used · resets <when>". Splits on the FIRST colon so
    /// reset times like "5:10am" don't confuse the label split.
    pub fn parse_limit(s: &str) -> Option<UsageLimit> {
        if !s.contains("% used") { return None; }
        let colon = s.find(':')?;
        let label = s[..colon].trim().to_string();
        let rest = s[colon + 1..].trim();
        let pct_end = rest.find("% used")?;
        let percent: i32 = rest[..pct_end].trim().parse().ok()?;
        let resets = rest.find("resets ").map(|i| rest[i + "resets ".len()..].trim().to_string());
        Some(UsageLimit { label, percent, resets })
    }
}
```

- [ ] **Step 4b: Run tests to verify they pass**

Run: `cargo test -p helm-core usage_report::`
Expected: 3 tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/src/usage_report.rs crates/helm-core/src/lib.rs
git commit -m "feat(core): /usage text parser (limits + sections)"
```

---

## Task 3: helm-core knowledge-graph logic (`knowledge_graph.rs`)

**Files:** Create `crates/helm-core/src/knowledge_graph.rs`; Modify `crates/helm-core/src/lib.rs`.

- [ ] **Step 1: Declare the module**

In `crates/helm-core/src/lib.rs` add:
```rust
pub mod knowledge_graph;
```

- [ ] **Step 2: Write the failing tests**

Append to `crates/helm-core/src/knowledge_graph.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    const GRAPH: &str = r#"{
      "directed": true,
      "nodes": [
        {"id":"a","label":"A","community":1,"file_type":"rs","source_location":"a.rs:1"},
        {"id":"b","label":"B"},
        {"id":"c","label":"C"},
        {"id":"d","label":"D"}
      ],
      "links": [
        {"source":"a","target":"b","relation":"calls"},
        {"source":"a","target":"c","relation":"calls"},
        {"source":"a","target":"d","relation":"uses"},
        {"source":"b","target":"c","relation":"calls"}
      ]
    }"#;

    #[test]
    fn reads_counts_from_nodes_and_links() {
        assert_eq!(read_graph_counts(GRAPH), Some((4, 4)));
    }

    #[test]
    fn build_vis_graph_keeps_all_when_under_limit() {
        let g = build_vis_graph(GRAPH, 400).unwrap();
        assert_eq!(g.total_nodes, 4);
        assert_eq!(g.shown_nodes, 4);
        assert!(!g.truncated);
        assert!(g.directed);
        assert_eq!(g.edges.len(), 4);
        let a = g.nodes.iter().find(|n| n.id == "a").unwrap();
        assert_eq!(a.label, "A");
        assert!(a.title.as_deref().unwrap().contains("rs"));
    }

    #[test]
    fn build_vis_graph_keeps_highest_degree_nodes_when_truncated() {
        // degrees: a=3, b=2, c=2, d=1. 'a' is top; b and c tie at 2 and the stable
        // sort keeps original order, so the top-2 is {a, b}.
        let g = build_vis_graph(GRAPH, 2).unwrap();
        assert_eq!(g.total_nodes, 4);
        assert_eq!(g.shown_nodes, 2);
        assert!(g.truncated);
        let kept: Vec<&str> = g.nodes.iter().map(|n| n.id.as_str()).collect();
        assert!(kept.contains(&"a") && kept.contains(&"b"));
        // only edges between kept nodes survive: a->b
        assert_eq!(g.edges.len(), 1);
        assert_eq!((g.edges[0].from.as_str(), g.edges[0].to.as_str()), ("a", "b"));
    }

    #[test]
    fn resolves_python_from_shebang() {
        let script = "#!/opt/py/bin/python3\nimport sys\n";
        assert_eq!(resolve_python_from_shebang(script).as_deref(), Some("/opt/py/bin/python3"));
        assert_eq!(resolve_python_from_shebang("no shebang here"), None);
    }

    #[test]
    fn mcp_config_json_has_space_kg_server() {
        let json = mcp_config_json("/opt/py/bin/python3", &["-m".into(), "graphify.serve".into(), "/g/graph.json".into()]);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["mcpServers"]["space-kg"]["command"], "/opt/py/bin/python3");
        assert_eq!(v["mcpServers"]["space-kg"]["args"][1], "graphify.serve");
    }
}
```

- [ ] **Step 3: Run tests to verify they fail**

Run: `cargo test -p helm-core knowledge_graph::`
Expected: FAIL — symbols not found.

- [ ] **Step 4: Write the implementation**

Prepend to `crates/helm-core/src/knowledge_graph.rs`:
```rust
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct KGStatus {
    pub nodes: usize,
    pub edges: usize,
    pub project_count: usize,
    pub built_at: Option<String>, // ISO timestamp, set by the app crate
}

impl KGStatus {
    pub fn is_built(&self) -> bool { self.built_at.is_some() && self.nodes > 0 }
}

#[derive(Debug, Clone, Serialize)]
pub struct KGBuildResult {
    pub success: bool,
    pub status: KGStatus,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VisNode {
    pub id: String,
    pub label: String,
    pub group: Option<Value>,
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VisEdge {
    pub from: String,
    pub to: String,
    pub label: Option<String>,
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VisGraph {
    pub nodes: Vec<VisNode>,
    pub edges: Vec<VisEdge>,
    pub total_nodes: usize,
    pub shown_nodes: usize,
    pub truncated: bool,
    pub directed: bool,
}

/// Node/edge counts from a graphify `graph.json` (string).
pub fn read_graph_counts(graph_json: &str) -> Option<(usize, usize)> {
    let obj: Value = serde_json::from_str(graph_json).ok()?;
    let nodes = obj.get("nodes").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
    let edges = obj.get("edges").and_then(Value::as_array)
        .or_else(|| obj.get("links").and_then(Value::as_array))
        .map(|a| a.len()).unwrap_or(0);
    Some((nodes, edges))
}

fn id_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Transform a graphify `graph.json` into vis-network nodes/edges, keeping only
/// the `node_limit` highest-degree nodes (and edges among them) for big graphs.
pub fn build_vis_graph(graph_json: &str, node_limit: usize) -> Option<VisGraph> {
    let obj: Value = serde_json::from_str(graph_json).ok()?;
    let raw_nodes = obj.get("nodes").and_then(Value::as_array).cloned().unwrap_or_default();
    let raw_edges = obj.get("links").and_then(Value::as_array)
        .or_else(|| obj.get("edges").and_then(Value::as_array))
        .cloned().unwrap_or_default();
    let directed = obj.get("directed").and_then(Value::as_bool).unwrap_or(false);
    let total_nodes = raw_nodes.len();

    // Degree per node id.
    let mut degree: HashMap<String, i64> = HashMap::new();
    for e in &raw_edges {
        if let Some(s) = e.get("source") { *degree.entry(id_string(s)).or_default() += 1; }
        if let Some(t) = e.get("target") { *degree.entry(id_string(t)).or_default() += 1; }
    }

    // Select nodes: top-N by degree if over the limit.
    let mut selected: Vec<&Value> = raw_nodes.iter().collect();
    if total_nodes > node_limit {
        selected.sort_by(|a, b| {
            let da = a.get("id").map(|id| *degree.get(&id_string(id)).unwrap_or(&0)).unwrap_or(0);
            let db = b.get("id").map(|id| *degree.get(&id_string(id)).unwrap_or(&0)).unwrap_or(0);
            db.cmp(&da)
        });
        selected.truncate(node_limit);
    }
    let keep: HashSet<String> = selected.iter().filter_map(|n| n.get("id").map(id_string)).collect();

    let mut nodes = Vec::with_capacity(selected.len());
    for n in &selected {
        let Some(id) = n.get("id") else { continue; };
        let id_s = id_string(id);
        let label = n.get("label").and_then(Value::as_str).map(String::from).unwrap_or_else(|| id_s.clone());
        let group = n.get("community").cloned();
        let mut tip = n.get("file_type").and_then(Value::as_str).unwrap_or("").to_string();
        if let Some(loc) = n.get("source_location").and_then(Value::as_str) {
            tip = if tip.is_empty() { loc.to_string() } else { format!("{tip} · {loc}") };
        }
        nodes.push(VisNode { id: id_s, label, group, title: (!tip.is_empty()).then_some(tip) });
    }

    let mut edges = Vec::new();
    for e in &raw_edges {
        let (Some(s), Some(t)) = (e.get("source"), e.get("target")) else { continue; };
        let (from, to) = (id_string(s), id_string(t));
        if !keep.contains(&from) || !keep.contains(&to) { continue; }
        let relation = e.get("relation").and_then(Value::as_str).map(String::from);
        edges.push(VisEdge { from, to, label: relation.clone(), title: relation });
    }

    let shown_nodes = nodes.len();
    Some(VisGraph { nodes, edges, total_nodes, shown_nodes, truncated: total_nodes > shown_nodes, directed })
}

/// Resolve the interpreter from a script's `#!` shebang (first line).
pub fn resolve_python_from_shebang(script_text: &str) -> Option<String> {
    let first = script_text.lines().next()?.trim();
    let path = first.strip_prefix("#!")?.trim();
    (!path.is_empty()).then(|| path.to_string())
}

/// The `--mcp-config` JSON wiring graphify's MCP server (`space-kg`).
pub fn mcp_config_json(command: &str, args: &[String]) -> String {
    let object = serde_json::json!({
        "mcpServers": { "space-kg": { "command": command, "args": args } }
    });
    serde_json::to_string_pretty(&object).unwrap_or_else(|_| "{}".to_string())
}
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `cargo test -p helm-core knowledge_graph::`
Expected: 5 tests PASS.

- [ ] **Step 6: Commit**

```bash
git add crates/helm-core/src/knowledge_graph.rs crates/helm-core/src/lib.rs
git commit -m "feat(core): knowledge-graph counts, vis transform, mcp config"
```

---

## Task 4: Session `--mcp-config` support (`session.rs`)

**Files:** Modify `crates/helm-core/src/session.rs`.

- [ ] **Step 1: Update the failing tests**

In `crates/helm-core/src/session.rs`, add to `mod tests`:
```rust
    #[test]
    fn new_session_includes_mcp_config_after_settings() {
        let args = build_new_session_args("sid", None, None, PermissionMode::Default, None, Some(r"C:\mcp.json"));
        assert_eq!(args, vec!["--session-id", "sid", "--mcp-config", r"C:\mcp.json"]);
    }
```
And update the three existing calls to `build_new_session_args(...)` to pass a trailing `None` for the new `mcp_config_path` argument (so they still compile).

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test -p helm-core session::`
Expected: FAIL — `build_new_session_args` takes 5 args, test passes 6.

- [ ] **Step 3: Update the implementation**

In `crates/helm-core/src/session.rs`, change `build_new_session_args` to accept and emit the mcp-config:
```rust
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
```
(`build_resume_args` already accepts `settings_path`; leave it — resume reuses the session's recorded config.)

**Also update the app-crate call site now** so the workspace keeps compiling: in `src-tauri/src/commands.rs`, the `start_session` call to `build_new_session_args(&session_id, prompt.as_deref(), model.as_deref(), permission_mode.unwrap_or(PermissionMode::Default), None)` must pass a trailing `None` for the new `mcp_config_path` arg:
```rust
    let core_args = build_new_session_args(
        &session_id, prompt.as_deref(), model.as_deref(),
        permission_mode.unwrap_or(PermissionMode::Default), None, None,
    );
```
(Task 7 Step 3 replaces this trailing `None` with the real space MCP config.)

- [ ] **Step 4: Run to verify it passes**

Run: `cargo test -p helm-core session::`
Expected: 5 tests PASS (4 existing updated + 1 new).

- [ ] **Step 5: Commit**

```bash
git add crates/helm-core/src/session.rs
git commit -m "feat(core): pass --mcp-config to new sessions"
```

---

## Task 5: Usage commands (`usage_cmd.rs`)

**Files:** Create `src-tauri/src/usage_cmd.rs`; Modify `src-tauri/src/lib.rs`.

- [ ] **Step 1: Write the implementation**

Create `src-tauri/src/usage_cmd.rs`:
```rust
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
    let Some(project) = state.store.lock().project(project_id).cloned() else {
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
    let Some(project) = state.store.lock().project(project_id).cloned() else { return UsageSummary::default(); };
    let Some(dir) = crate::commands::project_transcript_dir(&state, &project) else { return UsageSummary::default(); };
    let text = std::fs::read_to_string(dir.join(format!("{session_id}.jsonl"))).unwrap_or_default();
    usage_summary(&text)
}
```

- [ ] **Step 2: Make two Task-13 helpers callable from this module**

In `src-tauri/src/commands.rs`, change the visibility of `claude_invocation` and `project_transcript_dir` from private `fn` to `pub(crate) fn` (so `usage_cmd.rs` and `kg_cmd.rs` can reuse them). No body changes.

- [ ] **Step 3: Register the module + commands**

In `src-tauri/src/lib.rs` add `mod usage_cmd;` and add to the `generate_handler!` list:
```
usage_cmd::fetch_usage,
usage_cmd::session_usage,
```

- [ ] **Step 4: Build**

Run: `cargo build -p helm`
Expected: compiles.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/usage_cmd.rs src-tauri/src/commands.rs src-tauri/src/lib.rs
git commit -m "feat(app): /usage fetch and per-session token commands"
```

---

## Task 6: Knowledge-graph service (`kg_service.rs`)

**Files:** Create `src-tauri/src/kg_service.rs`.

- [ ] **Step 1: Write the implementation**

Create `src-tauri/src/kg_service.rs`:
```rust
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::io::{BufRead, BufReader};
use uuid::Uuid;

use helm_core::knowledge_graph::{read_graph_counts, KGBuildResult, KGStatus};
use helm_core::model::ClaudeRuntime;
use helm_core::path_map::windows_to_wsl;
use helm_core::transcript_path::encoding_path;

/// `%APPDATA%\Helm\spaces`
pub fn spaces_root() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("Helm").join("spaces")
}
pub fn space_dir(space_id: Uuid) -> PathBuf { spaces_root().join(space_id.to_string()) }
pub fn graph_path(space_id: Uuid) -> PathBuf { space_dir(space_id).join("graph.json") }
pub fn mcp_config_path(space_id: Uuid) -> PathBuf { space_dir(space_id).join("mcp.json") }

/// MCP config path (Windows) iff a built graph + config exist for the space.
pub fn mcp_config_if_built(space_id: Uuid) -> Option<String> {
    let cfg = mcp_config_path(space_id);
    if cfg.exists() && graph_path(space_id).exists() {
        Some(cfg.to_string_lossy().to_string())
    } else { None }
}

/// Current status from the on-disk graph (built_at = graph.json mtime as ISO-ish secs).
pub fn status(space_id: Uuid, project_count: usize) -> KGStatus {
    let gp = graph_path(space_id);
    let Ok(text) = std::fs::read_to_string(&gp) else { return KGStatus { project_count, ..Default::default() }; };
    let (nodes, edges) = read_graph_counts(&text).unwrap_or((0, 0));
    let built_at = std::fs::metadata(&gp).ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs().to_string());
    KGStatus { nodes, edges, project_count, built_at }
}

/// Build a `graphify` command for a path in the given runtime (native graphify.exe
/// vs `wsl -d <distro> --cd <linuxdir> -- graphify`).
fn graphify_cmd(runtime: &ClaudeRuntime, cwd: &str) -> Command {
    match runtime {
        ClaudeRuntime::Native => { let mut c = Command::new("graphify"); c.current_dir(cwd); c }
        ClaudeRuntime::Wsl { distro } => {
            let linux = encoding_path(cwd, runtime).unwrap_or_else(|| cwd.to_string());
            let mut c = Command::new("wsl");
            c.args(["-d", distro, "--cd", &linux, "--", "graphify"]);
            c
        }
    }
}

/// Build the merged space graph from its projects. Blocking; `log` gets progress lines.
pub fn build(
    space_id: Uuid,
    project_paths: &[String],
    runtime: &ClaudeRuntime,
    mut log: impl FnMut(String),
) -> KGBuildResult {
    let existing: Vec<&String> = project_paths.iter().filter(|p| std::path::Path::new(p).exists()
        || matches!(runtime, ClaudeRuntime::Wsl { .. })).collect();
    if existing.is_empty() {
        log("⚠ No project folders to scan.".into());
        return KGBuildResult { success: false, status: KGStatus::default(), message: "No project directories to index.".into() };
    }

    // 1. graphify update per project → each writes graphify-out/graph.json.
    let mut project_graphs: Vec<String> = Vec::new();
    for path in &existing {
        log(format!("▶ Indexing {path}"));
        let mut cmd = graphify_cmd(runtime, path);
        cmd.arg("update").arg(path).stdout(Stdio::piped()).stderr(Stdio::piped());
        if let Ok(mut child) = cmd.spawn() {
            if let Some(out) = child.stdout.take() {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if !line.trim().is_empty() { log(format!("   {line}")); }
                }
            }
            let _ = child.wait();
        }
        // graphify writes graphify-out/graph.json INSIDE the project dir.
        let produced = std::path::Path::new(path).join("graphify-out").join("graph.json");
        if produced.exists() { project_graphs.push(produced.to_string_lossy().to_string()); log("   ✓ graph ready".into()); }
        else { log("   ⚠ no graph produced".into()); }
    }
    if project_graphs.is_empty() {
        return KGBuildResult { success: false, status: KGStatus { project_count: existing.len(), ..Default::default() },
            message: "graphify produced no graph for any project.".into() };
    }

    // 2. Merge (or copy single) into the space graph at %APPDATA%\Helm\spaces\<id>\graph.json.
    let dir = space_dir(space_id);
    let _ = std::fs::create_dir_all(&dir);
    let out = graph_path(space_id);
    let _ = std::fs::remove_file(&out);
    if project_graphs.len() == 1 {
        log("Using single project graph.".into());
        let _ = std::fs::copy(&project_graphs[0], &out);
    } else {
        log(format!("Merging {} project graphs…", project_graphs.len()));
        let mut cmd = graphify_cmd(runtime, &dir.to_string_lossy());
        cmd.arg("merge-graphs");
        for g in &project_graphs { cmd.arg(g); }
        cmd.arg("--out").arg(&out);
        let _ = cmd.output();
    }
    if !out.exists() {
        return KGBuildResult { success: false, status: KGStatus { project_count: existing.len(), ..Default::default() },
            message: "Failed to assemble the space graph.".into() };
    }

    // 3. Write the MCP config. The command claude will run depends on the runtime;
    //    keep it best-effort: native → `graphify serve <winpath>`; WSL → `graphify serve <linuxpath>`
    //    (graphify is on PATH inside the runtime where claude runs).
    let graph_for_runtime = match runtime {
        ClaudeRuntime::Native => out.to_string_lossy().to_string(),
        ClaudeRuntime::Wsl { .. } => windows_to_wsl(&out.to_string_lossy()).unwrap_or_else(|| out.to_string_lossy().to_string()),
    };
    let cfg = helm_core::knowledge_graph::mcp_config_json("graphify", &["serve".into(), graph_for_runtime]);
    let _ = std::fs::write(mcp_config_path(space_id), cfg);
    log("Wrote MCP config (space-kg).".into());

    let (nodes, edges) = read_graph_counts(&std::fs::read_to_string(&out).unwrap_or_default()).unwrap_or((0, 0));
    let built_at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs().to_string());
    log(format!("✓ Done — {nodes} nodes, {edges} edges from {} project(s).", existing.len()));
    KGBuildResult {
        success: true,
        status: KGStatus { nodes, edges, project_count: existing.len(), built_at },
        message: format!("Indexed {} project(s): {nodes} nodes, {edges} edges.", existing.len()),
    }
}
```

> **Note (best-effort):** the MCP `command` is `graphify serve <graph>`. The macOS app used `<python> -m graphify.serve`; we use the `graphify` launcher directly so it works whether graphify is native or WSL-installed, without resolving a python path on Windows. `resolve_python_from_shebang` remains available in helm-core if a python-based command is needed for a specific install. graphify must be on PATH in the runtime where `claude` runs.

- [ ] **Step 2: Register the module**

In `src-tauri/src/lib.rs` add `mod kg_service;`.

- [ ] **Step 3: Build**

Run: `cargo build -p helm`
Expected: compiles.

- [ ] **Step 4: Commit**

```bash
git add src-tauri/src/kg_service.rs src-tauri/src/lib.rs
git commit -m "feat(app): graphify-backed knowledge-graph build service"
```

---

## Task 7: Knowledge-graph commands + session MCP injection (`kg_cmd.rs`, `commands.rs`)

**Files:** Create `src-tauri/src/kg_cmd.rs`; Modify `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/state.rs`.

- [ ] **Step 1: Add a space lookup to the workspace store**

In `crates/helm-core/src/workspace_store.rs` add (inside `impl WorkspaceStore`):
```rust
    /// The space id that owns a project, if any.
    pub fn space_of_project(&self, project_id: Uuid) -> Option<Uuid> {
        self.spaces.iter().find(|s| s.projects.iter().any(|p| p.id == project_id)).map(|s| s.id)
    }
    /// Project paths in a space.
    pub fn project_paths_in_space(&self, space_id: Uuid) -> Vec<String> {
        self.spaces.iter().find(|s| s.id == space_id)
            .map(|s| s.projects.iter().map(|p| p.path.clone()).collect()).unwrap_or_default()
    }
    /// A representative runtime for a space (the first project's runtime).
    pub fn space_runtime(&self, space_id: Uuid) -> Option<crate::model::ClaudeRuntime> {
        self.spaces.iter().find(|s| s.id == space_id)
            .and_then(|s| s.projects.first()).map(|p| p.runtime.clone())
    }
```
Add a quick test in its `mod tests`:
```rust
    #[test]
    fn finds_space_of_project_and_paths() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = WorkspaceStore::load(dir.path().join("w.json"));
        let s = space("S"); let sid = s.id;
        store.add_space(s);
        let p = project(r"C:\a"); let pid = p.id;
        store.add_project(sid, p);
        assert_eq!(store.space_of_project(pid), Some(sid));
        assert_eq!(store.project_paths_in_space(sid), vec![r"C:\a".to_string()]);
    }
```
Run: `cargo test -p helm-core workspace_store::` → PASS. Commit:
```bash
git add crates/helm-core/src/workspace_store.rs
git commit -m "feat(core): workspace space/project lookups for kg"
```

- [ ] **Step 2: Write `kg_cmd.rs`**

Create `src-tauri/src/kg_cmd.rs`:
```rust
use helm_core::knowledge_graph::{build_vis_graph, KGBuildResult, KGStatus, VisGraph};
use helm_core::model::ClaudeRuntime;
use tauri::{AppHandle, Emitter, State};
use uuid::Uuid;

use crate::state::AppState;

#[tauri::command]
pub fn graph_status(state: State<AppState>, space_id: Uuid) -> KGStatus {
    let count = state.store.lock().project_paths_in_space(space_id).len();
    crate::kg_service::status(space_id, count)
}

#[tauri::command]
pub fn get_graph_viz(space_id: Uuid, node_limit: Option<usize>) -> Option<VisGraph> {
    let text = std::fs::read_to_string(crate::kg_service::graph_path(space_id)).ok()?;
    build_vis_graph(&text, node_limit.unwrap_or(400))
}

/// Build the space graph; streams progress on `kg://<space_id>/log` and returns the result.
#[tauri::command]
pub fn build_graph(app: AppHandle, state: State<AppState>, space_id: Uuid) -> KGBuildResult {
    let (paths, runtime) = {
        let store = state.store.lock();
        (store.project_paths_in_space(space_id), store.space_runtime(space_id).unwrap_or(ClaudeRuntime::Native))
    };
    let app_log = app.clone();
    let sid = space_id;
    crate::kg_service::build(space_id, &paths, &runtime, move |line| {
        let _ = app_log.emit(&format!("kg://{sid}/log"), line);
    })
}
```

- [ ] **Step 3: Inject `--mcp-config` into `start_session`**

In `src-tauri/src/commands.rs`, inside `start_session`, after `let session_id = ...` and before building `core_args`, resolve the space's MCP config (runtime-path-translated) and pass it:
```rust
    // If the project's space has a built knowledge graph, inject its MCP config.
    let mcp_config = state.store.lock().space_of_project(project_id)
        .and_then(crate::kg_service::mcp_config_if_built)
        .map(|win_path| match &project.runtime {
            ClaudeRuntime::Native => win_path.clone(),
            ClaudeRuntime::Wsl { .. } => helm_core::path_map::windows_to_wsl(&win_path).unwrap_or(win_path),
        });

    let core_args = build_new_session_args(
        &session_id,
        prompt.as_deref(),
        model.as_deref(),
        permission_mode.unwrap_or(PermissionMode::Default),
        None,
        mcp_config.as_deref(),
    );
```
(Remove the old `build_new_session_args(... None)` call this replaces. The `resume_session` path is unchanged.)

- [ ] **Step 4: Register the module + commands**

In `src-tauri/src/lib.rs` add `mod kg_cmd;` and add to `generate_handler!`:
```
kg_cmd::graph_status,
kg_cmd::get_graph_viz,
kg_cmd::build_graph,
```

- [ ] **Step 5: Build + test**

Run: `cargo build -p helm && cargo test -p helm`
Expected: compiles; existing 3 app tests still pass.

- [ ] **Step 6: Commit**

```bash
git add src-tauri/src/kg_cmd.rs src-tauri/src/commands.rs src-tauri/src/lib.rs
git commit -m "feat(app): kg commands and session mcp-config injection"
```

---

## Task 8: Frontend — API types, Usage view, Graph view + build sheet

**Files:** Modify `src/api.ts`, `src/components/ProjectDetail.tsx`, `src/components/Sidebar.tsx`, `src/App.tsx`, `package.json`; Create `src/components/UsageView.tsx`, `src/components/KnowledgeGraphView.tsx`, `src/components/KnowledgeGraphSheet.tsx`.

- [ ] **Step 1: Add vis-network**

Run:
```bash
npm install vis-network vis-data
```

- [ ] **Step 2: Extend `api.ts`**

Append to `src/api.ts` (before the event helpers):
```ts
export interface UsageSummary {
  turns: number; input_tokens: number; output_tokens: number;
  cache_creation_tokens: number; cache_read_tokens: number; models: string[]; last_context_tokens: number;
}
export interface UsageLimit { label: string; percent: number; resets?: string; }
export interface UsageSection { title: string; subtitle?: string; items: string[]; }
export interface UsageReport { headline?: string; note?: string; limits: UsageLimit[]; sections: UsageSection[]; raw: string; }
export interface UsageResult { report: UsageReport; succeeded: boolean; }

export interface KGStatus { nodes: number; edges: number; project_count: number; built_at?: string; }
export interface KGBuildResult { success: boolean; status: KGStatus; message: string; }
export interface VisNode { id: string; label: string; group?: unknown; title?: string; }
export interface VisEdge { from: string; to: string; label?: string; title?: string; }
export interface VisGraph { nodes: VisNode[]; edges: VisEdge[]; total_nodes: number; shown_nodes: number; truncated: boolean; directed: boolean; }
```
Add to the `api` object:
```ts
  fetchUsage: (projectId: string) => invoke<UsageResult>("fetch_usage", { projectId }),
  sessionUsage: (projectId: string, sessionId: string) => invoke<UsageSummary>("session_usage", { projectId, sessionId }),
  graphStatus: (spaceId: string) => invoke<KGStatus>("graph_status", { spaceId }),
  getGraphViz: (spaceId: string, nodeLimit?: number) => invoke<VisGraph | null>("get_graph_viz", { spaceId, nodeLimit }),
  buildGraph: (spaceId: string) => invoke<KGBuildResult>("build_graph", { spaceId }),
```
Add an event helper at the bottom:
```ts
export function onKgLog(spaceId: string, cb: (line: string) => void): Promise<UnlistenFn> {
  return listen<string>(`kg://${spaceId}/log`, (e) => cb(e.payload));
}
```

- [ ] **Step 3: Write `UsageView.tsx`**

Create `src/components/UsageView.tsx`:
```tsx
import { useEffect, useState } from "react";
import { api, UsageResult, UsageSummary } from "../api";
import { useHelm } from "../store";

export function UsageView({ projectId }: { projectId: string }) {
  const { sessionByProject } = useHelm();
  const sessionId = sessionByProject[projectId];
  const [usage, setUsage] = useState<UsageResult | null>(null);
  const [tokens, setTokens] = useState<UsageSummary | null>(null);
  const [loading, setLoading] = useState(false);

  async function refresh() {
    setLoading(true);
    try { setUsage(await api.fetchUsage(projectId)); } finally { setLoading(false); }
    if (sessionId) setTokens(await api.sessionUsage(projectId, sessionId));
  }
  useEffect(() => { refresh(); /* eslint-disable-next-line */ }, [projectId, sessionId]);

  return (
    <div className="h-full overflow-y-auto p-5 space-y-5">
      <div className="flex items-center justify-between">
        <h2 className="font-semibold">Usage</h2>
        <button onClick={refresh} className="text-xs px-2 py-1 rounded bg-white/10">{loading ? "…" : "Refresh"}</button>
      </div>

      {tokens && !(tokens.turns === 0) && (
        <div className="rounded-lg border border-white/10 p-3 text-sm">
          <div className="text-white/60 mb-2">This session</div>
          <div className="grid grid-cols-3 gap-2">
            <Stat label="Turns" value={tokens.turns} />
            <Stat label="Input" value={tokens.input_tokens} />
            <Stat label="Output" value={tokens.output_tokens} />
            <Stat label="Cache read" value={tokens.cache_read_tokens} />
            <Stat label="Cache write" value={tokens.cache_creation_tokens} />
            <Stat label="Last ctx" value={tokens.last_context_tokens} />
          </div>
        </div>
      )}

      {usage?.report.limits.map((l) => (
        <div key={l.label} className="space-y-1">
          <div className="flex justify-between text-sm"><span>{l.label}</span><span className="text-white/50">{l.percent}%{l.resets ? ` · resets ${l.resets}` : ""}</span></div>
          <div className="h-2 rounded bg-white/10 overflow-hidden"><div className="h-full bg-accent" style={{ width: `${Math.min(l.percent, 100)}%` }} /></div>
        </div>
      ))}

      {usage?.report.sections.map((s) => (
        <div key={s.title} className="rounded-lg border border-white/10 p-3 text-sm">
          <div className="font-medium">{s.title}{s.subtitle ? <span className="text-white/40"> · {s.subtitle}</span> : null}</div>
          <ul className="mt-1 text-white/70 list-disc list-inside">{s.items.map((i, n) => <li key={n}>{i}</li>)}</ul>
        </div>
      ))}

      {usage && !usage.report.limits.length && !usage.report.sections.length && (
        <pre className="text-xs whitespace-pre-wrap text-white/60">{usage.report.raw || "No usage output. Is claude installed for this runtime?"}</pre>
      )}
    </div>
  );
}

function Stat({ label, value }: { label: string; value: number }) {
  return <div><div className="text-white/40 text-[11px]">{label}</div><div className="tabular-nums">{value.toLocaleString()}</div></div>;
}
```

- [ ] **Step 4: Write `KnowledgeGraphView.tsx` (vis-network)**

Create `src/components/KnowledgeGraphView.tsx`:
```tsx
import { useEffect, useRef } from "react";
import { Network } from "vis-network";
import { DataSet } from "vis-data";
import { VisGraph } from "../api";

export function KnowledgeGraphView({ graph }: { graph: VisGraph }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!ref.current) return;
    const nodes = new DataSet(graph.nodes.map((n) => ({ id: n.id, label: n.label, group: n.group as any, title: n.title })));
    const edges = new DataSet(graph.edges.map((e, i) => ({ id: i, from: e.from, to: e.to, title: e.title, label: e.label })));
    const network = new Network(ref.current, { nodes: nodes as any, edges: edges as any }, {
      nodes: { shape: "dot", size: 14, font: { color: "#e0e0e0", size: 13 }, borderWidth: 1 },
      edges: { arrows: graph.directed ? "to" : "", color: { color: "#555", highlight: "#7c5cff", hover: "#888" }, smooth: { enabled: true, type: "continuous", roundness: 0.5 }, font: { size: 0, color: "#888" } },
      physics: { barnesHut: { gravitationalConstant: -9000, springLength: 130, springConstant: 0.03 }, stabilization: { iterations: 250 }, minVelocity: 0.5 },
      interaction: { hover: true, zoomView: true, dragView: true, dragNodes: true, navigationButtons: true, keyboard: true, tooltipDelay: 120 },
    });
    network.on("zoom", (p) => { edges.forEach((e: any) => edges.update({ id: e.id, font: { size: p.scale > 1.3 ? 9 : 0 } } as any)); });
    return () => network.destroy();
  }, [graph]);

  return (
    <div className="relative h-full w-full">
      <div ref={ref} className="h-full w-full" />
      <div className="absolute bottom-2 left-3 text-[11px] text-white/40">
        {graph.truncated ? `showing top ${graph.shown_nodes} of ${graph.total_nodes} nodes (most connected)` : `${graph.shown_nodes} nodes`} · scroll to zoom · drag to pan
      </div>
    </div>
  );
}
```

- [ ] **Step 5: Write `KnowledgeGraphSheet.tsx` (build + status + view)**

Create `src/components/KnowledgeGraphSheet.tsx`:
```tsx
import { useEffect, useRef, useState } from "react";
import { api, KGStatus, VisGraph, onKgLog } from "../api";
import { KnowledgeGraphView } from "./KnowledgeGraphView";

export function KnowledgeGraphSheet({ spaceId, spaceName, onClose }: { spaceId: string; spaceName: string; onClose: () => void; }) {
  const [status, setStatus] = useState<KGStatus | null>(null);
  const [graph, setGraph] = useState<VisGraph | null>(null);
  const [building, setBuilding] = useState(false);
  const [log, setLog] = useState<string[]>([]);
  const logBox = useRef<HTMLDivElement>(null);

  async function loadStatus() { setStatus(await api.graphStatus(spaceId)); }
  async function loadGraph() { setGraph(await api.getGraphViz(spaceId)); }
  useEffect(() => { loadStatus(); loadGraph(); }, [spaceId]);

  async function build() {
    setBuilding(true); setLog([]);
    const un = await onKgLog(spaceId, (line) => {
      setLog((l) => [...l, line]);
      requestAnimationFrame(() => logBox.current?.scrollTo(0, logBox.current.scrollHeight));
    });
    try { await api.buildGraph(spaceId); await loadStatus(); await loadGraph(); }
    finally { setBuilding(false); un(); }
  }

  return (
    <div className="fixed inset-0 bg-black/50 flex items-center justify-center" onClick={onClose}>
      <div className="bg-[#1c1925] rounded-xl w-[80vw] h-[80vh] flex flex-col overflow-hidden" onClick={(e) => e.stopPropagation()}>
        <div className="flex items-center gap-3 px-4 py-2 border-b border-white/10">
          <span className="font-semibold">{spaceName} · Knowledge Graph</span>
          <span className="text-xs text-white/50">{status?.built_at ? `${status.nodes} nodes · ${status.edges} edges` : "not built"}</span>
          <button onClick={build} disabled={building} className="ml-auto text-sm px-3 py-1 rounded bg-accent text-white disabled:opacity-50">{building ? "Building…" : "Build / Rebuild"}</button>
          <button onClick={onClose} className="text-sm px-3 py-1 rounded bg-white/10">Close</button>
        </div>
        <div className="flex-1 min-h-0">
          {graph ? <KnowledgeGraphView graph={graph} /> : <div className="h-full flex items-center justify-center text-white/40 text-sm">No graph yet. Click Build.</div>}
        </div>
        {(building || log.length > 0) && (
          <div ref={logBox} className="h-32 overflow-y-auto border-t border-white/10 p-2 text-[11px] font-mono text-white/60 whitespace-pre-wrap">
            {log.join("\n")}
          </div>
        )}
      </div>
    </div>
  );
}
```

- [ ] **Step 6: Add the Usage tab to `ProjectDetail.tsx`**

In `src/components/ProjectDetail.tsx`: import `UsageView`, extend the `Tab` type and `tabs` array with `"usage"`, and render it:
```tsx
import { UsageView } from "./UsageView";
// type Tab: add "usage"
type Tab = "terminal" | "conversation" | "diffs" | "history" | "usage";
// tabs array: add "usage"
const tabs: Tab[] = ["terminal", "conversation", "diffs", "history", "usage"];
// in the body switch, add:
{tab === "usage" && <UsageView projectId={projectId} />}
```

- [ ] **Step 7: Add a per-space Graph action in `Sidebar.tsx` + host the sheet in `App.tsx`**

In `src/components/Sidebar.tsx`, add an `onOpenGraph(spaceId, spaceName)` prop and, next to the space's "+ Project" button, a small "Graph" button:
```tsx
<button className="text-xs opacity-60 hover:opacity-100" onClick={() => onOpenGraph(s.id, s.name)}>Graph</button>
```
(Add `onOpenGraph: (id: string, name: string) => void` to the Sidebar props.)

In `src/App.tsx`, host the sheet:
```tsx
import { KnowledgeGraphSheet } from "./components/KnowledgeGraphSheet";
// state:
const [graphSpace, setGraphSpace] = useState<{ id: string; name: string } | null>(null);
// pass to Sidebar:
<Sidebar onNewSpace={() => setNewSpace(true)} onOpenGraph={(id, name) => setGraphSpace({ id, name })} />
// render near the other sheets:
{graphSpace && <KnowledgeGraphSheet spaceId={graphSpace.id} spaceName={graphSpace.name} onClose={() => setGraphSpace(null)} />}
```

- [ ] **Step 8: Build the frontend**

Run: `npm run build`
Expected: tsc + vite succeed. Fix any type errors minimally.

- [ ] **Step 9: Commit**

```bash
git add src package.json package-lock.json
git commit -m "feat(ui): usage view and vis-network knowledge-graph sheet"
```

---

## Task 9: Phase 2 verification + tag

- [ ] **Step 1: Full workspace test**

Run: `cargo test --workspace`
Expected: all helm-core tests (Phase 1 + new usage/usage_report/knowledge_graph/session/workspace_store) and the 3 app tests pass.

- [ ] **Step 2: Frontend + release compile**

Run: `npm run build` then `npm run tauri build -- --no-bundle`
Expected: both succeed.

- [ ] **Step 3: Manual smoke (where claude + graphify are installed)**

- Usage tab → shows live `/usage` limits/sections and (with a session) per-session tokens.
- Sidebar → a space's **Graph** → **Build** streams graphify log, then renders the vis-network graph; status shows node/edge counts.
- Start a new session in that space → confirm `--mcp-config` is passed (the `space-kg` MCP server is available to Claude).
Record any failure as a bug task.

- [ ] **Step 4: Commit + tag**

```bash
git commit --allow-empty -m "chore: phase 2 verification"
git tag phase-2-usage-graph
```

---

## Phase 2 Done — Definition

- `cargo test --workspace` green; `npm run build` + release compile green.
- Usage tab renders live `/usage` + per-session tokens.
- Per-space knowledge graph builds via graphify, renders in vis-network, and injects `--mcp-config` into new sessions.

**Deferred to Phase 3:** remote phone-control server, ngrok, Web Push, QR pairing, hook bridge.
