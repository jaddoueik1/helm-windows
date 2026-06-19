use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use hkdf::Hkdf;
use sha2::Sha256;
use p256::ecdh::diffie_hellman;
use p256::{PublicKey, SecretKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use aes_gcm::{aead::Aead, Aes128Gcm, Key, KeyInit, Nonce};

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
    let sk = SecretKey::from_slice(private_raw).ok()?;
    Some(b64url(sk.public_key().to_encoded_point(false).as_bytes()))
}

/// VAPID JWT (RFC 8292), ES256 over P-256, signature = raw r‖s (64 bytes).
pub fn vapid_jwt(private_raw: &[u8], audience: &str, subject: &str, exp_epoch: i64) -> Option<String> {
    use p256::ecdsa::{signature::Signer, Signature, SigningKey};
    let sk = SigningKey::from_slice(private_raw).ok()?;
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
    Hkdf::<Sha256>::new(Some(auth), shared_bytes).expand(&info, &mut ikm).ok()?;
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

/// SSRF guard for push endpoints (defense-in-depth — a paired client is already
/// trusted). Require `https` and reject `localhost` or a private/loopback/
/// link-local IP literal. Hostnames (real push services) pass; a hostname that
/// resolves to a private IP is not blocked here (acceptable under the pairing
/// threat model). The send path additionally disables redirect-following.
pub fn is_safe_push_endpoint(endpoint: &str) -> bool {
    use std::net::IpAddr;
    let Some((scheme, rest)) = endpoint.split_once("://") else { return false; };
    if !scheme.eq_ignore_ascii_case("https") { return false; }
    let mut host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if let Some((_, h)) = host.rsplit_once('@') { host = h; } // strip userinfo
    let host = if let Some(inner) = host.strip_prefix('[').and_then(|h| h.split(']').next()) {
        inner // [IPv6]
    } else if let Some((h, p)) = host.rsplit_once(':') {
        if !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()) { h } else { host }
    } else {
        host
    };
    if host.is_empty() || host.eq_ignore_ascii_case("localhost") { return false; }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => !(v4.is_loopback() || v4.is_private() || v4.is_link_local()
            || v4.is_unspecified() || v4.is_broadcast() || v4.octets()[0] == 0),
        Ok(IpAddr::V6(v6)) => {
            let s = v6.segments();
            !(v6.is_loopback() || v6.is_unspecified()
                || (s[0] & 0xfe00) == 0xfc00   // fc00::/7 ULA
                || (s[0] & 0xffc0) == 0xfe80)  // fe80::/10 link-local
        }
        Err(_) => true, // a hostname (public push service)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::SecretKey;
    use p256::elliptic_curve::sec1::ToEncodedPoint;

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

        let ephemeral = SecretKey::from_slice(&as_private).unwrap();
        let pt = ephemeral.public_key().to_encoded_point(false);
        assert_eq!(b64url(pt.as_bytes()), "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8");

        let body = encrypt(plaintext, &ua_public, &auth, &salt, &ephemeral).unwrap();
        assert_eq!(b64url(&body), expected);
    }

    #[test]
    fn push_endpoint_ssrf_guard() {
        assert!(is_safe_push_endpoint("https://fcm.googleapis.com/fcm/send/abc"));
        assert!(is_safe_push_endpoint("https://web.push.apple.com/x"));
        assert!(!is_safe_push_endpoint("http://fcm.googleapis.com/x")); // not https
        assert!(!is_safe_push_endpoint("https://localhost/x"));
        assert!(!is_safe_push_endpoint("https://127.0.0.1/x"));
        assert!(!is_safe_push_endpoint("https://10.0.0.5/x"));
        assert!(!is_safe_push_endpoint("https://192.168.1.1:8080/x"));
        assert!(!is_safe_push_endpoint("https://169.254.1.1/x"));
        assert!(!is_safe_push_endpoint("https://[::1]/x"));
        assert!(!is_safe_push_endpoint("not a url"));
    }
}
