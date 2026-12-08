#![allow(clippy::result_large_err, clippy::too_many_arguments)]
use adapter_protocol::{
    authenticate, content_sha256, page_write_schema, validate_instance, BoundRequest, Problem,
    SignedHeaders, SigningKey, REQUIRED_CAPABILITIES,
};
use axum::body::Bytes;
use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde_json::{json, Value};
use sqlx::{AssertSqlSafe, PgPool, Postgres, Transaction};
use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, Barrier, Notify};
use uuid::Uuid;

mod catalog;
mod design;
mod glyphs;
mod journal;
mod media;
mod moderation;
mod orders;
pub mod store;
mod storefront;
pub use moderation::moderation_form_token;
mod page_doc;

#[derive(Clone)]
pub struct MethodCounters {
    pub get: Arc<AtomicU64>,
    pub post: Arc<AtomicU64>,
    pub patch: Arc<AtomicU64>,
}

impl MethodCounters {
    fn new() -> Self {
        Self {
            get: Arc::new(AtomicU64::new(0)),
            post: Arc::new(AtomicU64::new(0)),
            patch: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn snapshot(&self) -> (u64, u64, u64) {
        (
            self.get.load(Ordering::SeqCst),
            self.post.load(Ordering::SeqCst),
            self.patch.load(Ordering::SeqCst),
        )
    }
}

#[derive(Clone)]
struct App {
    pool: PgPool,
    keys: Arc<Vec<SigningKey>>,
    policy: Arc<RwLock<BTreeMap<String, BTreeSet<String>>>>,
    protocol: Arc<String>,
    counters: MethodCounters,
    publish_barrier: Option<Arc<Barrier>>,
    media_gate: Option<Arc<MediaGate>>,
    race_gate: Option<Arc<PairGate>>,
    page_gate: Option<Arc<Barrier>>,
    submit_gate: Option<Arc<Barrier>>,
    decide_gate: Option<Arc<Barrier>>,
    rate_limit: usize,
    captcha: String,
    authority: Arc<String>,
    fail_reservations: Arc<AtomicUsize>,
    catalog: Arc<Mutex<catalog::CatalogStore>>,
    design: Arc<Mutex<design::Store>>,
    orders: Arc<Mutex<orders::Desk>>,
}

struct MediaGate {
    need: usize,
    archives: AtomicUsize,
    saw_get: AtomicBool,
    saw_list: AtomicBool,
    notify: Notify,
}

impl MediaGate {
    fn new(need: usize) -> Self {
        Self {
            need,
            archives: AtomicUsize::new(0),
            saw_get: AtomicBool::new(false),
            saw_list: AtomicBool::new(false),
            notify: Notify::new(),
        }
    }

    fn signal_get(&self) {
        self.saw_get.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    fn signal_list(&self) {
        self.saw_list.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    async fn hold_archive(&self) {
        if self.need < 2 {
            return;
        }
        self.archives.fetch_add(1, Ordering::SeqCst);
        self.notify.notify_waiters();
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            let ready = self.archives.load(Ordering::SeqCst) >= self.need
                && self.saw_get.load(Ordering::SeqCst)
                && self.saw_list.load(Ordering::SeqCst);
            if ready {
                return;
            }
            notified.await;
        }
    }
}

pub struct FixtureConfig {
    pub database_url: String,
    pub keys: Vec<SigningKey>,
    pub policy: BTreeMap<String, BTreeSet<String>>,
    pub protocol: String,
    pub publish_barrier: usize,
    pub fail_reservations: usize,
    pub media_barrier: usize,
    pub race_barrier: bool,
    pub page_race: bool,
    pub rate_limit: usize,
    pub captcha: String,
    pub submit_barrier: usize,
    pub decide_race: bool,
}

struct PairGate {
    derive: AtomicBool,
    archive: AtomicBool,
    notify: Notify,
}

impl PairGate {
    fn new() -> Self {
        Self {
            derive: AtomicBool::new(false),
            archive: AtomicBool::new(false),
            notify: Notify::new(),
        }
    }

    async fn wait(&self, derive: bool) {
        if derive {
            self.derive.store(true, Ordering::SeqCst);
        } else {
            self.archive.store(true, Ordering::SeqCst);
        }
        self.notify.notify_waiters();
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            if self.derive.load(Ordering::SeqCst) && self.archive.load(Ordering::SeqCst) {
                return;
            }
            notified.await;
        }
    }
}

pub struct Running {
    pub base: String,
    pub database_url: String,
    pub counters: MethodCounters,
    _shutdown: oneshot::Sender<()>,
}

struct Claims {
    key_id: String,
    actor: String,
    capability: String,
}

struct PageRow {
    id: String,
    slug: String,
    title: String,
    body: String,
    summary: Option<String>,
    status: String,
    revision: i64,
    document: Option<Value>,
}

pub async fn ephemeral_database(prefix: &str) -> String {
    let base = std::env::var("DATABASE_URL").unwrap_or_else(|_| {
        "postgres://ubuntu@localhost/postgres?host=/var/run/postgresql".to_owned()
    });
    let name = format!("{prefix}_{}", Uuid::new_v4().simple());
    assert!(name
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_'));
    let maint = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(&base)
        .await
        .expect("maintenance database");
    let sql = format!("CREATE DATABASE \"{name}\"");
    sqlx::query(AssertSqlSafe(sql))
        .execute(&maint)
        .await
        .expect("create database");
    maint.close().await;
    with_database(&base, &name)
}

#[derive(Debug)]
pub struct TeardownError {
    pub statement: &'static str,
    pub detail: String,
}

impl std::fmt::Display for TeardownError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "database teardown {} failed: {}",
            self.statement, self.detail
        )
    }
}

pub async fn drop_database(database_url: &str) -> Result<(), TeardownError> {
    let url = url::Url::parse(database_url).map_err(|err| TeardownError {
        statement: "parse",
        detail: err.to_string(),
    })?;
    let name = url.path().trim_start_matches('/').to_owned();
    if name.is_empty()
        || name == "postgres"
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        return Err(TeardownError {
            statement: "name",
            detail: format!("refusing to drop database {name:?}"),
        });
    }
    let mut maint = url.clone();
    maint.set_path("/postgres");
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(maint.as_str())
        .await
        .map_err(|err| TeardownError {
            statement: "connect",
            detail: err.to_string(),
        })?;
    let terminate = format!("SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{name}' AND pid <> pg_backend_pid()");
    sqlx::query(AssertSqlSafe(terminate))
        .execute(&pool)
        .await
        .map_err(|err| TeardownError {
            statement: "terminate",
            detail: err.to_string(),
        })?;
    let drop_sql = format!("DROP DATABASE IF EXISTS \"{name}\"");
    sqlx::query(AssertSqlSafe(drop_sql))
        .execute(&pool)
        .await
        .map_err(|err| TeardownError {
            statement: "drop",
            detail: err.to_string(),
        })?;
    let left: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM pg_database WHERE datname = $1")
            .bind(&name)
            .fetch_one(&pool)
            .await
            .map_err(|err| TeardownError {
                statement: "leftover",
                detail: err.to_string(),
            })?;
    pool.close().await;
    if left != 0 {
        return Err(TeardownError {
            statement: "leftover",
            detail: format!("{name} still has {left} pg_database rows"),
        });
    }
    Ok(())
}

