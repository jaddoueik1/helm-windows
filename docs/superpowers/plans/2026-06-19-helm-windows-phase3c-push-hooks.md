# Helm for Windows — Phase 3c (Web Push + Hooks + Attention) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development or superpowers:executing-plans. Steps use `- [ ]`.

**Goal:** Notify the user when a session needs attention. Claude `Notification`/`Stop` hooks POST `/internal/attention`; the foreground PWA shows a live banner over `/ws/events`, the background PWA gets a **Web Push** notification (RFC 8291 + VAPID), and the desktop shows a native toast. Sessions launch with a generated `--settings` hooks file.

**Architecture:** `helm-core` gains a faithful, **RFC-8291-vector-tested** Web Push crypto module (b64url, VAPID keypair + JWT(ES256), `aes128gcm` encrypt) and a pure HookBridge file generator. The app crate persists the VAPID key + push subscriptions, sends pushes (HTTPS POST via `ureq`), adds the server routes (`/api/vapid`, `/api/push/subscribe`, `/ws/events`, `/internal/attention`), installs hooks on remote start, threads the hooks `--settings` into session launches, and shows a desktop toast on attention.

**Tech Stack:** `helm-core` += `base64`, `p256` (ecdh+ecdsa), `hkdf`, `sha2`, `aes-gcm`, `rand_core`; app += `ureq` (TLS). Existing Tauri/axum/React stack. **Builds on:** 3a + 3b (merged).

**Dev/verify note:** The encryption is **proven by the RFC 8291 §5 worked-example vector** as a unit test (no device needed). VAPID-key/b64url helpers are unit-tested. The actual push delivery, hook firing, and `/ws/events` flow need a real phone + Claude run, so they are **manual-only**; the automated gate is `cargo test --workspace` + `npm run build` + compile.

---

## Task 1: helm-core Web Push crypto (`web_push.rs`)

**Files:** Create `crates/helm-core/src/web_push.rs`; Modify `crates/helm-core/src/lib.rs`, `crates/helm-core/Cargo.toml`.

- [ ] **Step 1: Deps + module** — in `crates/helm-core/Cargo.toml` `[dependencies]` add:
```toml
base64 = "0.22"
p256 = { version = "0.13", features = ["ecdh", "ecdsa"] }
hkdf = "0.12"
sha2 = "0.10"
aes-gcm = "0.10"
rand_core = { version = "0.6", features = ["getrandom"] }
```
Add `pub mod web_push;` to `crates/helm-core/src/lib.rs`.

- [ ] **Step 2: Write the failing tests** (ported from the macOS `WebPushTests`, incl. the RFC 8291 vector) — append to `crates/helm-core/src/web_push.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use p256::SecretKey;

    #[test]
    fn base64url_round_trips() {
        let data = [0u8, 1, 2, 250, 255, 65, 66];
        assert_eq!(b64url_decode(&b64url(&data)).unwrap(), data);
    }

    #[test]
    fn vapid_public_key_is_uncompressed_point() {
        let priv_raw = generate_vapid_private_key();
        let pub_b64 = vapid_public_key_b64url(&priv_raw).unwrap();
        let raw = b64url_decode(&pub_b64).unwrap();
        assert_eq!(raw.len(), 65);
        assert_eq!(raw[0], 0x04);
    }

    /// RFC 8291 §5 worked example — proves aes128gcm encryption is correct.
    #[test]
    fn encrypt_matches_rfc8291_vector() {
        let as_private = b64url_decode("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw").unwrap();
        let ua_public = b64url_decode("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4").unwrap();
        let auth = b64url_decode("BTBZMqHH6r4Tts7J_aSIgg").unwrap();
        let salt = b64url_decode("DGv6ra1nlYgDCS1FRnbzlw").unwrap();
        let plaintext = b"When I grow up, I want to be a watermelon";
        let expected = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN";

        let ephemeral = SecretKey::from_bytes(as_private.as_slice().into()).unwrap();
        // sanity: derived public matches the vector
        let pt = ephemeral.public_key().to_encoded_point(false);
        assert_eq!(b64url(pt.as_bytes()), "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8");

        let body = encrypt(plaintext, &ua_public, &auth, &salt, &ephemeral).unwrap();
        assert_eq!(b64url(&body), expected);
    }
}
```

