use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use parking_lot::Mutex;
use axum::{
    body::Bytes,
    extract::{ws::{Message, WebSocket, WebSocketUpgrade}, Path, Query, State as AxState},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use serde_json::Value;
use uuid::Uuid;
use tauri::AppHandle;

use helm_core::model::ClaudeRuntime;
use helm_core::remote::constant_time_eq;
use helm_core::workspace_store::WorkspaceStore;
use crate::pty_host::PtyHost;
use crate::runtime_probe::DetectedRuntimes;
use crate::commands::{start_session_core, SharedRefs};

#[derive(Clone)]
struct Ctx {
    token: Arc<String>,
    app: AppHandle,
    store: Arc<Mutex<WorkspaceStore>>,
    runtimes: Arc<Mutex<DetectedRuntimes>>,
    sessions: Arc<Mutex<HashMap<String, Arc<PtyHost>>>>,
    push: Arc<crate::push::PushStore>,
    /// Foreground `/ws/events` listeners (attention banners).
    events: Arc<Mutex<Vec<tokio::sync::mpsc::UnboundedSender<String>>>>,
}

/// Handle to a running server: dropping/aborting it stops the server.
pub struct RemoteHandle {
    pub port: u16,
    pub token: String,
    shutdown: tokio::sync::oneshot::Sender<()>,
    _runtime: tokio::runtime::Runtime,
}

impl RemoteHandle {
    pub fn stop(self) { let _ = self.shutdown.send(()); }
}

fn unauth() -> Response { (StatusCode::FORBIDDEN, "forbidden").into_response() }
fn json(v: Value) -> Response {
    ([("content-type", "application/json"), ("cache-control", "no-store")], v.to_string()).into_response()
}
fn header_ok(ctx: &Ctx, headers: &HeaderMap) -> bool {
    headers.get("x-helm-token").and_then(|h| h.to_str().ok())
        .map(|t| constant_time_eq(t, &ctx.token)).unwrap_or(false)
}

const INDEX: &str = include_str!("../remote-assets/index.html");
const SW: &str = include_str!("../remote-assets/sw.js");
const MANIFEST: &str = include_str!("../remote-assets/manifest.webmanifest");
const XTERM_JS: &str = include_str!("../remote-assets/xterm.js");
const XTERM_CSS: &str = include_str!("../remote-assets/xterm.css");
const XTERM_FIT: &str = include_str!("../remote-assets/xterm-fit.js");
pub(crate) const EDITOR: &str = include_str!("../remote-assets/editor.html");
const SP_MARKED: &str = include_str!("../remote-assets/marked.min.js");
const SP_HLJS: &str = include_str!("../remote-assets/highlight.min.js");
const SP_HLCSS: &str = include_str!("../remote-assets/github-dark.min.css");
const SP_DOMPURIFY: &str = include_str!("../remote-assets/dompurify.min.js");

fn asset(body: &'static str, ct: &'static str) -> Response {
    ([("content-type", ct), ("cache-control", "no-store")], body).into_response()
}

/// Validate a Monaco-relative path before it is joined onto the cache dir AND the CDN URL.
pub(crate) fn monaco_rel_ok(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.starts_with('/')
        && !rel.contains('\\')
        && !rel.contains(':')
        && rel.split('/').all(|s| {
            !s.is_empty() && s != ".." && s != "."
                && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
        })
}

pub(crate) fn monaco_ct(rel: &str) -> &'static str {
    if rel.ends_with(".js") { "application/javascript" }
    else if rel.ends_with(".css") { "text/css" }
    else if rel.ends_with(".ttf") { "font/ttf" }
    else if rel.ends_with(".json") { "application/json" }
    else if rel.ends_with(".svg") { "image/svg+xml" }
    else { "application/octet-stream" }
}

