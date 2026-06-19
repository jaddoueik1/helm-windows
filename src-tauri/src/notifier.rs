use tauri::AppHandle;
use tauri_plugin_notification::NotificationExt;

/// Fire a Windows toast when a tracked session ends. Invoked from the frontend
/// on a `pty://<id>/exit` event (the frontend knows the human title).
#[tauri::command]
pub fn notify_session_exit(app: AppHandle, title: String, body: String) {
    let _ = app.notification().builder().title(title).body(body).show();
}
