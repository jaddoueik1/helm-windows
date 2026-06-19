use serde::Serialize;
use tauri::{AppHandle, State};
use crate::state::AppState;

#[derive(Serialize)]
pub struct RemoteInfo {
    pub running: bool,
    pub port: u16,
    pub token: String,
    /// `http://<lan-ip>:<port>/#<token>` — scanning the QR auto-pairs (token in
    /// the URL fragment, never sent to the server).
    pub url: String,
    pub qr_svg: String,
}

fn lan_ip() -> String {
    // Best-effort: connect a UDP socket to a public addr to learn our LAN ip.
    use std::net::UdpSocket;
    UdpSocket::bind("0.0.0.0:0").ok()
        .and_then(|s| { s.connect("8.8.8.8:80").ok()?; s.local_addr().ok() })
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|| "127.0.0.1".into())
}

fn qr_svg(data: &str) -> String {
    use qrcode::{QrCode, render::svg};
    match QrCode::new(data.as_bytes()) {
        Ok(code) => code.render::<svg::Color>().min_dimensions(220, 220)
            .dark_color(svg::Color("#111116")).light_color(svg::Color("#ffffff")).build(),
        Err(_) => String::new(),
    }
}

#[tauri::command]
pub fn start_remote(app: AppHandle, state: State<AppState>, port: Option<u16>) -> Result<RemoteInfo, String> {
    let mut guard = state.remote.lock();
    if let Some(h) = guard.as_ref() { return Ok(info_from(h.port, &h.token)); }
    let token = crate::remote_server::random_token();
    let port = port.unwrap_or(8765);
    let handle = crate::remote_server::start(
        app, token.clone(), port,
        state.store.clone(), state.runtimes.clone(), state.sessions.clone(),
    ).map_err(|e| e.to_string())?;
    let info = info_from(port, &token);
    *guard = Some(handle);
    Ok(info)
}

#[tauri::command]
pub fn stop_remote(state: State<AppState>) {
    if let Some(h) = state.remote.lock().take() { h.stop(); }
}

#[tauri::command]
pub fn remote_info(state: State<AppState>) -> RemoteInfo {
    match state.remote.lock().as_ref() {
        Some(h) => info_from(h.port, &h.token),
        None => RemoteInfo { running: false, port: 8765, token: String::new(), url: String::new(), qr_svg: String::new() },
    }
}

fn info_from(port: u16, token: &str) -> RemoteInfo {
    let url = format!("http://{}:{port}/#{token}", lan_ip());
    RemoteInfo { running: true, port, token: token.to_string(), qr_svg: qr_svg(&url), url }
}
