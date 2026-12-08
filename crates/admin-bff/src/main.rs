#[cfg(all(feature = "test-resolver", debug_assertions))]
use adapter_client::fixture_dial_linked;
#[cfg(all(feature = "test-resolver", debug_assertions))]
use adapter_protocol::SigningKey;
use admin_bff::{
    boot_with, migrate, parse_factor_key, require_loopback_bind, router_for_test,
    router_with_staff, staff_runtime_ready, valid_client_ip_header, StaffParams,
};
use admin_core::{BootDecision, Profile};
use sqlx::postgres::PgPoolOptions;
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;

#[tokio::main]
async fn main() {
    let profile = match std::env::var("UA_PROFILE").as_deref() {
        Ok("production") => Profile::Production,
        _ => Profile::Development,
    };
    if cfg!(debug_assertions) && profile == Profile::Production {
        eprintln!(
            "UA_PROFILE=production needs a release build: this debug build carries demo-only routes and a fixture client"
        );
        std::process::exit(1);
    }
    let dev_login = std::env::var("UA_DEV_LOGIN").ok().as_deref() == Some("1");
    let factor_key = std::env::var("UA_FACTOR_KEY").unwrap_or_default();
    let rp_id = std::env::var("UA_WEBAUTHN_RP_ID").unwrap_or_default();
    let origin = std::env::var("UA_WEBAUTHN_ORIGIN")
        .or_else(|_| std::env::var("UA_SHELL_ORIGIN"))
        .unwrap_or_default();
    let client_ip_header = std::env::var("UA_CLIENT_IP_HEADER").unwrap_or_default();
    let staff_ready = staff_runtime_ready(&factor_key, &rp_id, &origin);
    match boot_with(profile, dev_login, staff_ready) {
        BootDecision::Refuse { reason } => {
            eprintln!("{reason}");
            std::process::exit(1);
        }
        BootDecision::ServeDevDemo => run_dev().await,
        BootDecision::ServeStaff => {
            if !valid_client_ip_header(&client_ip_header) {
                eprintln!(
                    "UA_CLIENT_IP_HEADER must name the header the loopback proxy sets to one client IP"
                );
                std::process::exit(1);
            }
            run_staff(&factor_key, rp_id, origin, client_ip_header).await
        }
    }
}

