use tauri::http::{Request, Response};
use tauri::{AppHandle, Manager};
use uuid::Uuid;
use helm_core::model::ClaudeRuntime;
use crate::state::AppState;

fn resp(status: u16, ct: &str, body: Vec<u8>) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header("content-type", ct)
        .header("cache-control", "no-store")
        .body(body)
        .unwrap()
}

/// Minimal percent-decoder for query values (editor.html encodes `path` with encodeURIComponent).
fn pct_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hx = |c: u8| (c as char).to_digit(16);
                match (hx(bytes[i + 1]), hx(bytes[i + 2])) {
                    (Some(h), Some(l)) => { out.push((h * 16 + l) as u8); i += 3; }
                    _ => { out.push(bytes[i]); i += 1; }
                }
            }
            b'+' => { out.push(b' '); i += 1; }
            c => { out.push(c); i += 1; }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn query_get(query: Option<&str>, key: &str) -> String {
    let Some(q) = query else { return String::new(); };
    for pair in q.split('&') {
        let mut it = pair.splitn(2, '=');
        if it.next() == Some(key) {
            return pct_decode(it.next().unwrap_or(""));
        }
    }
    String::new()
}

fn resolve(app: &AppHandle, id: &str) -> Option<(String, ClaudeRuntime)> {
    let uid = Uuid::parse_str(id).ok()?;
    let state = app.state::<AppState>();
    let store = state.store.lock();
    store.project(uid).map(|p| (p.path.clone(), p.runtime.clone()))
}

/// Serve the editor app, Monaco assets, and the file API in-process for the native webview.
pub fn handle_editor_request(app: &AppHandle, req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let path = req.uri().path().to_string();
    let query = req.uri().query().map(|s| s.to_string());
    let q = |key: &str| query_get(query.as_deref(), key);

    if path == "/editor" || path == "/" {
        return resp(200, "text/html; charset=utf-8", crate::remote_server::EDITOR.as_bytes().to_vec());
    }
    if let Some(rel) = path.strip_prefix("/vs/") {
        let rel = rel.trim_start_matches('/');
        if crate::remote_server::monaco_rel_ok(rel) {
            if let Some(bytes) = crate::remote_server::monaco_fetch(rel) {
                return resp(200, crate::remote_server::monaco_ct(rel), bytes);
            }
        }
        return resp(404, "text/plain", b"not found".to_vec());
    }
    if path == "/api/state" {
        let state = app.state::<AppState>();
        let v = crate::remote_state::state_json(&state.store, &state.sessions);
        return resp(200, "application/json", v.to_string().into_bytes());
    }

    match path.as_str() {
        "/api/file/tree" => {
            let Some((root, rt)) = resolve(app, &q("projectId")) else { return resp(404, "application/json", b"[]".to_vec()); };
            let entries = crate::file_service::list_dir(&root, &q("path"), &rt);
            resp(200, "application/json", serde_json::to_vec(&entries).unwrap_or_default())
        }
        "/api/file/read" => {
            let Some((root, rt)) = resolve(app, &q("projectId")) else { return resp(404, "application/json", br#"{"ok":false,"stderr":"unknown project"}"#.to_vec()); };
            let mut r = crate::file_service::read_file(&root, &q("path"), &rt);
            r.stderr = crate::remote_server::sanitize_paths(&r.stderr, &root);
            resp(200, "application/json", serde_json::to_vec(&r).unwrap_or_default())
        }
        "/api/file/write" | "/api/file/create" | "/api/file/rename" | "/api/file/delete" => {
            let body: serde_json::Value = serde_json::from_slice(req.body()).unwrap_or(serde_json::Value::Null);
            let bs = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
            let Some((root, rt)) = resolve(app, &bs("projectId")) else { return resp(404, "application/json", br#"{"ok":false,"stderr":"unknown project"}"#.to_vec()); };
            let mut r = match path.as_str() {
                "/api/file/write" => crate::file_service::write_file(&root, &bs("path"), &bs("content"), &rt),
                "/api/file/create" => crate::file_service::create(&root, &bs("path"), &bs("kind"), &rt),
                "/api/file/rename" => crate::file_service::rename(&root, &bs("from"), &bs("to"), &rt),
                _ => crate::file_service::delete(&root, &bs("path"), &rt),
            };
            r.stderr = crate::remote_server::sanitize_paths(&r.stderr, &root);
            resp(200, "application/json", serde_json::to_vec(&r).unwrap_or_default())
        }
        "/api/file/list-all" => {
            let Some((root, rt)) = resolve(app, &q("projectId")) else { return resp(404, "application/json", b"{}".to_vec()); };
            let r = crate::file_service::list_all(&root, &rt);
            resp(200, "application/json", serde_json::to_vec(&r).unwrap_or_default())
        }
        "/api/file/read-bytes" => {
            let Some((root, rt)) = resolve(app, &q("projectId")) else { return resp(404, "application/json", br#"{"ok":false,"stderr":"unknown project"}"#.to_vec()); };
            let mut r = crate::file_service::read_bytes(&root, &q("path"), &rt);
            r.stderr = crate::remote_server::sanitize_paths(&r.stderr, &root);
            resp(200, "application/json", serde_json::to_vec(&r).unwrap_or_default())
        }
        "/api/file/search" => {
            let body: serde_json::Value = serde_json::from_slice(req.body()).unwrap_or(serde_json::Value::Null);
            let bs = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
            let bb = |k: &str| body.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
            let Some((root, rt)) = resolve(app, &bs("projectId")) else { return resp(404, "application/json", b"{}".to_vec()); };
            let r = crate::file_service::search(&root, &bs("query"), bb("regex"), bb("caseInsensitive"), &rt);
            resp(200, "application/json", serde_json::to_vec(&r).unwrap_or_default())
        }
        "/api/file/format" => {
            let body: serde_json::Value = serde_json::from_slice(req.body()).unwrap_or(serde_json::Value::Null);
            let bs = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
            let Some((root, rt)) = resolve(app, &bs("projectId")) else { return resp(404, "application/json", br#"{"ok":false,"stderr":"unknown project"}"#.to_vec()); };
            let mut r = crate::file_service::format(&root, &bs("path"), &bs("content"), &rt);
            r.stderr = crate::remote_server::sanitize_paths(&r.stderr, &root);
            resp(200, "application/json", serde_json::to_vec(&r).unwrap_or_default())
        }
        _ => resp(404, "text/plain", b"not found".to_vec()),
    }
}
