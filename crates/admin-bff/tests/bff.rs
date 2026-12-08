#![cfg(all(feature = "dev-login", debug_assertions))]

use adapter_client::{AdapterCall, AdapterResponse, BoxFut, ClientError, FixtureClient, Operation};
use adapter_protocol::SigningKey;
use admin_bff::{migrate, require_loopback_bind, router_for_test};
use serde_json::{json, Value};
use site_rust::{demo_policy, drop_database, ephemeral_database, spawn, FixtureConfig};
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use uuid::Uuid;

struct Share {
    inner: FixtureClient,
    writes: Arc<AtomicU64>,
}

impl AdapterCall for Share {
    fn execute<'a>(
        &'a self,
        operation: Operation,
    ) -> BoxFut<'a, Result<AdapterResponse, ClientError>> {
        if operation.method != "GET" {
            self.writes.fetch_add(1, Ordering::SeqCst);
        }
        AdapterCall::execute(&self.inner, operation)
    }
}

struct Boot {
    bff: std::net::SocketAddr,
    origin: String,
    sink: std::path::PathBuf,
    database_url: String,
    fixture_url: Option<String>,
    files: Option<std::path::PathBuf>,
    writes: Arc<AtomicU64>,
    faults: Arc<AtomicUsize>,
    _shutdown: tokio::sync::oneshot::Sender<()>,
}

async fn boot() -> Boot {
    boot_rust_version("1.1.0").await
}

async fn boot_rust_version(protocol: &str) -> Boot {
    boot_rust_opts(protocol, 60, Arc::new(AtomicUsize::new(0))).await
}

async fn boot_rust_opts(protocol: &str, otp_ttl: i64, faults: Arc<AtomicUsize>) -> Boot {
    let fixture_url = ephemeral_database("fx").await;
    let running = spawn(FixtureConfig {
        database_url: fixture_url.clone(),
        keys: vec![key()],
        policy: demo_policy(),
        protocol: protocol.into(),
        publish_barrier: 0,
        fail_reservations: 0,
        media_barrier: 0,
        race_barrier: false,
        page_race: false,
        rate_limit: 3,
        captcha: "disabled".into(),
        submit_barrier: 0,
        decide_race: false,
    })
    .await;
    let fixture_addr = running.base.trim_start_matches("http://").parse().unwrap();
    std::mem::forget(running);
    let database_url = ephemeral_database("bff").await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&database_url)
        .await
        .unwrap();
    migrate(&pool).await.unwrap();
    let writes = Arc::new(AtomicU64::new(0));
    let client = Arc::new(Share {
        inner: FixtureClient::new(fixture_addr, key()).unwrap(),
        writes: writes.clone(),
    });
    let origin = "https://staff.example".to_owned();
    let sink = std::env::temp_dir().join(format!("otp-{}", Uuid::new_v4().simple()));
    let faults_handle = faults.clone();
    let app = router_for_test(
        pool,
        client,
        origin.clone(),
        Some(sink.clone()),
        otp_ttl,
        faults,
    )
    .await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bff = listener.local_addr().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = rx.await;
            })
            .await;
    });
    Boot {
        bff,
        origin,
        sink,
        database_url,
        fixture_url: Some(fixture_url),
        files: None,
        writes,
        faults: faults_handle,
        _shutdown: tx,
    }
}

async fn boot_node(protocol: &str) -> Boot {
    let root = std::env::temp_dir().join(format!("ua-bff-node-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(root.join("content")).unwrap();
    let policy = json!({
        "actors": {
            "demo-owner": ["page.read", "page.draft", "page.publish"],
            "demo-editor": ["page.read", "page.draft"],
            "demo-viewer": ["page.read"]
        }
    })
    .to_string();
    let keys = json!([{
        "id": "k",
        "secret_hex": "11".repeat(32),
        "not_before": 0,
        "not_after": i64::MAX / 2
    }])
    .to_string();
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut child = std::process::Command::new("node")
        .arg("--experimental-strip-types")
        .arg("fixtures/site-node/src/server.ts")
        .current_dir(repo)
        .env("FIXTURE_ROOT", &root)
        .env("FIXTURE_PROTOCOL", protocol)
        .env("FIXTURE_KEYS", keys)
        .env("FIXTURE_POLICY", policy)
        .env("PORT", "0")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("node");
    let stdout = child.stdout.take().unwrap();
    let addr = tokio::task::spawn_blocking(move || {
        use std::io::{BufRead, BufReader};
        for line in BufReader::new(stdout).lines() {
            let line = line.unwrap();
            if let Some(rest) = line.strip_prefix("ua-fixture-listen ") {
                return rest.to_owned();
            }
        }
        panic!("node fixture did not listen");
    })
    .await
    .unwrap();
    std::mem::forget(child);
    let fixture_addr: std::net::SocketAddr = addr.parse().unwrap();
    let database_url = ephemeral_database("bffn").await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&database_url)
        .await
        .unwrap();
    migrate(&pool).await.unwrap();
    let writes = Arc::new(AtomicU64::new(0));
    let client = Arc::new(Share {
        inner: FixtureClient::new(fixture_addr, key()).unwrap(),
        writes: writes.clone(),
    });
    let origin = "https://staff.example".to_owned();
    let sink = std::env::temp_dir().join(format!("otp-{}", Uuid::new_v4().simple()));
    let app = router_for_test(
        pool,
        client,
        origin.clone(),
        Some(sink.clone()),
        60,
        Arc::new(AtomicUsize::new(0)),
    )
    .await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bff = listener.local_addr().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = rx.await;
            })
            .await;
    });
    Boot {
        bff,
        origin,
        sink,
        database_url,
        fixture_url: None,
        files: Some(root),
        writes,
        faults: Arc::new(AtomicUsize::new(0)),
        _shutdown: tx,
    }
}

fn key() -> SigningKey {
    SigningKey {
        id: "k".into(),
        secret: vec![0x11; 32],
        not_before: 0,
        not_after: i64::MAX / 2,
    }
}

async fn http(
    addr: std::net::SocketAddr,
    method: &str,
    path: &str,
    body: &str,
    headers: &[(&str, &str)],
) -> (u16, String, String) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nhost: {addr}\r\ncontent-length: {}\r\nconnection: close\r\n",
        body.len()
    );
    for (name, value) in headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(body.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf).to_string();
    let status = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    let cookie = text
        .lines()
        .find_map(|line| {
            line.to_ascii_lowercase()
                .starts_with("set-cookie:")
                .then(|| line.split_once(':').unwrap().1.trim().to_owned())
        })
        .unwrap_or_default();
    let raw = text.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
    (status, raw, cookie)
}

