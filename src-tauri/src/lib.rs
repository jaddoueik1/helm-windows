mod state;
mod runtime_probe;
mod git_service;
mod file_service;
mod pty_host;
mod watcher;
mod commands;
mod notifier;
mod usage_cmd;
mod kg_service;
mod kg_cmd;
mod remote_state;
mod remote_server;
mod remote_cmd;
mod ngrok;
mod push;
mod hooks;
mod secure_fs;
mod editor_protocol;

use state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::new())
        .invoke_handler(tauri::generate_handler![
            commands::load_workspace,
            commands::add_space,
            commands::remove_space,
            commands::update_space,
            commands::add_project,
            commands::remove_project,
            commands::update_project,
            commands::detect_runtimes,
            commands::start_session,
            commands::write_stdin,
            commands::resize_pty,
            commands::read_conversation,
            commands::list_history,
            commands::list_superpowers,
            commands::read_superpowers_doc,
            commands::resume_session,
            commands::git_status,
            commands::git_diff,
            commands::git_commit_diff,
            commands::git_branches,
            commands::git_log,
            commands::git_stashes,
            commands::git_stage,
            commands::git_unstage,
            commands::git_stage_all,
            commands::git_unstage_all,
            commands::git_commit,
            commands::git_fetch,
            commands::git_pull,
            commands::git_push,
            commands::git_create_branch,
            commands::git_switch_branch,
            commands::git_delete_branch,
            commands::git_stash_save,
            commands::git_stash_pop,
            commands::git_stash_drop,
            commands::git_discard,
            commands::git_discard_all,
            commands::git_init,
            notifier::notify_session_exit,
            usage_cmd::fetch_usage,
            usage_cmd::session_usage,
            kg_cmd::graph_status,
            kg_cmd::get_graph_viz,
            kg_cmd::build_graph,
            remote_cmd::start_remote,
            remote_cmd::stop_remote,
            remote_cmd::remote_info,
            remote_cmd::start_tunnel,
            remote_cmd::stop_tunnel,
        ])
        .register_asynchronous_uri_scheme_protocol("helmeditor", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            std::thread::spawn(move || {
                let response = crate::editor_protocol::handle_editor_request(&app, &request);
                responder.respond(response);
            });
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