fn load_staff_oauth(origin: &str) -> Vec<admin_bff::OauthProvider> {
    let loaded = if cfg!(debug_assertions) {
        admin_bff::oauth_providers_from_env(origin)
    } else {
        admin_bff::load_release_oauth(origin)
    };
    match loaded {
        Ok(providers) => providers,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}

async fn run_staff(factor_key_hex: &str, rp_id: String, origin: String, client_ip_header: String) {
    precheck_signing_key();
    let Some(factor_key) = parse_factor_key(factor_key_hex) else {
        eprintln!("staff authenticator is not configured");
        std::process::exit(1);
    };
    let oauth = load_staff_oauth(&origin);
    let database_url = std::env::var("UA_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://ubuntu@localhost/ua_admin?host=/var/run/postgresql".into());
    let pool = PgPoolOptions::new()
        .max_connections(8)
        .connect(&database_url)
        .await
        .expect("database");
    migrate(&pool).await.expect("migrations");
    let outbound = build_outbound();
    let mut params = StaffParams::production(factor_key, rp_id, origin.clone(), client_ip_header);
    params.password_login = password_login_enabled(
        oauth.is_empty(),
        std::env::var("UA_PASSWORD_LOGIN").ok().as_deref(),
    );
    params.oauth = oauth;
    if !params.password_login && params.oauth.is_empty() {
        eprintln!(
            "no staff login method: configure an OAuth provider or keep UA_PASSWORD_LOGIN on"
        );
        std::process::exit(1);
    }
    let app = match router_with_staff(pool, outbound, params).await {
        Ok(app) => app,
        Err(reason) => {
            eprintln!("{reason}");
            std::process::exit(1);
        }
    };
    serve(app).await;
}

/// Password + TOTP is on when no OAuth provider is configured, and can be forced
/// with `UA_PASSWORD_LOGIN=1` or turned off with `UA_PASSWORD_LOGIN=0`.
fn password_login_enabled(no_oauth: bool, flag: Option<&str>) -> bool {
    match flag {
        Some("1") => true,
        Some("0") => false,
        _ => no_oauth,
    }
}

async fn serve(app: axum::Router) {
    let bind = match require_loopback_bind(
        &std::env::var("UA_BIND").unwrap_or_else(|_| "127.0.0.1:8080".into()),
    ) {
        Ok(addr) => addr,
        Err(reason) => {
            eprintln!("{reason}");
            std::process::exit(1);
        }
    };
    let listener = tokio::net::TcpListener::bind(bind).await.expect("listen");
    let bound = listener.local_addr().expect("local addr");
    println!("ua-bff-listen {bound}");
    let _ = std::io::Write::flush(&mut std::io::stdout());
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await
    .expect("serve");
}

async fn run_dev() {
    if !cfg!(all(feature = "dev-login", debug_assertions)) {
        eprintln!("dev-login is not linked into this build");
        std::process::exit(1);
    }
    let database_url = std::env::var("UA_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://ubuntu@localhost/ua_admin?host=/var/run/postgresql".into());
    let pool = PgPoolOptions::new()
        .max_connections(8)
        .connect(&database_url)
        .await
        .expect("database");
    migrate(&pool).await.expect("migrations");
    let origin =
        std::env::var("UA_SHELL_ORIGIN").unwrap_or_else(|_| "https://127.0.0.1:8443".into());
    let sink = std::env::var("UA_OTP_SINK").ok().map(PathBuf::from);
    let outbound = build_outbound();
    let faults = std::env::var("UA_AUDIT_FAULTS")
        .ok()
        .and_then(|raw| raw.parse::<usize>().ok())
        .unwrap_or(0);
    let app = router_for_test(
        pool,
        outbound,
        origin,
        sink,
        60,
        Arc::new(AtomicUsize::new(faults)),
    )
    .await;
    serve(app).await;
}

fn build_outbound() -> Arc<dyn adapter_client::AdapterCall> {
    #[cfg(all(feature = "test-resolver", debug_assertions))]
    {
        if fixture_dial_linked() {
            let key = SigningKey {
                id: std::env::var("UA_SIGNING_KEY_ID").unwrap_or_else(|_| "bff-dev".into()),
                secret: signing_key_or_exit(
                    &std::env::var("UA_SIGNING_KEY").unwrap_or_else(|_| "11".repeat(32)),
                ),
                not_before: 0,
                not_after: i64::MAX / 2,
            };
            if let Ok(socket) = std::env::var("UA_FIXTURE_SOCKET") {
                if let Ok(addr) = socket.parse() {
                    if let Ok(client) = adapter_client::FixtureClient::new(addr, key) {
                        let client = if let Ok(authority) = std::env::var("UA_FIXTURE_AUTHORITY") {
                            client.with_authority(authority)
                        } else {
                            client
                        };
                        return Arc::new(client);
                    }
                }
            }
        }
        eprintln!("UA_FIXTURE_SOCKET is required for the debug fixture client");
        std::process::exit(1);
    }
    #[cfg(not(all(feature = "test-resolver", debug_assertions)))]
    {
        let url = std::env::var("UA_ADAPTER_URL").unwrap_or_default();
        let id = std::env::var("UA_SIGNING_KEY_ID").unwrap_or_default();
        let secret = signing_key_or_exit(&std::env::var("UA_SIGNING_KEY").unwrap_or_default());
        match admin_bff::configure_production_adapter(&url, &id, &secret) {
            Ok(client) => client,
            Err(reason) => {
                eprintln!("{reason}");
                std::process::exit(1);
            }
        }
    }
}

/// Fail on a bad `UA_SIGNING_KEY` before any other work (database, listeners).
/// The debug fixture build may leave it unset and use its built-in demo key.
fn precheck_signing_key() {
    let optional = cfg!(all(feature = "test-resolver", debug_assertions));
    match std::env::var("UA_SIGNING_KEY") {
        Ok(value) => {
            signing_key_or_exit(&value);
        }
        Err(_) if optional => {}
        Err(_) => {
            signing_key_or_exit("");
        }
    }
}

fn signing_key_or_exit(hex: &str) -> Vec<u8> {
    match admin_bff::parse_signing_key(hex) {
        Ok(key) => key,
        Err(reason) => {
            eprintln!("{reason}");
            std::process::exit(1);
        }
    }
}
