use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use helm_core::ngrok_api::public_url_from_tunnels;

/// A running ngrok tunnel (outbound from this machine → public HTTPS URL).
pub struct NgrokTunnel {
    child: Child,
    pub public_url: String,
}

/// Resolve the `ngrok` binary (`where` on Windows, `which` elsewhere).
fn ngrok_path() -> Option<String> {
    let cmd = if cfg!(windows) { "where" } else { "which" };
    let out = Command::new(cmd).arg("ngrok").output().ok()?;
    if !out.status.success() { return None; }
    String::from_utf8_lossy(&out.stdout).lines().next().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Kill stray ngrok agents so our session can establish (free tier = 1 agent).
fn kill_strays() {
    if cfg!(windows) {
        let _ = Command::new("taskkill").args(["/F", "/IM", "ngrok.exe"]).stdout(Stdio::null()).stderr(Stdio::null()).output();
    } else {
        let _ = Command::new("pkill").args(["-f", "ngrok http"]).stdout(Stdio::null()).stderr(Stdio::null()).output();
    }
    std::thread::sleep(Duration::from_millis(1500));
}

/// Raw HTTP/1.0 GET of ngrok's local agent API (avoids a dependency; HTTP/1.0
/// so the server closes the socket → we read to EOF, no chunked decoding).
fn fetch_public_url() -> Option<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", 4040)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream.write_all(b"GET /api/tunnels HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n").ok()?;
    let mut buf = String::new();
    stream.read_to_string(&mut buf).ok()?;
    let body = buf.split("\r\n\r\n").nth(1)?;
    public_url_from_tunnels(body)
}

impl NgrokTunnel {
    /// Start ngrok against `port` and resolve the public URL (polls up to ~20s).
    pub fn start(port: u16) -> Result<NgrokTunnel, String> {
        let ngrok = ngrok_path().ok_or("ngrok not found on PATH")?;
        kill_strays();
        let child = Command::new(ngrok)
            .args(["http", &port.to_string(), "--log=stdout"])
            .stdout(Stdio::null()).stderr(Stdio::null())
            .spawn().map_err(|e| format!("could not launch ngrok: {e}"))?;

        let mut tunnel = NgrokTunnel { child, public_url: String::new() };
        for _ in 0..40 {
            if let Some(url) = fetch_public_url() { tunnel.public_url = url; return Ok(tunnel); }
            std::thread::sleep(Duration::from_millis(500));
        }
        let _ = tunnel.child.kill();
        Err("ngrok started but no tunnel URL appeared (authtoken set?)".into())
    }

    pub fn stop(mut self) { let _ = self.child.kill(); }
}