/// Return the cached Monaco file bytes, downloading once from jsdelivr and caching to disk.
pub(crate) fn monaco_fetch(rel: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    let base = dirs::config_dir().unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("Helm").join("vendor").join("monaco");
    let path = base.join(rel);
    if let Ok(b) = std::fs::read(&path) { if !b.is_empty() { return Some(b); } }
    let url = format!("https://cdn.jsdelivr.net/npm/monaco-editor@0.52.0/min/vs/{}", rel);
    let resp = ureq::get(&url).call().ok()?;
    let mut bytes = Vec::new();
    resp.into_reader().read_to_end(&mut bytes).ok()?;
    if bytes.is_empty() { return None; }
    if let Some(parent) = path.parent() { let _ = std::fs::create_dir_all(parent); }
    let fname = path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{}.part", fname));
    if std::fs::write(&tmp, &bytes).is_ok() { let _ = std::fs::rename(&tmp, &path); }
    Some(bytes)
}

async fn vs_asset(Path(path): Path<String>) -> Response {
    let rel = path.trim_start_matches('/').to_string();
    if !monaco_rel_ok(&rel) { return (StatusCode::NOT_FOUND, "not found").into_response(); }
    let ct = monaco_ct(&rel);
    let fetched = tokio::task::spawn_blocking(move || monaco_fetch(&rel)).await.ok().flatten();
    match fetched {
        Some(bytes) => ([("content-type", ct), ("cache-control", "public, max-age=31536000")], bytes).into_response(),
        None => (StatusCode::BAD_GATEWAY, "monaco fetch failed").into_response(),
    }
}

/// Start the server on a background tokio runtime. Returns a handle.
pub fn start(app: AppHandle, token: String, port: u16,
             store: Arc<Mutex<WorkspaceStore>>,
             runtimes: Arc<Mutex<DetectedRuntimes>>,
             sessions: Arc<Mutex<HashMap<String, Arc<PtyHost>>>>,
             push: Arc<crate::push::PushStore>) -> std::io::Result<RemoteHandle> {
    let events = Arc::new(Mutex::new(Vec::new()));
    let ctx = Ctx { token: Arc::new(token.clone()), app, store, runtimes, sessions, push, events };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();

    let router = Router::new()
        .route("/", get(|| async { asset(INDEX, "text/html; charset=utf-8") }))
        .route("/sw.js", get(|| async { asset(SW, "application/javascript") }))
        .route("/manifest.webmanifest", get(|| async { asset(MANIFEST, "application/manifest+json") }))
        .route("/xterm.js", get(|| async { asset(XTERM_JS, "application/javascript") }))
        .route("/xterm.css", get(|| async { asset(XTERM_CSS, "text/css") }))
        .route("/xterm-fit.js", get(|| async { asset(XTERM_FIT, "application/javascript") }))
        .route("/api/state", get(api_state))
        .route("/api/browse", get(api_browse))
        .route("/api/session/new", post(api_session_new))
        .route("/api/space/new", post(api_space_new))
        .route("/api/space/rename", post(api_space_rename))
        .route("/api/space/delete", post(api_space_delete))
        .route("/api/project/add", post(api_project_add))
        .route("/api/project/remove", post(api_project_remove))
        .route("/api/mkdir", post(api_mkdir))
        .route("/ws/term/:id", get(ws_term))
        .route("/api/vapid", get(api_vapid))
        .route("/api/push/subscribe", post(api_push_subscribe))
        .route("/ws/events", get(ws_events))
        .route("/internal/attention", post(api_attention))
        .route("/api/git/status", get(api_git_status))
        .route("/api/git/branches", get(api_git_branches))
        .route("/api/git/log", get(api_git_log))
        .route("/api/git/stashes", get(api_git_stashes))
        .route("/api/git/diff", get(api_git_diff))
        .route("/api/git/stage", post(api_git_stage))
        .route("/api/git/unstage", post(api_git_unstage))
        .route("/api/git/stage-all", post(api_git_stage_all))
        .route("/api/git/unstage-all", post(api_git_unstage_all))
        .route("/api/git/commit", post(api_git_commit))
        .route("/api/git/fetch", post(api_git_fetch))
        .route("/api/git/pull", post(api_git_pull))
        .route("/api/git/push", post(api_git_push))
        .route("/api/git/branch/create", post(api_git_branch_create))
        .route("/api/git/branch/switch", post(api_git_branch_switch))
        .route("/api/git/branch/delete", post(api_git_branch_delete))
        .route("/api/git/stash/save", post(api_git_stash_save))
        .route("/api/git/stash/pop", post(api_git_stash_pop))
        .route("/api/git/stash/drop", post(api_git_stash_drop))
        .route("/api/git/discard", post(api_git_discard))
        .route("/api/git/discard-all", post(api_git_discard_all))
        .route("/api/git/init", post(api_git_init))
        .route("/editor", get(|| async { asset(EDITOR, "text/html; charset=utf-8") }))
        .route("/api/file/tree", get(api_file_tree))
        .route("/api/file/read", get(api_file_read))
        .route("/api/file/write", post(api_file_write))
        .route("/api/file/create", post(api_file_create))
        .route("/api/file/rename", post(api_file_rename))
        .route("/api/file/delete", post(api_file_delete))
        .route("/api/file/list-all", get(api_file_list_all))
        .route("/api/file/read-bytes", get(api_file_read_bytes))
        .route("/api/file/search", post(api_file_search))
        .route("/api/file/format", post(api_file_format))
        .route("/vs/*path", get(vs_asset))
        .route("/superpowers/marked.js", get(|| async { asset(SP_MARKED, "application/javascript") }))
        .route("/superpowers/highlight.js", get(|| async { asset(SP_HLJS, "application/javascript") }))
        .route("/superpowers/highlight.css", get(|| async { asset(SP_HLCSS, "text/css") }))
        .route("/superpowers/dompurify.js", get(|| async { asset(SP_DOMPURIFY, "application/javascript") }))
        .route("/api/superpowers/list", get(api_superpowers_list))
        .route("/api/superpowers/read", get(api_superpowers_read))
        .with_state(ctx);

    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    runtime.spawn(async move {
        if let Ok(listener) = tokio::net::TcpListener::bind(addr).await {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async { let _ = rx.await; })
                .await;
        }
    });

    Ok(RemoteHandle { port, token, shutdown: tx, _runtime: runtime })
}

