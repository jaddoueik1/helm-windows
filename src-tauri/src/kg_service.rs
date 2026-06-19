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
