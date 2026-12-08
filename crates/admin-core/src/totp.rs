//! RFC 6238 TOTP. The staff default is HMAC-SHA1, 6 digits, and a 30 second step.

use hmac::{Hmac, Mac};
use sha1::Sha1;
use subtle::ConstantTimeEq;

type HmacSha1 = Hmac<Sha1>;

pub const TOTP_STEP_SECS: u64 = 30;
pub const TOTP_DIGITS: u32 = 6;
pub const TOTP_ISSUER: &str = "Stol";

pub fn totp_sha1(secret: &[u8], unix_time: u64, step: u64, digits: u32) -> u32 {
    let step = step.max(1);
    let counter = unix_time / step;
    hotp_sha1(secret, counter, digits)
}

pub fn hotp_sha1(secret: &[u8], counter: u64, digits: u32) -> u32 {
    let digits = digits.clamp(1, 9);
    let Some(mac) = hmac_sha1(secret, &counter.to_be_bytes()) else {
        return 0;
    };
    let offset = (mac[19] & 0x0f) as usize;
    let bin = u32::from_be_bytes([
        mac[offset] & 0x7f,
        mac[offset + 1],
        mac[offset + 2],
        mac[offset + 3],
    ]);
    bin % 10u32.pow(digits)
}

/// Accept a 6-digit code at `unix_time` within one step, skipping steps already used.
/// The current step wins when more than one candidate matches.
pub fn accept_totp(secret: &[u8], code: &str, unix_time: u64, used: &[u64]) -> Option<u64> {
    if code.len() != TOTP_DIGITS as usize || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let current = unix_time / TOTP_STEP_SECS;
    let mut chosen = None;
    for delta in [0_i64, -1, 1] {
        if delta < 0 && current == 0 {
            continue;
        }
        let candidate = current as i64 + delta;
        if candidate < 0 {
            continue;
        }
        let candidate = candidate as u64;
        let generated = format!("{:06}", hotp_sha1(secret, candidate, TOTP_DIGITS));
        let matches = bool::from(code.as_bytes().ct_eq(generated.as_bytes()));
        if matches && !used.contains(&candidate) && chosen.is_none() {
            chosen = Some(candidate);
        }
    }
    chosen
}

pub fn otpauth_uri(account: &str, secret: &[u8]) -> String {
    let label = url_encode(&format!("{TOTP_ISSUER}:{account}"));
    format!(
        "otpauth://totp/{label}?secret={}&issuer={TOTP_ISSUER}&algorithm=SHA1&digits={TOTP_DIGITS}&period={TOTP_STEP_SECS}",
        base32_encode(secret)
    )
}

pub fn base32_encode(data: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = String::new();
    let mut buffer = 0_u32;
    let mut bits = 0;
    for byte in data {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            let index = ((buffer >> bits) & 0x1f) as usize;
            out.push(ALPHABET[index] as char);
        }
    }
    if bits > 0 {
        let index = ((buffer << (5 - bits)) & 0x1f) as usize;
        out.push(ALPHABET[index] as char);
    }
    out
}

pub fn base32_decode(value: &str) -> Option<Vec<u8>> {
    let mut buffer = 0_u32;
    let mut bits = 0;
    let mut out = Vec::new();
    for byte in value.bytes() {
        if byte == b'=' || byte.is_ascii_whitespace() {
            continue;
        }
        let index = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a',
            b'2'..=b'7' => byte - b'2' + 26,
            _ => return None,
        };
        buffer = (buffer << 5) | u32::from(index);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Some(out)
}

fn hmac_sha1(secret: &[u8], message: &[u8]) -> Option<[u8; 20]> {
    let mut mac = HmacSha1::new_from_slice(secret).ok()?;
    mac.update(message);
    let bytes = mac.finalize().into_bytes();
    let mut out = [0_u8; 20];
    out.copy_from_slice(&bytes);
    Some(out)
}

fn url_encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ua_sa_totp_rfc6238_sha1_appendix_b() {
        let secret = b"12345678901234567890";
        let cases = [
            (59_u64, "94287082"),
            (1_111_111_109, "07081804"),
            (1_111_111_111, "14050471"),
            (1_234_567_890, "89005924"),
            (2_000_000_000, "69279037"),
            (20_000_000_000, "65353130"),
        ];
        for (unix_time, expected) in cases {
            let code = format!("{:08}", totp_sha1(secret, unix_time, 30, 8));
            assert_eq!(code, expected, "{unix_time}");
            let six = format!("{:06}", totp_sha1(secret, unix_time, 30, 6));
            assert_eq!(six, &expected[expected.len() - 6..]);
        }
    }

    #[test]
    fn ua_sa_totp_window_edges_and_replay() {
        let secret = b"12345678901234567890";
        let now = 1_111_111_111_u64;
        let current = now / TOTP_STEP_SECS;
        let at = |step: u64| format!("{:06}", hotp_sha1(secret, step, TOTP_DIGITS));
        assert_eq!(accept_totp(secret, &at(current), now, &[]), Some(current));
        assert_eq!(
            accept_totp(secret, &at(current - 1), now, &[]),
            Some(current - 1)
        );
        assert_eq!(
            accept_totp(secret, &at(current + 1), now, &[]),
            Some(current + 1)
        );
        assert_eq!(accept_totp(secret, &at(current - 2), now, &[]), None);
        assert_eq!(accept_totp(secret, &at(current + 2), now, &[]), None);
        assert_eq!(accept_totp(secret, &at(current), now, &[current]), None);
        assert_eq!(accept_totp(secret, "12345", now, &[]), None);
        assert_eq!(accept_totp(secret, "1234567", now, &[]), None);
    }

    #[test]
    fn ua_sa_base32_rfc4648_and_otpauth_uri() {
        assert_eq!(base32_encode(b""), "");
        assert_eq!(base32_encode(b"f"), "MY");
        assert_eq!(base32_encode(b"fo"), "MZXQ");
        assert_eq!(base32_encode(b"foo"), "MZXW6");
        assert_eq!(base32_encode(b"foob"), "MZXW6YQ");
        assert_eq!(base32_encode(b"fooba"), "MZXW6YTB");
        assert_eq!(base32_encode(b"foobar"), "MZXW6YTBOI");
        assert_eq!(base32_decode("MZXW6YTBOI").as_deref(), Some(&b"foobar"[..]));
        assert_eq!(base32_decode("mzxw6ytboi").as_deref(), Some(&b"foobar"[..]));
        assert!(base32_decode("MZXW6YTB1").is_none());
        let uri = otpauth_uri("owner", b"hello");
        assert!(uri.starts_with("otpauth://totp/Stol%3Aowner?secret="));
        assert!(uri.contains("&issuer=Stol&algorithm=SHA1&digits=6&period=30"));
        assert!(!uri.contains("—"));
    }
}