- [ ] **Step 3: Run → FAIL** — `cargo test -p helm-core web_push::`.

- [ ] **Step 4: Implementation** — prepend to `crates/helm-core/src/web_push.rs`:
```rust
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use hkdf::Hkdf;
use sha2::Sha256;
use p256::ecdh::diffie_hellman;
use p256::{PublicKey, SecretKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use aes_gcm::{aead::Aead, Aes128Gcm, Key, KeyInit, Nonce};

pub use p256::elliptic_curve::sec1::ToEncodedPoint as _ToEncodedPoint;

pub fn b64url(data: &[u8]) -> String { URL_SAFE_NO_PAD.encode(data) }
pub fn b64url_decode(s: &str) -> Option<Vec<u8>> { URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')).ok() }

/// A browser push subscription (from the PWA's `pushManager.subscribe()`).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq, Hash)]
pub struct PushSubscription {
    pub endpoint: String,
    pub p256dh: String, // base64url client public key (65 bytes 0x04‖x‖y)
    pub auth: String,   // base64url 16-byte auth secret
}

pub fn generate_vapid_private_key() -> Vec<u8> {
    SecretKey::random(&mut rand_core::OsRng).to_bytes().to_vec()
}

pub fn vapid_public_key_b64url(private_raw: &[u8]) -> Option<String> {
    let sk = SecretKey::from_bytes(private_raw.into()).ok()?;
    Some(b64url(sk.public_key().to_encoded_point(false).as_bytes()))
}

/// VAPID JWT (RFC 8292), ES256 over P-256, signature = raw r‖s (64 bytes).
pub fn vapid_jwt(private_raw: &[u8], audience: &str, subject: &str, exp_epoch: i64) -> Option<String> {
    use p256::ecdsa::{signature::Signer, Signature, SigningKey};
    let sk = SigningKey::from_bytes(private_raw.into()).ok()?;
    let header = b64url(br#"{"typ":"JWT","alg":"ES256"}"#);
    let claims = b64url(format!("{{\"aud\":\"{audience}\",\"exp\":{exp_epoch},\"sub\":\"{subject}\"}}").as_bytes());
    let input = format!("{header}.{claims}");
    let sig: Signature = sk.sign(input.as_bytes());
    Some(format!("{input}.{}", b64url(&sig.to_bytes())))
}

/// Encrypt `payload` for a subscriber (RFC 8291 `aes128gcm`). Salt + ephemeral
/// key are explicit so this is deterministically testable against the RFC vector.
pub fn encrypt(payload: &[u8], p256dh: &[u8], auth: &[u8], salt: &[u8], ephemeral_private: &SecretKey) -> Option<Vec<u8>> {
    let ua_pub = PublicKey::from_sec1_bytes(p256dh).ok()?;
    let shared = diffie_hellman(ephemeral_private.to_nonzero_scalar(), ua_pub.as_affine());
    let shared_bytes = shared.raw_secret_bytes();
    let as_point = ephemeral_private.public_key().to_encoded_point(false);
    let as_pub = as_point.as_bytes(); // 65 bytes

    let mut info = Vec::with_capacity(14 + 65 + 65);
    info.extend_from_slice(b"WebPush: info\0");
    info.extend_from_slice(p256dh);
    info.extend_from_slice(as_pub);

    let mut ikm = [0u8; 32];
    Hkdf::<Sha256>::new(Some(auth), &shared_bytes).expand(&info, &mut ikm).ok()?;
    let mut cek = [0u8; 16];
    Hkdf::<Sha256>::new(Some(salt), &ikm).expand(b"Content-Encoding: aes128gcm\0", &mut cek).ok()?;
    let mut nonce = [0u8; 12];
    Hkdf::<Sha256>::new(Some(salt), &ikm).expand(b"Content-Encoding: nonce\0", &mut nonce).ok()?;

    let mut plaintext = payload.to_vec();
    plaintext.push(0x02); // single-record padding delimiter

    let cipher = Aes128Gcm::new(Key::<Aes128Gcm>::from_slice(&cek));
    let sealed = cipher.encrypt(Nonce::from_slice(&nonce), plaintext.as_ref()).ok()?; // ciphertext‖tag

    let mut body = Vec::new();
    body.extend_from_slice(salt);                   // 16
    body.extend_from_slice(&4096u32.to_be_bytes()); // record size
    body.push(65);                                  // key id length
    body.extend_from_slice(as_pub);                 // server public key (65)
    body.extend_from_slice(&sealed);                // ciphertext + tag
    Some(body)
}
```

