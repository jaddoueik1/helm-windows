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

fn asset(body: &'static str, ct: &'static str) -> Response {
    ([("content-type", ct), ("cache-control", "no-store")], body).into_response()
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
    ctx.store.lock().add_space(Space { id: Uuid::new_v4(), name: name.into(), symbol: "folder".into(), projects: vec![] });
    ok_json(true)
}
async fn api_space_rename(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v = body_obj(&body);
    let (Some(id), Some(name)) = (v.get("id").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s).ok()), v.get("name").and_then(Value::as_str)) else { return ok_json(false); };
    let mut store = ctx.store.lock();
    if let Some(s) = store.spaces.iter_mut().find(|s| s.id == id) { s.name = name.to_string(); }
    let _ = store.save();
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