async fn sign_in(world: &Boot, actor: &str) -> (String, String) {
    let (status, _, _) = http(
        world.bff,
        "POST",
        "/api/dev/login/start",
        &json!({"actor": actor}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
        ],
    )
    .await;
    assert_eq!(
        status, 202,
        "UA-N08 dev-login route is reachable in this debug build"
    );
    let sink = std::fs::read_to_string(&world.sink).unwrap();
    let code = sink.split_whitespace().nth(1).unwrap().to_owned();
    let (status, _, cookie) = http(
        world.bff,
        "POST",
        "/api/dev/login",
        &json!({"actor": actor, "code": code}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
        ],
    )
    .await;
    assert_eq!(status, 204, "{cookie}");
    assert!(cookie.starts_with("__Host-ua_session="), "UA-N02 {cookie}");
    assert!(
        cookie.contains("Secure")
            && cookie.contains("HttpOnly")
            && cookie.contains("SameSite=Strict")
            && cookie.contains("Path=/")
    );
    assert!(!cookie.to_ascii_lowercase().contains("domain="));
    let cookie_header = cookie.split(';').next().unwrap().to_owned();
    let (status, body, _) = http(
        world.bff,
        "GET",
        "/api/session",
        "",
        &[("cookie", &cookie_header)],
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let session: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(session["label"], "Demo");
    (
        cookie_header,
        session["csrf_token"].as_str().unwrap().to_owned(),
    )
}

async fn finish(world: &Boot) {
    drop_database(&world.database_url)
        .await
        .expect("database teardown");
    if let Some(url) = &world.fixture_url {
        drop_database(url).await.expect("database teardown");
    }
    if let Some(root) = &world.files {
        let _ = std::fs::remove_dir_all(root);
    }
}

#[tokio::test]
async fn ua_bff_staff_flow_rust() {
    staff_flow(boot().await).await;
}

#[tokio::test]
async fn ua_bff_staff_flow_node() {
    staff_flow(boot_node("1.1.0").await).await;
}

async fn staff_flow(world: Boot) {
    let (owner, owner_csrf) = sign_in(&world, "demo-owner").await;
    let (editor, editor_csrf) = sign_in(&world, "demo-editor").await;
    let (viewer, viewer_csrf) = sign_in(&world, "demo-viewer").await;
    let slug = format!("bff-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let draft = json!({"title": "Hello", "slug": slug, "body": "text"}).to_string();
    let (status, raw, _) = http(
        world.bff,
        "POST",
        "/api/pages",
        &draft,
        &[
            ("content-type", "application/json"),
            ("cookie", &viewer),
            ("origin", &world.origin),
            ("x-csrf-token", &viewer_csrf),
            ("idempotency-key", "viewer-1"),
            ("ua-actor", "demo-owner"),
            ("ua-capability", "page.publish"),
        ],
    )
    .await;
    assert_eq!(status, 403, "UA-N01/UA-N10 browser claim ignored {raw}");
    let before = world.writes.load(Ordering::SeqCst);
    let (status, raw, _) = http(
        world.bff,
        "POST",
        "/api/pages",
        &draft,
        &[
            ("content-type", "application/json"),
            ("cookie", &viewer),
            ("origin", &world.origin),
            ("x-csrf-token", &viewer_csrf),
            ("idempotency-key", "viewer-2"),
        ],
    )
    .await;
    assert_eq!(status, 403, "UA-N01 {raw}");
    assert_eq!(
        world.writes.load(Ordering::SeqCst),
        before,
        "UA-N01 adapter was not called"
    );
    let (status, raw, _) = http(
        world.bff,
        "POST",
        "/api/pages",
        &draft,
        &[
            ("content-type", "application/json"),
            ("cookie", &editor),
            ("origin", "https://evil.example"),
            ("x-csrf-token", &editor_csrf),
            ("idempotency-key", "origin"),
        ],
    )
    .await;
    assert_eq!(status, 403, "UA-N02 origin {raw}");
    let (status, raw, _) = http(
        world.bff,
        "POST",
        "/api/pages",
        &draft,
        &[
            ("content-type", "application/json"),
            ("cookie", &editor),
            ("origin", &world.origin),
            ("idempotency-key", "nocsrf"),
        ],
    )
    .await;
    assert_eq!(status, 403, "UA-N02 csrf {raw}");
    let (status, raw, _) = http(
        world.bff,
        "POST",
        "/api/pages",
        &json!({"title":"T","slug":"","body":""}).to_string(),
        &[
            ("content-type", "application/json"),
            ("cookie", &editor),
            ("origin", &world.origin),
            ("x-csrf-token", &editor_csrf),
            ("idempotency-key", "bad"),
        ],
    )
    .await;
    assert_eq!(status, 422, "UA-N03 {raw}");
    let (status, raw, _) = http(
        world.bff,
        "POST",
        "/api/pages",
        &draft,
        &[
            ("content-type", "application/json"),
            ("cookie", &editor),
            ("origin", &world.origin),
            ("x-csrf-token", &editor_csrf),
            ("idempotency-key", "create"),
        ],
    )
    .await;
    assert_eq!(status, 201, "UA-P02 {raw}");
    let created: Value = serde_json::from_str(&raw).unwrap();
    let id = created["id"].as_str().unwrap();
    let edited = json!({"expected_revision": 1, "title": "Hello", "slug": slug, "body": "edited"})
        .to_string();
    let (status, raw, _) = http(
        world.bff,
        "PATCH",
        &format!("/api/pages/{id}"),
        &edited,
        &[
            ("content-type", "application/json"),
            ("cookie", &editor),
            ("origin", &world.origin),
            ("x-csrf-token", &editor_csrf),
            ("idempotency-key", "edit"),
        ],
    )
    .await;
    assert_eq!(status, 200, "UA-P02 edit {raw}");
    let (status, raw, _) = http(
        world.bff,
        "POST",
        &format!("/api/pages/{id}/publish"),
        &json!({"expected_revision": 2}).to_string(),
        &[
            ("content-type", "application/json"),
            ("cookie", &owner),
            ("origin", &world.origin),
            ("x-csrf-token", &owner_csrf),
            ("idempotency-key", "pub"),
        ],
    )
    .await;
    assert_eq!(status, 200, "UA-P02 publish {raw}");
    let published: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(published["status"], "published");
    let (status, raw, _) = http(
        world.bff,
        "POST",
        &format!("/api/pages/{id}/publish"),
        &json!({"expected_revision": 2}).to_string(),
        &[
            ("content-type", "application/json"),
            ("cookie", &owner),
            ("origin", &world.origin),
            ("x-csrf-token", &owner_csrf),
            ("idempotency-key", "pub-stale"),
        ],
    )
    .await;
    assert_eq!(status, 409, "UA-C01 via BFF {raw}");
    let (status, raw, _) = http(world.bff, "GET", "/api/audit", "", &[("cookie", &owner)]).await;
    assert_eq!(status, 200, "{raw}");
    let audit: Value = serde_json::from_str(&raw).unwrap();
    assert!(
        audit["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|event| event["result"] == "forbidden"),
        "UA-N07"
    );
    let writes_before = world.writes.load(Ordering::SeqCst);
    if let Some(url) = &world.fixture_url {
        sqlx::query("UPDATE pages SET title = 'from-site', revision = revision + 1 WHERE id = $1")
            .bind(id)
            .execute(
                &sqlx::postgres::PgPoolOptions::new()
                    .connect(url)
                    .await
                    .unwrap(),
            )
            .await
            .unwrap();
    }
    if let Some(root) = &world.files {
        let path = root.join("content").join(format!("{id}.json"));
        let mut page: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        page["title"] = json!("from-site");
        page["revision"] = json!(page["revision"].as_i64().unwrap() + 1);
        std::fs::write(path, page.to_string()).unwrap();
    }
    let (status, raw, _) = http(
        world.bff,
        "GET",
        &format!("/api/pages/{id}"),
        "",
        &[("cookie", &owner)],
    )
    .await;
    assert_eq!(status, 200, "UA-C03 {raw}");
    let page: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(page["title"], "from-site");
    assert_eq!(
        world.writes.load(Ordering::SeqCst),
        writes_before,
        "UA-C03 BFF did not write"
    );
    let mirror: (i64,) = sqlx::query_as("SELECT revision FROM page_mirror WHERE page_id = $1")
        .bind(id)
        .fetch_one(
            &sqlx::postgres::PgPoolOptions::new()
                .connect(&world.database_url)
                .await
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        mirror.0,
        page["revision"].as_i64().unwrap(),
        "UA-C03 mirror follows adapter revision"
    );
    finish(&world).await;
}

/// SEC-21: a brand-new database applies every bundled migration without conflict.
#[tokio::test]
async fn ua_oss_empty_database_applies_every_migration() {
    let url = ephemeral_database("ossempty").await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&url)
        .await
        .unwrap();
    migrate(&pool).await.unwrap();
    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        versions,
        vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
        "expected the published baseline, got {versions:?}"
    );
    let site_user: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM information_schema.columns
            WHERE table_schema = 'public' AND table_name = 'staff_accounts' AND column_name = 'site_user_id'
        )",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        site_user,
        "staff_accounts.site_user_id missing after a clean apply"
    );
    let leftover: Vec<String> = sqlx::query_scalar(
        "SELECT column_name FROM information_schema.columns
         WHERE table_schema = 'public'
           AND column_name LIKE '%user_id'
           AND column_name <> 'site_user_id'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        leftover.is_empty(),
        "a clean apply must not leave another user-id column: {leftover:?}"
    );
    drop_database(&url).await.expect("database teardown");
}