async fn api_state(AxState(ctx): AxState<Ctx>, headers: HeaderMap) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    json(crate::remote_state::state_json(&ctx.store, &ctx.sessions))
}

async fn api_browse(AxState(ctx): AxState<Ctx>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    json(crate::remote_state::browse_json(q.get("path").map(String::as_str).unwrap_or("")))
}

async fn api_session_new(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let Some(pid) = v.get("projectId").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s).ok()) else {
        return (StatusCode::BAD_REQUEST, "missing projectId").into_response();
    };
    let refs = SharedRefs { store: ctx.store.clone(), runtimes: ctx.runtimes.clone(), sessions: ctx.sessions.clone() };
    match start_session_core(&ctx.app, &refs, pid, 80, 24) {
        Ok(sid) => json(serde_json::json!({ "sessionId": sid })),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

fn body_obj(body: &Bytes) -> Value { serde_json::from_slice(body).unwrap_or(Value::Null) }
fn ok_json(ok: bool) -> Response { json(serde_json::json!({ "ok": ok })) }

async fn api_space_new(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let name = v.get("name").and_then(Value::as_str).unwrap_or("");
    if name.is_empty() { return ok_json(false); }
    use helm_core::model::Space;
    ctx.store.lock().add_space(Space { id: Uuid::new_v4(), name: name.into(), symbol: "folder".into(), projects: vec![], description: None });
    ok_json(true)
}
async fn api_space_rename(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let (Some(id), Some(name)) = (v.get("id").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s).ok()), v.get("name").and_then(Value::as_str)) else { return ok_json(false); };
    let mut store = ctx.store.lock();
    let description = store.spaces.iter().find(|s| s.id == id).and_then(|s| s.description.clone());
    store.update_space(id, name.to_string(), description);
    ok_json(true)
}
async fn api_space_delete(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let Some(id) = v.get("id").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s).ok()) else { return ok_json(false); };
    ctx.store.lock().remove_space(id);
    ok_json(true)
}
async fn api_project_add(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let (Some(sid), Some(path)) = (v.get("spaceId").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s).ok()), v.get("path").and_then(Value::as_str)) else { return ok_json(false); };
    ok_json(crate::remote_state::add_project_remote(&ctx.store, &ctx.runtimes, sid, path))
}
async fn api_project_remove(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let Some(id) = v.get("id").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s).ok()) else { return ok_json(false); };
    ctx.store.lock().remove_project(id);
    ok_json(true)
}