fn with_database(base: &str, name: &str) -> String {
    let mut url = url::Url::parse(base).expect("database url");
    url.set_path(&format!("/{name}"));
    url.to_string()
}

pub fn demo_policy() -> BTreeMap<String, BTreeSet<String>> {
    let mut policy = BTreeMap::new();
    policy.insert(
        "demo-owner".into(),
        caps(&[
            "page.read",
            "page.draft",
            "page.publish",
            "media.read",
            "media.upload",
            "media.archive",
            "media.derive",
            "page.document",
            "moderation.read",
            "moderation.decide",
            "moderation.submit",
        ]),
    );
    policy.insert(
        "demo-editor".into(),
        caps(&[
            "page.read",
            "page.draft",
            "page.document",
            "media.read",
            "moderation.read",
        ]),
    );
    policy.insert("guest-1".into(), caps(&["moderation.submit"]));
    policy.insert("user-fixture".into(), caps(&["moderation.submit"]));
    policy.insert("demo-viewer".into(), caps(&["page.read"]));
    grant(
        &mut policy,
        "demo-owner",
        &[
            "catalog.read",
            "catalog.draft",
            "catalog.publish",
            "catalog.price",
            "catalog.unlock",
            "catalog.rollback",
        ],
    );
    grant(&mut policy, "demo-editor", &["catalog.read"]);
    grant(&mut policy, "demo-viewer", &["catalog.read"]);
    const ORDERS_DESK: &[&str] = &[
        "orders.read",
        "orders.phase",
        "orders.assign",
        "orders.message",
        "orders.cancel",
    ];
    grant(&mut policy, "demo-owner", ORDERS_DESK);
    grant(&mut policy, "owner", ORDERS_DESK);
    grant(&mut policy, "admin-1", ORDERS_DESK);
    grant(&mut policy, "manager-1", ORDERS_DESK);
    grant(&mut policy, "demo-editor", &["orders.read"]);
    grant(&mut policy, "demo-viewer", &["orders.read"]);
    grant(
        &mut policy,
        "owner",
        &[
            "page.read",
            "catalog.read",
            "catalog.draft",
            "catalog.publish",
            "catalog.price",
            "catalog.unlock",
            "catalog.rollback",
        ],
    );
    grant(
        &mut policy,
        "admin-1",
        &[
            "page.read",
            "catalog.read",
            "catalog.draft",
            "catalog.publish",
            "catalog.rollback",
        ],
    );
    grant(
        &mut policy,
        "manager-1",
        &["page.read", "catalog.read", "catalog.draft"],
    );
    const DESIGN_ALL: &[&str] = &[
        "design.read",
        "design.write",
        "design.publish",
        "template.read",
        "template.write",
        "template.publish",
        "content.fill",
        "layout.publish",
    ];
    grant(&mut policy, "demo-owner", DESIGN_ALL);
    grant(&mut policy, "owner", DESIGN_ALL);
    grant(&mut policy, "admin-1", DESIGN_ALL);
    grant(
        &mut policy,
        "manager-1",
        &["design.read", "template.read", "content.fill"],
    );
    grant(
        &mut policy,
        "demo-editor",
        &["template.read", "content.fill"],
    );
    grant(
        &mut policy,
        "demo-viewer",
        &["design.read", "template.read"],
    );
    policy
}

fn grant(policy: &mut BTreeMap<String, BTreeSet<String>>, actor: &str, items: &[&str]) {
    policy
        .entry(actor.to_owned())
        .or_default()
        .extend(items.iter().map(|item| (*item).to_owned()));
}

fn caps(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

pub async fn spawn(config: FixtureConfig) -> Running {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(8)
        .connect(&config.database_url)
        .await
        .expect("fixture database");
    for statement in DDL {
        sqlx::query(statement)
            .execute(&pool)
            .await
            .expect("fixture ddl");
    }
    let counters = MethodCounters::new();
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let state = App {
        pool,
        keys: Arc::new(config.keys),
        policy: Arc::new(RwLock::new(config.policy)),
        protocol: Arc::new(config.protocol),
        counters: counters.clone(),
        publish_barrier: (config.publish_barrier >= 2)
            .then(|| Arc::new(Barrier::new(config.publish_barrier))),
        media_gate: (config.media_barrier >= 2)
            .then(|| Arc::new(MediaGate::new(config.media_barrier))),
        race_gate: config.race_barrier.then(|| Arc::new(PairGate::new())),
        page_gate: config.page_race.then(|| Arc::new(Barrier::new(2))),
        submit_gate: (config.submit_barrier >= 2)
            .then(|| Arc::new(Barrier::new(config.submit_barrier))),
        decide_gate: config.decide_race.then(|| Arc::new(Barrier::new(2))),
        rate_limit: config.rate_limit.max(1),
        captcha: config.captcha,
        authority: Arc::new(format!("http://127.0.0.1:{port}")),
        fail_reservations: Arc::new(AtomicUsize::new(config.fail_reservations)),
        catalog: catalog::new_store(),
        design: design::new_store(),
        orders: orders::new_store(),
    };
    let app = router(state);
    let (tx, rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = rx.await;
            })
            .await;
    });
    Running {
        base: format!("http://127.0.0.1:{port}"),
        database_url: config.database_url,
        counters,
        _shutdown: tx,
    }
}

