//! SEC-04: every admin API response forbids framing and carries the baseline security headers.

use adapter_client::{AdapterCall, AdapterResponse, BoxFut, ClientError, Operation};
use admin_bff::router;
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

async fn head_of(addr: std::net::SocketAddr, path: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8_lossy(&raw).to_ascii_lowercase();
    let status = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, text.split("\r\n\r\n").next().unwrap().to_owned())
}

#[tokio::test]
async fn api_responses_carry_security_headers() {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://nobody@127.0.0.1:1/none")
        .unwrap();
    let sink = std::env::temp_dir().join("ua-security-headers-otp");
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
    // an authenticated route (401), a public route and an unknown route (404)
    for path in ["/api/session", "/api/store", "/api/does-not-exist"] {
        let (status, head) = head_of(addr, path).await;
        assert!(status >= 200, "{path} answered {status}");
        assert!(head.contains("content-security-policy:"), "{path}: {head}");
        assert!(head.contains("frame-ancestors 'none'"), "{path}: {head}");
        assert!(
            head.contains("x-content-type-options: nosniff"),
            "{path}: {head}"
        );
        assert!(head.contains("x-frame-options: deny"), "{path}: {head}");
        assert!(
            head.contains("strict-transport-security: max-age="),
            "{path}: {head}"
        );
        assert!(
            head.contains("referrer-policy: same-origin"),
            "{path}: {head}"
        );
    }
}

#[tokio::test]
async fn session_probe_is_204_when_signed_out_and_plain_call_is_401() {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://nobody@127.0.0.1:1/none")
        .unwrap();
    let sink = std::env::temp_dir().join("ua-session-probe-otp");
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
    assert_eq!(head_of(addr, "/api/session?probe=1").await.0, 204);
    assert_eq!(head_of(addr, "/api/session").await.0, 401);
}