/// Create a folder (a single validated component) inside the browsed directory.
async fn api_mkdir(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let (Some(path), Some(name)) = (v.get("path").and_then(Value::as_str), v.get("name").and_then(Value::as_str)) else {
        return json(serde_json::json!({ "ok": false }));
    };
    if path.is_empty() || !helm_core::remote::safe_dir_name(name) {
        return json(serde_json::json!({ "ok": false }));
    }
    let dir = std::path::Path::new(path).join(name);
    let ok = std::fs::create_dir_all(&dir).is_ok() && dir.is_dir();
    json(serde_json::json!({ "ok": ok, "path": dir.to_string_lossy() }))
}

/// Terminal WS: first text frame is the token; then frames are input or a
/// `{"helm_resize":[cols,rows]}` control message. PTY output streams as binary.
async fn ws_term(AxState(ctx): AxState<Ctx>, Path(id): Path<String>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| handle_term(socket, ctx, id))
}

async fn handle_term(mut socket: WebSocket, ctx: Ctx, session_id: String) {
    // First message must be the token.
    let authed = match socket.recv().await {
        Some(Ok(Message::Text(t))) => constant_time_eq(&t, &ctx.token),
        _ => false,
    };
    if !authed { let _ = socket.send(Message::Text("unauthorized".into())).await; return; }

    let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    let sub_id = {
        let sessions = ctx.sessions.lock();
        match sessions.get(&session_id) {
            Some(host) => {
                let tx = out_tx.clone();
                Some((host.clone(), host.subscribe(move |b| { let _ = tx.send(b.to_vec()); })))
            }
            None => None,
        }
    };
    let Some((host, sub)) = sub_id else { return; };

    loop {
        tokio::select! {
            out = out_rx.recv() => match out {
                Some(bytes) => { if socket.send(Message::Binary(bytes)).await.is_err() { break; } }
                None => break,
            },
            inc = socket.recv() => match inc {
                Some(Ok(Message::Text(t))) => {
                    if let Some(dims) = parse_resize(&t) { host.resize(dims.0, dims.1); }
                    else { host.write_input(t.as_bytes()); }
                }
                Some(Ok(Message::Binary(b))) => host.write_input(&b),
                Some(Ok(_)) => {}
                _ => break,
            }
        }
    }
    host.unsubscribe(sub);
}

fn parse_resize(t: &str) -> Option<(u16, u16)> {
    if !t.contains("helm_resize") { return None; }
    let v: Value = serde_json::from_str(t).ok()?;
    let a = v.get("helm_resize")?.as_array()?;
    Some((a.first()?.as_u64()? as u16, a.get(1)?.as_u64()? as u16))
}

async fn api_vapid(AxState(ctx): AxState<Ctx>, headers: HeaderMap) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    json(serde_json::json!({ "publicKey": crate::push::vapid_public() }))
}

async fn api_push_subscribe(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let (Some(ep), Some(p), Some(a)) = (
        v.get("endpoint").and_then(Value::as_str),
        v.get("keys").and_then(|k| k.get("p256dh")).and_then(Value::as_str),
        v.get("keys").and_then(|k| k.get("auth")).and_then(Value::as_str),
    ) else { return json(serde_json::json!({ "ok": false })); };
    if !helm_core::web_push::is_safe_push_endpoint(ep) { return json(serde_json::json!({ "ok": false })); }
    ctx.push.add(helm_core::web_push::PushSubscription { endpoint: ep.into(), p256dh: p.into(), auth: a.into() });
    json(serde_json::json!({ "ok": true }))
}