const DDL: [&str; 14] = [
    "CREATE TABLE IF NOT EXISTS pages (
        id TEXT PRIMARY KEY, slug TEXT NOT NULL UNIQUE, title TEXT NOT NULL, body TEXT NOT NULL,
        summary TEXT, status TEXT NOT NULL, revision BIGINT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS idempotency (
        key_id TEXT NOT NULL, actor TEXT NOT NULL, method TEXT NOT NULL, path TEXT NOT NULL,
        idem_key TEXT NOT NULL, body_hash TEXT NOT NULL, status INTEGER, response TEXT,
        PRIMARY KEY (key_id, actor, method, path, idem_key))",
    "CREATE TABLE IF NOT EXISTS nonces (nonce TEXT PRIMARY KEY, expires_at BIGINT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS audit_events (
        id BIGSERIAL PRIMARY KEY, at_unix_ms BIGINT NOT NULL, actor TEXT NOT NULL,
        capability TEXT NOT NULL, resource TEXT NOT NULL, revision BIGINT, result TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS media (
        id TEXT PRIMARY KEY, sha256 TEXT NOT NULL, mime TEXT NOT NULL, width INT NOT NULL,
        height INT NOT NULL, bytes BYTEA NOT NULL, status TEXT NOT NULL, revision BIGINT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS media_derivatives (
        id TEXT PRIMARY KEY, media_id TEXT NOT NULL, preset TEXT NOT NULL,
        cx INT NOT NULL, cy INT NOT NULL, cw INT NOT NULL, ch INT NOT NULL,
        sha256 TEXT NOT NULL, mime TEXT NOT NULL, width INT NOT NULL, height INT NOT NULL,
        bytes BYTEA NOT NULL, UNIQUE (media_id, preset, cx, cy, cw, ch))",
    "ALTER TABLE pages ADD COLUMN IF NOT EXISTS body_format TEXT NOT NULL DEFAULT 'markdown_lite'",
    "ALTER TABLE pages ADD COLUMN IF NOT EXISTS body_document JSONB",
    "ALTER TABLE pages ADD COLUMN IF NOT EXISTS published_document JSONB",
    "CREATE TABLE IF NOT EXISTS media_refs (
        page_id TEXT NOT NULL, source TEXT NOT NULL, media_id TEXT NOT NULL, preset TEXT NOT NULL,
        PRIMARY KEY (page_id, source, media_id, preset))",
    "CREATE TABLE IF NOT EXISTS moderation_items (
        id TEXT PRIMARY KEY, author TEXT NOT NULL, body TEXT NOT NULL, status TEXT NOT NULL,
        revision BIGINT NOT NULL, reason_code TEXT, note TEXT, decided_by TEXT)",
    "CREATE TABLE IF NOT EXISTS moderation_quota (
        bucket TEXT PRIMARY KEY, successes BIGINT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS layout_releases (
        page TEXT NOT NULL, number INTEGER NOT NULL, sha256 TEXT NOT NULL, css TEXT NOT NULL,
        at BIGINT NOT NULL, PRIMARY KEY (page, number))",
    "CREATE TABLE IF NOT EXISTS moderation_form_nonces (
        nonce TEXT PRIMARY KEY)",
];

fn router(state: App) -> Router {
    Router::new()
        .route("/.well-known/admin-adapter", get(manifest))
        .route("/v1/pages", get(list_pages).post(create_page))
        .route("/v1/pages/validate", post(validate_page))
        .route("/v1/pages/{id}", get(get_page).patch(update_page))
        .route("/v1/pages/{id}/publish", post(publish_page))
        .route("/v1/pages/{id}/archive", post(archive_page))
        .route("/v1/audit", get(list_audit))
        .route(
            "/v1/media",
            get(media::list_media).post(media::create_media),
        )
        .route("/v1/media/{id}", get(media::get_media))
        .route("/v1/media/{id}/archive", post(media::archive_media))
        .route(
            "/v1/media/{id}/derivatives",
            get(media::list_derivatives).post(media::create_derivative),
        )
        .route(
            "/v1/media/{id}/derivatives/{preset}",
            get(media::get_derivative),
        )
        .route(
            "/v1/moderation/form-token",
            get(moderation::issue_form_token),
        )
        .route(
            "/v1/moderation/items",
            get(moderation::list_items).post(moderation::submit_item),
        )
        .route("/v1/moderation/items/{id}", get(moderation::get_item))
        .route(
            "/v1/moderation/items/{id}/public",
            get(moderation::get_public),
        )
        .route(
            "/v1/moderation/items/{id}/decide",
            post(moderation::decide_item),
        )
        .route("/v1/catalog/fields", get(catalog::fields))
        .route("/v1/catalog/items", get(catalog::items))
        .route("/v1/catalog/items/{sku}", get(catalog::item))
        .route("/v1/catalog/items/{sku}/draft", put(catalog::put_draft))
        .route("/v1/catalog/drafts/{id}/preview", get(catalog::preview))
        .route("/v1/catalog/drafts/{id}", delete(catalog::delete_draft))
        .route(
            "/v1/catalog/publications",
            get(catalog::publications).post(catalog::create_publication),
        )
        .route("/v1/catalog/publications/{id}", get(catalog::publication))
        .route(
            "/v1/catalog/publications/{id}/rollback",
            post(catalog::rollback),
        )
        .route("/v1/catalog/changes", get(catalog::changes))
        .route("/v1/catalog/drift", get(catalog::drift))
        .route("/v1/design/draft", get(design::draft))
        .route(
            "/v1/design/draft/tokens",
            put(design::put_token)
                .post(design::put_token)
                .delete(design::delete_token),
        )
        .route("/v1/design/publications", post(design::publish_design))
        .route("/v1/fonts", get(design::fonts).post(design::create_font))
        .route("/v1/fonts/{id}", delete(design::delete_font))
        .route("/v1/templates", get(design::templates))
        .route("/v1/templates/{id}", get(design::template))
        .route("/v1/templates/{id}/slots", get(design::slots))
        .route("/v1/design/layout", put(design::put_layout))
        .route(
            "/v1/templates/{id}/publications",
            post(design::publish_template),
        )
        .route("/v1/templates/{id}/copies", post(design::copy_template))
        .route(
            "/v1/speed/budget",
            get(design::budget).put(design::put_budget),
        )
        .route("/v1/staff", post(catalog::upsert_staff))
        .route("/v1/orders", get(orders::list))
        .route("/v1/orders/intake", post(orders::intake))
        .route("/v1/orders/{id}", get(orders::card))
        .route("/v1/orders/{id}/phase", post(orders::phase))
        .route("/v1/orders/{id}/assignee", post(orders::assignee))
        .route(
            "/v1/orders/{id}/messages",
            get(orders::messages).post(orders::post_message),
        )
        .route("/v1/orders/{id}/journal", get(orders::journal))
        .route("/v1/orders/{id}/cancel", post(orders::cancel))
        .route("/v1/orders/{id}/items", post(orders::items))
        .route("/v1/pages/{id}/preview", get(journal::preview))
        .route("/journal", get(journal::index))
        .route("/journal/{slug}", get(journal::article))
        .route("/media/{id}", get(journal::media))
        .route("/fonts/{name}", get(journal::font))
        .route("/favicon.ico", get(favicon))
        .route("/", get(storefront::home))
        .route("/product/{slug}", get(storefront::product))
        .route("/layout/{file}", get(storefront::layout_css))
        .route("/assets/catalog/{file}", get(storefront::photo))
        .route("/api/catalog/products", get(storefront::products))
        .route("/api/public/overrides.json", get(storefront::overrides))
        .route("/api/public/store.json", get(storefront::store))
        .layer(axum::extract::DefaultBodyLimit::max(10 * 1024 * 1024 + 1))
        .with_state(state)
}