- [ ] **Step 5: Run → PASS** (3 tests, incl. the RFC vector). **Commit:**
```bash
git add crates/helm-core/src/web_push.rs crates/helm-core/src/lib.rs crates/helm-core/Cargo.toml
git commit -m "feat(core): RFC 8291 web-push crypto (vector-tested) + VAPID"
```

---

## Task 2: helm-core HookBridge generator (`hook_bridge.rs`)

**Files:** Create `crates/helm-core/src/hook_bridge.rs`; Modify `crates/helm-core/src/lib.rs` (`pub mod hook_bridge;`).

**Context:** Hooks run in Claude's runtime. The script writes hook payloads to a hooks dir and POSTs `/internal/attention` on `Notification`/`Stop`. The script/settings *strings* are pure (given token + port + hooks-dir + attention URL) → testable.

- [ ] **Step 1: Failing test** — append to `crates/helm-core/src/hook_bridge.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_bakes_token_url_and_hooks_dir() {
        let s = hook_script("TKN123", "http://127.0.0.1:8765/internal/attention", "/tmp/hooks");
        assert!(s.contains("TKN123"));
        assert!(s.contains("http://127.0.0.1:8765/internal/attention"));
        assert!(s.contains("/tmp/hooks"));
        assert!(s.contains("Notification") && s.contains("Stop"));
    }

    #[test]
    fn settings_references_the_command_on_all_events() {
        let s = hook_settings_json("python3 '/x/helm-hook.py'");
        assert!(s.contains("SessionStart") && s.contains("UserPromptSubmit")
            && s.contains("Notification") && s.contains("Stop"));
        assert!(s.contains("python3 '/x/helm-hook.py'"));
        // valid JSON
        let _: serde_json::Value = serde_json::from_str(&s).unwrap();
    }
}
```

- [ ] **Step 2: Run → FAIL.**

- [ ] **Step 3: Implementation** — prepend:
```rust
/// The Python hook script: records each session's hook payload to `hooks_dir`,
/// and POSTs `attention_url` (with the pairing token) on Notification/Stop.
pub fn hook_script(token: &str, attention_url: &str, hooks_dir: &str) -> String {
    format!(r#"#!/usr/bin/env python3
import sys, json, os, urllib.request
try:
    obj = json.loads(sys.stdin.read())
except Exception:
    sys.exit(0)
cwd = obj.get("cwd")
event = obj.get("hook_event_name", "")
if cwd:
    hooks_dir = r"{hooks_dir}"
    try:
        os.makedirs(hooks_dir, exist_ok=True)
        name = "".join(c if c.isalnum() else "-" for c in cwd) + ".json"
        with open(os.path.join(hooks_dir, name), "w") as f:
            json.dump(obj, f)
    except Exception:
        pass
if event in ("Notification", "Stop"):
    try:
        body = json.dumps({{
            "event": event,
            "session_id": obj.get("session_id", ""),
            "cwd": cwd or "",
            "message": obj.get("message", ""),
            "last": obj.get("last_assistant_message", ""),
        }}).encode()
        req = urllib.request.Request("{attention_url}", data=body,
            headers={{"Content-Type": "application/json", "x-helm-token": "{token}"}})
        urllib.request.urlopen(req, timeout=3)
    except Exception:
        pass
sys.exit(0)
"#)
}

/// The `--settings` JSON wiring the hook command on the relevant events.
pub fn hook_settings_json(command: &str) -> String {
    let hook = format!(r#"[{{ "hooks": [{{ "type": "command", "command": "{command}" }}] }}]"#);
    format!(r#"{{
  "hooks": {{
    "SessionStart": {hook},
    "UserPromptSubmit": {hook},
    "Notification": {hook},
    "Stop": {hook}
  }}
}}"#)
}
```

