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
