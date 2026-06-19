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
    /// True when the URL/QR point at a public ngrok tunnel.
    pub public: bool,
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
    if let Some(h) = guard.as_ref() { return Ok(info_from(h.port, &h.token, None)); }
    let token = crate::remote_server::random_token();
    let port = port.unwrap_or(8765);
    let handle = crate::remote_server::start(
        app, token.clone(), port,
        state.store.clone(), state.runtimes.clone(), state.sessions.clone(), state.push.clone(),
    ).map_err(|e| e.to_string())?;
    // Install Claude hooks (baking in token+port) so sessions can ping /internal/attention.
    crate::hooks::install(&token, port);
    let info = info_from(port, &token, None);
    *guard = Some(handle);
    Ok(info)
}

#[tauri::command]
pub fn stop_remote(state: State<AppState>) {
    if let Some(t) = state.tunnel.lock().take() { t.stop(); }
    if let Some(h) = state.remote.lock().take() { h.stop(); }
}

#[tauri::command]
pub fn remote_info(state: State<AppState>) -> RemoteInfo {
    match state.remote.lock().as_ref() {
        Some(h) => {
            let public = state.tunnel.lock().as_ref().map(|t| t.public_url.clone());
            info_from(h.port, &h.token, public.as_deref())
        }
        None => RemoteInfo { running: false, port: 8765, token: String::new(), url: String::new(), qr_svg: String::new(), public: false },
    }
}

/// Expose the running remote server publicly via ngrok; returns the public URL/QR.
#[tauri::command]
pub fn start_tunnel(state: State<AppState>) -> Result<RemoteInfo, String> {
    let (port, token) = {
        let r = state.remote.lock();
        let h = r.as_ref().ok_or("remote server is not running")?;
        (h.port, h.token.clone())
    };
    if let Some(t) = state.tunnel.lock().as_ref() {
        return Ok(info_from(port, &token, Some(&t.public_url)));
    }
    let tunnel = crate::ngrok::NgrokTunnel::start(port)?;
    let info = info_from(port, &token, Some(&tunnel.public_url));
    *state.tunnel.lock() = Some(tunnel);
    Ok(info)
}

#[tauri::command]
pub fn stop_tunnel(state: State<AppState>) {
    if let Some(t) = state.tunnel.lock().take() { t.stop(); }
}

fn info_from(port: u16, token: &str, public_url: Option<&str>) -> RemoteInfo {
    let base = public_url.map(|u| u.to_string()).unwrap_or_else(|| format!("http://{}:{port}", lan_ip()));
    let url = format!("{base}/#{token}");
    RemoteInfo { running: true, port, token: token.to_string(), qr_svg: qr_svg(&url), url, public: public_url.is_some() }
}
