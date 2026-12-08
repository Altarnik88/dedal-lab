use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

pub const SIG_VERSION: &str = "ua-sig-v2";
pub const MAX_LIFETIME_SECS: i64 = 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInput<'a> {
    pub key_id: &'a str,
    pub issued_at: i64,
    pub expires_at: i64,
    pub nonce: &'a str,
    pub actor: &'a str,
    pub capability: &'a str,
    pub method: &'a str,
    pub authority: &'a str,
    pub path_and_query: &'a str,
    pub body: &'a [u8],
    pub idempotency_key: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedHeaders {
    pub key_id: String,
    pub actor: String,
    pub capability: String,
    pub nonce: String,
    pub issued_at: i64,
    pub expires_at: i64,
    pub content_sha256: String,
    pub signature: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SignError {
    #[error("signature field contains a line break")]
    IllegalField,
    #[error("lifetime is outside 1..=60 seconds")]
    Lifetime,
    #[error("signing key is missing or outside its window")]
    Key,
    #[error("content hash does not match the body")]
    ContentHash,
    #[error("signature does not match")]
    Signature,
    #[error("signed request is expired or not yet valid")]
    Window,
}

#[derive(Debug, Clone)]
pub struct SigningKey {
    pub id: String,
    pub secret: Vec<u8>,
    pub not_before: i64,
    pub not_after: i64,
}

impl SigningKey {
    pub fn covers(&self, issued_at: i64) -> bool {
        self.not_before <= issued_at && issued_at < self.not_after
    }
}

pub fn content_sha256(body: &[u8]) -> String {
    hex::encode(Sha256::digest(body))
}

pub fn normalize_authority(scheme: &str, host: &str, port: u16) -> Result<String, SignError> {
    let scheme = scheme.trim().to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(SignError::IllegalField);
    }
    let host = normalize_host(host)?;
    Ok(format!("{scheme}://{host}:{port}"))
}

fn normalize_host(host: &str) -> Result<String, SignError> {
    let trimmed = host.trim().trim_end_matches('.').to_ascii_lowercase();
    let bare = trimmed
        .strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
        .unwrap_or(trimmed.as_str());
    if bare.is_empty() || bare.contains(['\n', '\r', ' ', '/', '\\', '@', '?', '#']) {
        return Err(SignError::IllegalField);
    }
    let canonical = if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
        ip.to_string()
    } else {
        bare.to_owned()
    };
    if canonical.contains(':') {
        Ok(format!("[{canonical}]"))
    } else {
        Ok(canonical)
    }
}

pub fn canonical(input: &SignInput<'_>) -> Result<String, SignError> {
    for field in [
        input.key_id,
        input.nonce,
        input.actor,
        input.capability,
        input.method,
        input.authority,
        input.path_and_query,
    ] {
        if field.is_empty() || field.contains(['\n', '\r']) {
            return Err(SignError::IllegalField);
        }
    }
    if input.idempotency_key.contains(['\n', '\r']) {
        return Err(SignError::IllegalField);
    }
    check_lifetime_bounds(input.issued_at, input.expires_at)?;
    let hash = content_sha256(input.body);
    Ok(format!(
        "{SIG_VERSION}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{hash}\n{}\n",
        input.key_id,
        input.issued_at,
        input.expires_at,
        input.nonce,
        input.actor,
        input.capability,
        input.method,
        input.authority,
        input.path_and_query,
        input.idempotency_key,
    ))
}

pub fn check_lifetime_bounds(issued_at: i64, expires_at: i64) -> Result<(), SignError> {
    let span = expires_at
        .checked_sub(issued_at)
        .ok_or(SignError::Lifetime)?;
    if (1..=MAX_LIFETIME_SECS).contains(&span) {
        Ok(())
    } else {
        Err(SignError::Lifetime)
    }
}

pub fn check_time_window(now: i64, issued_at: i64, expires_at: i64) -> Result<(), SignError> {
    check_lifetime_bounds(issued_at, expires_at)?;
    if now < issued_at || now >= expires_at {
        Err(SignError::Window)
    } else {
        Ok(())
    }
}

pub fn sign(secret: &[u8], input: &SignInput<'_>) -> Result<SignedHeaders, SignError> {
    let canonical = canonical(input)?;
    let mut mac = HmacSha256::new_from_slice(secret).map_err(|_| SignError::Key)?;
    mac.update(canonical.as_bytes());
    let signature = hex::encode(mac.finalize().into_bytes());
    Ok(SignedHeaders {
        key_id: input.key_id.to_owned(),
        actor: input.actor.to_owned(),
        capability: input.capability.to_owned(),
        nonce: input.nonce.to_owned(),
        issued_at: input.issued_at,
        expires_at: input.expires_at,
        content_sha256: content_sha256(input.body),
        signature,
    })
}

pub fn verify(secret: &[u8], input: &SignInput<'_>, signature_hex: &str) -> Result<(), SignError> {
    let expected = sign(secret, input)?;
    let Ok(got) = hex::decode(signature_hex) else {
        return Err(SignError::Signature);
    };
    let expected_bytes = hex::decode(&expected.signature).map_err(|_| SignError::Signature)?;
    let matches = if got.len() == expected_bytes.len() {
        bool::from(got.ct_eq(&expected_bytes))
    } else {
        let _ = expected_bytes.ct_eq(&expected_bytes);
        false
    };
    if matches {
        Ok(())
    } else {
        Err(SignError::Signature)
    }
}

