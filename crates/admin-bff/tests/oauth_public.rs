//! Authorize URLs for configured admin OAuth apps (placeholder IDs). The provider is not called.

use adapter_client::{AdapterCall, AdapterResponse, BoxFut, ClientError, Operation};
use admin_bff::{
    authorization_request_url, migrate, router_with_staff, OauthProvider, StaffParams,
};
use serde_json::Value;
use site_rust::ephemeral_database;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const SECRET: &str = "oauth-secret-sentinel-9f3a";
const ORIGIN: &str = "https://admin.example.com";
const YANDEX_CLIENT_ID: &str = "example-yandex-client-id";
const GOOGLE_CLIENT_ID: &str = "000000000000-example.apps.googleusercontent.com";
const YANDEX_REDIRECT_URI: &str = "https://admin.example.com/api/auth/yandex/callback";
const GOOGLE_REDIRECT_URI: &str = "https://admin.example.com/api/auth/google/callback";

struct Dead;

impl AdapterCall for Dead {
    fn execute<'a>(
        &'a self,
        _operation: Operation,
    ) -> BoxFut<'a, Result<AdapterResponse, ClientError>> {
        Box::pin(async { Err(ClientError::Transport) })
    }
}

fn provider(name: &str, client_id: &str, redirect: &str, authorize: &str) -> OauthProvider {
    OauthProvider {
        name: name.into(),
        client_id: client_id.into(),
        client_secret: SECRET.into(),
        authorize_url: authorize.into(),
        token_url: "https://invalid.example/token".into(),
        userinfo_url: None,
        jwks_url: if name == "google" {
            Some("https://invalid.example/certs".into())
        } else {
            None
        },
        issuers: Vec::new(),
        scopes: if name == "google" {
            "openid email profile".into()
        } else {
            "login:info".into()
        },
        optional_scope: if name == "yandex" {
            Some("login:email".into())
        } else {
            None
        },
        redirect_uri: redirect.into(),
    }
}

async fn http(addr: std::net::SocketAddr, path: &str) -> (u16, String, String) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let head = format!("GET {path} HTTP/1.1\r\nhost: {addr}\r\nconnection: close\r\n\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf).to_string();
    let status = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    let header = text.split("\r\n\r\n").next().unwrap_or("").to_owned();
    let body = text.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
    (status, header, body)
}

fn query(url: &str, name: &str) -> String {
    let query = url.split_once('?').unwrap().1;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap();
        if key == name {
            return urlencoding_decode(value);
        }
    }
    panic!("missing {name} in {url}");
}

fn urlencoding_decode(value: &str) -> String {
    let mut out = Vec::new();
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap();
            out.push(u8::from_str_radix(hex, 16).unwrap());
            index += 3;
        } else if bytes[index] == b'+' {
            out.push(b' ');
            index += 1;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

fn masked(url: &str) -> String {
    let mut parts = Vec::new();
    let (base, query) = url.split_once('?').unwrap();
    parts.push(base.to_owned());
    let mut query_parts = Vec::new();
    for pair in query.split('&') {
        let (key, _) = pair.split_once('=').unwrap();
        if key == "state" || key == "code_challenge" || key == "nonce" {
            query_parts.push(format!("{key}=***"));
        } else {
            query_parts.push(pair.to_owned());
        }
    }
    format!("{}?{}", parts[0], query_parts.join("&"))
}

#[tokio::test]
async fn start_authorize_url_matches_the_registered_apps_and_hides_the_secret() {
    let database_url = ephemeral_database("oauthpub").await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&database_url)
        .await
        .unwrap();
    migrate(&pool).await.unwrap();
    let yandex = provider(
        "yandex",
        YANDEX_CLIENT_ID,
        YANDEX_REDIRECT_URI,
        "https://oauth.yandex.ru/authorize",
    );
    let google = provider(
        "google",
        GOOGLE_CLIENT_ID,
        GOOGLE_REDIRECT_URI,
        "https://accounts.google.com/o/oauth2/v2/auth",
    );
    let exact_yandex = authorization_request_url(&yandex, "STATE", None, "CHALLENGE");
    let exact_google = authorization_request_url(&google, "STATE", Some("NONCE"), "CHALLENGE");
    assert!(!exact_yandex.contains(SECRET) && !exact_google.contains(SECRET));
    let app = router_with_staff(
        pool.clone(),
        Arc::new(Dead),
        StaffParams {
            factor_key: [9_u8; 32],
            rp_id: "admin.example.com".into(),
            origin: ORIGIN.into(),
            lockout_limit: 5,
            lockout_window_ms: 15 * 60 * 1000,
            session_ttl_secs: 1800,
            step_up_ttl_secs: 300,
            pending_ttl_secs: 300,
            absolute_ttl_secs: 8 * 60 * 60,
            password_login: false,
            oauth: vec![yandex, google],
            overlap: None,
            client_ip_header: Some("x-ua-client-ip".into()),
            trusted_proxy_ips: Vec::new(),
        },
    )
    .await
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await;
    });

    let (status, header, body) = http(addr, "/api/auth/yandex/start").await;
    assert_eq!(status, 302, "{header} {body}");
    let location = header
        .lines()
        .find(|line| line.to_ascii_lowercase().starts_with("location:"))
        .unwrap()
        .split_once(':')
        .unwrap()
        .1
        .trim()
        .to_owned();
    assert_eq!(query(&location, "client_id"), YANDEX_CLIENT_ID);
    assert_eq!(query(&location, "redirect_uri"), YANDEX_REDIRECT_URI);
    assert_eq!(query(&location, "scope"), "login:info");
    assert_eq!(query(&location, "optional_scope"), "login:email");
    assert_eq!(query(&location, "code_challenge_method"), "S256");
    assert!(location.starts_with("https://oauth.yandex.ru/authorize?"));
    assert!(!location.contains(SECRET), "{location}");
    assert!(!body.contains(SECRET));
    assert!(!header.contains(SECRET));
    eprintln!("yandex {}", masked(&location));

    let (status, header, body) = http(addr, "/api/auth/google/start").await;
    assert_eq!(status, 302, "{header} {body}");
    let location = header
        .lines()
        .find(|line| line.to_ascii_lowercase().starts_with("location:"))
        .unwrap()
        .split_once(':')
        .unwrap()
        .1
        .trim()
        .to_owned();
    assert_eq!(query(&location, "client_id"), GOOGLE_CLIENT_ID);
    assert_eq!(query(&location, "redirect_uri"), GOOGLE_REDIRECT_URI);
    assert_eq!(query(&location, "scope"), "openid email profile");
    assert!(location.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
    assert!(!location.contains(SECRET));
    assert!(!body.contains(SECRET));
    assert!(!header.contains(SECRET));
    eprintln!("google {}", masked(&location));

    let (status, _, body) = http(addr, "/api/auth/mode").await;
    assert_eq!(status, 200, "{body}");
    let mode: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(mode["providers"][0], "yandex");
    assert_eq!(mode["providers"][1], "google");
    assert!(!body.contains(SECRET));

    let audit: String = sqlx::query_scalar(
        "SELECT coalesce(string_agg(actor || ' ' || capability || ' ' || resource || ' ' || result, ','), '') FROM audit_events",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!audit.contains(SECRET), "{audit}");
    site_rust::drop_database(&database_url)
        .await
        .expect("database teardown");
}