async fn manifest(State(state): State<App>, request: Request) -> impl IntoResponse {
    state.counters.get.fetch_add(1, Ordering::SeqCst);
    let requested = request.uri().query().and_then(|query| {
        query.split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            (key == "ua-protocol").then_some(value)
        })
    });
    let version = advertised_protocol(&state.protocol, requested);
    let mut body = json!({
        "protocol_version": version,
        "adapter_version": "site-rust-0.1.0",
        "resources": ["page"],
        "capabilities": REQUIRED_CAPABILITIES,
        "optional_capabilities": [],
        "modules": [{"id": "pages", "title": "Pages", "capability": "page.read"}],
        "schemas": {"page": format!("https://ua.invalid/schema/page-write-{}.json", if version.starts_with("1.0") { "1.0.0" } else { "1.1.0" })},
        "limits": {"max_body_bytes": 65536},
        "storage": "postgres-pages-slug-unique"
    });
    if keeps_page_summary(&version) {
        body["optional_capabilities"] = json!(["page.export"]);
    }
    let minor = protocol_minor(&version);
    if minor >= 2 {
        body["resources"] = json!(["page", "media"]);
        let mut caps = vec![
            "page.read",
            "page.draft",
            "page.publish",
            "media.read",
            "media.upload",
            "media.archive",
        ];
        if minor >= 3 {
            caps.push("media.derive");
        }
        if minor >= 4 {
            caps.push("page.document");
        }
        if minor >= 5 {
            caps.push("moderation.read");
            caps.push("moderation.decide");
            caps.push("moderation.submit");
        }
        body["capabilities"] = json!(caps);
        let mut modules = vec![
            json!({"id": "pages", "title": "Pages", "capability": "page.read"}),
            json!({"id": "media", "title": "Media", "capability": "media.read"}),
        ];
        if minor >= 4 {
            modules.push(
                json!({"id": "document", "title": "Documents", "capability": "page.document"}),
            );
        }
        if minor >= 5 {
            modules.push(
                json!({"id": "moderation", "title": "Queue", "capability": "moderation.read"}),
            );
            let mut optional = body["optional_capabilities"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            optional.push(json!("moderation.submit_signals"));
            body["optional_capabilities"] = json!(optional);
        }
        if minor >= 6 {
            caps.push("catalog.read");
            caps.push("catalog.draft");
            caps.push("catalog.publish");
            caps.push("catalog.price");
            caps.push("catalog.unlock");
            caps.push("catalog.rollback");
            body["capabilities"] = json!(caps);
            modules
                .push(json!({"id": "catalog", "title": "Products", "capability": "catalog.read"}));
            let mut resources = body["resources"].as_array().cloned().unwrap_or_default();
            resources.push(json!("catalog"));
            body["resources"] = json!(resources);
        }
        if minor >= 7 {
            caps.push("design.read");
            caps.push("design.write");
            caps.push("design.publish");
            caps.push("template.read");
            caps.push("template.write");
            caps.push("template.publish");
            caps.push("content.fill");
            body["capabilities"] = json!(caps);
            modules.push(
                json!({"id": "templates", "title": "Templates", "capability": "template.read"}),
            );
            let mut resources = body["resources"].as_array().cloned().unwrap_or_default();
            resources.push(json!("design"));
            resources.push(json!("font"));
            resources.push(json!("template"));
            body["resources"] = json!(resources);
            body["schemas"]["design"] = json!("https://ua.invalid/schema/design-token-1.7.0.json");
            body["schemas"]["template"] = json!("https://ua.invalid/schema/template-1.7.0.json");
            body["schemas"]["speed"] = json!("https://ua.invalid/schema/speed-report-1.7.0.json");
            // Visual editor layout (docs/layout.md): slot catalogs and hashed layout stylesheets.
            let mut optional = body["optional_capabilities"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            optional.push(json!("template.slots"));
            optional.push(json!("layout.publish"));
            body["optional_capabilities"] = json!(optional);
        }
        body["modules"] = json!(modules);
        body["limits"]["max_body_bytes"] = json!(10 * 1024 * 1024);
        if minor >= 4 {
            body["schemas"]["document"] = json!("https://ua.invalid/schema/document-v1.json");
        }
    }
    Json(body)
}

fn protocol_minor(protocol: &str) -> u32 {
    protocol
        .strip_prefix("1.")
        .and_then(|rest| rest.split('.').next())
        .and_then(|minor| minor.parse().ok())
        .unwrap_or(0)
}

fn keeps_page_summary(protocol: &str) -> bool {
    protocol_minor(protocol) >= 1
}

fn advertised_protocol(max: &str, requested: Option<&str>) -> String {
    let cap = protocol_minor(max);
    let ask = requested
        .and_then(|value| value.strip_prefix("1."))
        .filter(|rest| !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_digit()))
        .and_then(|rest| rest.parse::<u32>().ok())
        .unwrap_or_else(|| cap.min(1));
    format!("1.{}.0", ask.min(cap))
}

async fn list_pages(State(state): State<App>, request: Request) -> Response {
    state.counters.get.fetch_add(1, Ordering::SeqCst);
    let (method, path, headers) = parts_of(&request);
    if let Err(response) = guard(&state, &method, &path, &headers, &Bytes::new(), "page.read").await
    {
        return response;
    }
    let rows = sqlx::query_as::<_, (String, String, String, String, Option<String>, String, i64)>(
        "SELECT id, slug, title, body, summary, status, revision FROM pages ORDER BY slug",
    )
    .fetch_all(&state.pool)
    .await
    .expect("list");
    let pages: Vec<_> = rows
        .iter()
        .map(|row| page_json(&from_tuple(row), &state.protocol))
        .collect();
    json_ok(StatusCode::OK, json!({"pages": pages}))
}

async fn get_page(State(state): State<App>, Path(id): Path<String>, request: Request) -> Response {
    state.counters.get.fetch_add(1, Ordering::SeqCst);
    let (method, path, headers) = parts_of(&request);
    if let Err(response) = guard(&state, &method, &path, &headers, &Bytes::new(), "page.read").await
    {
        return response;
    }
    match load_page(&state, &id).await {
        Some(mut row) => {
            if protocol_minor(&state.protocol) >= 4 {
                if let Some(document) = page_doc::load_document(&state.pool, &id).await {
                    match present_document(&document, &headers) {
                        Ok(projected) => row.document = Some(projected),
                        Err(err) => {
                            return problem(Problem::new(
                                422,
                                err.code,
                                "Rejected document",
                                err.detail,
                            ))
                        }
                    }
                }
            }
            json_ok(StatusCode::OK, page_json(&row, &state.protocol))
        }
        None => problem(Problem::new(
            404,
            "not_found",
            "Not found",
            "page does not exist",
        )),
    }
}