#[tokio::test]
async fn ua_m01_migration_checksum() {
    let url = ephemeral_database("mig").await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&url)
        .await
        .unwrap();
    migrate(&pool).await.unwrap();
    migrate(&pool).await.unwrap();
    let dir = std::env::temp_dir().join(format!("mig-{}", Uuid::new_v4().simple()));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join("0001_init.sql"),
        include_str!("../migrations/0001_init.sql"),
    )
    .unwrap();
    std::fs::write(
        dir.join("0002_media_upload.sql"),
        include_str!("../migrations/0002_media_upload.sql"),
    )
    .unwrap();
    std::fs::write(
        dir.join("0003_media_derive.sql"),
        include_str!("../migrations/0003_media_derive.sql"),
    )
    .unwrap();
    std::fs::write(
        dir.join("0004_document_check.sql"),
        include_str!("../migrations/0004_document_check.sql"),
    )
    .unwrap();
    std::fs::write(
        dir.join("0005_moderation_mirror.sql"),
        include_str!("../migrations/0005_moderation_mirror.sql"),
    )
    .unwrap();
    std::fs::write(
        dir.join("0006_staff_auth.sql"),
        include_str!("../migrations/0006_staff_auth.sql"),
    )
    .unwrap();
    std::fs::write(
        dir.join("0007_oauth_roles.sql"),
        include_str!("../migrations/0007_oauth_roles.sql"),
    )
    .unwrap();
    std::fs::write(
        dir.join("0008_owner_link_catalog.sql"),
        include_str!("../migrations/0008_owner_link_catalog.sql"),
    )
    .unwrap();
    std::fs::write(
        dir.join("0009_templates_design.sql"),
        include_str!("../migrations/0009_templates_design.sql"),
    )
    .unwrap();
    std::fs::write(
        dir.join("0010_editor_styles.sql"),
        include_str!("../migrations/0010_editor_styles.sql"),
    )
    .unwrap();
    std::fs::write(
        dir.join("0011_category_templates.sql"),
        include_str!("../migrations/0011_category_templates.sql"),
    )
    .unwrap();
    std::fs::write(
        dir.join("0012_editor_resources.sql"),
        include_str!("../migrations/0012_editor_resources.sql"),
    )
    .unwrap();
    std::fs::write(
        dir.join("0013_layout.sql"),
        include_str!("../migrations/0013_layout.sql"),
    )
    .unwrap();
    std::fs::write(
        dir.join("0014_layout_releases.sql"),
        include_str!("../migrations/0014_layout_releases.sql"),
    )
    .unwrap();
    std::fs::write(
        dir.join("0015_journal.sql"),
        include_str!("../migrations/0015_journal.sql"),
    )
    .unwrap();
    std::fs::write(
        dir.join("0016_probe.sql"),
        "CREATE TABLE checksum_probe (id INT);\n",
    )
    .unwrap();
    let migrator = sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap();
    migrator.run(&pool).await.unwrap();
    std::fs::write(
        dir.join("0016_probe.sql"),
        "CREATE TABLE checksum_probe (id INT, extra INT);\n",
    )
    .unwrap();
    let migrator = sqlx::migrate::Migrator::new(dir.as_path()).await.unwrap();
    let err = migrator.run(&pool).await.unwrap_err();
    assert!(
        matches!(err, sqlx::migrate::MigrateError::VersionMismatch(_)),
        "UA-M01 {err}"
    );
    drop_database(&url).await.expect("database teardown");
}

const TPL1_DOWN: &[&str] = &[
    "DROP TABLE IF EXISTS speed_budgets",
    "DROP TABLE IF EXISTS template_versions",
    "DROP TABLE IF EXISTS templates",
    "DROP TABLE IF EXISTS font_files",
    "DROP TABLE IF EXISTS fonts",
    "DROP TABLE IF EXISTS ds_tokens",
    "DROP TABLE IF EXISTS ds_versions",
];

async fn table_exists(pool: &sqlx::PgPool, name: &str) -> bool {
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM information_schema.tables WHERE table_schema = 'public' AND table_name = $1)",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn tpl1_04_migration_applies_on_empty_and_after_0008() {
    let url = ephemeral_database("tpl1empty").await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&url)
        .await
        .unwrap();
    migrate(&pool).await.unwrap();
    for name in [
        "ds_versions",
        "ds_tokens",
        "fonts",
        "font_files",
        "templates",
        "template_versions",
        "speed_budgets",
    ] {
        assert!(
            table_exists(&pool, name).await,
            "{name} missing on empty database"
        );
    }
    for statement in TPL1_DOWN {
        sqlx::query(sqlx::AssertSqlSafe(*statement))
            .execute(&pool)
            .await
            .unwrap();
    }
    assert!(
        !table_exists(&pool, "templates").await,
        "rollback left templates"
    );
    assert!(!table_exists(&pool, "fonts").await, "rollback left fonts");
    drop_database(&url).await.expect("database teardown");

    let url = ephemeral_database("tpl1up").await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&url)
        .await
        .unwrap();
    let dir = std::env::temp_dir().join(format!("tpl1-{}", Uuid::new_v4().simple()));
    std::fs::create_dir(&dir).unwrap();
    for (name, sql) in [
        ("0001_init.sql", include_str!("../migrations/0001_init.sql")),
        (
            "0002_media_upload.sql",
            include_str!("../migrations/0002_media_upload.sql"),
        ),
        (
            "0003_media_derive.sql",
            include_str!("../migrations/0003_media_derive.sql"),
        ),
        (
            "0004_document_check.sql",
            include_str!("../migrations/0004_document_check.sql"),
        ),
        (
            "0005_moderation_mirror.sql",
            include_str!("../migrations/0005_moderation_mirror.sql"),
        ),
        (
            "0006_staff_auth.sql",
            include_str!("../migrations/0006_staff_auth.sql"),
        ),
        (
            "0007_oauth_roles.sql",
            include_str!("../migrations/0007_oauth_roles.sql"),
        ),
        (
            "0008_owner_link_catalog.sql",
            include_str!("../migrations/0008_owner_link_catalog.sql"),
        ),
    ] {
        std::fs::write(dir.join(name), sql).unwrap();
    }
    sqlx::migrate::Migrator::new(dir.as_path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    assert!(!table_exists(&pool, "templates").await);
    for statement in include_str!("../migrations/0009_templates_design.sql").split(';') {
        let statement = statement.trim();
        if statement.is_empty() {
            continue;
        }
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&pool)
            .await
            .unwrap();
    }
    assert!(
        table_exists(&pool, "template_versions").await,
        "0009 did not apply on top of 0008"
    );
    let _ = std::fs::remove_dir_all(&dir);
    drop_database(&url).await.expect("database teardown");
}

#[tokio::test]
async fn ua_n05_major_two_manifest_disables_bff_mutations() {
    let hits = Arc::new(AtomicU64::new(0));
    let hits_route = hits.clone();
    let manifest = axum::Router::new()
        .route(
            "/.well-known/admin-adapter",
            axum::routing::get(|| async {
                axum::Json(json!({
                    "protocol_version": "2.0.0",
                    "adapter_version": "fake",
                    "resources": ["page"],
                    "capabilities": ["page.read", "page.draft", "page.publish"],
                    "modules": [{"id": "pages", "title": "Pages", "capability": "page.read"}],
                    "schemas": {"page": "https://ua.invalid/schema/page-write-1.0.0.json"},
                    "limits": {"max_body_bytes": 65536}
                }))
            }),
        )
        .route(
            "/v1/pages",
            axum::routing::post(move || {
                let hits_route = hits_route.clone();
                async move {
                    hits_route.fetch_add(1, Ordering::SeqCst);
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR
                }
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, manifest).await;
    });
    let database_url = ephemeral_database("maj").await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&database_url)
        .await
        .unwrap();
    migrate(&pool).await.unwrap();
    let client: Arc<dyn adapter_client::AdapterCall> =
        Arc::new(FixtureClient::new(addr, key()).unwrap());
    let origin = "https://staff.example".to_owned();
    let sink = std::env::temp_dir().join(format!("otp-{}", Uuid::new_v4().simple()));
    let app = router_for_test(
        pool,
        client,
        origin.clone(),
        Some(sink.clone()),
        60,
        Arc::new(AtomicUsize::new(0)),
    )
    .await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bff = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let world = Boot {
        bff,
        origin,
        sink,
        database_url: database_url.clone(),
        fixture_url: None,
        files: None,
        writes: Arc::new(AtomicU64::new(0)),
        faults: Arc::new(AtomicUsize::new(0)),
        _shutdown: tokio::sync::oneshot::channel().0,
    };
    let (owner, csrf) = sign_in(&world, "demo-owner").await;
    let (status, raw, _) = http(bff, "GET", "/api/manifest", "", &[("cookie", &owner)]).await;
    assert_eq!(status, 200, "{raw}");
    let body: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(body["compatible"], false, "UA-N05");
    let (status, raw, _) = http(
        bff,
        "POST",
        "/api/pages",
        &json!({"title":"T","slug":"major","body":"b"}).to_string(),
        &[
            ("content-type", "application/json"),
            ("cookie", &owner),
            ("origin", &world.origin),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "major"),
        ],
    )
    .await;
    assert_eq!(status, 409, "UA-N05 mutation {raw}");
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "UA-N05 adapter write was not called"
    );
    drop_database(&database_url)
        .await
        .expect("database teardown");
}

