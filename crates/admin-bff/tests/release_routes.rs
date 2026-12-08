//! The passwordless demo login (`/api/dev/login*`) must exist only in debug builds.
//!
//! `cargo test -p admin-bff --test release_routes` checks that a debug build mounts it (so the
//! Docker demo works), and `cargo test --release -p admin-bff --test release_routes` checks that a
//! release build answers 404 even when the `dev-login` feature is compiled in.
//! `scripts/check-release-symbols.sh` runs the release variant.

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

async fn post_status(addr: std::net::SocketAddr, path: &str) -> u16 {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let body = r#"{"actor":"demo-owner","code":"000000"}"#;
    let request = format!(
        "POST {path} HTTP/1.1\r\nhost: localhost\r\norigin: https://staff.example\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8_lossy(&raw);
    text.split_whitespace().nth(1).unwrap().parse().unwrap()
}

#[tokio::test]
async fn dev_login_routes_follow_the_build_profile() {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://nobody@127.0.0.1:1/none")
        .unwrap();
    let sink = std::env::temp_dir().join("ua-release-routes-otp");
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
    for path in ["/api/dev/login", "/api/dev/login/start"] {
        let status = post_status(addr, path).await;
        if cfg!(debug_assertions) {
            assert_ne!(status, 404, "{path} should be mounted in a debug build");
        } else {
            assert_eq!(status, 404, "{path} must not exist in a release build");
        }
    }
}