async fn ws_events(AxState(ctx): AxState<Ctx>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| handle_events(socket, ctx))
}

/// Foreground attention channel: first text frame is the token; then the socket
/// receives attention JSON frames pushed from `/internal/attention`.
async fn handle_events(mut socket: WebSocket, ctx: Ctx) {
    match socket.recv().await {
        Some(Ok(Message::Text(t))) if constant_time_eq(&t, &ctx.token) => {}
        _ => return,
    }
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    ctx.events.lock().push(tx);
    while let Some(msg) = rx.recv().await {
        if socket.send(Message::Text(msg)).await.is_err() { break; }
    }
}

/// Hook endpoint: a session needs attention → foreground banner + Web Push + toast.
async fn api_attention(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let event = v.get("event").and_then(Value::as_str).unwrap_or("");
    let cwd = v.get("cwd").and_then(Value::as_str).unwrap_or("");
    let (title, btext) = helm_core::remote::attention_text(
        event, cwd,
        v.get("message").and_then(Value::as_str).unwrap_or(""),
        v.get("last").and_then(Value::as_str).unwrap_or(""));

    // 1) foreground banner to /ws/events listeners (drop dead senders)
    let msg = serde_json::json!({ "type": "attention", "title": title, "body": btext, "event": event }).to_string();
    ctx.events.lock().retain(|tx| tx.send(msg.clone()).is_ok());
    // 2) background web push (blocking HTTPS — off the async runtime)
    let store = ctx.push.clone();
    let (t2, b2) = (title.clone(), btext.clone());
    std::thread::spawn(move || crate::push::send_all(&store, &crate::push::vapid_private(), &t2, &b2));
    // 3) desktop toast
    use tauri_plugin_notification::NotificationExt;
    let _ = ctx.app.notification().builder().title(title).body(btext).show();

    json(serde_json::json!({ "ok": true }))
}

/// A 26-char (~130-bit) token from the OS CSPRNG.
pub fn random_token() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 26];
    rand::thread_rng().fill_bytes(&mut bytes);
    helm_core::remote::token_from_bytes(&bytes)
}

// ---- Git helpers ----

/// Resolve a project's (path, runtime) from its id string, then drop the store lock
/// (so git ops never run while holding it). Returns None for unknown/invalid ids.
fn resolve_git_path(ctx: &Ctx, id: &str) -> Option<(String, ClaudeRuntime)> {
    let uid = Uuid::parse_str(id).ok()?;
    let store = ctx.store.lock();
    store.project(uid).map(|p| (p.path.clone(), p.runtime.clone()))
}

fn git_no_project() -> Response { json(serde_json::json!({ "ok": false, "stderr": "unknown project" })) }

fn git_bad_arg() -> Response {
    (StatusCode::BAD_REQUEST,
     [("content-type", "application/json")],
     serde_json::json!({ "ok": false, "stderr": "invalid argument" }).to_string()
    ).into_response()
}

/// Read the `projectId` from a parsed body and resolve its (path, runtime).
fn git_body_path(ctx: &Ctx, v: &serde_json::Value) -> Option<(String, ClaudeRuntime)> {
    v.get("projectId").and_then(serde_json::Value::as_str).and_then(|id| resolve_git_path(ctx, id))
}

fn git_str<'a>(v: &'a serde_json::Value, key: &str) -> &'a str {
    v.get(key).and_then(serde_json::Value::as_str).unwrap_or("")
}

/// Replace the absolute project root in an error string with a placeholder, so a remote
/// client never sees server filesystem paths.
pub(crate) fn sanitize_paths(s: &str, root: &str) -> String {
    if root.is_empty() { return s.to_string(); }
    let mut out = s.replace(root, "<project>");
    if let Ok(canon) = std::fs::canonicalize(root) {
        let c = canon.to_string_lossy();
        if c != root { out = out.replace(c.as_ref(), "<project>"); }
    }
    out
}

// ---- File handlers ----