#[tokio::test]
async fn ua_m02_bff_projects_summary_and_keeps_closed_requests() {
    let v10 = boot_rust_version("1.0.0").await;
    let (editor, csrf) = sign_in(&v10, "demo-editor").await;
    let slug = format!("sum-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let (status, raw, _) = http(
        v10.bff,
        "POST",
        "/api/pages",
        &json!({"title":"T","slug":slug,"body":"b","summary":"s"}).to_string(),
        &[
            ("content-type", "application/json"),
            ("cookie", &editor),
            ("origin", &v10.origin),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "m02-10"),
        ],
    )
    .await;
    assert_eq!(status, 201, "UA-M02 v1.0 fixture via v1.1 BFF {raw}");
    let created: Value = serde_json::from_str(&raw).unwrap();
    assert!(created.get("summary").is_none());
    let (status, raw, _) = http(
        v10.bff,
        "POST",
        "/api/pages",
        &json!({"title":"T","slug":"extra-field","body":"b","nope":1}).to_string(),
        &[
            ("content-type", "application/json"),
            ("cookie", &editor),
            ("origin", &v10.origin),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "m02-extra"),
        ],
    )
    .await;
    assert_eq!(
        status, 422,
        "closed request still rejects unknown fields {raw}"
    );
    finish(&v10).await;

    let v11 = boot_node("1.1.0").await;
    let (editor, csrf) = sign_in(&v11, "demo-editor").await;
    let (status, raw, _) = http(
        v11.bff,
        "POST",
        "/api/pages",
        &json!({"title":"T","slug":slug,"body":"b","summary":"kept"}).to_string(),
        &[
            ("content-type", "application/json"),
            ("cookie", &editor),
            ("origin", &v11.origin),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "m02-11"),
        ],
    )
    .await;
    assert_eq!(status, 201, "{raw}");
    let created: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(created["summary"], "kept");
    finish(&v11).await;
}

#[test]
fn ua_n08_debug_binary_contains_sentinels() {
    let bin = std::path::Path::new(env!("CARGO_BIN_EXE_admin-bff"));
    let bytes =
        std::fs::read(bin).unwrap_or_else(|_| panic!("debug binary missing at {}", bin.display()));
    let dev = b"UA1_DEV_LOGIN_SENTINEL_9f3a";
    let resolver = b"UA1_TEST_RESOLVER_SENTINEL_9f3a";
    assert!(
        bytes.windows(dev.len()).any(|window| window == dev),
        "UA-N08 positive control"
    );
    assert!(
        bytes
            .windows(resolver.len())
            .any(|window| window == resolver),
        "UA-N11 positive control"
    );
}

#[test]
fn ua_n08_bind_must_be_loopback() {
    assert!(require_loopback_bind("127.0.0.1:8080").is_ok());
    assert!(require_loopback_bind("[::1]:8080").is_ok());
    assert!(require_loopback_bind("[::ffff:127.0.0.1]:9").is_ok());
    assert!(require_loopback_bind("0.0.0.0:8080").is_err());
    assert!(require_loopback_bind("[::]:8080").is_err());
    assert!(require_loopback_bind("192.168.1.1:80").is_err());
    assert!(require_loopback_bind("[::ffff:8.8.8.8]:443").is_err());
    assert!(require_loopback_bind("localhost:8080").is_err());
    assert!(require_loopback_bind("127.0.0.1").is_err());
}

async fn start_code(world: &Boot, actor: &str) -> (u16, String) {
    let (status, raw, _) = http(
        world.bff,
        "POST",
        "/api/dev/login/start",
        &json!({"actor": actor}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
        ],
    )
    .await;
    let code = std::fs::read_to_string(&world.sink)
        .unwrap_or_default()
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_owned();
    assert!(!raw.contains(&code) || code.is_empty());
    (status, code)
}

async fn finish_code(world: &Boot, actor: &str, code: &str) -> u16 {
    let (status, _, _) = http(
        world.bff,
        "POST",
        "/api/dev/login",
        &json!({"actor": actor, "code": code}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
        ],
    )
    .await;
    status
}

#[tokio::test]
async fn ua_n08_otp_is_one_time_mode_0600_and_attempt_limited() {
    let world = boot().await;
    let (status, code) = start_code(&world, "demo-owner").await;
    assert_eq!(status, 202);
    assert!(code.len() >= 32);
    let mode = std::fs::metadata(&world.sink).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    for _ in 0..5 {
        assert_eq!(finish_code(&world, "demo-owner", "wrong-code").await, 401);
    }
    assert_eq!(finish_code(&world, "demo-owner", &code).await, 401);
    let (status, code) = start_code(&world, "demo-owner").await;
    assert_eq!(status, 202);
    assert_eq!(finish_code(&world, "demo-owner", &code).await, 204);
    assert_eq!(finish_code(&world, "demo-owner", &code).await, 401);
    finish(&world).await;
}

#[tokio::test]
async fn ua_n08_parallel_otp_consume_issues_one_session() {
    let world = boot().await;
    let (status, code) = start_code(&world, "demo-editor").await;
    assert_eq!(status, 202);
    let left = finish_code(&world, "demo-editor", &code);
    let right = finish_code(&world, "demo-editor", &code);
    let (left, right) = tokio::join!(left, right);
    let mut statuses = [left, right];
    statuses.sort();
    assert_eq!(statuses, [204, 401]);
    finish(&world).await;
}

#[tokio::test]
async fn ua_n08_otp_start_rate_and_expiry_fail_closed() {
    let world = boot().await;
    for _ in 0..5 {
        assert_eq!(start_code(&world, "demo-viewer").await.0, 202);
    }
    assert_eq!(start_code(&world, "demo-viewer").await.0, 429);
    finish(&world).await;

    let expired = boot_rust_opts("1.1.0", 0, Arc::new(AtomicUsize::new(0))).await;
    let (status, code) = start_code(&expired, "demo-owner").await;
    assert_eq!(status, 202);
    assert_eq!(finish_code(&expired, "demo-owner", &code).await, 401);
    finish(&expired).await;
}

