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