async fn create_page(State(state): State<App>, request: Request) -> Response {
    state.counters.post.fetch_add(1, Ordering::SeqCst);
    let (request, bytes) = read_body(request).await;
    let (method, path, headers) = parts_of(&request);
    let wants_document = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .is_some_and(|value| value.get("document").is_some());
    let draft_capability = if wants_document {
        "page.document"
    } else {
        "page.draft"
    };
    let claims = match guard(&state, &method, &path, &headers, &bytes, draft_capability).await {
        Ok(claims) => claims,
        Err(response) => return response,
    };
    let Some(key) = idempotency_key(request.headers()) else {
        return deny(
            &state,
            &claims,
            "page",
            None,
            400,
            "idempotency_required",
            "Idempotency key required",
            "Idempotency-Key is required",
        )
        .await;
    };
    let value = match parse_json(&bytes) {
        Ok(value) => value,
        Err(response) => return response,
    };
    if wants_document && protocol_minor(&state.protocol) < 4 {
        return deny(
            &state,
            &claims,
            "page",
            None,
            409,
            "incompatible_adapter",
            "Adapter incompatible",
            "this adapter does not accept a document",
        )
        .await;
    }
    if let Err(detail) = validate_write(&state, &value) {
        return deny(
            &state,
            &claims,
            "page",
            None,
            422,
            "invalid_payload",
            "Invalid payload",
            &detail,
        )
        .await;
    }
    if wants_document && protocol_minor(&state.protocol) < 4 {
        return deny(
            &state,
            &claims,
            "page",
            None,
            409,
            "incompatible_adapter",
            "Adapter incompatible",
            "this adapter does not accept a document",
        )
        .await;
    }
    let checked = if wants_document {
        match value
            .get("document")
            .map(|document| accept_document(document, &headers))
        {
            Some(Ok(checked)) => Some(checked),
            Some(Err(err)) => {
                return deny(
                    &state,
                    &claims,
                    "page",
                    None,
                    422,
                    err.code,
                    "Rejected document",
                    err.detail,
                )
                .await;
            }
            None => None,
        }
    } else {
        None
    };
    let path = if wants_document {
        request.uri().path().to_owned()
    } else {
        path_of(&request)
    };
    let hash = content_sha256(&bytes);
    let mut tx = match hold_idempotency(&state, &claims, "POST", &path, &key, &hash).await {
        Hold::Replay(response) => return response,
        Hold::Mismatch => {
            return deny(
                &state,
                &claims,
                "page",
                None,
                409,
                "idempotency_mismatch",
                "Idempotency mismatch",
                "key was reused with a different body",
            )
            .await
        }
        Hold::Unavailable => return idempotency_unavailable(),
        Hold::Ready(tx) => tx,
    };
    let id = Uuid::new_v4().to_string();
    let summary = text_opt(&value, "summary");
    let inserted = sqlx::query_as::<_, (String, String, String, String, Option<String>, String, i64)>(
        "INSERT INTO pages (id, slug, title, body, summary, status, revision) VALUES ($1,$2,$3,$4,$5,'draft',1) RETURNING id, slug, title, body, summary, status, revision",
    )
    .bind(&id)
    .bind(text(&value, "slug"))
    .bind(text(&value, "title"))
    .bind(text(&value, "body"))
    .bind(&summary)
    .fetch_optional(&mut *tx)
    .await;
    let Ok(Some(row)) = inserted else {
        drop(tx);
        return deny(
            &state,
            &claims,
            "page",
            None,
            409,
            "slug_taken",
            "Slug taken",
            "slug already exists",
        )
        .await;
    };
    let mut row = from_tuple(&row);
    if let Some(checked) = &checked {
        if page_doc::ensure_full_frame(&mut tx, &checked.images)
            .await
            .is_err()
            || page_doc::ensure_plain(&mut tx, &checked.plain)
                .await
                .is_err()
        {
            drop(tx);
            return deny(
                &state,
                &claims,
                "page",
                None,
                422,
                "invalid_media_ref",
                "Invalid media ref",
                "the full-frame derivative is not stored",
            )
            .await;
        }
        if page_doc::store_draft(&mut tx, &row.id, checked)
            .await
            .is_err()
        {
            drop(tx);
            return idempotency_unavailable();
        }
        row.body = checked.text.clone();
        row.document = Some(
            present_document(&checked.value, &headers).unwrap_or_else(|_| checked.value.clone()),
        );
    }
    let body = page_json(&row, &state.protocol);
    if commit_idempotent(
        tx,
        &claims,
        "POST",
        &path,
        &key,
        StatusCode::CREATED,
        &body,
        draft_capability,
        &format!("page:{}", row.id),
        Some(row.revision),
        "created",
    )
    .await
    .is_err()
    {
        return idempotency_unavailable();
    }
    json_ok(StatusCode::CREATED, body)
}

async fn update_page(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    state.counters.patch.fetch_add(1, Ordering::SeqCst);
    let (request, bytes) = read_body(request).await;
    let (method, path, headers) = parts_of(&request);
    let wants_document = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .is_some_and(|value| value.get("document").is_some());
    let draft_capability = if wants_document {
        "page.document"
    } else {
        "page.draft"
    };
    let claims = match guard(&state, &method, &path, &headers, &bytes, draft_capability).await {
        Ok(claims) => claims,
        Err(response) => return response,
    };
    let Some(key) = idempotency_key(request.headers()) else {
        return deny(
            &state,
            &claims,
            &format!("page:{id}"),
            None,
            400,
            "idempotency_required",
            "Idempotency key required",
            "Idempotency-Key is required",
        )
        .await;
    };
    let mut value = match parse_json(&bytes) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let expected = value.get("expected_revision").and_then(Value::as_i64);
    if let Some(obj) = value.as_object_mut() {
        obj.remove("expected_revision");
    }
    let Some(expected) = expected else {
        return deny(
            &state,
            &claims,
            &format!("page:{id}"),
            None,
            422,
            "invalid_payload",
            "Invalid payload",
            "expected_revision is required",
        )
        .await;
    };
    if let Err(detail) = validate_write(&state, &value) {
        return deny(
            &state,
            &claims,
            &format!("page:{id}"),
            Some(expected),
            422,
            "invalid_payload",
            "Invalid payload",
            &detail,
        )
        .await;
    }
    if wants_document && protocol_minor(&state.protocol) < 4 {
        return deny(
            &state,
            &claims,
            &format!("page:{id}"),
            Some(expected),
            409,
            "incompatible_adapter",
            "Adapter incompatible",
            "this adapter does not accept a document",
        )
        .await;
    }
    let checked = if wants_document {
        match value
            .get("document")
            .map(|document| accept_document(document, &headers))
        {
            Some(Ok(checked)) => Some(checked),
            Some(Err(err)) => {
                return deny(
                    &state,
                    &claims,
                    &format!("page:{id}"),
                    Some(expected),
                    422,
                    err.code,
                    "Rejected document",
                    err.detail,
                )
                .await;
            }
            None => None,
        }
    } else {
        None
    };
    let path = if wants_document {
        request.uri().path().to_owned()
    } else {
        path_of(&request)
    };
    let hash = content_sha256(&bytes);
    if let Some(gate) = &state.page_gate {
        gate.wait().await;
    }
    let mut tx = match hold_idempotency(&state, &claims, "PATCH", &path, &key, &hash).await {
        Hold::Replay(response) => return response,
        Hold::Mismatch => {
            return deny(
                &state,
                &claims,
                &format!("page:{id}"),
                Some(expected),
                409,
                "idempotency_mismatch",
                "Idempotency mismatch",
                "key was reused with a different body",
            )
            .await
        }
        Hold::Unavailable => return idempotency_unavailable(),
        Hold::Ready(tx) => tx,
    };
    let updated = sqlx::query_as::<_, (String, String, String, String, Option<String>, String, i64)>(
        "UPDATE pages SET title = $1, slug = $2, body = $3, summary = $4, revision = revision + 1 WHERE id = $5 AND revision = $6 AND (status = 'draft' OR (status = 'published' AND $7)) RETURNING id, slug, title, body, summary, status, revision",
    )
    .bind(text(&value, "title"))
    .bind(text(&value, "slug"))
    .bind(text(&value, "body"))
    .bind(text_opt(&value, "summary"))
    .bind(&id)
    .bind(expected)
    .bind(wants_document)
    .fetch_optional(&mut *tx)
    .await;
    let mut row = match updated {
        Ok(Some(row)) => from_tuple(&row),
        Ok(None) => {
            drop(tx);
            return deny(
                &state,
                &claims,
                &format!("page:{id}"),
                Some(expected),
                409,
                "conflict",
                "Conflict",
                "revision does not match or the page is not a draft",
            )
            .await;
        }
        Err(_) => {
            drop(tx);
            return deny(
                &state,
                &claims,
                &format!("page:{id}"),
                Some(expected),
                409,
                "slug_taken",
                "Slug taken",
                "slug already exists",
            )
            .await;
        }
    };
    if let Some(checked) = &checked {
        if page_doc::ensure_full_frame(&mut tx, &checked.images)
            .await
            .is_err()
            || page_doc::ensure_plain(&mut tx, &checked.plain)
                .await
                .is_err()
        {
            drop(tx);
            return deny(
                &state,
                &claims,
                &format!("page:{id}"),
                Some(expected),
                422,
                "invalid_media_ref",
                "Invalid media ref",
                "the full-frame derivative is not stored",
            )
            .await;
        }
        if page_doc::store_draft(&mut tx, &row.id, checked)
            .await
            .is_err()
        {
            drop(tx);
            return idempotency_unavailable();
        }
        row.body = checked.text.clone();
        row.document = Some(
            present_document(&checked.value, &headers).unwrap_or_else(|_| checked.value.clone()),
        );
    }
    let body = page_json(&row, &state.protocol);
    if commit_idempotent(
        tx,
        &claims,
        "PATCH",
        &path,
        &key,
        StatusCode::OK,
        &body,
        draft_capability,
        &format!("page:{id}"),
        Some(row.revision),
        "updated",
    )
    .await
    .is_err()
    {
        return idempotency_unavailable();
    }
    json_ok(StatusCode::OK, body)
}