#[tokio::test]
async fn ua_p05_audit_keeps_revision_and_withholds_on_insert_failure() {
    let faults = Arc::new(AtomicUsize::new(3));
    let world = boot_rust_opts("1.1.0", 60, faults).await;
    let (cookie, csrf) = sign_in(&world, "demo-editor").await;
    let slug = format!("aud-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let body = json!({"title":"T","slug":slug,"body":"b"}).to_string();
    let headers = [
        ("content-type", "application/json"),
        ("cookie", cookie.as_str()),
        ("origin", world.origin.as_str()),
        ("x-csrf-token", csrf.as_str()),
        ("idempotency-key", "audit-1"),
    ];
    let (status, raw, _) = http(world.bff, "POST", "/api/pages", &body, &headers).await;
    assert_eq!(status, 503, "{raw}");
    let fixture = world.fixture_url.clone().unwrap();
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&fixture)
        .await
        .unwrap();
    let (count,): (i64,) = sqlx::query_as("SELECT count(*) FROM pages")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1, "adapter committed one page");
    let bff_pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let (audited,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM audit_events WHERE result = 'created'")
            .fetch_one(&bff_pool)
            .await
            .unwrap();
    assert_eq!(audited, 0);
    let (status, raw, _) = http(world.bff, "POST", "/api/pages", &body, &headers).await;
    assert_eq!(status, 201, "{raw}");
    let page: Value = serde_json::from_str(&raw).unwrap();
    let (count,): (i64,) = sqlx::query_as("SELECT count(*) FROM pages")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1, "retry did not write a second page");
    let row: (String, Option<i64>, String) = sqlx::query_as(
        "SELECT resource, revision, result FROM audit_events WHERE result = 'created'",
    )
    .fetch_one(&bff_pool)
    .await
    .unwrap();
    assert_eq!(row.0, format!("page:{}", page["id"].as_str().unwrap()));
    assert_eq!(row.1, page["revision"].as_i64());
    assert_eq!(row.2, "created");
    finish(&world).await;
}

fn tiny_jpeg() -> Vec<u8> {
    let image = image::RgbImage::from_pixel(2, 2, image::Rgb([10, 20, 30]));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgb8(image)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Jpeg,
        )
        .unwrap();
    bytes
}

async fn http_bytes(
    addr: std::net::SocketAddr,
    method: &str,
    path: &str,
    body: &[u8],
    headers: &[(&str, &str)],
) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nhost: {addr}\r\ncontent-length: {}\r\nconnection: close\r\n",
        body.len()
    );
    for (name, value) in headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(body).await.unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf).to_string();
    let status = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    let raw = text.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
    (status, raw)
}

fn set_sanitizer(path: &str) {
    admin_bff::set_sanitizer_override(Some(std::path::PathBuf::from(path)));
}

fn clear_sanitizer() {
    admin_bff::set_sanitizer_override(None);
}

