#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Production,
    Development,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BootDecision {
    ServeDevDemo,
    ServeStaff,
    Refuse { reason: &'static str },
}

pub const fn dev_login_linked() -> bool {
    cfg!(all(feature = "dev-login", debug_assertions))
}

pub fn decide(profile: Profile, dev_login_requested: bool) -> BootDecision {
    decide_with(profile, dev_login_requested, false)
}

pub fn decide_with(
    profile: Profile,
    dev_login_requested: bool,
    staff_auth_configured: bool,
) -> BootDecision {
    if profile == Profile::Production && dev_login_requested {
        return BootDecision::Refuse {
            reason: "production configuration must not enable dev-login",
        };
    }
    if dev_login_requested {
        return if dev_login_linked() {
            BootDecision::ServeDevDemo
        } else {
            BootDecision::Refuse {
                reason: "dev-login is not linked into this build",
            }
        };
    }
    if staff_auth_configured {
        return BootDecision::ServeStaff;
    }
    BootDecision::Refuse {
        reason: "no approved staff authenticator; refusing to start",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ua_n08_production_with_dev_login_refuses() {
        let decision = decide(Profile::Production, true);
        assert!(matches!(
            decision,
            BootDecision::Refuse { reason } if reason.contains("dev-login")
        ));
    }

    #[test]
    fn ua_n08_production_without_authenticator_refuses() {
        assert!(matches!(
            decide(Profile::Production, false),
            BootDecision::Refuse { .. }
        ));
    }

    #[test]
    fn ua_n08_development_without_dev_login_refuses() {
        assert!(matches!(
            decide(Profile::Development, false),
            BootDecision::Refuse { .. }
        ));
    }

    #[test]
    fn ua_sa_configured_staff_auth_serves_without_dev_login() {
        assert_eq!(
            decide_with(Profile::Production, false, true),
            BootDecision::ServeStaff
        );
        assert_eq!(
            decide_with(Profile::Development, false, true),
            BootDecision::ServeStaff
        );
    }

    #[test]
    fn sa_08_release_build_with_dev_login_does_not_start() {
        assert!(matches!(
            decide_with(Profile::Production, true, true),
            BootDecision::Refuse { reason } if reason.contains("dev-login")
        ));
    }

    #[test]
    fn ua_sa_production_still_refuses_dev_login_when_staff_auth_is_configured() {
        assert!(matches!(
            decide_with(Profile::Production, true, true),
            BootDecision::Refuse { reason } if reason.contains("dev-login")
        ));
    }

    #[test]
    fn ua_n08_development_dev_login_follows_linkage() {
        let decision = decide(Profile::Development, true);
        if dev_login_linked() {
            assert_eq!(decision, BootDecision::ServeDevDemo);
        } else {
            assert!(matches!(
                decision,
                BootDecision::Refuse { reason } if reason.contains("not linked")
            ));
        }
    }
}