async fn publish_page(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    state.counters.post.fetch_add(1, Ordering::SeqCst);
    transition(
        &state,
        id,
        request,
        "page.publish",
        "published",
        "published",
    )
    .await
}

async fn archive_page(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    state.counters.post.fetch_add(1, Ordering::SeqCst);
    transition(&state, id, request, "page.draft", "archived", "archived").await
}

async fn transition(
    state: &App,
    id: String,
    request: Request,
    capability: &str,
    status_name: &str,
    result: &str,
) -> Response {
    let (request, bytes) = read_body(request).await;
    let (method, path, headers) = parts_of(&request);
    let claims = match guard(state, &method, &path, &headers, &bytes, capability).await {
        Ok(claims) => claims,
        Err(response) => return response,
    };
    let Some(key) = idempotency_key(request.headers()) else {
        return deny(
            state,
            &claims,
            &format!("page:{id}"),
            None,
            400,
            "idempotency_required",
            "Idempotency key required",
            "Idempotency-Key is required",
        )
        .await;
    };
    let value = match parse_json(&bytes) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let expected = value.get("expected_revision").and_then(Value::as_i64);
    let mut extras = value.clone();
    if let Some(obj) = extras.as_object_mut() {
        obj.remove("expected_revision");
    }
    if extras.as_object().is_some_and(|obj| !obj.is_empty()) || expected.is_none() {
        return deny(
            state,
            &claims,
            &format!("page:{id}"),
            expected,
            422,
            "invalid_payload",
            "Invalid payload",
            "publish requires only expected_revision",
        )
        .await;
    }
    let expected = expected.expect("checked");
    if status_name == "published" {
        if let Some(barrier) = &state.publish_barrier {
            barrier.wait().await;
        }
        if let Some(gate) = &state.race_gate {
            gate.wait(true).await;
        }
    }
    if let Some(gate) = &state.page_gate {
        gate.wait().await;
    }
    let path = path_of(&request);
    let hash = content_sha256(&bytes);
    let mut tx = match hold_idempotency(state, &claims, "POST", &path, &key, &hash).await {
        Hold::Replay(response) => return response,
        Hold::Mismatch => {
            return deny(
                state,
                &claims,
                &format!("page:{id}"),
                Some(expected),
                409,
                "idempotency_mismatch",
                "Idempotency mismatch",
                "key was reused with a different body",
            )
            .await
        }
        Hold::Unavailable => return idempotency_unavailable(),
        Hold::Ready(tx) => tx,
    };
    let row = sqlx::query_as::<_, (String, String, String, String, Option<String>, String, i64)>(
        "UPDATE pages SET status = $1, revision = revision + 1 WHERE id = $2 AND revision = $3 RETURNING id, slug, title, body, summary, status, revision",
    )
    .bind(status_name)
    .bind(&id)
    .bind(expected)
    .fetch_optional(&mut *tx)
    .await;
    let Ok(row) = row else {
        drop(tx);
        return idempotency_unavailable();
    };
    let Some(row) = row else {
        drop(tx);
        return with_observed(
            deny(
                state,
                &claims,
                &format!("page:{id}"),
                Some(expected),
                409,
                "conflict",
                "Conflict",
                "revision does not match",
            )
            .await,
            expected,
        );
    };
    let mut row = from_tuple(&row);
    if status_name == "published" {
        match page_doc::publish_document(&mut tx, &id).await {
            Err(()) => {
                drop(tx);
                return idempotency_unavailable();
            }
            Ok(Some((code, detail))) => {
                drop(tx);
                return deny(
                    state,
                    &claims,
                    &format!("page:{id}"),
                    Some(expected),
                    422,
                    code,
                    "Rejected document",
                    detail,
                )
                .await;
            }
            Ok(None) => {}
        }
        if let Some(document) = page_doc::load_document(&state.pool, &id).await {
            if let Ok(projected) = present_document(&document, &headers) {
                row.document = Some(projected);
            }
        }
    }
    let body = page_json(&row, &state.protocol);
    if commit_idempotent(
        tx,
        &claims,
        "POST",
        &path,
        &key,
        StatusCode::OK,
        &body,
        capability,
        &format!("page:{id}"),
        Some(row.revision),
        result,
    )
    .await
    .is_err()
    {
        return idempotency_unavailable();
    }
    with_observed(json_ok(StatusCode::OK, body), expected)
}

fn with_observed(response: Response, revision: i64) -> Response {
    let (mut parts, body) = response.into_parts();
    if let Ok(value) = revision.to_string().parse() {
        parts.headers.insert("x-ua-observed-revision", value);
    }
    Response::from_parts(parts, body)
}