static MEDIA_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test]
async fn ua2_m01_media_migration_is_additive() {
    let url = ephemeral_database("ua2m").await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&url)
        .await
        .unwrap();
    migrate(&pool).await.unwrap();
    migrate(&pool).await.unwrap();
    let hash = adapter_protocol::content_sha256(include_bytes!("../migrations/0001_init.sql"));
    assert_eq!(
        hash,
        "88291c4ca4fdac88a7a8a7a85ab18ddd02abd1b01214f1c41dba8f1aa9c2eb85"
    );
    let media_hash =
        adapter_protocol::content_sha256(include_bytes!("../migrations/0002_media_upload.sql"));
    assert_eq!(
        media_hash,
        "b8bcd58ec74404d87282d080a464b235adeb3662349de5d9fc21ea5ebfc9bd5c"
    );
    let derive_columns: Vec<(String,)> = sqlx::query_as(
        "SELECT column_name FROM information_schema.columns WHERE table_name = 'media_derives'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let derive_names: Vec<_> = derive_columns.into_iter().map(|row| row.0).collect();
    assert!(
        derive_names
            .iter()
            .all(|name| name != "bytes" && name != "filename"),
        "{derive_names:?}"
    );
    let columns: Vec<(String,)> = sqlx::query_as(
        "SELECT column_name FROM information_schema.columns WHERE table_name = 'media_uploads'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let names: Vec<_> = columns.into_iter().map(|row| row.0).collect();
    for required in ["id", "idem_key", "sha256", "state", "actor", "created_at"] {
        assert!(names.iter().any(|name| name == required), "{names:?}");
    }
    assert!(names
        .iter()
        .all(|name| name != "bytes" && name != "filename"));
    drop_database(&url).await.expect("database teardown");
}

#[tokio::test]
async fn ua2_p06_audit_has_no_client_filename() {
    let _lock = MEDIA_LOCK.lock().await;
    clear_sanitizer();
    let world = boot_rust_version("1.2.0").await;
    let (cookie, csrf) = sign_in(&world, "demo-owner").await;
    let before = world.writes.load(Ordering::SeqCst);
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        "/api/media",
        &tiny_jpeg(),
        &[
            ("content-type", "image/jpeg"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua2-p03"),
            ("x-filename", "secret-name.jpg"),
        ],
    )
    .await;
    assert_eq!(status, 201, "{raw}");
    assert!(!raw.contains("secret-name"));
    assert!(world.writes.load(Ordering::SeqCst) > before);
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let (state, sha): (String, Option<String>) =
        sqlx::query_as("SELECT state, sha256 FROM media_uploads WHERE idem_key = 'ua2-p03'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(state, "stored");
    assert!(sha.unwrap().len() == 64);
    let audit: String = sqlx::query_scalar(
        "SELECT coalesce(string_agg(resource || ' ' || result, ','), '') FROM audit_events",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(audit.contains("created"), "{audit}");
    assert!(!audit.contains("secret-name"));
    finish(&world).await;
}

#[tokio::test]
async fn ua2_n01_editor_cannot_upload_and_old_protocol_hides_media() {
    let _lock = MEDIA_LOCK.lock().await;
    clear_sanitizer();
    let world = boot_rust_version("1.2.0").await;
    let (cookie, csrf) = sign_in(&world, "demo-editor").await;
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        "/api/media",
        &tiny_jpeg(),
        &[
            ("content-type", "image/jpeg"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua2-n01"),
        ],
    )
    .await;
    assert_eq!(status, 403, "{raw}");
    assert_eq!(world.writes.load(Ordering::SeqCst), 0);
    finish(&world).await;
    let old = boot_rust_version("1.1.0").await;
    let (cookie, csrf) = sign_in(&old, "demo-owner").await;
    let (status, raw) = http_bytes(
        old.bff,
        "POST",
        "/api/media",
        &tiny_jpeg(),
        &[
            ("content-type", "image/jpeg"),
            ("origin", &old.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua2-old"),
        ],
    )
    .await;
    assert_eq!(status, 409, "{raw}");
    assert!(raw.contains("incompatible_adapter"));
    finish(&old).await;
}

#[tokio::test]
async fn ua2_n08_media_post_requires_csrf() {
    let _lock = MEDIA_LOCK.lock().await;
    clear_sanitizer();
    let world = boot_rust_version("1.2.0").await;
    let (cookie, csrf) = sign_in(&world, "demo-owner").await;
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        "/api/media",
        &tiny_jpeg(),
        &[
            ("content-type", "image/jpeg"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("idempotency-key", "ua2-n08"),
        ],
    )
    .await;
    assert_eq!(status, 403, "{raw}");
    assert_eq!(world.writes.load(Ordering::SeqCst), 0);
    let (multipart, multipart_raw) = http_bytes(
        world.bff,
        "POST",
        "/api/media",
        b"not-an-image",
        &[
            ("content-type", "multipart/form-data; boundary=x"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua2-n08b"),
        ],
    )
    .await;
    assert_eq!(multipart, 415, "{multipart_raw}");
    assert_eq!(world.writes.load(Ordering::SeqCst), 0);
    finish(&world).await;
}

#[tokio::test]
async fn ua2_n04_probe_hang_and_crash_store_nothing() {
    let _lock = MEDIA_LOCK.lock().await;
    let scratch = std::env::temp_dir().join(format!("ua2-n04-{}", Uuid::new_v4().simple()));
    std::fs::create_dir(&scratch).unwrap();
    let path = scratch.join("crash");
    std::fs::write(&path, "#!/bin/sh\nexit 9\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    set_sanitizer(&path.to_string_lossy());
    let world = boot_rust_version("1.2.0").await;
    let (cookie, csrf) = sign_in(&world, "demo-owner").await;
    let marker = b"UA2N04ORIGINALMARKER";
    let mut upload = tiny_jpeg();
    upload.extend_from_slice(marker);
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        "/api/media",
        &upload,
        &[
            ("content-type", "image/jpeg"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua2-n04"),
        ],
    )
    .await;
    assert_eq!(status, 502, "{raw}");
    assert!(raw.contains("sanitizer_crashed"));
    assert_eq!(world.writes.load(Ordering::SeqCst), 0);
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let (state,): (String,) =
        sqlx::query_as("SELECT state FROM media_uploads WHERE idem_key = 'ua2-n04'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(state, "rejected");
    let dumped: String = sqlx::query_scalar(
        "SELECT coalesce(string_agg(state || coalesce(sha256,''), ''), '') FROM media_uploads",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!dumped.contains("secret-name"));
    assert!(!dumped.contains("UA2N04ORIGINALMARKER"));
    for entry in std::fs::read_dir(&scratch).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            let bytes = std::fs::read(entry.path()).unwrap_or_default();
            assert!(
                !bytes.windows(marker.len()).any(|window| window == marker),
                "original marker written in {}",
                entry.path().display()
            );
        }
    }
    clear_sanitizer();
    finish(&world).await;
}

#[tokio::test]
async fn ua2_c03_sanitizer_concurrency_and_no_orphans() {
    let _lock = MEDIA_LOCK.lock().await;
    let path = std::path::Path::new(env!("CARGO_BIN_EXE_admin-bff"))
        .with_file_name("admin-media-sanitizer-probe");
    assert!(path.exists(), "probe binary missing at {}", path.display());
    set_sanitizer(&path.to_string_lossy());
    admin_bff::reset_sanitizer_peak();
    let world = boot_rust_version("1.2.0").await;
    let (cookie, csrf) = sign_in(&world, "demo-owner").await;
    let mut tasks = Vec::new();
    for index in 0..8 {
        let cookie = cookie.clone();
        let csrf = csrf.clone();
        let origin = world.origin.clone();
        let addr = world.bff;
        tasks.push(tokio::spawn(async move {
            let key = format!("ua2-c03-{index}");
            http_bytes(
                addr,
                "POST",
                "/api/media",
                &tiny_jpeg(),
                &[
                    ("content-type", "image/jpeg"),
                    ("origin", &origin),
                    ("cookie", &cookie),
                    ("x-csrf-token", &csrf),
                    ("idempotency-key", &key),
                ],
            )
            .await
        }));
    }
    let mut statuses = Vec::new();
    for task in tasks {
        statuses.push(task.await.unwrap().0);
    }
    assert_eq!(statuses.len(), 8);
    assert!(
        statuses
            .iter()
            .all(|status| *status == 503 || *status == 504),
        "{statuses:?}"
    );
    assert!(
        admin_bff::sanitizer_peak() <= 2,
        "peak {}",
        admin_bff::sanitizer_peak()
    );
    assert_eq!(world.writes.load(Ordering::SeqCst), 0);
    let listed = std::process::Command::new("pgrep")
        .args(["-af", "admin-media-sanitizer"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&listed.stdout);
    assert!(
        !text.contains("admin-media-sanitizer-probe") && !text.contains("admin-media-sanitizer "),
        "orphan sanitizer still running:\n{text}"
    );
    clear_sanitizer();
    finish(&world).await;
}

#[tokio::test]
async fn ua2_p01_bff_upload_drops_app1_before_the_adapter() {
    let _lock = MEDIA_LOCK.lock().await;
    clear_sanitizer();
    let world = boot_rust_version("1.2.0").await;
    let (cookie, csrf) = sign_in(&world, "demo-owner").await;
    let mut dirty = tiny_jpeg();
    let payload = b"Exif\0\0GPSLatitude\0<x:xmpmeta>ua2</x:xmpmeta>";
    let mut segment = vec![0xff, 0xe1];
    segment.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    segment.extend_from_slice(payload);
    dirty.splice(2..2, segment);
    assert!(dirty.windows(4).any(|window| window == b"Exif"));
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        "/api/media",
        &dirty,
        &[
            ("content-type", "image/jpeg"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua2-dirty"),
        ],
    )
    .await;
    assert_eq!(status, 201, "{raw}");
    let created: Value = serde_json::from_str(&raw).unwrap();
    let id = created["id"].as_str().unwrap();
    assert_ne!(
        created["sha256"].as_str().unwrap(),
        adapter_protocol::content_sha256(&dirty)
    );
    let (got, bytes) = http_bytes(
        world.bff,
        "GET",
        &format!("/api/media/{id}"),
        &[],
        &[("cookie", &cookie)],
    )
    .await;
    assert_eq!(got, 200, "{bytes}");
    assert!(!bytes.contains("Exif"));
    assert!(!bytes.contains("xmpmeta"));
    assert!(!bytes.contains("GPSLatitude"));
    finish(&world).await;
}

#[tokio::test]
async fn ua2_archive_missing_is_not_recorded_as_archived() {
    let _lock = MEDIA_LOCK.lock().await;
    clear_sanitizer();
    let world = boot_rust_version("1.2.0").await;
    let (cookie, csrf) = sign_in(&world, "demo-owner").await;
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        "/api/media/00000000-0000-0000-0000-000000000001/archive",
        &[],
        &[
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua2-missing"),
        ],
    )
    .await;
    assert_eq!(status, 404, "{raw}");
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let results: Vec<(String,)> = sqlx::query_as(
        "SELECT result FROM audit_events WHERE resource = 'media:00000000-0000-0000-0000-000000000001'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        results.iter().any(|row| row.0 == "adapter_error"),
        "{results:?}"
    );
    assert!(results.iter().all(|row| row.0 != "archived"), "{results:?}");
    finish(&world).await;
}

#[tokio::test]
async fn ua2_archive_audit_failure_returns_503_and_retry_keeps_one_object() {
    let _lock = MEDIA_LOCK.lock().await;
    clear_sanitizer();
    let world = boot_rust_version("1.2.0").await;
    let (cookie, csrf) = sign_in(&world, "demo-owner").await;
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        "/api/media",
        &tiny_jpeg(),
        &[
            ("content-type", "image/jpeg"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua2-arch-up"),
        ],
    )
    .await;
    assert_eq!(status, 201, "{raw}");
    let id = serde_json::from_str::<Value>(&raw).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    world.faults.store(3, Ordering::SeqCst);
    let headers = [
        ("origin", world.origin.as_str()),
        ("cookie", cookie.as_str()),
        ("x-csrf-token", csrf.as_str()),
        ("idempotency-key", "ua2-arch"),
    ];
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        &format!("/api/media/{id}/archive"),
        &[],
        &headers,
    )
    .await;
    assert_eq!(status, 503, "{raw}");
    assert!(!raw.contains(&id));
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let archived: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE result = 'archived'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(archived, 0);
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        &format!("/api/media/{id}/archive"),
        &[],
        &headers,
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let archived: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE result = 'archived'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(archived, 1);
    finish(&world).await;
}

#[tokio::test]
async fn ua2b_p05_derive_audit_has_no_filename_and_503_retries_same_key() {
    let _lock = MEDIA_LOCK.lock().await;
    clear_sanitizer();
    let world = boot_rust_version("1.3.0").await;
    let (cookie, csrf) = sign_in(&world, "demo-owner").await;
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        "/api/media",
        &tiny_jpeg(),
        &[
            ("content-type", "image/jpeg"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua2b-p05-up"),
        ],
    )
    .await;
    assert_eq!(status, 201, "{raw}");
    let id = serde_json::from_str::<Value>(&raw).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let body = br#"{"preset":"thumb","crop":{"x":0,"y":0,"w":1,"h":1}}"#;
    let headers = [
        ("content-type", "application/json"),
        ("origin", world.origin.as_str()),
        ("cookie", cookie.as_str()),
        ("x-csrf-token", csrf.as_str()),
        ("idempotency-key", "ua2b-p05"),
        ("x-filename", "secret-name.jpg"),
    ];
    world.faults.store(3, Ordering::SeqCst);
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        &format!("/api/media/{id}/derivatives"),
        body,
        &headers,
    )
    .await;
    assert_eq!(status, 503, "{raw}");
    assert!(!raw.contains(&id));
    assert!(!raw.contains("secret-name"));
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        &format!("/api/media/{id}/derivatives"),
        body,
        &headers,
    )
    .await;
    assert_eq!(status, 201, "{raw}");
    assert!(!raw.contains("secret-name"));
    let created: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(created["preset"], "thumb");
    assert_eq!(created["width"], 2);
    assert_eq!(created["height"], 2);
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let audit: String = sqlx::query_scalar(
        "SELECT coalesce(string_agg(resource || ' ' || result, ','), '') FROM audit_events WHERE capability = 'media.derive'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(audit.contains("created"), "{audit}");
    assert!(!audit.contains("secret-name"), "{audit}");
    let rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM media_derives WHERE idem_key = 'ua2b-p05'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(rows, 1);
    finish(&world).await;
}

#[tokio::test]
async fn ua2b_n08_width_px_and_bad_crop_are_422_before_adapter() {
    let _lock = MEDIA_LOCK.lock().await;
    clear_sanitizer();
    let world = boot_rust_version("1.3.0").await;
    let (cookie, csrf) = sign_in(&world, "demo-owner").await;
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        "/api/media",
        &tiny_jpeg(),
        &[
            ("content-type", "image/jpeg"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua2b-n08-up"),
        ],
    )
    .await;
    assert_eq!(status, 201, "{raw}");
    let id = serde_json::from_str::<Value>(&raw).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let writes = world.writes.load(Ordering::SeqCst);
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        &format!("/api/media/{id}/derivatives"),
        br#"{"preset":"thumb","width_px":400}"#,
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua2b-width"),
        ],
    )
    .await;
    assert_eq!(status, 422, "{raw}");
    assert!(raw.contains("invalid_payload"));
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        &format!("/api/media/{id}/derivatives"),
        br#"{"preset":"poster"}"#,
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua2b-preset"),
        ],
    )
    .await;
    assert_eq!(status, 422, "{raw}");
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        &format!("/api/media/{id}/derivatives"),
        br#"{"preset":"thumb","crop":{"x":0,"y":0,"w":0,"h":1}}"#,
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua2b-zero"),
        ],
    )
    .await;
    assert_eq!(status, 422, "{raw}");
    assert!(raw.contains("invalid_crop"));
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        &format!("/api/media/{id}/derivatives"),
        br#"{"preset":"thumb","crop":{"x":0,"y":0,"w":NaN,"h":1}}"#,
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua2b-nan"),
        ],
    )
    .await;
    assert_eq!(status, 422, "{raw}");
    assert_eq!(world.writes.load(Ordering::SeqCst), writes);
    finish(&world).await;
}

