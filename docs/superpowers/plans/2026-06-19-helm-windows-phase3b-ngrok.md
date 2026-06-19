# Helm for Windows — Phase 3b (ngrok Public Tunnel) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development or superpowers:executing-plans. Steps use `- [ ]`.

**Goal:** Optionally expose the running remote server to a public HTTPS URL via **ngrok**, so a phone can pair from anywhere (token encrypted in transit over HTTPS). Wire the public URL into the pairing QR.

**Architecture:** A pure, tested `helm-core` parser turns ngrok's local agent-API JSON into a public URL. The app crate's `ngrok.rs` resolves the `ngrok` binary, kills stray agents (free tier = 1 session), spawns `ngrok http <port> --log=stdout`, and polls `127.0.0.1:4040/api/tunnels` (raw HTTP/1.0 over TCP — no new dependency) until the URL appears. `AppState` gains a tunnel slot; `remote_info` returns the public URL (and the QR encodes it) when the tunnel is up.

**Tech Stack:** existing stack (std `Command`/`TcpStream`; no new crates). **Builds on:** Phase 3a (merged to main).

**Dev/verify note:** Pure parsing is unit-tested on macOS. The actual tunnel needs the `ngrok` binary + an authtoken/account, so it is **manual-only** to verify; the automated gate is `cargo test --workspace` + `npm run build` + the app compiling.

---

## Task 1: helm-core ngrok URL parser (`ngrok_api.rs`)

**Files:** Create `crates/helm-core/src/ngrok_api.rs`; Modify `crates/helm-core/src/lib.rs` (`pub mod ngrok_api;`).

- [ ] **Step 1: Failing test** — append to `crates/helm-core/src/ngrok_api.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_https_public_url() {
        let json = r#"{"tunnels":[
          {"public_url":"http://abc.ngrok.io"},
          {"public_url":"https://abc.ngrok.io"}]}"#;
        assert_eq!(public_url_from_tunnels(json).as_deref(), Some("https://abc.ngrok.io"));
    }

    #[test]
    fn falls_back_to_first_when_no_https() {
        let json = r#"{"tunnels":[{"public_url":"http://only.ngrok.io"}]}"#;
        assert_eq!(public_url_from_tunnels(json).as_deref(), Some("http://only.ngrok.io"));
    }

    #[test]
    fn none_when_empty_or_garbage() {
        assert_eq!(public_url_from_tunnels(r#"{"tunnels":[]}"#), None);
        assert_eq!(public_url_from_tunnels("not json"), None);
    }
}
```

- [ ] **Step 2: Run → FAIL** — `cargo test -p helm-core ngrok_api::`.

- [ ] **Step 3: Implementation** — prepend:
```rust
use serde_json::Value;

/// Extract the public URL from ngrok's `GET /api/tunnels` JSON, preferring an
/// `https://` tunnel, else the first one.
pub fn public_url_from_tunnels(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    let tunnels = v.get("tunnels")?.as_array()?;
    let url_of = |t: &Value| t.get("public_url").and_then(Value::as_str).map(String::from);
    if let Some(https) = tunnels.iter().find(|t| t.get("public_url").and_then(Value::as_str).map(|u| u.starts_with("https")).unwrap_or(false)) {
        return url_of(https);
    }
    tunnels.first().and_then(url_of)
}
```

- [ ] **Step 4: Run → PASS** (3 tests). **Commit:**
```bash
git add crates/helm-core/src/ngrok_api.rs crates/helm-core/src/lib.rs
git commit -m "feat(core): parse ngrok agent-API tunnels JSON"
```

---

## Task 2: ngrok tunnel manager (`ngrok.rs`)

**Files:** Create `src-tauri/src/ngrok.rs`; Modify `src-tauri/src/lib.rs` (`mod ngrok;`).

- [ ] **Step 1: Implementation** — create `src-tauri/src/ngrok.rs`:
```rust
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
```

- [ ] **Step 2: Register + build** — `mod ngrok;` in `lib.rs`; `cargo build -p helm` → compiles.

- [ ] **Step 3: Commit**
```bash
git add src-tauri/src/ngrok.rs src-tauri/src/lib.rs
git commit -m "feat(app): ngrok tunnel manager (resolve, kill strays, spawn, poll)"
```

---

## Task 3: Tunnel state + commands (`state.rs`, `remote_cmd.rs`)

**Files:** Modify `src-tauri/src/state.rs`, `src-tauri/src/remote_cmd.rs`, `src-tauri/src/lib.rs`.

- [ ] **Step 1: Add a tunnel slot** — in `src-tauri/src/state.rs`, add to `AppState`:
```rust
    pub tunnel: Mutex<Option<crate::ngrok::NgrokTunnel>>,