async fn validate_page(State(state): State<App>, request: Request) -> Response {
    state.counters.post.fetch_add(1, Ordering::SeqCst);
    let (request, bytes) = read_body(request).await;
    let (method, path, headers) = parts_of(&request);
    let wants_document = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .is_some_and(|value| value.get("document").is_some());
    let draft_capability = if wants_document {
        "page.document"
    } else {
        "page.draft"
    };
    let claims = match guard(&state, &method, &path, &headers, &bytes, draft_capability).await {
        Ok(claims) => claims,
        Err(response) => return response,
    };
    let value = match parse_json(&bytes) {
        Ok(value) => value,
        Err(response) => return response,
    };
    if value.get("document").is_some() && protocol_minor(&state.protocol) < 4 {
        return deny(
            &state,
            &claims,
            "page",
            None,
            409,
            "incompatible_adapter",
            "Adapter incompatible",
            "this adapter does not accept a document",
        )
        .await;
    }
    if let Err(detail) = validate_write(&state, &value) {
        return deny(
            &state,
            &claims,
            "page",
            None,
            422,
            "invalid_payload",
            "Invalid payload",
            &detail,
        )
        .await;
    }
    let mut rendered = json!({"valid": true});
    if let Some(document) = value.get("document") {
        match accept_document(document, &headers) {
            Ok(checked) => {
                rendered["rendered_html"] = json!(checked.html);
                rendered["content_security_policy"] = json!(adapter_protocol::DOCUMENT_CSP);
            }
            Err(err) => {
                return deny(
                    &state,
                    &claims,
                    "page",
                    None,
                    422,
                    err.code,
                    "Rejected document",
                    err.detail,
                )
                .await;
            }
        }
    }
    audit(
        &state,
        &claims.actor,
        if value.get("document").is_some() {
            "page.document"
        } else {
            "page.draft"
        },
        "page",
        None,
        "validated",
    )
    .await;
    (
        StatusCode::OK,
        [(
            header::CONTENT_SECURITY_POLICY,
            adapter_protocol::DOCUMENT_CSP,
        )],
        Json(rendered),
    )
        .into_response()
}

async fn list_audit(State(state): State<App>, request: Request) -> Response {
    state.counters.get.fetch_add(1, Ordering::SeqCst);
    let (method, path, headers) = parts_of(&request);
    if let Err(response) = guard(&state, &method, &path, &headers, &Bytes::new(), "page.read").await
    {
        return response;
    }
    let rows = sqlx::query_as::<_, (String, String, String, Option<i64>, String)>(
        "SELECT actor, capability, resource, revision, result FROM audit_events ORDER BY id",
    )
    .fetch_all(&state.pool)
    .await
    .expect("audit");
    let events: Vec<_> = rows.into_iter().map(|(actor, capability, resource, revision, result)| {
        json!({"actor": actor, "capability": capability, "resource": resource, "revision": revision, "result": result})
    }).collect();
    json_ok(StatusCode::OK, json!({"events": events}))
}

async fn read_body(request: Request) -> (Request, Bytes) {
    let (parts, body) = request.into_parts();
    let bytes = axum::body::to_bytes(body, 65_536).await.unwrap_or_default();
    (Request::from_parts(parts, axum::body::Body::empty()), bytes)
}

fn path_of(request: &Request) -> String {
    request
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str().to_owned())
        .unwrap_or_else(|| "/".into())
}

fn parts_of(request: &Request) -> (String, String, HeaderMap) {
    (
        request.method().as_str().to_owned(),
        path_of(request),
        request.headers().clone(),
    )
}

fn idempotency_key(headers: &HeaderMap) -> Option<String> {
    headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
}

fn parse_json(bytes: &Bytes) -> Result<Value, Response> {
    serde_json::from_slice(bytes).map_err(|_| {
        problem(Problem::new(
            400,
            "invalid_json",
            "Invalid JSON",
            "body is not json",
        ))
    })
}

async fn guard(
    state: &App,
    method: &str,
    path: &str,
    headers: &HeaderMap,
    body: &Bytes,
    capability: &str,
) -> Result<Claims, Response> {
    let Some(signed) = read_signed(headers) else {
        audit(
            state,
            "anonymous",
            capability,
            "request",
            None,
            "unauthenticated",
        )
        .await;
        return Err(problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "signature is missing",
        )));
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let idem = idempotency_key(headers).unwrap_or_default();
    if let Err(err) = authenticate(
        &state.keys,
        now,
        &signed,
        BoundRequest {
            method,
            path_and_query: path,
            body,
            authority: &state.authority,
            idempotency_key: &idem,
        },
    ) {
        audit(
            state,
            &signed.actor,
            capability,
            "request",
            None,
            "unauthenticated",
        )
        .await;
        return Err(problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            err.to_string(),
        )));
    }
    let _ = sqlx::query("DELETE FROM nonces WHERE expires_at <= $1")
        .bind(now)
        .execute(&state.pool)
        .await;
    let fresh = sqlx::query("INSERT INTO nonces (nonce, expires_at) VALUES ($1, $2) ON CONFLICT DO NOTHING RETURNING nonce")
        .bind(&signed.nonce)
        .bind(signed.expires_at)
        .fetch_optional(&state.pool)
        .await
        .expect("nonce");
    if fresh.is_none() {
        audit(state, &signed.actor, capability, "request", None, "replay").await;
        return Err(problem(Problem::new(
            401,
            "replay",
            "Replay",
            "nonce was already used",
        )));
    }
    let allowed = state
        .policy
        .read()
        .unwrap_or_else(|err| err.into_inner())
        .get(&signed.actor)
        .is_some_and(|have| have.contains(capability));
    if signed.capability != capability || !allowed {
        audit(
            state,
            &signed.actor,
            capability,
            "request",
            None,
            "forbidden",
        )
        .await;
        return Err(problem(Problem::new(
            403,
            "forbidden",
            "Forbidden",
            "actor capability policy denied the operation",
        )));
    }
    Ok(Claims {
        key_id: signed.key_id,
        actor: signed.actor,
        capability: signed.capability,
    })
}

fn read_signed(headers: &HeaderMap) -> Option<SignedHeaders> {
    Some(SignedHeaders {
        key_id: headers.get("ua-key-id")?.to_str().ok()?.to_owned(),
        actor: headers.get("ua-actor")?.to_str().ok()?.to_owned(),
        capability: headers.get("ua-capability")?.to_str().ok()?.to_owned(),
        nonce: headers.get("ua-nonce")?.to_str().ok()?.to_owned(),
        issued_at: headers.get("ua-issued-at")?.to_str().ok()?.parse().ok()?,
        expires_at: headers.get("ua-expires-at")?.to_str().ok()?.parse().ok()?,
        content_sha256: headers.get("ua-content-sha256")?.to_str().ok()?.to_owned(),
        signature: headers.get("ua-signature")?.to_str().ok()?.to_owned(),
    })
}