#[tokio::test]
async fn ua2b_n06_derive_requires_csrf() {
    let _lock = MEDIA_LOCK.lock().await;
    clear_sanitizer();
    let world = boot_rust_version("1.3.0").await;
    let (cookie, csrf) = sign_in(&world, "demo-owner").await;
    let _ = csrf;
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        "/api/media/00000000-0000-0000-0000-000000000099/derivatives",
        br#"{"preset":"thumb"}"#,
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("idempotency-key", "ua2b-n06"),
        ],
    )
    .await;
    assert_eq!(status, 403, "{raw}");
    assert_eq!(world.writes.load(Ordering::SeqCst), 0);
    finish(&world).await;
}

#[tokio::test]
async fn ua2b_n04_derive_crash_stores_nothing_and_leaves_the_master() {
    let _lock = MEDIA_LOCK.lock().await;
    clear_sanitizer();
    let world = boot_rust_version("1.3.0").await;
    let (cookie, csrf) = sign_in(&world, "demo-owner").await;
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        "/api/media",
        &tiny_jpeg(),
        &[
            ("content-type", "image/jpeg"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua2b-n04-up"),
        ],
    )
    .await;
    assert_eq!(status, 201, "{raw}");
    let id = serde_json::from_str::<Value>(&raw).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (got, master) = http_bytes(
        world.bff,
        "GET",
        &format!("/api/media/{id}"),
        &[],
        &[("cookie", &cookie)],
    )
    .await;
    assert_eq!(got, 200);
    let scratch = std::env::temp_dir().join(format!("ua2b-n04-{}", Uuid::new_v4().simple()));
    std::fs::create_dir(&scratch).unwrap();
    let path = scratch.join("crash");
    std::fs::write(&path, "#!/bin/sh\nexit 9\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    set_sanitizer(&path.to_string_lossy());
    let writes = world.writes.load(Ordering::SeqCst);
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        &format!("/api/media/{id}/derivatives"),
        br#"{"preset":"content"}"#,
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua2b-n04"),
        ],
    )
    .await;
    assert_eq!(status, 502, "{raw}");
    assert!(raw.contains("sanitizer_crashed"));
    assert_eq!(world.writes.load(Ordering::SeqCst), writes);
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM media_derives")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 0);
    let (got, again) = http_bytes(
        world.bff,
        "GET",
        &format!("/api/media/{id}"),
        &[],
        &[("cookie", &cookie)],
    )
    .await;
    assert_eq!(got, 200);
    assert_eq!(again, master);
    for entry in std::fs::read_dir(&scratch).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            let bytes = std::fs::read(entry.path()).unwrap_or_default();
            assert!(
                !bytes
                    .windows(master.len())
                    .any(|window| window == master.as_bytes()),
                "master copied into {}",
                entry.path().display()
            );
        }
    }
    clear_sanitizer();
    finish(&world).await;
}

#[tokio::test]
async fn ua2b_n07_old_fixture_hides_derive() {
    let _lock = MEDIA_LOCK.lock().await;
    clear_sanitizer();
    let world = boot_rust_version("1.2.0").await;
    let (cookie, csrf) = sign_in(&world, "demo-owner").await;
    let (status, raw, _) = http(
        world.bff,
        "GET",
        "/api/manifest",
        "",
        &[("cookie", &cookie)],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let manifest: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(manifest["manifest"]["protocol_version"], "1.2.0");
    assert!(manifest["manifest"]["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .all(|cap| cap != "media.derive"));
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        "/api/media/00000000-0000-0000-0000-000000000001/derivatives",
        br#"{"preset":"thumb"}"#,
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua2b-old"),
        ],
    )
    .await;
    assert_eq!(status, 409, "{raw}");
    assert!(raw.contains("incompatible_adapter"));
    assert_eq!(world.writes.load(Ordering::SeqCst), 0);
    finish(&world).await;
}

#[tokio::test]
async fn ua3_n04_document_post_requires_csrf() {
    let world = boot_rust_version("1.4.0").await;
    let (cookie, _csrf) = sign_in(&world, "demo-owner").await;
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        "/api/pages",
        br#"{"title":"T","slug":"csrf-doc","body":"","document":{"schema":"document/v1","blocks":[{"type":"paragraph","text":"a","marks":[]}]}}"#,
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("idempotency-key", "ua3-csrf"),
        ],
    )
    .await;
    assert_eq!(status, 403, "{raw}");
    assert_eq!(world.writes.load(Ordering::SeqCst), 0);
    finish(&world).await;
}

#[tokio::test]
async fn ua3_p06_document_audit_failure_withholds_the_body_and_retries() {
    let world = boot_rust_version("1.4.0").await;
    let (cookie, csrf) = sign_in(&world, "demo-owner").await;
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        "/api/pages/validate",
        br#"{"title":"T","slug":"aud-bad","body":"","document":{"schema":"document/v1","blocks":[{"type":"html","text":"x"}]}}"#,
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua3-bad"),
        ],
    )
    .await;
    assert_eq!(status, 422, "{raw}");
    assert!(raw.contains("unknown_block"), "{raw}");
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let rejected: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE result = 'unknown_block'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(rejected, 1);
    let headers = [
        ("content-type", "application/json"),
        ("origin", world.origin.as_str()),
        ("cookie", cookie.as_str()),
        ("x-csrf-token", csrf.as_str()),
        ("idempotency-key", "ua3-p06"),
    ];
    world.faults.store(3, Ordering::SeqCst);
    let body = br#"{"title":"T","slug":"aud-doc","body":"","document":{"schema":"document/v1","blocks":[{"type":"paragraph","text":"kept","marks":[]}]}}"#;
    let (status, raw) = http_bytes(world.bff, "POST", "/api/pages", body, &headers).await;
    assert_eq!(status, 503, "{raw}");
    assert!(!raw.contains("aud-doc"), "{raw}");
    assert!(!raw.contains("kept"), "{raw}");
    let (listed, list_raw, _) =
        http(world.bff, "GET", "/api/pages", "", &[("cookie", &cookie)]).await;
    assert_eq!(listed, 200, "{list_raw}");
    let pages: Value = serde_json::from_str(&list_raw).unwrap();
    assert_eq!(pages["pages"].as_array().unwrap().len(), 1, "{pages}");
    let (status, raw) = http_bytes(world.bff, "POST", "/api/pages", body, &headers).await;
    assert_eq!(status, 201, "{raw}");
    let (listed, list_raw, _) =
        http(world.bff, "GET", "/api/pages", "", &[("cookie", &cookie)]).await;
    assert_eq!(listed, 200, "{list_raw}");
    let pages: Value = serde_json::from_str(&list_raw).unwrap();
    assert_eq!(pages["pages"].as_array().unwrap().len(), 1, "{pages}");
    let created: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE result = 'created'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(created, 1);
    finish(&world).await;
}

