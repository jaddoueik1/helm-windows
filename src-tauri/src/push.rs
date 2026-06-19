use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use parking_lot::Mutex;
use helm_core::web_push::{b64url_decode, encrypt, generate_vapid_private_key, is_safe_push_endpoint, vapid_jwt, vapid_public_key_b64url, PushSubscription};
use p256::SecretKey;

fn helm_dir() -> PathBuf { dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("Helm") }
fn vapid_path() -> PathBuf { helm_dir().join("vapid.key") }
fn subs_path() -> PathBuf { helm_dir().join("push-subscriptions.json") }

/// VAPID private key (raw 32 bytes), generated + persisted once.
pub fn vapid_private() -> Vec<u8> {
    if let Ok(b) = std::fs::read(vapid_path()) { if b.len() == 32 { return b; } }
    let key = generate_vapid_private_key();
    crate::secure_fs::ensure_private_dir(&helm_dir());
    crate::secure_fs::write_private(&vapid_path(), &key);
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
        crate::secure_fs::ensure_private_dir(&helm_dir());
        crate::secure_fs::write_private(&subs_path(), &serde_json::to_vec(&*v).unwrap_or_default());
    }
}

/// `scheme://host` of a push endpoint (the VAPID JWT audience).
fn origin_of(endpoint: &str) -> Option<String> {
    let (scheme, rest) = endpoint.split_once("://")?;
    let host = rest.split('/').next()?;
    if host.is_empty() { return None; }
    Some(format!("{scheme}://{host}"))
}

/// Send a push to one subscriber (blocking HTTPS POST). Returns whether accepted.
pub fn send_one(sub: &PushSubscription, payload: &[u8], vapid_raw: &[u8], subject: &str) -> bool {
    if !is_safe_push_endpoint(&sub.endpoint) { return false; } // SSRF guard (defense-in-depth)
    let (Some(p256dh), Some(auth)) = (b64url_decode(&sub.p256dh), b64url_decode(&sub.auth)) else { return false; };
    let salt = rand_16();
    let ephemeral = SecretKey::random(&mut rand_core::OsRng);
    let Some(body) = encrypt(payload, &p256dh, &auth, &salt, &ephemeral) else { return false; };

    let Some(audience) = origin_of(&sub.endpoint) else { return false; };
    let exp = now() + 12 * 3600;
    let (Some(jwt), pubk) = (vapid_jwt(vapid_raw, &audience, subject, exp), vapid_public_key_b64url(vapid_raw).unwrap_or_default()) else { return false; };

    // Disable redirect-following so a push service can't redirect us to an
    // internal address (SSRF re-validation would otherwise be needed).
    let agent = ureq::builder().redirects(0).build();
    agent.post(&sub.endpoint)
        .set("Content-Encoding", "aes128gcm")
        .set("Content-Type", "application/octet-stream")
        .set("TTL", "60")
        .set("Authorization", &format!("vapid t={jwt}, k={pubk}"))
        .send_bytes(&body)
        .map(|r| (200..300).contains(&r.status()))
        .unwrap_or(false)
}

pub fn send_all(store: &Arc<PushStore>, vapid_raw: &[u8], title: &str, body_text: &str) {
    let payload = serde_json::json!({ "title": title, "body": body_text }).to_string();
    let subs = store.subs.lock().clone();
    for s in &subs { let _ = send_one(s, payload.as_bytes(), vapid_raw, "mailto:helm@localhost"); }
}

fn now() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) }
fn rand_16() -> [u8; 16] { use rand::RngCore; let mut b = [0u8; 16]; rand::thread_rng().fill_bytes(&mut b); b }
