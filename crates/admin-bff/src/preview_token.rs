//! Short-lived capability for the sandboxed editor preview.
//!
//! The preview runs in an opaque origin (SEC-01), so the browser sends no cookie with its
//! sub-requests. Uploaded fonts and background images are staff-only files, so the preview page
//! carries a token that opens those files and the public storefront asset proxy, and nothing else.
//! The token is bound to the staff session that issued it (SEC-20): logout or expiry of that
//! session invalidates it. It also expires after 15 minutes and is bound to this process
//! (random key per start).

use hmac::{Hmac, Mac};
use sha2::Sha256;
use sqlx::PgPool;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

pub const PLACEHOLDER: &str = "__UA_PREVIEW_TOKEN__";
const LIFETIME_SECS: i64 = 15 * 60;

struct Issued {
    expiry: i64,
    session_id: String,
}

fn key() -> &'static [u8; 32] {
    static KEY: OnceLock<[u8; 32]> = OnceLock::new();
    KEY.get_or_init(rand::random)
}

fn issued() -> &'static Mutex<HashMap<String, Issued>> {
    static ISSUED: OnceLock<Mutex<HashMap<String, Issued>>> = OnceLock::new();
    ISSUED.get_or_init(|| Mutex::new(HashMap::new()))
}

fn mac(expiry: i64, binding: &str, session_id: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(key()).expect("hmac accepts any key length");
    mac.update(format!("ua-preview|{expiry}|{binding}|{session_id}").as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

/// Issues a token that only this session can spend. The session id stays in process
/// memory; the token itself carries a random binding, not the id.
pub fn issue(session_id: &str) -> String {
    let expiry = crate::now_secs() + LIFETIME_SECS;
    let binding = hex::encode(rand::random::<[u8; 16]>());
    let token = format!("{expiry}.{binding}.{}", mac(expiry, &binding, session_id));
    if let Ok(mut guard) = issued().lock() {
        guard.retain(|_, item| item.expiry >= crate::now_secs());
        guard.insert(
            binding,
            Issued {
                expiry,
                session_id: session_id.to_owned(),
            },
        );
    }
    token
}

fn parts(token: &str) -> Option<(i64, &str, &str)> {
    let mut bits = token.splitn(3, '.');
    let expiry = bits.next()?.parse::<i64>().ok()?;
    let binding = bits.next()?;
    let given = bits.next()?;
    if binding.is_empty() || given.is_empty() {
        return None;
    }
    Some((expiry, binding, given))
}

/// MAC, expiry and process binding, without talking to the database.
pub fn valid(token: &str) -> bool {
    let Some((expiry, binding, given)) = parts(token) else {
        return false;
    };
    if expiry < crate::now_secs() {
        return false;
    }
    let Ok(guard) = issued().lock() else {
        return false;
    };
    let Some(item) = guard.get(binding) else {
        return false;
    };
    if item.expiry != expiry {
        return false;
    }
    let expected = mac(expiry, binding, &item.session_id);
    bool::from(expected.as_bytes().ct_eq(given.as_bytes()))
}

/// `valid`, plus the bound session must still exist and not have expired (SEC-20).
pub async fn accepts(pool: &PgPool, token: &str) -> bool {
    if !valid(token) {
        return false;
    }
    let Some((_, binding, _)) = parts(token) else {
        return false;
    };
    let session_id = issued()
        .lock()
        .ok()
        .and_then(|guard| guard.get(binding).map(|item| item.session_id.clone()));
    let Some(session_id) = session_id else {
        return false;
    };
    let now = crate::now_secs();
    sqlx::query_scalar::<_, i64>(
        "SELECT 1::bigint FROM sessions WHERE id = $1 AND expires_at >= $2 AND (absolute_expires_at = 0 OR absolute_expires_at >= $2)",
    )
    .bind(session_id)
    .bind(now)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
    .is_some()
}

/// Adds `pt=<token>` to every preview-gated URL in `text` (HTML or CSS):
/// `/api/editor/resources/<id>/file` and `/api/site/assets/...`.
pub fn tokenize(text: &str, token: &str) -> String {
    let with_resources = tokenize_span(text, "/api/editor/resources/", token, |after| {
        let id_len = after
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'))
            .unwrap_or(after.len());
        if id_len == 0 || !after[id_len..].starts_with("/file") {
            None
        } else {
            Some(id_len + "/file".len())
        }
    });
    tokenize_span(&with_resources, "/api/site/assets/", token, |after| {
        let path_len = after
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || "-_./~%".contains(ch)))
            .unwrap_or(after.len());
        if path_len == 0 {
            None
        } else {
            Some(path_len)
        }
    })
}