#[tokio::test]
async fn ua3b_n03_document_post_without_csrf_is_forbidden() {
    let world = boot_rust_version("1.4.0").await;
    let (cookie, _csrf) = sign_in(&world, "demo-owner").await;
    let (status, raw) = http_bytes(
        world.bff,
        "POST",
        "/api/pages",
        br#"{"title":"T","slug":"ua3b-csrf","body":"","document":{"schema":"document/v1","blocks":[{"type":"paragraph","text":"a","marks":[]}]}}"#,
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("idempotency-key", "ua3b-n03"),
        ],
    )
    .await;
    assert_eq!(status, 403, "{raw}");
    assert_eq!(world.writes.load(Ordering::SeqCst), 0);
    finish(&world).await;
}

#[tokio::test]
async fn ua4_n05_captcha_secret_is_not_exposed() {
    let world = boot_rust_version("1.5.0").await;
    let (cookie, csrf) = sign_in(&world, "demo-owner").await;
    let (status, raw, _) = http(
        world.bff,
        "GET",
        "/api/settings/captcha",
        "",
        &[("cookie", &cookie)],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    assert_eq!(raw.replace(' ', ""), "{\"configured\":false}");
    assert!(!raw.to_ascii_lowercase().contains("secret"));
    let secret = "raw-secret-value";
    let reference = "projects/fixture/secrets/captcha";
    let (status, raw, _) = http(
        world.bff,
        "POST",
        "/api/settings/captcha",
        &json!({"secret": secret}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 422, "{raw}");
    assert!(!raw.contains(secret), "{raw}");
    let (status, raw, _) = http(
        world.bff,
        "POST",
        "/api/settings/captcha",
        &json!({"secret": secret, "secret_ref": reference}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 422, "{raw}");
    assert!(!raw.contains(secret) && !raw.contains(reference), "{raw}");
    let (status, raw, _) = http(
        world.bff,
        "POST",
        "/api/settings/captcha",
        &json!({"secret_ref": reference}).to_string(),
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    assert_eq!(raw.replace(' ', ""), "{\"configured\":true}");
    assert!(!raw.contains(reference), "{raw}");
    finish(&world).await;
}

#[tokio::test]
async fn ua4_n01_bff_missing_csrf_does_not_decide() {
    let world = boot_rust_version("1.5.0").await;
    let (cookie, csrf) = sign_in(&world, "demo-owner").await;
    let nonce = Uuid::new_v4().simple().to_string();
    let issued = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
        - 5_000;
    let token = site_rust::moderation_form_token(&key().secret, issued, &nonce);
    let submit = json!({"author":"guest-1","body":"queue item","filled_ms":3000.5,"client_key":"ip-fixture-1","form_token": token}).to_string();
    let (status, raw, _) = http(
        world.bff,
        "POST",
        "/api/moderation/items",
        &submit,
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua4-n01-submit"),
        ],
    )
    .await;
    assert_eq!(status, 201, "{raw}");
    let created: Value = serde_json::from_str(&raw).unwrap();
    let id = created["id"].as_str().unwrap();
    let writes = world.writes.load(Ordering::SeqCst);
    let decide =
        json!({"expected_revision":1,"action":"approve","reason_code":"other","note":"note-1"})
            .to_string();
    let (status, raw, _) = http(
        world.bff,
        "POST",
        &format!("/api/moderation/items/{id}/decide"),
        &decide,
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("idempotency-key", "ua4-n01-decide"),
        ],
    )
    .await;
    assert_eq!(status, 403, "{raw}");
    assert_eq!(
        world.writes.load(Ordering::SeqCst),
        writes,
        "csrf denial must not call the adapter"
    );
    let (status, raw, _) = http(
        world.bff,
        "GET",
        &format!("/api/moderation/items/{id}"),
        "",
        &[("cookie", &cookie)],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let item: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(item["status"], "pending");
    let (editor, editor_csrf) = sign_in(&world, "demo-editor").await;
    let (status, raw, _) = http(
        world.bff,
        "POST",
        &format!("/api/moderation/items/{id}/decide"),
        &decide,
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &editor),
            ("x-csrf-token", &editor_csrf),
            ("idempotency-key", "ua4-n01-editor"),
        ],
    )
    .await;
    assert_eq!(status, 403, "{raw}");
    let (status, raw, _) = http(
        world.bff,
        "POST",
        &format!("/api/moderation/items/{id}/decide"),
        &decide,
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua4-n01-decide"),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let decided: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(decided["status"], "approved");
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect(&world.database_url)
        .await
        .unwrap();
    let row: (String, i64, String, Option<String>) = sqlx::query_as(
        "SELECT item_id, revision, status, reason_code FROM moderation_mirror WHERE item_id = $1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row.0, id);
    assert_eq!(row.2, "approved");
    assert_eq!(row.3.as_deref(), Some("other"));
    let columns: Vec<String> = sqlx::query_scalar(
        "SELECT column_name FROM information_schema.columns WHERE table_name = 'moderation_mirror'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(!columns
        .iter()
        .any(|column| column == "body" || column == "note" || column == "author"));
    finish(&world).await;
}

#[tokio::test]
async fn ua4_i4_decide_audit_fault_withholds_the_body_and_retries() {
    let world = boot_rust_version("1.5.0").await;
    let (cookie, csrf) = sign_in(&world, "demo-owner").await;
    let nonce = Uuid::new_v4().simple().to_string();
    let issued = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
        - 5_000;
    let token = site_rust::moderation_form_token(&key().secret, issued, &nonce);
    let submit = json!({"author":"guest-1","body":"queue item","filled_ms":0,"client_key":"ip-fixture-1","form_token": token}).to_string();
    let (status, raw, _) = http(
        world.bff,
        "POST",
        "/api/moderation/items",
        &submit,
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua4-i4-submit"),
        ],
    )
    .await;
    assert_eq!(status, 201, "{raw}");
    let created: Value = serde_json::from_str(&raw).unwrap();
    let id = created["id"].as_str().unwrap();
    let decide =
        json!({"expected_revision":1,"action":"approve","reason_code":"other","note":"note-1"})
            .to_string();
    world.faults.store(3, Ordering::SeqCst);
    let (status, raw, _) = http(
        world.bff,
        "POST",
        &format!("/api/moderation/items/{id}/decide"),
        &decide,
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua4-i4-decide"),
        ],
    )
    .await;
    assert_eq!(status, 503, "{raw}");
    assert!(!raw.contains("queue item"), "{raw}");
    assert!(!raw.contains("note-1"), "{raw}");
    let (status, raw, _) = http(
        world.bff,
        "POST",
        &format!("/api/moderation/items/{id}/decide"),
        &decide,
        &[
            ("content-type", "application/json"),
            ("origin", &world.origin),
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("idempotency-key", "ua4-i4-decide"),
        ],
    )
    .await;
    assert_eq!(status, 200, "{raw}");
    let decided: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(decided["status"], "approved");
    finish(&world).await;
}
