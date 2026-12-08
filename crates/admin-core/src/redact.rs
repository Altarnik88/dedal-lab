pub fn redact_for_log(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for line in input.split_inclusive('\n') {
        let lower = line.to_ascii_lowercase();
        let sensitive = [
            "ua-signature",
            "cookie",
            "authorization",
            "signing_key",
            "secret",
            "ua-nonce",
        ]
        .iter()
        .any(|needle| lower.contains(needle));
        if sensitive {
            let key_end = line.find([':', '=']).unwrap_or(0);
            out.push_str(&line[..key_end]);
            out.push_str(": [redacted]");
            if line.ends_with('\n') {
                out.push('\n');
            }
        } else {
            out.push_str(line);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ua_n06_redaction_strips_signature_cookie_and_secret() {
        let raw = "ua-signature: abcdef\ncookie: session=1\nsecret=hunter2\nactor: demo-owner\n";
        let clean = redact_for_log(raw);
        assert!(!clean.contains("abcdef"));
        assert!(!clean.contains("session=1"));
        assert!(!clean.contains("hunter2"));
        assert!(clean.contains("actor: demo-owner"));
        assert!(clean.contains("[redacted]"));
    }
}
