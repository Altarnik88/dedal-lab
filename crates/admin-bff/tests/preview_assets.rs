//! SEC-24: a valid preview token must be accepted and must actually serve the file.
//! A decode error in `accepts` (SELECT 1 as i64) would make every token look invalid.

use adapter_client::{AdapterCall, AdapterResponse, BoxFut, ClientError, Operation};
use admin_bff::{migrate, preview_token_accepts, preview_token_issue, router};
use site_rust::{drop_database, ephemeral_database};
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

const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 8, 215, 99, 248, 207, 192, 0, 0, 0, 3, 0,
    1, 139, 141, 183, 87, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

async fn get(addr: std::net::SocketAddr, path: &str) -> (u16, Vec<u8>, String) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, raw[split + 4..].to_vec(), head)
}

#[tokio::test]
async fn a_valid_preview_token_serves_the_file_without_a_cookie() {
    let site = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let site_addr = site.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = site.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut buf = [0_u8; 2048];
                let _ = stream.read(&mut buf).await;
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    PNG.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
                let _ = stream.write_all(PNG).await;
            });
        }
    });
    std::env::set_var("UA_SITE_ORIGIN", format!("http://{site_addr}"));

    let database_url = ephemeral_database("previewtok").await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&database_url)
        .await
        .unwrap();
    migrate(&pool).await.unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let session_id = "session-preview-token-1";
    sqlx::query(
        "INSERT INTO sessions (id, actor, role, csrf_token, expires_at, created_at, absolute_expires_at)
         VALUES ($1, 'owner', 'owner', 'csrf', $2, $2, $2)",
    )
    .bind(session_id)
    .bind(now + 3600)
    .execute(&pool)
    .await
    .unwrap();

    let token = preview_token_issue(session_id);
    assert!(
        preview_token_accepts(&pool, &token).await,
        "accepts() must succeed for a live session and a freshly issued token"
    );
    assert!(
        !preview_token_accepts(&pool, "1.00.00").await,
        "a forged token must still be rejected"
    );

    let app = router(
        pool,
        Arc::new(NoAdapter),
        "https://staff.example",
        Some(std::env::temp_dir().join("ua-preview-token-otp")),
    )
    .await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let (status, _body, head) = get(addr, "/api/site/assets/catalog/01.png").await;
    assert_eq!(
        status, 401,
        "no token and no cookie must stay unauthenticated {head}"
    );

    let (status, body, head) =
        get(addr, &format!("/api/site/assets/catalog/01.png?pt={token}")).await;
    assert_eq!(
        status,
        200,
        "a valid preview token must serve the file {head} {}",
        String::from_utf8_lossy(&body)
    );
    assert_eq!(body, PNG, "the proxied body must be the storefront file");
    assert!(
        head.to_ascii_lowercase().contains("image/png"),
        "content type {head}"
    );

    drop_database(&database_url)
        .await
        .expect("database teardown");
}