```
and in `new()`: `tunnel: Mutex::new(None),`.

- [ ] **Step 2: Thread the public URL through `remote_cmd.rs`**

In `src-tauri/src/remote_cmd.rs`, add a `public` flag to `RemoteInfo`, make `info_from` take an optional public URL, and add `start_tunnel`/`stop_tunnel`:
```rust
// In RemoteInfo, add:  pub public: bool,

fn info_from(port: u16, token: &str, public_url: Option<&str>) -> RemoteInfo {
    let base = public_url.map(|u| u.to_string()).unwrap_or_else(|| format!("http://{}:{port}", lan_ip()));
    let url = format!("{base}/#{token}");
    RemoteInfo { running: true, port, token: token.to_string(), qr_svg: qr_svg(&url), url, public: public_url.is_some() }
}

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
```
Update the **three existing** `info_from(port, &token)` / `info_from(h.port, &h.token)` call sites in `start_remote` and `remote_info` to pass a trailing `None` for `public_url` — EXCEPT `remote_info`, which should report the live public URL if a tunnel is up:
```rust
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
```
Also: `stop_remote` should drop any tunnel too — add `if let Some(t) = state.tunnel.lock().take() { t.stop(); }` at the top of `stop_remote`.

- [ ] **Step 3: Register commands** — in `lib.rs` `generate_handler!` add:
```
remote_cmd::start_tunnel,
remote_cmd::stop_tunnel,
```

- [ ] **Step 4: Build** — `cargo build -p helm` → compiles.

- [ ] **Step 5: Commit**
```bash
git add src-tauri/src/state.rs src-tauri/src/remote_cmd.rs src-tauri/src/lib.rs
git commit -m "feat(app): start/stop ngrok tunnel; public URL drives the pairing QR"
```

---

## Task 4: Settings tunnel toggle + verify

**Files:** Modify `src/api.ts`, `src/components/SettingsView.tsx`.

- [ ] **Step 1: api.ts** — add `public: boolean;` to the `RemoteInfo` interface, and wrappers:
```ts
  startTunnel: () => invoke<RemoteInfo>("start_tunnel"),
  stopTunnel: () => invoke("stop_tunnel"),
```

- [ ] **Step 2: SettingsView** — inside the `remote?.running` block (after the QR), add a tunnel toggle:
```tsx
<button
  onClick={async () => { remote.public ? (await api.stopTunnel(), setRemote(await api.remoteInfo())) : setRemote(await api.startTunnel()); }}
  className={`text-xs px-2 py-1 rounded ${remote.public ? "bg-red-500/20 text-red-300" : "bg-white/10"}`}
>
  {remote.public ? "Disable public (ngrok)" : "Expose publicly (ngrok)"}
</button>
```
(Place it just below the `<div ...>Scan on a phone…</div>` hint. When `remote.public` is true the URL/QR above already show the public HTTPS URL because `remoteInfo`/`startTunnel` return it.)

- [ ] **Step 3: Build** — `npm run build` → succeeds.

- [ ] **Step 4: Commit + verify + tag**
```bash
git add src/api.ts src/components/SettingsView.tsx
git commit -m "feat(ui): settings ngrok public-tunnel toggle"
```
Then: `cargo test --workspace` + `npm run build` + `npm run tauri build -- --no-bundle` → all green.
```bash
git tag phase-3b-ngrok
```

## Phase 3b Done — Definition
- `cargo test --workspace` + `npm run build` + release compile green.
- With `ngrok` installed + authed, Settings → Remote → "Expose publicly" yields a public HTTPS URL and the QR encodes it (`https://…/#token`). (Tunnel itself verified manually.)

**Deferred:** Phase 3c — Web Push + VAPID + service worker + HookBridge + `/ws/events` + `/internal/attention`.