- [ ] **Step 4: Run → PASS** (2 tests). **Commit:**
```bash
git add crates/helm-core/src/hook_bridge.rs crates/helm-core/src/lib.rs
git commit -m "feat(core): claude hook script + settings generator"
```

---

## Task 3: App — VAPID key + subscriptions + push send + hooks install (`push.rs`, `hooks.rs`)

**Files:** Create `src-tauri/src/push.rs`, `src-tauri/src/hooks.rs`; Modify `src-tauri/Cargo.toml` (`ureq = "2"`), `src-tauri/src/state.rs`, `src-tauri/src/lib.rs`.

- [ ] **Step 1: Add `ureq`** — in `src-tauri/Cargo.toml`: `ureq = "2"`.

- [ ] **Step 2: `push.rs`** — VAPID key persistence, subscription store, send:
```rust
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use parking_lot::Mutex;
use helm_core::web_push::{b64url, b64url_decode, encrypt, generate_vapid_private_key, vapid_jwt, vapid_public_key_b64url, PushSubscription};
use p256::SecretKey;

fn helm_dir() -> PathBuf { dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("Helm") }
fn vapid_path() -> PathBuf { helm_dir().join("vapid.key") }
fn subs_path() -> PathBuf { helm_dir().join("push-subscriptions.json") }

/// VAPID private key (raw 32 bytes), generated + persisted once.
pub fn vapid_private() -> Vec<u8> {
    if let Ok(b) = std::fs::read(vapid_path()) { if b.len() == 32 { return b; } }
    let key = generate_vapid_private_key();
    let _ = std::fs::create_dir_all(helm_dir());
    let _ = std::fs::write(vapid_path(), &key);
    key
}

pub fn vapid_public() -> String { vapid_public_key_b64url(&vapid_private()).unwrap_or_default() }

#[derive(Default)]
pub struct PushStore { pub subs: Mutex<Vec<PushSubscription>> }

impl PushStore {
    pub fn load() -> Self {
        let subs = std::fs::read(subs_path()).ok()
            .and_then(|b| serde_json::from_slice::<Vec<PushSubscription>>(&b).ok())
            .unwrap_or_default();
        PushStore { subs: Mutex::new(subs) }
    }
    pub fn add(&self, s: PushSubscription) {
        let mut v = self.subs.lock();
        if !v.iter().any(|x| x.endpoint == s.endpoint) { v.push(s); }
        let _ = std::fs::create_dir_all(helm_dir());
        let _ = std::fs::write(subs_path(), serde_json::to_vec(&*v).unwrap_or_default());
    }
}

/// Send a push to one subscriber (blocking HTTPS POST). Returns whether accepted.
pub fn send_one(sub: &PushSubscription, payload: &[u8], vapid_raw: &[u8], subject: &str) -> bool {
    let (Some(p256dh), Some(auth)) = (b64url_decode(&sub.p256dh), b64url_decode(&sub.auth)) else { return false; };
    let salt: [u8; 16] = rand_16();
    let ephemeral = SecretKey::random(&mut rand_core::OsRng);
    let Some(body) = encrypt(payload, &p256dh, &auth, &salt, &ephemeral) else { return false; };

    let Ok(url) = url::Url::parse(&sub.endpoint) else { return false; };
    let host = url.host_str().unwrap_or("");
    let audience = format!("{}://{}", url.scheme(), host);
    let exp = now() + 12 * 3600;
    let (Some(jwt), pubk) = (vapid_jwt(vapid_raw, &audience, subject, exp), vapid_public_key_b64url(vapid_raw).unwrap_or_default()) else { return false; };

    ureq::post(&sub.endpoint)
        .set("Content-Encoding", "aes128gcm")
        .set("Content-Type", "application/octet-stream")
        .set("TTL", "60")
        .set("Authorization", &format!("vapid t={jwt}, k={pubk}"))
        .send_bytes(&body)
        .map(|r| (200..300).contains(&r.status())).unwrap_or(false)
}

pub fn send_all(store: &Arc<PushStore>, vapid_raw: &[u8], title: &str, body_text: &str) {
    let payload = serde_json::json!({ "title": title, "body": body_text }).to_string();
    let subs = store.subs.lock().clone();
    for s in &subs { let _ = send_one(s, payload.as_bytes(), vapid_raw, "mailto:helm@localhost"); }
}

fn now() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) }
fn rand_16() -> [u8; 16] { use rand::RngCore; let mut b = [0u8; 16]; rand::thread_rng().fill_bytes(&mut b); b }

// NB: also add `url = "2"` to Cargo.toml for endpoint parsing (or parse host by hand).
```
*(Add `url = "2"` to `src-tauri/Cargo.toml` too, used above. Alternatively parse the host from the endpoint string without the crate.)*

