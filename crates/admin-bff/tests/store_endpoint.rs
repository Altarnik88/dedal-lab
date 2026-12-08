//! SEC-06: the unauthenticated `GET /api/store` must not start a process or call the site per request.

use adapter_client::{AdapterCall, AdapterResponse, BoxFut, ClientError, Operation};
use admin_bff::router;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

struct NoAdapter;

impl AdapterCall for NoAdapter {
    fn execute<'a>(
        &'a self,
        _operation: Operation,
    ) -> BoxFut<'a, Result<AdapterResponse, ClientError>> {
        Box::pin(async { Err(ClientError::Url) })
    }
}

async fn get(addr: std::net::SocketAddr, path: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8_lossy(&raw).to_string();
    let status = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = text.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
    (status, body)
}

#[tokio::test]
async fn store_endpoint_does_not_spawn_per_request() {
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = hits.clone();
    let site = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let site_addr = site.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = site.accept().await else {
                return;
            };
            counter.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = [0_u8; 2048];
                let _ = stream.read(&mut buf).await;
                let body = r#"{"name":"Acme Store","currency":"USD"}"#;
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            });
        }
    });
    std::env::set_var("UA_SITE_ORIGIN", format!("http://{site_addr}"));
    std::env::remove_var("UA_STORE_NAME");
    std::env::remove_var("UA_CURRENCY");
    std::env::remove_var("UA_ACCENT");

    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://nobody@127.0.0.1:1/none")
        .unwrap();
    let sink = std::env::temp_dir().join("ua-store-endpoint-otp");
    let app = router(
        pool,
        Arc::new(NoAdapter),
        "https://staff.example",
        Some(sink),
    )
    .await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let mut requests = Vec::new();
    for _ in 0..50 {
        requests.push(tokio::spawn(get(addr, "/api/store")));
    }
    for request in requests {
        let (status, body) = request.await.unwrap();
        assert_eq!(status, 200, "{body}");
        assert!(body.contains("Acme Store"), "{body}");
        assert!(body.contains("USD"), "{body}");
        assert!(
            !body.contains("http"),
            "only name and currency are exposed: {body}"
        );
        assert!(
            !body.contains("accent"),
            "no accent is configured, so the shell keeps its default: {body}"
        );
    }
    assert!(
        hits.load(Ordering::SeqCst) <= 1,
        "50 requests reached the site {} times",
        hits.load(Ordering::SeqCst)
    );

    std::env::set_var("UA_STORE_NAME", "Env Shop");
    std::env::set_var("UA_CURRENCY", "eur");
    let (status, body) = get(addr, "/api/store").await;
    assert_eq!(status, 200);
    assert!(body.contains("Env Shop") && body.contains("EUR"), "{body}");
    assert!(
        hits.load(Ordering::SeqCst) <= 1,
        "configured values need no call to the site"
    );

    std::env::set_var("UA_ACCENT", " #2a9d8f ");
    let (status, body) = get(addr, "/api/store").await;
    assert_eq!(status, 200);
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["accent"], "#2A9D8F", "{body}");

    for bad in ["teal", "#2A9D8", "#2A9D8FF", "#ZZZZZZ", "url(javascript:x)"] {
        std::env::set_var("UA_ACCENT", bad);
        let (status, body) = get(addr, "/api/store").await;
        assert_eq!(status, 200);
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert!(
            json.get("accent").is_none(),
            "{bad:?} must be dropped: {body}"
        );
    }
    std::env::remove_var("UA_ACCENT");
}

#[tokio::test]
async fn site_assets_require_a_session_or_preview_token() {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://nobody@127.0.0.1:1/none")
        .unwrap();
    let sink = std::env::temp_dir().join("ua-site-assets-otp");
    let app = router(
        pool,
        Arc::new(NoAdapter),
        "https://staff.example",
        Some(sink),
    )
    .await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    for path in [
        "/api/site/assets/catalog/01.svg",
        "/api/site/assets/catalog/01.svg?pt=not-a-token",
    ] {
        let (status, body) = get(addr, path).await;
        assert_eq!(
            status, 401,
            "{path} should be unauthenticated, got {status} {body}"
        );
        assert!(
            body.contains("unauthenticated") || body.contains("Unauthenticated"),
            "{body}"
        );
    }
}
