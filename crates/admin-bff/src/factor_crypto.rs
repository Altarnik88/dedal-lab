//! Password hashing, TOTP secret encryption, and recovery-code hashing.
//!
//! Argon2id parameters are the OWASP minimum: 19 MiB, 2 iterations, parallelism 1,
//! 16 byte salt, 32 byte tag, version 0x13. TOTP secrets use AES-256-GCM with the
//! staff id as associated data. The key comes from configuration and is not logged.
//! Recovery codes are HMAC-SHA256 under that same key, so a database copy alone
//! does not reveal them.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};
use hmac::{Hmac, Mac};
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::Sha256;
use subtle::ConstantTimeEq;

pub const ARGON2_MEMORY_KIB: u32 = 19_456;
pub const ARGON2_TIME: u32 = 2;
pub const ARGON2_PARALLELISM: u32 = 1;
pub const ARGON2_OUTPUT_LEN: usize = 32;
pub const SESSION_TTL_SECS: i64 = 30 * 60;
pub const SESSION_ABSOLUTE_SECS: i64 = 8 * 60 * 60;
pub const STEP_UP_TTL_SECS: i64 = 5 * 60;
pub const PENDING_TTL_SECS: i64 = 5 * 60;
pub const LOCKOUT_LIMIT: i64 = 5;
pub const LOCKOUT_WINDOW_MS: i64 = 15 * 60 * 1000;
pub const RECOVERY_CODE_COUNT: usize = 10;

type HmacSha256 = Hmac<Sha256>;

pub fn parse_factor_key(hex_key: &str) -> Option<[u8; 32]> {
    if hex_key.len() != 64 || !hex_key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut key = [0_u8; 32];
    for (index, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex_key[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(key)
}

pub fn staff_runtime_ready(factor_key_hex: &str, rp_id: &str, origin: &str) -> bool {
    if parse_factor_key(factor_key_hex).is_none() || !valid_rp_id(rp_id) {
        return false;
    }
    let Ok(url) = url::Url::parse(origin) else {
        return false;
    };
    if url.scheme() != "https" {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    host == rp_id || host.ends_with(&format!(".{rp_id}"))
}

pub fn valid_login(login: &str) -> bool {
    let bytes = login.as_bytes();
    (3..=32).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes[1..]
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

pub fn valid_password(password: &str) -> bool {
    let length = password.chars().count();
    (12..=128).contains(&length) && !password.chars().any(|ch| ch.is_control())
}

pub fn valid_passkey_label(label: &str) -> bool {
    let length = label.chars().count();
    (1..=40).contains(&length) && !label.chars().any(|ch| ch.is_control())
}

pub fn random_bytes(len: usize) -> Vec<u8> {
    let mut bytes = vec![0_u8; len];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

pub fn hash_password(password: &str) -> Result<String, ()> {
    let argon = argon2id()?;
    let salt = SaltString::generate(&mut OsRng);
    argon
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|_| ())
}

pub fn verify_password(phc: &str, password: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(phc) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

pub fn encrypt_secret(key: &[u8; 32], aad: &[u8], secret: &[u8]) -> Result<(Vec<u8>, Vec<u8>), ()> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| ())?;
    let mut nonce_bytes = [0_u8; 12];
    OsRng.fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, Payload { msg: secret, aad })
        .map_err(|_| ())?;
    Ok((nonce_bytes.to_vec(), ciphertext))
}

pub fn decrypt_secret(
    key: &[u8; 32],
    aad: &[u8],
    nonce: &[u8],
    ciphertext: &[u8],
) -> Option<Vec<u8>> {
    if nonce.len() != 12 {
        return None;
    }
    let cipher = Aes256Gcm::new_from_slice(key).ok()?;
    cipher
        .decrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .ok()
}

pub fn qr_svg(uri: &str) -> Result<String, ()> {
    let code = qrcode::QrCode::new(uri.as_bytes()).map_err(|_| ())?;
    Ok(code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(220, 220)
        .build())
}

pub fn new_recovery_codes() -> Vec<String> {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    (0..RECOVERY_CODE_COUNT)
        .map(|_| {
            let mut raw = [0_u8; 12];
            OsRng.fill_bytes(&mut raw);
            let chars: String = raw
                .iter()
                .map(|byte| ALPHABET[(*byte as usize) % ALPHABET.len()] as char)
                .collect();
            format!("{}-{}-{}", &chars[0..4], &chars[4..8], &chars[8..12])
        })
        .collect()
}

pub fn normalize_recovery(code: &str) -> String {
    code.chars()
        .filter(|ch| *ch != '-' && !ch.is_whitespace())
        .flat_map(|ch| ch.to_uppercase())
        .collect()
}

pub fn recovery_hash(key: &[u8; 32], code: &str) -> [u8; 32] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(key).expect("hmac accepts a 32 byte key");
    mac.update(normalize_recovery(code).as_bytes());
    let bytes = mac.finalize().into_bytes();
    let mut out = [0_u8; 32];
    out.copy_from_slice(&bytes);
    out
}

pub fn recovery_hash_matches(key: &[u8; 32], code: &str, stored: &[u8]) -> bool {
    let digest = recovery_hash(key, code);
    stored.len() == digest.len() && bool::from(digest.as_slice().ct_eq(stored))
}

fn argon2id() -> Result<Argon2<'static>, ()> {
    let params = Params::new(
        ARGON2_MEMORY_KIB,
        ARGON2_TIME,
        ARGON2_PARALLELISM,
        Some(ARGON2_OUTPUT_LEN),
    )
    .map_err(|_| ())?;
    Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
}