- [ ] **Step 3: `hooks.rs`** — install the hook files + resolve the `--settings` path:
```rust
use std::path::PathBuf;
use helm_core::hook_bridge::{hook_script, hook_settings_json};

fn helm_dir() -> PathBuf { dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("Helm") }
pub fn hooks_dir() -> PathBuf { helm_dir().join("hooks") }
fn script_path() -> PathBuf { helm_dir().join("helm-hook.py") }
pub fn settings_path() -> PathBuf { helm_dir().join("helm-hooks-settings.json") }

/// Write the hook script + settings, baking in token + port. Idempotent.
pub fn install(token: &str, port: u16) {
    let _ = std::fs::create_dir_all(hooks_dir());
    let attention = format!("http://127.0.0.1:{port}/internal/attention");
    let script = hook_script(token, &attention, &hooks_dir().to_string_lossy());
    let _ = std::fs::write(script_path(), script);
    let cmd = format!("python3 '{}'", script_path().to_string_lossy());
    let _ = std::fs::write(settings_path(), hook_settings_json(&cmd));
}

/// The `--settings` path (Windows) iff installed; None otherwise.
pub fn settings_if_installed() -> Option<String> {
    let p = settings_path();
    p.exists().then(|| p.to_string_lossy().to_string())
}
```

- [ ] **Step 4: AppState** — add a push store (`src-tauri/src/state.rs`):
```rust
    pub push: std::sync::Arc<crate::push::PushStore>,
```
and in `new()`: `push: std::sync::Arc::new(crate::push::PushStore::load()),`.

- [ ] **Step 5: Register + build** — `mod push; mod hooks;` in `lib.rs`; `cargo build -p helm`.

- [ ] **Step 6: Commit**
```bash
git add src-tauri/src/push.rs src-tauri/src/hooks.rs src-tauri/src/state.rs src-tauri/src/lib.rs src-tauri/Cargo.toml
git commit -m "feat(app): vapid key, push subscriptions + send, hook installer"
```

---

## Task 4: Server routes + attention broadcast + session hooks + toast

**Files:** Modify `src-tauri/src/remote_server.rs`, `src-tauri/src/commands.rs`, `src-tauri/src/remote_cmd.rs`.

- [ ] **Step 1: Event sockets + new routes in `remote_server.rs`**