fn tokenize_span(text: &str, mark: &str, token: &str, take: fn(&str) -> Option<usize>) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    let mut rest = text;
    while let Some(at) = rest.find(mark) {
        let after = &rest[at + mark.len()..];
        let Some(len) = take(after) else {
            out.push_str(&rest[..at + mark.len()]);
            rest = after;
            continue;
        };
        let end = at + mark.len() + len;
        out.push_str(&rest[..end]);
        rest = &rest[end..];
        if let Some(query) = rest.strip_prefix('?') {
            out.push_str(&format!("?pt={token}&"));
            rest = query;
        } else {
            out.push_str(&format!("?pt={token}"));
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_roundtrip_and_tamper() {
        let token = issue("session-a");
        assert!(valid(&token));
        assert!(!valid("1.00"));
        assert!(!valid("x.y.z"));
        let (expiry, rest) = token.split_once('.').unwrap();
        let (binding, given) = rest.split_once('.').unwrap();
        assert!(!valid(&format!("1.{binding}.{given}")));
        let flipped = given
            .chars()
            .map(|c| if c == 'a' { 'b' } else { c })
            .collect::<String>();
        if flipped != given {
            assert!(!valid(&format!("{expiry}.{binding}.{flipped}")));
        }
        assert!(!valid(&format!(
            "{}.{}.{}",
            crate::now_secs() - 5,
            binding,
            given
        )));
    }

    #[test]
    fn token_is_bound_to_the_issuing_session() {
        let for_a = issue("session-a");
        let for_b = issue("session-b");
        assert!(valid(&for_a));
        assert!(valid(&for_b));
        let (_, rest) = for_a.split_once('.').unwrap();
        let (binding_a, _) = rest.split_once('.').unwrap();
        // A token whose MAC was computed for A must not verify against B's binding.
        if let Ok(mut guard) = issued().lock() {
            if let Some(item) = guard.get_mut(binding_a) {
                item.session_id = "session-b".into();
            }
        }
        assert!(!valid(&for_a));
    }

    #[test]
    fn tokenize_adds_the_token_to_resource_and_asset_urls_only() {
        let t = "T";
        assert_eq!(
            tokenize("url('/api/editor/resources/f-1/file') x", t),
            "url('/api/editor/resources/f-1/file?pt=T') x"
        );
        assert_eq!(
            tokenize(
                "srcset=\"/api/editor/resources/b/file?role=avif-1440 1440w, /api/editor/resources/b/file?role=avif-390 390w\"",
                t
            ),
            "srcset=\"/api/editor/resources/b/file?pt=T&role=avif-1440 1440w, /api/editor/resources/b/file?pt=T&role=avif-390 390w\""
        );
        assert_eq!(
            tokenize("/api/editor/resources/f-1", t),
            "/api/editor/resources/f-1"
        );
        assert_eq!(
            tokenize("src=\"/api/site/assets/catalog/01.svg\"", t),
            "src=\"/api/site/assets/catalog/01.svg?pt=T\""
        );
        assert_eq!(
            tokenize("/api/site/assets/photo.png?w=390", t),
            "/api/site/assets/photo.png?pt=T&w=390"
        );
        assert_eq!(tokenize("no urls", t), "no urls");
    }
}