fn valid_rp_id(rp_id: &str) -> bool {
    if rp_id.is_empty() || rp_id.len() > 253 || rp_id.starts_with('.') || rp_id.ends_with('.') {
        return false;
    }
    if rp_id.contains('/') || rp_id.contains(':') || rp_id.contains(' ') {
        return false;
    }
    let labels: Vec<&str> = rp_id.split('.').collect();
    if labels
        .iter()
        .any(|label| label.is_empty() || label.len() > 63)
    {
        return false;
    }
    !rp_id
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'.')
        && rp_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ua_sa_argon2id_phc_records_the_documented_params() {
        let phc = hash_password("local-fixture-pass-1").expect("hash");
        assert!(phc.starts_with("$argon2id$"), "{phc}");
        assert!(phc.contains("m=19456"), "{phc}");
        assert!(phc.contains("t=2"), "{phc}");
        assert!(phc.contains("p=1"), "{phc}");
        assert!(verify_password(&phc, "local-fixture-pass-1"));
        assert!(!verify_password(&phc, "local-fixture-pass-2"));
    }

    #[test]
    fn ua_sa_totp_secret_is_bound_to_the_staff_id() {
        let key = [7_u8; 32];
        let secret = b"0123456789abcdefghij";
        let (nonce, ciphertext) = encrypt_secret(&key, b"staff-1", secret).expect("encrypt");
        assert_eq!(
            decrypt_secret(&key, b"staff-1", &nonce, &ciphertext).as_deref(),
            Some(&secret[..])
        );
        assert!(decrypt_secret(&key, b"staff-2", &nonce, &ciphertext).is_none());
        assert!(decrypt_secret(&[8_u8; 32], b"staff-1", &nonce, &ciphertext).is_none());
    }

    #[test]
    fn ua_sa_factor_key_and_runtime_ready_reject_incomplete_config() {
        let key = "ab".repeat(32);
        assert!(parse_factor_key(&key).is_some());
        assert!(parse_factor_key(&key[..63]).is_none());
        assert!(parse_factor_key(&format!("{key}zz")).is_none());
        assert!(staff_runtime_ready(
            &key,
            "localhost",
            "https://localhost:8443"
        ));
        assert!(!staff_runtime_ready(
            &key,
            "localhost",
            "http://localhost:8443"
        ));
        assert!(!staff_runtime_ready(&key, "127.0.0.1", "https://127.0.0.1"));
        assert!(!staff_runtime_ready("11", "localhost", "https://localhost"));
        assert!(valid_login("owner"));
        assert!(!valid_login("Owner"));
        assert!(!valid_login("a@b"));
        assert!(valid_password("local-fixture-pass-1"));
        assert!(!valid_password("short-pass"));
    }

    #[test]
    fn ua_sa_recovery_hash_ignores_dashes_and_needs_the_key() {
        let key = [3_u8; 32];
        let code = "ABCD-EFGH-JKLM";
        let digest = recovery_hash(&key, code);
        assert!(recovery_hash_matches(&key, "abcdefghjklm", &digest));
        assert!(!recovery_hash_matches(&[4_u8; 32], code, &digest));
        let codes = new_recovery_codes();
        assert_eq!(codes.len(), RECOVERY_CODE_COUNT);
        assert!(codes
            .iter()
            .all(|item| item.len() == 14 && item.matches('-').count() == 2));
    }
}