Add to `Ctx`: `push: Arc<crate::push::PushStore>` and `events: Arc<Mutex<Vec<tokio::sync::mpsc::UnboundedSender<String>>>>` (foreground listeners). Pass them through `start(...)` (add params) and from `remote_cmd::start_remote`. Add routes:
```rust
    .route("/api/vapid", get(api_vapid))
    .route("/api/push/subscribe", post(api_push_subscribe))
    .route("/ws/events", get(ws_events))
    .route("/internal/attention", post(api_attention))
```
Handlers:
```rust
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
    ctx.push.add(helm_core::web_push::PushSubscription { endpoint: ep.into(), p256dh: p.into(), auth: a.into() });
    json(serde_json::json!({ "ok": true }))
}
async fn ws_events(AxState(ctx): AxState<Ctx>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| handle_events(socket, ctx))
}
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
async fn api_attention(AxState(ctx): AxState<Ctx>, headers: HeaderMap, body: Bytes) -> Response {
    if !header_ok(&ctx, &headers) { return unauth(); }
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let event = v.get("event").and_then(Value::as_str).unwrap_or("");
    let cwd = v.get("cwd").and_then(Value::as_str).unwrap_or("");
    let (title, btext) = helm_core::remote::attention_text(
        event, cwd, v.get("message").and_then(Value::as_str).unwrap_or(""), v.get("last").and_then(Value::as_str).unwrap_or(""));
    // 1) foreground banner to /ws/events listeners
    let json_msg = serde_json::json!({ "type": "attention", "title": title, "body": btext, "event": event }).to_string();
    ctx.events.lock().retain(|tx| tx.send(json_msg.clone()).is_ok());
    // 2) background web push
    let store = ctx.push.clone(); let vapid = crate::push::vapid_private();
    let (t2, b2) = (title.clone(), btext.clone());
    std::thread::spawn(move || crate::push::send_all(&store, &vapid, &t2, &b2));
    // 3) desktop toast
    use tauri_plugin_notification::NotificationExt;
    let _ = ctx.app.notification().builder().title(&title).body(&btext).show();
    json(serde_json::json!({ "ok": true }))
}
```
(Build the `events` Vec in `start()` and store it on `RemoteHandle` too if you want `start_remote` to keep a reference; simplest is to create it inside `start()` and clone into `Ctx`.)

- [ ] **Step 2: Install hooks on remote start + thread settings into sessions**

In `src-tauri/src/remote_cmd.rs` `start_remote`, after the server starts, call `crate::hooks::install(&token, port);`. Pass `state.push.clone()` into `crate::remote_server::start(...)` (new param).

In `src-tauri/src/commands.rs`, both `start_session` and `start_session_core` should pass the hooks `--settings` file when installed (runtime-path-translated), via the existing `settings_path` arg of `build_new_session_args`:
```rust
    let settings = crate::hooks::settings_if_installed().map(|win| match &project.runtime {
        ClaudeRuntime::Native => win.clone(),
        ClaudeRuntime::Wsl { .. } => helm_core::path_map::windows_to_wsl(&win).unwrap_or(win),
    });
    // ...pass settings.as_deref() as the 5th arg (settings_path) of build_new_session_args.
```
(Replace the current `None` settings arg in both call sites.)

- [ ] **Step 3: Build** — `cargo build -p helm`. Fix signature/borrow issues (esp. `start()`'s new params and the `events` Vec lifetime). Re-run until it compiles.

- [ ] **Step 4: Commit**
```bash
git add src-tauri/src
git commit -m "feat(app): attention routes (events/vapid/subscribe/attention), session hooks, desktop toast"
```

---

## Task 5: Verify + tag

- [ ] **Step 1** — `cargo test --workspace` → all pass (incl. the RFC 8291 vector + hook generator tests).
- [ ] **Step 2** — `npm run build` + `npm run tauri build -- --no-bundle` → green.
- [ ] **Step 3: Manual** (where a phone + claude are available): add the PWA to the home screen, grant notifications → it registers the service worker + subscribes; run a session that hits a `Notification`/`Stop` hook → confirm a foreground banner (PWA open), a background push (PWA closed), and a desktop toast.
- [ ] **Step 4: Commit + tag**
```bash
git commit --allow-empty -m "chore: phase 3c verification"
git tag phase-3c-push-hooks
```

## Phase 3c Done — Definition
- `cargo test --workspace` (incl. the RFC 8291 vector) + `npm run build` + release compile green.
- The full attention path is wired: hooks → `/internal/attention` → foreground `/ws/events` banner + background Web Push + desktop toast; sessions launch with the hooks `--settings`.

**This completes Phase 3 (remote phone control) and the planned Helm-for-Windows feature parity** (Phases 1, 2, 3a, 3b, 3c). Remaining work is Windows-target verification (MSI bundle, real-device/CI smoke), not new features.