enum Hold {
    Replay(Response),
    Mismatch,
    Unavailable,
    Ready(Transaction<'static, Postgres>),
}

fn idempotency_unavailable() -> Response {
    problem(Problem::new(
        503,
        "idempotency_unavailable",
        "Idempotency unavailable",
        "the reservation failed before a page write",
    ))
}

async fn hold_idempotency(
    state: &App,
    claims: &Claims,
    method: &str,
    path: &str,
    key: &str,
    hash: &str,
) -> Hold {
    if state.fail_reservations.load(Ordering::SeqCst) > 0
        && state
            .fail_reservations
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |current| {
                current.checked_sub(1)
            })
            .is_ok()
    {
        return Hold::Unavailable;
    }
    let mut tx = match state.pool.begin().await {
        Ok(tx) => tx,
        Err(_) => return Hold::Unavailable,
    };
    for _ in 0..8 {
        let inserted = sqlx::query(
            "INSERT INTO idempotency (key_id, actor, method, path, idem_key, body_hash, status, response) VALUES ($1,$2,$3,$4,$5,$6,NULL,NULL) ON CONFLICT DO NOTHING RETURNING idem_key",
        )
        .bind(&claims.key_id)
        .bind(&claims.actor)
        .bind(method)
        .bind(path)
        .bind(key)
        .bind(hash)
        .fetch_optional(&mut *tx)
        .await;
        let Ok(inserted) = inserted else {
            let _ = tx.rollback().await;
            return Hold::Unavailable;
        };
        if inserted.is_some() {
            return Hold::Ready(tx);
        }
        let row = sqlx::query_as::<_, (String, Option<i32>, Option<String>)>(
            "SELECT body_hash, status, response FROM idempotency WHERE key_id = $1 AND actor = $2 AND method = $3 AND path = $4 AND idem_key = $5 FOR UPDATE",
        )
        .bind(&claims.key_id)
        .bind(&claims.actor)
        .bind(method)
        .bind(path)
        .bind(key)
        .fetch_optional(&mut *tx)
        .await;
        let Ok(row) = row else {
            let _ = tx.rollback().await;
            return Hold::Unavailable;
        };
        let Some((seen, status, response)) = row else {
            continue;
        };
        if seen != hash {
            let _ = tx.rollback().await;
            return Hold::Mismatch;
        }
        if let (Some(status), Some(response)) = (status, response) {
            let _ = tx.rollback().await;
            let body = serde_json::from_str(&response).unwrap_or(json!({}));
            return Hold::Replay(json_ok(
                StatusCode::from_u16(status as u16).unwrap_or(StatusCode::OK),
                body,
            ));
        }
        let _ = tx.rollback().await;
        return Hold::Unavailable;
    }
    let _ = tx.rollback().await;
    Hold::Unavailable
}

async fn commit_idempotent(
    mut tx: Transaction<'static, Postgres>,
    claims: &Claims,
    method: &str,
    path: &str,
    key: &str,
    status: StatusCode,
    body: &Value,
    capability: &str,
    resource: &str,
    revision: Option<i64>,
    result: &str,
) -> Result<(), ()> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let audited = sqlx::query(
        "INSERT INTO audit_events (at_unix_ms, actor, capability, resource, revision, result) VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(now)
    .bind(&claims.actor)
    .bind(capability)
    .bind(resource)
    .bind(revision)
    .bind(result)
    .execute(&mut *tx)
    .await;
    let stored = sqlx::query(
        "UPDATE idempotency SET status = $1, response = $2 WHERE key_id = $3 AND actor = $4 AND method = $5 AND path = $6 AND idem_key = $7",
    )
    .bind(i32::from(status.as_u16()))
    .bind(body.to_string())
    .bind(&claims.key_id)
    .bind(&claims.actor)
    .bind(method)
    .bind(path)
    .bind(key)
    .execute(&mut *tx)
    .await;
    if audited.is_err()
        || stored
            .as_ref()
            .map(|done| done.rows_affected())
            .unwrap_or(0)
            != 1
    {
        let _ = tx.rollback().await;
        return Err(());
    }
    tx.commit().await.map_err(|_| ())
}

fn validate_write(state: &App, value: &Value) -> Result<(), String> {
    validate_instance(&page_write_schema(state.protocol.as_str()), value)
        .map_err(|err| err.to_string())
}

async fn load_page(state: &App, id: &str) -> Option<PageRow> {
    sqlx::query_as::<_, (String, String, String, String, Option<String>, String, i64)>(
        "SELECT id, slug, title, body, summary, status, revision FROM pages WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await
    .expect("load")
    .as_ref()
    .map(from_tuple)
}

fn from_tuple(row: &(String, String, String, String, Option<String>, String, i64)) -> PageRow {
    PageRow {
        id: row.0.clone(),
        slug: row.1.clone(),
        title: row.2.clone(),
        body: row.3.clone(),
        summary: row.4.clone(),
        status: row.5.clone(),
        revision: row.6,
        document: None,
    }
}

fn v2_allowed(headers: &HeaderMap) -> bool {
    adapter_protocol::allows_document_v2(
        headers
            .get("x-ua-document")
            .and_then(|value| value.to_str().ok()),
    )
}

fn accept_document(
    value: &Value,
    headers: &HeaderMap,
) -> Result<adapter_protocol::CheckedDocument, adapter_protocol::DocumentError> {
    adapter_protocol::validate_for_write(value, v2_allowed(headers))
}

fn present_document(
    value: &Value,
    headers: &HeaderMap,
) -> Result<Value, adapter_protocol::DocumentError> {
    adapter_protocol::project_document(value, v2_allowed(headers))
}

fn page_json(row: &PageRow, protocol: &str) -> Value {
    let mut value = json!({
        "id": row.id, "slug": row.slug, "title": row.title, "body": row.body,
        "status": row.status, "revision": row.revision,
    });
    if keeps_page_summary(protocol) {
        if let Some(summary) = &row.summary {
            value["summary"] = json!(summary);
        }
    }
    if protocol_minor(protocol) >= 4 {
        if let Some(document) = &row.document {
            value["document"] = document.clone();
        }
    }
    value
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}
fn text_opt(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

async fn audit(
    state: &App,
    actor: &str,
    capability: &str,
    resource: &str,
    revision: Option<i64>,
    result: &str,
) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let _ = sqlx::query(
        "INSERT INTO audit_events (at_unix_ms, actor, capability, resource, revision, result) VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(now).bind(actor).bind(capability).bind(resource).bind(revision).bind(result)
    .execute(&state.pool).await;
}

async fn deny(
    state: &App,
    claims: &Claims,
    resource: &str,
    revision: Option<i64>,
    status: u16,
    code: &'static str,
    title: &'static str,
    detail: &str,
) -> Response {
    audit(
        state,
        &claims.actor,
        &claims.capability,
        resource,
        revision,
        code,
    )
    .await;
    problem(Problem::new(status, code, title, detail))
}

fn problem(problem: Problem) -> Response {
    (
        StatusCode::from_u16(problem.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        [(header::CONTENT_TYPE, "application/problem+json")],
        problem.to_json().to_string(),
    )
        .into_response()
}

fn json_ok(status: StatusCode, value: Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        value.to_string(),
    )
        .into_response()
}
/// A transparent 1x1 PNG for the demo storefront, so a first visit logs no 404 (R5 n-7).
const FAVICON: [u8; 68] = [
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 31, 21, 196, 137, 0, 0, 0, 11, 73, 68, 65, 84, 120, 156, 99, 96, 0, 2, 0, 0, 5, 0, 1,
    122, 94, 171, 63, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

async fn favicon() -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        FAVICON.as_slice(),
    )
        .into_response()
}