pub struct BoundRequest<'a> {
    pub method: &'a str,
    pub path_and_query: &'a str,
    pub body: &'a [u8],
    pub authority: &'a str,
    pub idempotency_key: &'a str,
}

pub fn authenticate(
    keys: &[SigningKey],
    now: i64,
    headers: &SignedHeaders,
    request: BoundRequest<'_>,
) -> Result<(), SignError> {
    check_time_window(now, headers.issued_at, headers.expires_at)?;
    if content_sha256(request.body) != headers.content_sha256 {
        return Err(SignError::ContentHash);
    }
    let key = keys
        .iter()
        .find(|key| key.id == headers.key_id && key.covers(headers.issued_at))
        .ok_or(SignError::Key)?;
    let input = SignInput {
        key_id: &headers.key_id,
        issued_at: headers.issued_at,
        expires_at: headers.expires_at,
        nonce: &headers.nonce,
        actor: &headers.actor,
        capability: &headers.capability,
        method: request.method,
        authority: request.authority,
        path_and_query: request.path_and_query,
        body: request.body,
        idempotency_key: request.idempotency_key,
    };
    verify(&key.secret, &input, &headers.signature)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret(byte: u8) -> [u8; 32] {
        [byte; 32]
    }

    fn sample<'a>(body: &'a [u8]) -> SignInput<'a> {
        SignInput {
            key_id: "key-1",
            issued_at: 1_700_000_000,
            expires_at: 1_700_000_060,
            nonce: "nonce-1",
            actor: "demo-owner",
            capability: "page.read",
            method: "GET",
            authority: "https://adapter.example:443",
            path_and_query: "/v1/pages",
            body,
            idempotency_key: "",
        }
    }

    #[test]
    fn ua_vector_matches_committed_hmac() {
        let secret = secret(0x11);
        let signed = sign(&secret, &sample(b"")).unwrap();
        assert_eq!(
            signed.content_sha256,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            signed.signature,
            "f68c5345b62540b5d5003fde2b1d2b90d6dda5cf0f7a45d7936216a679cbb59f"
        );
        verify(&secret, &sample(b""), &signed.signature).unwrap();
        let legacy = "337cf3154dcd8feabafc04ec1c1fc328d27099c9e46ee3b882fb46010a973cea";
        assert_eq!(
            verify(&secret, &sample(b""), legacy).unwrap_err(),
            SignError::Signature
        );
    }

    #[test]
    fn authority_and_idempotency_key_are_bound() {
        let secret = secret(0x11);
        let signed = sign(&secret, &sample(b"")).unwrap();
        let mut other = sample(b"");
        other.authority = "https://other.example:443";
        assert_eq!(
            verify(&secret, &other, &signed.signature).unwrap_err(),
            SignError::Signature
        );
        other = sample(b"");
        other.idempotency_key = "create-1";
        assert_eq!(
            verify(&secret, &other, &signed.signature).unwrap_err(),
            SignError::Signature
        );
        assert_eq!(
            normalize_authority("HTTPS", "Adapter.Example.", 443).unwrap(),
            "https://adapter.example:443"
        );
        assert_eq!(
            normalize_authority("http", "::1", 9).unwrap(),
            "http://[::1]:9"
        );
    }

    #[test]
    fn tampered_body_fails() {
        let secret = secret(0x11);
        let signed = sign(&secret, &sample(b"")).unwrap();
        let err = verify(&secret, &sample(b"x"), &signed.signature).unwrap_err();
        assert_eq!(err, SignError::Signature);
    }

    #[test]
    fn foreign_key_fails() {
        let signed = sign(&secret(0x11), &sample(b"")).unwrap();
        let err = verify(&secret(0x22), &sample(b""), &signed.signature).unwrap_err();
        assert_eq!(err, SignError::Signature);
    }

    #[test]
    fn lifetime_over_60_fails() {
        let mut input = sample(b"");
        input.expires_at = input.issued_at + 61;
        assert_eq!(canonical(&input).unwrap_err(), SignError::Lifetime);
    }

    #[test]
    fn expired_window_fails_closed() {
        let headers = sign(&secret(0x11), &sample(b"")).unwrap();
        let keys = [SigningKey {
            id: "key-1".into(),
            secret: secret(0x11).to_vec(),
            not_before: 0,
            not_after: i64::MAX,
        }];
        let err = authenticate(
            &keys,
            headers.expires_at,
            &headers,
            BoundRequest {
                method: "GET",
                path_and_query: "/v1/pages",
                body: b"",
                authority: "https://adapter.example:443",
                idempotency_key: "",
            },
        )
        .unwrap_err();
        assert_eq!(err, SignError::Window);
    }

    #[test]
    fn key_outside_window_fails() {
        let headers = sign(&secret(0x11), &sample(b"")).unwrap();
        let keys = [SigningKey {
            id: "key-1".into(),
            secret: secret(0x11).to_vec(),
            not_before: 0,
            not_after: headers.issued_at,
        }];
        let err = authenticate(
            &keys,
            headers.issued_at,
            &headers,
            BoundRequest {
                method: "GET",
                path_and_query: "/v1/pages",
                body: b"",
                authority: "https://adapter.example:443",
                idempotency_key: "",
            },
        )
        .unwrap_err();
        assert_eq!(err, SignError::Key);
    }

    #[test]
    fn newline_in_actor_rejected() {
        let mut input = sample(b"");
        input.actor = "a\nb";
        assert_eq!(canonical(&input).unwrap_err(), SignError::IllegalField);
    }
}
