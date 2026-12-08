//! SEC-05: the adapter signing key is validated strictly at start.

use admin_bff::parse_signing_key;
use std::process::Command;

#[test]
fn signing_key_must_be_32_bytes_hex() {
    for bad in [
        "",
        "01",
        "zz00",
        "abc",
        &"11".repeat(31),
        &format!("{}zz", "11".repeat(31)),
    ] {
        assert!(parse_signing_key(bad).is_err(), "{bad:?} must be refused");
    }
    let ok = parse_signing_key(&"ab".repeat(32)).expect("64 hex digits are accepted");
    assert_eq!(ok.len(), 32);
    assert!(
        parse_signing_key(&"ab".repeat(48)).is_ok(),
        "longer keys are fine"
    );
}

#[test]
fn bff_binary_exits_with_a_clear_error_on_a_bad_signing_key() {
    for bad in ["01", "zz00", "abc"] {
        let output = Command::new(env!("CARGO_BIN_EXE_admin-bff"))
            .env_clear()
            .env("UA_SIGNING_KEY", bad)
            .env("UA_SIGNING_KEY_ID", "k1")
            .env("UA_FACTOR_KEY", "22".repeat(32))
            .env("UA_WEBAUTHN_RP_ID", "localhost")
            .env("UA_WEBAUTHN_ORIGIN", "https://localhost")
            .env("UA_CLIENT_IP_HEADER", "x-real-ip")
            .env("UA_ADAPTER_URL", "https://adapter.example")
            .env("UA_FIXTURE_SOCKET", "127.0.0.1:1")
            .output()
            .expect("binary starts");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{bad}: {stderr}");
        assert!(stderr.contains("UA_SIGNING_KEY"), "{bad}: {stderr}");
        assert!(!stderr.contains("panicked"), "{bad}: {stderr}");
    }
}

/// SEC-10: a debug build (demo routes, fixture client) must refuse `UA_PROFILE=production`.
#[cfg(debug_assertions)]
#[test]
fn debug_build_refuses_the_production_profile() {
    let output = Command::new(env!("CARGO_BIN_EXE_admin-bff"))
        .env_clear()
        .env("UA_PROFILE", "production")
        .output()
        .expect("binary starts");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("release build"), "{stderr}");
}