async fn api_file_tree(AxState(ctx): AxState<Ctx>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let Some((path, rt)) = q.get("projectId").and_then(|id| resolve_git_path(&ctx, id)) else { return json(serde_json::json!([])); };
    let rel = q.get("path").cloned().unwrap_or_default();
    let entries = tokio::task::spawn_blocking(move || crate::file_service::list_dir(&path, &rel, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(entries).unwrap_or(serde_json::Value::Null))
}

async fn api_file_read(AxState(ctx): AxState<Ctx>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let Some((path, rt)) = q.get("projectId").and_then(|id| resolve_git_path(&ctx, id)) else { return json(serde_json::json!({ "ok": false, "stderr": "unknown project" })); };
    let rel = q.get("path").cloned().unwrap_or_default();
    let san = path.clone();
    let mut r = tokio::task::spawn_blocking(move || crate::file_service::read_file(&path, &rel, &rt)).await.unwrap_or_default();
    r.stderr = sanitize_paths(&r.stderr, &san);
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_file_write(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let Some((path, rt)) = git_body_path(&ctx, &v) else { return git_no_project(); };
    let rel = git_str(&v, "path").to_string();
    let content = git_str(&v, "content").to_string();
    let san = path.clone();
    let mut r = tokio::task::spawn_blocking(move || crate::file_service::write_file(&path, &rel, &content, &rt)).await.unwrap_or_default();
    r.stderr = sanitize_paths(&r.stderr, &san);
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_file_create(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let Some((path, rt)) = git_body_path(&ctx, &v) else { return git_no_project(); };
    let rel = git_str(&v, "path").to_string();
    let kind = git_str(&v, "kind").to_string();
    let san = path.clone();
    let mut r = tokio::task::spawn_blocking(move || crate::file_service::create(&path, &rel, &kind, &rt)).await.unwrap_or_default();
    r.stderr = sanitize_paths(&r.stderr, &san);
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_file_rename(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let Some((path, rt)) = git_body_path(&ctx, &v) else { return git_no_project(); };
    let from = git_str(&v, "from").to_string();
    let to = git_str(&v, "to").to_string();
    let san = path.clone();
    let mut r = tokio::task::spawn_blocking(move || crate::file_service::rename(&path, &from, &to, &rt)).await.unwrap_or_default();
    r.stderr = sanitize_paths(&r.stderr, &san);
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_file_delete(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let Some((path, rt)) = git_body_path(&ctx, &v) else { return git_no_project(); };
    let rel = git_str(&v, "path").to_string();
    let san = path.clone();
    let mut r = tokio::task::spawn_blocking(move || crate::file_service::delete(&path, &rel, &rt)).await.unwrap_or_default();
    r.stderr = sanitize_paths(&r.stderr, &san);
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_file_list_all(AxState(ctx): AxState<Ctx>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let Some((path, rt)) = q.get("projectId").and_then(|id| resolve_git_path(&ctx, id)) else { return json(serde_json::json!({})); };
    let r = tokio::task::spawn_blocking(move || crate::file_service::list_all(&path, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_file_read_bytes(AxState(ctx): AxState<Ctx>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let Some((path, rt)) = q.get("projectId").and_then(|id| resolve_git_path(&ctx, id)) else { return json(serde_json::json!({ "ok": false, "stderr": "unknown project" })); };
    let rel = q.get("path").cloned().unwrap_or_default();
    let san = path.clone();
    let mut r = tokio::task::spawn_blocking(move || crate::file_service::read_bytes(&path, &rel, &rt)).await.unwrap_or_default();
    r.stderr = sanitize_paths(&r.stderr, &san);
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_file_search(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let Some((path, rt)) = git_body_path(&ctx, &v) else { return git_no_project(); };
    let query = git_str(&v, "query").to_string();
    let regex = v.get("regex").and_then(serde_json::Value::as_bool).unwrap_or(false);
    let ci = v.get("caseInsensitive").and_then(serde_json::Value::as_bool).unwrap_or(false);
    let r = tokio::task::spawn_blocking(move || crate::file_service::search(&path, &query, regex, ci, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_file_format(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let Some((path, rt)) = git_body_path(&ctx, &v) else { return git_no_project(); };
    let rel = git_str(&v, "path").to_string();
    let content = git_str(&v, "content").to_string();
    let san = path.clone();
    let mut r = tokio::task::spawn_blocking(move || crate::file_service::format(&path, &rel, &content, &rt)).await.unwrap_or_default();
    r.stderr = sanitize_paths(&r.stderr, &san);
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

// ---- Git read handlers ----

async fn api_git_status(AxState(ctx): AxState<Ctx>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let Some((path, rt)) = q.get("projectId").and_then(|id| resolve_git_path(&ctx, id)) else { return json(serde_json::json!({})); };
    // A `JoinError` (blocking task panic) deliberately degrades to `Default` (here
    // `GitStatus::default()` → `is_repository:false`); the PWA then shows the init card.
    // The same `.unwrap_or_default()` fallback pattern applies to every git handler below.
    let r = tokio::task::spawn_blocking(move || crate::git_service::status(&path, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_branches(AxState(ctx): AxState<Ctx>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let Some((path, rt)) = q.get("projectId").and_then(|id| resolve_git_path(&ctx, id)) else { return json(serde_json::json!([])); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::branches(&path, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_log(AxState(ctx): AxState<Ctx>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let Some((path, rt)) = q.get("projectId").and_then(|id| resolve_git_path(&ctx, id)) else { return json(serde_json::json!([])); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::log(&path, 50, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_stashes(AxState(ctx): AxState<Ctx>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let Some((path, rt)) = q.get("projectId").and_then(|id| resolve_git_path(&ctx, id)) else { return json(serde_json::json!([])); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::stashes(&path, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_diff(AxState(ctx): AxState<Ctx>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let Some((path, rt)) = q.get("projectId").and_then(|id| resolve_git_path(&ctx, id)) else { return json(serde_json::json!({ "diff": "" })); };
    let file = q.get("file").cloned();
    let sha = q.get("sha").cloned();
    let staged = q.get("staged").map(|s| s == "1").unwrap_or(false);
    if let Some(f) = &file { if !f.is_empty() && !helm_core::git_diff::is_safe_arg(f, true) { return git_bad_arg(); } }
    // Defense-in-depth: the UI only ever sends a hex sha, so reject anything else
    // (e.g. `HEAD:foo` rev-parse forms) even though `is_safe_arg` would allow it.
    if let Some(s) = &sha {
        if !s.is_empty() && (!helm_core::git_diff::is_safe_arg(s, false) || !s.chars().all(|c| c.is_ascii_hexdigit())) {
            return git_bad_arg();
        }
    }
    let diff = tokio::task::spawn_blocking(move || {
        match sha.filter(|s| !s.is_empty()) {
            Some(s) => crate::git_service::commit_diff(&path, &s, &rt),
            None => crate::git_service::diff(&path, &rt, file.as_deref(), staged),
        }
    }).await.unwrap_or_default();
    json(serde_json::json!({ "diff": diff }))
}

// ---- Git mutation handlers ----

async fn api_git_stage(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let file = git_str(&v, "file").to_string();
    if !helm_core::git_diff::is_safe_arg(&file, true) { return git_bad_arg(); }
    let Some((path, rt)) = git_body_path(&ctx, &v) else { return git_no_project(); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::stage(&path, &file, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_unstage(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let file = git_str(&v, "file").to_string();
    if !helm_core::git_diff::is_safe_arg(&file, true) { return git_bad_arg(); }
    let Some((path, rt)) = git_body_path(&ctx, &v) else { return git_no_project(); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::unstage(&path, &file, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_stage_all(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let Some((path, rt)) = git_body_path(&ctx, &body_obj(&body)) else { return git_no_project(); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::stage_all(&path, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_unstage_all(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let Some((path, rt)) = git_body_path(&ctx, &body_obj(&body)) else { return git_no_project(); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::unstage_all(&path, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_commit(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let message = git_str(&v, "message").to_string();
    let Some((path, rt)) = git_body_path(&ctx, &v) else { return git_no_project(); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::commit(&path, &message, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_fetch(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let Some((path, rt)) = git_body_path(&ctx, &body_obj(&body)) else { return git_no_project(); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::fetch(&path, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_pull(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let Some((path, rt)) = git_body_path(&ctx, &body_obj(&body)) else { return git_no_project(); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::pull(&path, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_push(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let Some((path, rt)) = git_body_path(&ctx, &body_obj(&body)) else { return git_no_project(); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::push(&path, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_branch_create(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let name = git_str(&v, "name").to_string();
    if !helm_core::git_diff::is_safe_arg(&name, false) { return git_bad_arg(); }
    let Some((path, rt)) = git_body_path(&ctx, &v) else { return git_no_project(); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::create_branch(&path, &name, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_branch_switch(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let name = git_str(&v, "name").to_string();
    if !helm_core::git_diff::is_safe_arg(&name, false) { return git_bad_arg(); }
    let Some((path, rt)) = git_body_path(&ctx, &v) else { return git_no_project(); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::switch_branch(&path, &name, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_branch_delete(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let name = git_str(&v, "name").to_string();
    if !helm_core::git_diff::is_safe_arg(&name, false) { return git_bad_arg(); }
    let Some((path, rt)) = git_body_path(&ctx, &v) else { return git_no_project(); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::delete_branch(&path, &name, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_stash_save(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let message = v.get("message").and_then(serde_json::Value::as_str).map(str::to_string);
    let Some((path, rt)) = git_body_path(&ctx, &v) else { return git_no_project(); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::stash_save(&path, message.as_deref(), &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_stash_pop(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let index = v.get("index").and_then(serde_json::Value::as_i64).unwrap_or(0) as i32;
    let Some((path, rt)) = git_body_path(&ctx, &v) else { return git_no_project(); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::stash_pop(&path, index, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_stash_drop(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let index = v.get("index").and_then(serde_json::Value::as_i64).unwrap_or(0) as i32;
    let Some((path, rt)) = git_body_path(&ctx, &v) else { return git_no_project(); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::stash_drop(&path, index, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_discard(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let file = git_str(&v, "file").to_string();
    if !helm_core::git_diff::is_safe_arg(&file, true) { return git_bad_arg(); }
    let untracked = v.get("untracked").and_then(serde_json::Value::as_bool).unwrap_or(false);
    let Some((path, rt)) = git_body_path(&ctx, &v) else { return git_no_project(); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::discard(&path, &file, untracked, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_discard_all(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let Some((path, rt)) = git_body_path(&ctx, &body_obj(&body)) else { return git_no_project(); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::discard_all(&path, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_git_init(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let Some((path, rt)) = git_body_path(&ctx, &body_obj(&body)) else { return git_no_project(); };
    let r = tokio::task::spawn_blocking(move || crate::git_service::init_repo(&path, &rt)).await.unwrap_or_default();
    json(serde_json::to_value(r).unwrap_or(serde_json::Value::Null))
}

async fn api_superpowers_list(AxState(ctx): AxState<Ctx>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let Some((path, _)) = q.get("projectId").and_then(|id| resolve_git_path(&ctx, id)) else {
        return json(serde_json::json!({ "available": false, "specs": [], "plans": [] }));
    };
    let listing = helm_core::superpowers::list(std::path::Path::new(&path));
    json(serde_json::to_value(listing).unwrap_or(serde_json::Value::Null))
}

async fn api_superpowers_read(AxState(ctx): AxState<Ctx>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let Some((path, _)) = q.get("projectId").and_then(|id| resolve_git_path(&ctx, id)) else {
        return json(serde_json::json!({ "error": "unknown project" }));
    };
    let rel = q.get("path").cloned().unwrap_or_default();
    match helm_core::superpowers::read(std::path::Path::new(&path), &rel) {
        Ok(text) => json(serde_json::json!({ "content": text })),
        Err(e) => json(serde_json::json!({ "error": e })),
    }
}
