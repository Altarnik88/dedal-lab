mod boot;
mod mirror;
mod rbac;
mod redact;
mod totp;

pub use boot::{decide, decide_with, dev_login_linked, BootDecision, Profile};
pub use mirror::{refresh_mirror, MirrorEntry};
pub use rbac::{capabilities, Role};
pub use redact::redact_for_log;
pub use totp::{
    accept_totp, base32_decode, base32_encode, hotp_sha1, otpauth_uri, totp_sha1, TOTP_DIGITS,
    TOTP_ISSUER, TOTP_STEP_SECS,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEvent {
    pub actor: String,
    pub capability: String,
    pub resource: String,
    pub revision: Option<i64>,
    pub result: String,
}

pub fn audit_event(
    actor: &str,
    capability: &str,
    resource: &str,
    revision: Option<i64>,
    result: &str,
) -> AuditEvent {
    AuditEvent {
        actor: actor.to_owned(),
        capability: capability.to_owned(),
        resource: resource.to_owned(),
        revision,
        result: result.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_event_keeps_the_required_fields_only() {
        let event = audit_event("demo-owner", "page.publish", "page:1", Some(2), "published");
        assert_eq!(event.actor, "demo-owner");
        assert_eq!(event.capability, "page.publish");
        assert_eq!(event.revision, Some(2));
        assert_eq!(event.result, "published");
    }
}
