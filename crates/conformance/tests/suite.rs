use adapter_client::FixtureClient;
use adapter_protocol::{normalize_authority, sign, SignInput, SigningKey};
use serde_json::{json, Value};
use site_rust::{demo_policy, ephemeral_database, spawn, FixtureConfig};
use std::net::SocketAddr;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use uuid::Uuid;

struct Fixture {
    addr: SocketAddr,
    key: SigningKey,
    database_url: Option<String>,
    child: Option<Child>,
    root: Option<std::path::PathBuf>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(url) = self.database_url.clone() {
            let _ = std::thread::spawn(move || {
                if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    if let Err(err) = rt.block_on(site_rust::drop_database(&url)) {
                        if !std::thread::panicking() {
                            panic!("database teardown failed: {err}");
                        }
                    }
                }
            })
            .join();
        }
        if let Some(root) = &self.root {
            let _ = std::fs::remove_dir_all(root);
        }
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

async fn rust_fixture(protocol: &str) -> Fixture {
    rust_fixture_opts(protocol, 0, demo_policy(), 0, false).await
}

async fn rust_fixture_opts(
    protocol: &str,
    publish_barrier: usize,
    policy: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    media_barrier: usize,
    race: bool,
) -> Fixture {
    let database_url = ephemeral_database("ua").await;
    let running = spawn(FixtureConfig {
        database_url: database_url.clone(),
        keys: vec![key()],
        policy,
        protocol: protocol.to_owned(),
        publish_barrier,
        fail_reservations: 0,
        media_barrier,
        race_barrier: race,
        page_race: false,
        rate_limit: 3,
        captcha: "disabled".into(),
        submit_barrier: 0,
        decide_race: false,
    })
    .await;
    let addr = running.base.trim_start_matches("http://").parse().unwrap();
    std::mem::forget(running);
    Fixture {
        addr,
        key: key(),
        database_url: Some(database_url),
        child: None,
        root: None,
    }
}

async fn node_fixture(protocol: &str) -> Fixture {
    node_fixture_opts(protocol, false, None, 0, 0, false, false).await
}

async fn node_fixture_opts(
    protocol: &str,
    barrier: bool,
    owner_caps: Option<Vec<&str>>,
    fail_reserve: u32,
    media_barrier: u32,
    race: bool,
    page_race: bool,
) -> Fixture {
    let root = std::env::temp_dir().join(format!("ua-node-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&root).unwrap();
    let owner = owner_caps.unwrap_or_else(|| vec!["page.read", "page.draft", "page.publish"]);
    let policy = serde_json::to_string(&json!({
        "actors": {
            "demo-owner": owner,
            "demo-editor": ["page.read", "page.draft", "moderation.read"],
            "demo-viewer": ["page.read"],
            "guest-1": ["moderation.submit"],
            "user-fixture": ["moderation.submit"]
        }
    }))
    .unwrap();
    let keys = serde_json::to_string(&json!([{
        "id": "k",
        "secret_hex": hex_key(),
        "not_before": 0,
        "not_after": i64::MAX / 2
    }]))
    .unwrap();
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut child = Command::new("node")
        .arg("--experimental-strip-types")
        .arg("fixtures/site-node/src/server.ts")
        .current_dir(repo)
        .env("FIXTURE_ROOT", &root)
        .env("FIXTURE_PROTOCOL", protocol)
        .env("FIXTURE_KEYS", keys)
        .env("FIXTURE_POLICY", policy)
        .env("PORT", "0")
        .env("FIXTURE_PUBLISH_BARRIER", if barrier { "2" } else { "0" })
        .env("FIXTURE_FAIL_RESERVE", fail_reserve.to_string())
        .env("FIXTURE_MEDIA_BARRIER", media_barrier.to_string())
        .env("FIXTURE_RACE_BARRIER", if race { "1" } else { "0" })
        .env("FIXTURE_PAGE_RACE", if page_race { "1" } else { "0" })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|err| {
            panic!("node fixture failed to spawn ({err}). Node 22 must be on PATH")
        });
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let addr = read_listen(stdout, stderr).await;
    Fixture {
        addr,
        key: key(),
        database_url: None,
        child: Some(child),
        root: Some(root),
    }
}

fn hex_key() -> String {
    "11".repeat(32)
}

async fn read_listen(
    stdout: std::process::ChildStdout,
    stderr: std::process::ChildStderr,
) -> SocketAddr {
    use std::io::{BufRead, BufReader, Read};
    let err_task = tokio::task::spawn_blocking(move || {
        let mut text = String::new();
        let mut reader = stderr;
        let _ = reader.read_to_string(&mut text);
        text
    });
    let handle = tokio::task::spawn_blocking(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            let line = line.expect("stdout");
            if let Some(rest) = line.strip_prefix("ua-fixture-listen ") {
                return Ok(rest.parse().expect("addr"));
            }
        }
        Err("stdout ended without ua-fixture-listen".to_owned())
    });
    match tokio::time::timeout(Duration::from_secs(20), handle).await {
        Ok(Ok(Ok(addr))) => addr,
        other => {
            let stderr = err_task.await.unwrap_or_default();
            panic!("fixture did not listen ({other:?}). stderr:\n{stderr}");
        }
    }
}

async fn exchange(
    addr: SocketAddr,
    method: &str,
    path: &str,
    body: &[u8],
    headers: &[(&str, &str)],
) -> (u16, Value, Option<i64>) {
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
    let text = String::from_utf8_lossy(&buf);
    let status = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    let observed = text.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.eq_ignore_ascii_case("x-ua-observed-revision") {
            value.trim().parse().ok()
        } else {
            None
        }
    });
    let raw = text.split("\r\n\r\n").nth(1).unwrap_or("");
    let value = if raw.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(raw).unwrap_or(json!({"raw": raw}))
    };
    (status, value, observed)
}

#[allow(clippy::too_many_arguments)]
fn signed<'a>(
    key: &'a SigningKey,
    method: &'a str,
    path: &'a str,
    body: &'a [u8],
    actor: &'a str,
    capability: &'a str,
    nonce: &'a str,
    issued: i64,
    expires: i64,
    authority: &str,
    idempotency_key: &str,
) -> Vec<(String, String)> {
    let headers = sign(
        &key.secret,
        &SignInput {
            key_id: &key.id,
            issued_at: issued,
            expires_at: expires,
            nonce,
            actor,
            capability,
            method,
            authority,
            path_and_query: path,
            body,
            idempotency_key,
        },
    )
    .unwrap();
    let mut out = vec![
        ("content-type".into(), "application/json".into()),
        ("ua-key-id".into(), headers.key_id),
        ("ua-actor".into(), headers.actor),
        ("ua-capability".into(), headers.capability),
        ("ua-nonce".into(), headers.nonce),
        ("ua-issued-at".into(), headers.issued_at.to_string()),
        ("ua-expires-at".into(), headers.expires_at.to_string()),
        ("ua-content-sha256".into(), headers.content_sha256),
        ("ua-signature".into(), headers.signature),
    ];
    if !idempotency_key.is_empty() {
        out.push(("idempotency-key".into(), idempotency_key.to_owned()));
    }
    out
}

fn authority_of(addr: SocketAddr) -> String {
    normalize_authority("http", &addr.ip().to_string(), addr.port()).unwrap()
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

async fn authed(
    fx: &Fixture,
    method: &str,
    path: &str,
    body: &str,
    actor: &str,
    capability: &str,
    idem: Option<&str>,
) -> (u16, Value) {
    let stamp = now();
    let nonce = Uuid::new_v4().to_string();
    let headers = signed(
        &fx.key,
        method,
        path,
        body.as_bytes(),
        actor,
        capability,
        &nonce,
        stamp,
        stamp + 60,
        &authority_of(fx.addr),
        idem.unwrap_or(""),
    );
    let view: Vec<(&str, &str)> = headers
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let (status, value, _) = exchange(fx.addr, method, path, body.as_bytes(), &view).await;
    (status, value)
}

async fn cycle(protocol: &str, start: impl std::future::Future<Output = Fixture>) {
    let fx = start.await;
    let (status, manifest, _) =
        exchange(fx.addr, "GET", "/.well-known/admin-adapter", b"", &[]).await;
    assert_eq!(status, 200, "UA-P01");
    assert_eq!(manifest["protocol_version"], protocol);
    assert_eq!(manifest["modules"][0]["title"], "Pages");
    assert!(manifest.get("secret").is_none(), "UA-N06");
    let slug = format!("page-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let draft = json!({"title": "Hello", "slug": slug, "body": "text"}).to_string();
    let (status, bad) = authed(
        &fx,
        "POST",
        "/v1/pages",
        &json!({"title":"T","slug":"","body":""}).to_string(),
        "demo-editor",
        "page.draft",
        Some("bad-slug"),
    )
    .await;
    assert_eq!(status, 422, "UA-N03 {}", bad);
    let (status, extra) = authed(
        &fx,
        "POST",
        "/v1/pages",
        &json!({"title":"T","slug":"ok-extra","body":"","nope":1}).to_string(),
        "demo-editor",
        "page.draft",
        Some("bad-extra"),
    )
    .await;
    assert_eq!(status, 422, "UA-N03 extra {}", extra);
    let (status, denied) = authed(
        &fx,
        "POST",
        "/v1/pages",
        &draft,
        "demo-viewer",
        "page.draft",
        Some("viewer"),
    )
    .await;
    assert_eq!(status, 403, "UA-N01 {}", denied);
    let (status, missing, _) = exchange(
        fx.addr,
        "POST",
        "/v1/pages",
        draft.as_bytes(),
        &[("content-type", "application/json")],
    )
    .await;
    assert_eq!(status, 401, "UA-N01 unsigned {}", missing);
    let (status, created) = authed(
        &fx,
        "POST",
        "/v1/pages",
        &draft,
        "demo-editor",
        "page.draft",
        Some("create-1"),
    )
    .await;
    assert_eq!(status, 201, "UA-P02 create {}", created);
    let id = created["id"].as_str().unwrap().to_owned();
    let (again_status, again) = authed(
        &fx,
        "POST",
        "/v1/pages",
        &draft,
        "demo-editor",
        "page.draft",
        Some("create-1"),
    )
    .await;
    assert_eq!(again_status, 201, "UA-C02");
    assert_eq!(again, created, "UA-C02 canonical response");
    let (listed_status, listed) =
        authed(&fx, "GET", "/v1/pages", "", "demo-owner", "page.read", None).await;
    assert_eq!(listed_status, 200, "UA-C02 list");
    let matches = listed["pages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|page| page["id"] == created["id"])
        .count();
    assert_eq!(matches, 1, "UA-C02 one stored page");
    let edited = json!({"expected_revision": 1, "title": "Hello", "slug": slug, "body": "edited"})
        .to_string();
    let path = format!("/v1/pages/{id}");
    let (status, updated) = authed(
        &fx,
        "PATCH",
        &path,
        &edited,
        "demo-editor",
        "page.draft",
        Some("edit-1"),
    )
    .await;
    assert_eq!(status, 200, "UA-P02 edit {}", updated);
    assert_eq!(updated["revision"], 2);
    let (status, valid) = authed(
        &fx,
        "POST",
        "/v1/pages/validate",
        &json!({"title":"Hello","slug":slug,"body":"edited"}).to_string(),
        "demo-editor",
        "page.draft",
        None,
    )
    .await;
    assert_eq!(status, 200, "UA-P02 validate {}", valid);
    let publish = json!({"expected_revision": 2}).to_string();
    let publish_path = format!("/v1/pages/{id}/publish");
    let first = authed(
        &fx,
        "POST",
        &publish_path,
        &publish,
        "demo-owner",
        "page.publish",
        Some("pub-a"),
    );
    let second = authed(
        &fx,
        "POST",
        &publish_path,
        &publish,
        "demo-owner",
        "page.publish",
        Some("pub-b"),
    );
    let (left, right) = tokio::join!(first, second);
    let mut statuses = [left.0, right.0];
    statuses.sort();
    assert_eq!(statuses, [200, 409], "UA-C01 {:?} {:?}", left, right);
    let (status, page) = authed(&fx, "GET", &path, "", "demo-owner", "page.read", None).await;
    assert_eq!(status, 200, "UA-P02 get");
    assert_eq!(page["status"], "published");
    assert_eq!(page["revision"], 3, "UA-C01 single revision bump");
    let (status, audit) =
        authed(&fx, "GET", "/v1/audit", "", "demo-owner", "page.read", None).await;
    assert_eq!(status, 200, "UA-P05");
    let events = audit["events"].as_array().unwrap();
    assert!(
        events
            .iter()
            .any(|event| event["result"] == "created" && event["actor"] == "demo-editor"),
        "UA-P05"
    );
    assert!(
        events.iter().any(|event| event["result"] == "forbidden"),
        "UA-N07"
    );
    let stamp = now();
    let nonce = "replay-nonce";
    let replay_body = json!({"title":"T","slug":format!("replay-{}", &Uuid::new_v4().simple().to_string()[..8]),"body":"b"}).to_string();
    let with_idem = signed(
        &fx.key,
        "POST",
        "/v1/pages",
        replay_body.as_bytes(),
        "demo-editor",
        "page.draft",
        nonce,
        stamp,
        stamp + 60,
        &authority_of(fx.addr),
        "replay-key",
    );
    let view: Vec<(&str, &str)> = with_idem
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let before = authed(&fx, "GET", "/v1/pages", "", "demo-owner", "page.read", None)
        .await
        .1["pages"]
        .as_array()
        .unwrap()
        .len();
    let (status, _, _) =
        exchange(fx.addr, "POST", "/v1/pages", replay_body.as_bytes(), &view).await;
    assert_eq!(status, 201, "UA-N09 first");
    let view: Vec<(&str, &str)> = with_idem
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let (status, _, _) =
        exchange(fx.addr, "POST", "/v1/pages", replay_body.as_bytes(), &view).await;
    assert_eq!(status, 401, "UA-N09 replay");
    let after = authed(&fx, "GET", "/v1/pages", "", "demo-owner", "page.read", None)
        .await
        .1["pages"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(
        after,
        before + 1,
        "UA-N09 replay did not create another page"
    );
    let replay_audit = authed(&fx, "GET", "/v1/audit", "", "demo-owner", "page.read", None)
        .await
        .1;
    assert!(
        replay_audit["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|event| event["result"] == "replay"),
        "UA-N09 audit"
    );
    let expired = signed(
        &fx.key,
        "POST",
        "/v1/pages",
        replay_body.as_bytes(),
        "demo-editor",
        "page.draft",
        "expired-nonce",
        stamp - 120,
        stamp - 60,
        &authority_of(fx.addr),
        "replay-key",
    );
    let view: Vec<(&str, &str)> = expired
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let (status, _, _) =
        exchange(fx.addr, "POST", "/v1/pages", replay_body.as_bytes(), &view).await;
    assert_eq!(status, 401, "UA-N09 expired");
    let foreign = SigningKey {
        secret: vec![0x22; 32],
        ..key()
    };
    let bad = signed(
        &foreign,
        "GET",
        "/v1/pages",
        b"",
        "demo-owner",
        "page.read",
        "foreign",
        stamp,
        stamp + 60,
        &authority_of(fx.addr),
        "",
    );
    let view: Vec<(&str, &str)> = bad.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let (status, _, _) = exchange(fx.addr, "GET", "/v1/pages", b"", &view).await;
    assert_eq!(status, 401, "UA-N10 foreign key");
}

#[tokio::test]
async fn ua_p03_rust_1_1() {
    cycle("1.1.0", rust_fixture("1.1.0")).await;
}

#[tokio::test]
async fn ua_p03_node_1_1() {
    cycle("1.1.0", node_fixture("1.1.0")).await;
}

#[tokio::test]
async fn ua_p03_rust_1_0() {
    cycle("1.0.0", rust_fixture("1.0.0")).await;
}

#[tokio::test]
async fn ua_p03_node_1_0() {
    cycle("1.0.0", node_fixture("1.0.0")).await;
}

#[tokio::test]
async fn ua_m02_versions_and_summary() {
    let v10 = rust_fixture("1.0.0").await;
    let slug = format!("m02-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let with_summary = json!({"title":"T","slug":slug,"body":"b","summary":"s"}).to_string();
    let (status, _) = authed(
        &v10,
        "POST",
        "/v1/pages",
        &with_summary,
        "demo-editor",
        "page.draft",
        Some("sum"),
    )
    .await;
    assert_eq!(status, 422, "v1.0 fixture rejects the v1.1 field");
    let without = json!({"title":"T","slug":slug,"body":"b"}).to_string();
    let (status, created) = authed(
        &v10,
        "POST",
        "/v1/pages",
        &without,
        "demo-editor",
        "page.draft",
        Some("nosum"),
    )
    .await;
    assert_eq!(status, 201, "{}", created);
    assert!(created.get("summary").is_none());

    let v11 = node_fixture("1.1.0").await;
    let (status, manifest, _) =
        exchange(v11.addr, "GET", "/.well-known/admin-adapter", b"", &[]).await;
    assert_eq!(status, 200);
    assert_eq!(manifest["optional_capabilities"][0], "page.export");
    let (status, created) = authed(
        &v11,
        "POST",
        "/v1/pages",
        &with_summary,
        "demo-editor",
        "page.draft",
        Some("sum11"),
    )
    .await;
    assert_eq!(status, 201, "{}", created);
    assert_eq!(created["summary"], "s");
    let mut lenient = created.clone();
    lenient["future"] = json!(true);
    let doc =
        adapter_protocol::parse_page_document(&lenient).expect("UA-M02 unknown field ignored");
    assert_eq!(doc.title, "T");
}

#[tokio::test]
async fn ua_n11_fixture_client_dials_only_its_loopback_socket() {
    let fx = rust_fixture("1.0.0").await;
    let client = FixtureClient::new(fx.addr, key()).unwrap();
    let response = client
        .execute(adapter_client::Operation {
            method: "GET".into(),
            path_and_query: "/.well-known/admin-adapter".into(),
            body: Vec::new(),
            actor: "demo-owner".into(),
            capability: "page.read".into(),
            idempotency_key: None,
            extra_headers: Vec::new(),
        })
        .await
        .unwrap();
    assert_eq!(response.status, 200);
    assert!(FixtureClient::new("10.0.0.8:80".parse().unwrap(), key()).is_err());
}

async fn barrier_publish(_protocol: &str, start: impl std::future::Future<Output = Fixture>) {
    let fx = start.await;
    let slug = format!("cas-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let draft = json!({"title":"T","slug":slug,"body":"b"}).to_string();
    let (status, created) = authed(
        &fx,
        "POST",
        "/v1/pages",
        &draft,
        "demo-editor",
        "page.draft",
        Some("cas-create"),
    )
    .await;
    assert_eq!(status, 201, "{created}");
    let id = created["id"].as_str().unwrap();
    let edited =
        json!({"expected_revision": 1, "title":"T","slug":slug,"body":"ready"}).to_string();
    let (status, _) = authed(
        &fx,
        "PATCH",
        &format!("/v1/pages/{id}"),
        &edited,
        "demo-editor",
        "page.draft",
        Some("cas-edit"),
    )
    .await;
    assert_eq!(status, 200);
    let publish = json!({"expected_revision": 2}).to_string();
    let path = format!("/v1/pages/{id}/publish");
    let stamp = now();
    let one = signed(
        &fx.key,
        "POST",
        &path,
        publish.as_bytes(),
        "demo-owner",
        "page.publish",
        "cas-nonce-a",
        stamp,
        stamp + 60,
        &authority_of(fx.addr),
        "cas-a",
    );
    let two = signed(
        &fx.key,
        "POST",
        &path,
        publish.as_bytes(),
        "demo-owner",
        "page.publish",
        "cas-nonce-b",
        stamp,
        stamp + 60,
        &authority_of(fx.addr),
        "cas-b",
    );
    let left_headers = one
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect::<Vec<_>>();
    let right_headers = two
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect::<Vec<_>>();
    let left = exchange(fx.addr, "POST", &path, publish.as_bytes(), &left_headers);
    let right = exchange(fx.addr, "POST", &path, publish.as_bytes(), &right_headers);
    let (left, right) = tokio::join!(left, right);
    let mut statuses = [left.0, right.0];
    statuses.sort();
    assert_eq!(statuses, [200, 409], "UA-C01 {left:?} {right:?}");
    assert_eq!(left.2, Some(2), "UA-C01 both observed revision 2");
    assert_eq!(right.2, Some(2), "UA-C01 both observed revision 2");
    let page = authed(
        &fx,
        "GET",
        &format!("/v1/pages/{id}"),
        "",
        "demo-owner",
        "page.read",
        None,
    )
    .await
    .1;
    assert_eq!(page["revision"], 3);
}

#[tokio::test]
async fn ua_c01_barrier_rust() {
    barrier_publish(
        "1.1.0",
        rust_fixture_opts("1.1.0", 2, demo_policy(), 0, false),
    )
    .await;
}

#[tokio::test]
async fn ua_c01_barrier_node() {
    barrier_publish(
        "1.0.0",
        node_fixture_opts("1.0.0", true, None, 0, 0, false, false),
    )
    .await;
}

#[tokio::test]
async fn ua_n10_adapter_policy_denies_signed_owner_publish() {
    let mut policy = demo_policy();
    policy.get_mut("demo-owner").unwrap().remove("page.publish");
    let fx = rust_fixture_opts("1.1.0", 0, policy, 0, false).await;
    let slug = format!("grant-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let (status, created) = authed(
        &fx,
        "POST",
        "/v1/pages",
        &json!({"title":"T","slug":slug,"body":"b"}).to_string(),
        "demo-editor",
        "page.draft",
        Some("grant-create"),
    )
    .await;
    assert_eq!(status, 201, "{created}");
    let id = created["id"].as_str().unwrap();
    let path = format!("/v1/pages/{id}/publish");
    let body = json!({"expected_revision": 1}).to_string();
    let before = created["revision"].as_i64();
    let (status, problem) = authed(
        &fx,
        "POST",
        &path,
        &body,
        "demo-owner",
        "page.publish",
        Some("grant-pub"),
    )
    .await;
    assert_eq!(status, 403, "UA-N10 adapter policy {problem}");
    let page = authed(
        &fx,
        "GET",
        &format!("/v1/pages/{id}"),
        "",
        "demo-editor",
        "page.read",
        None,
    )
    .await
    .1;
    assert_eq!(page["revision"].as_i64(), before);
    assert_eq!(page["status"], "draft");

    let node = node_fixture_opts(
        "1.1.0",
        false,
        Some(vec!["page.read", "page.draft"]),
        0,
        0,
        false,
        false,
    )
    .await;
    let (status, created) = authed(
        &node,
        "POST",
        "/v1/pages",
        &json!({"title":"T","slug":slug,"body":"b"}).to_string(),
        "demo-editor",
        "page.draft",
        Some("grant-node"),
    )
    .await;
    assert_eq!(status, 201, "{created}");
    let id = created["id"].as_str().unwrap();
    let (status, _) = authed(
        &node,
        "POST",
        &format!("/v1/pages/{id}/publish"),
        &body,
        "demo-owner",
        "page.publish",
        Some("grant-node-pub"),
    )
    .await;
    assert_eq!(status, 403, "UA-N10 node adapter policy");
}

async fn page_count(fx: &Fixture) -> usize {
    authed(fx, "GET", "/v1/pages", "", "demo-owner", "page.read", None)
        .await
        .1["pages"]
        .as_array()
        .unwrap()
        .len()
}

async fn parallel_different_payloads(fx: Fixture) {
    let mut tasks = Vec::new();
    for index in 0..24 {
        let addr = fx.addr;
        let signing = fx.key.clone();
        tasks.push(tokio::spawn(async move {
            let stamp = now();
            let slug = format!("race-{index}-{}", &Uuid::new_v4().simple().to_string()[..6]);
            let body = json!({"title":"T","slug":slug,"body":"b"}).to_string();
            let headers = signed(
                &signing,
                "POST",
                "/v1/pages",
                body.as_bytes(),
                "demo-editor",
                "page.draft",
                &Uuid::new_v4().to_string(),
                stamp,
                stamp + 60,
                &authority_of(addr),
                "same-key",
            );
            let view: Vec<(&str, &str)> = headers
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            let (status, value, _) =
                exchange(addr, "POST", "/v1/pages", body.as_bytes(), &view).await;
            (status, value)
        }));
    }
    let mut created = 0;
    let mut mismatched = 0;
    for task in tasks {
        let (status, _) = task.await.unwrap();
        if status == 201 {
            created += 1;
        } else if status == 409 {
            mismatched += 1;
        } else {
            panic!("unexpected status {status}");
        }
    }
    assert_eq!(created, 1, "UA-C02 one winner");
    assert_eq!(mismatched, 23, "UA-C02 other payloads conflict");
    assert_eq!(page_count(&fx).await, 1);
}

async fn parallel_same_payload(fx: Fixture) {
    let body = json!({"title":"T","slug":format!("same-{}", &Uuid::new_v4().simple().to_string()[..8]),"body":"b"}).to_string();
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let addr = fx.addr;
        let signing = fx.key.clone();
        let body = body.clone();
        tasks.push(tokio::spawn(async move {
            let stamp = now();
            let headers = signed(
                &signing,
                "POST",
                "/v1/pages",
                body.as_bytes(),
                "demo-editor",
                "page.draft",
                &Uuid::new_v4().to_string(),
                stamp,
                stamp + 60,
                &authority_of(addr),
                "same-body",
            );
            let view: Vec<(&str, &str)> = headers
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            exchange(addr, "POST", "/v1/pages", body.as_bytes(), &view).await
        }));
    }
    let mut bodies = Vec::new();
    for task in tasks {
        let (status, value, _) = task.await.unwrap();
        assert_eq!(status, 201, "{value}");
        bodies.push(value);
    }
    for body in &bodies[1..] {
        assert_eq!(body, &bodies[0], "UA-C02 full stored response");
    }
    assert_eq!(page_count(&fx).await, 1);
    let (status, again) = authed(
        &fx,
        "POST",
        "/v1/pages",
        &body,
        "demo-editor",
        "page.draft",
        Some("same-body"),
    )
    .await;
    assert_eq!(status, 201);
    assert_eq!(again, bodies[0]);
    assert_eq!(page_count(&fx).await, 1);
}

#[tokio::test]
async fn ua_c02_parallel_different_payloads_rust() {
    parallel_different_payloads(rust_fixture("1.1.0").await).await;
}

#[tokio::test]
async fn ua_c02_parallel_different_payloads_node() {
    parallel_different_payloads(node_fixture("1.1.0").await).await;
}

#[tokio::test]
async fn ua_c02_parallel_same_payload_rust() {
    parallel_same_payload(rust_fixture("1.1.0").await).await;
}

#[tokio::test]
async fn ua_c02_parallel_same_payload_node() {
    parallel_same_payload(node_fixture("1.1.0").await).await;
}

#[tokio::test]
async fn ua_c02_tampered_key_is_not_a_second_write() {
    for fx in [rust_fixture("1.1.0").await, node_fixture("1.1.0").await] {
        let body = json!({"title":"T","slug":format!("tamper-{}", &Uuid::new_v4().simple().to_string()[..8]),"body":"b"}).to_string();
        let stamp = now();
        let mut headers = signed(
            &fx.key,
            "POST",
            "/v1/pages",
            body.as_bytes(),
            "demo-editor",
            "page.draft",
            &Uuid::new_v4().to_string(),
            stamp,
            stamp + 60,
            &authority_of(fx.addr),
            "signed-key",
        );
        for header in &mut headers {
            if header.0 == "idempotency-key" {
                header.1 = "mutated-key".into();
            }
        }
        let view: Vec<(&str, &str)> = headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let (status, _, _) = exchange(fx.addr, "POST", "/v1/pages", body.as_bytes(), &view).await;
        assert_eq!(status, 401, "tampered idempotency key");
        let mut wrong_host = signed(
            &fx.key,
            "POST",
            "/v1/pages",
            body.as_bytes(),
            "demo-editor",
            "page.draft",
            &Uuid::new_v4().to_string(),
            stamp,
            stamp + 60,
            "http://other.example:9",
            "signed-key",
        );
        let _ = &mut wrong_host;
        let view: Vec<(&str, &str)> = wrong_host
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let (status, _, _) = exchange(fx.addr, "POST", "/v1/pages", body.as_bytes(), &view).await;
        assert_eq!(status, 401, "wrong authority");
        assert_eq!(page_count(&fx).await, 0);
    }
}

#[tokio::test]
async fn ua_c02_reservation_failure_then_retry_rust() {
    let database_url = ephemeral_database("ua").await;
    let running = spawn(FixtureConfig {
        database_url: database_url.clone(),
        keys: vec![key()],
        policy: demo_policy(),
        protocol: "1.1.0".into(),
        publish_barrier: 0,
        fail_reservations: 1,
        media_barrier: 0,
        race_barrier: false,
        page_race: false,
        rate_limit: 3,
        captcha: "disabled".into(),
        submit_barrier: 0,
        decide_race: false,
    })
    .await;
    let addr = running.base.trim_start_matches("http://").parse().unwrap();
    std::mem::forget(running);
    let fx = Fixture {
        addr,
        key: key(),
        database_url: Some(database_url),
        child: None,
        root: None,
    };
    let body = json!({"title":"T","slug":"reserve-retry","body":"b"}).to_string();
    let (status, _) = authed(
        &fx,
        "POST",
        "/v1/pages",
        &body,
        "demo-editor",
        "page.draft",
        Some("reserve"),
    )
    .await;
    assert_eq!(status, 503);
    assert_eq!(page_count(&fx).await, 0);
    let (status, created) = authed(
        &fx,
        "POST",
        "/v1/pages",
        &body,
        "demo-editor",
        "page.draft",
        Some("reserve"),
    )
    .await;
    assert_eq!(status, 201, "{created}");
    assert_eq!(page_count(&fx).await, 1);
}

#[tokio::test]
async fn ua_c02_reservation_failure_then_retry_node() {
    let fx = node_fixture_opts("1.1.0", false, None, 1, 0, false, false).await;
    let body = json!({"title":"T","slug":"reserve-retry","body":"b"}).to_string();
    let (status, _) = authed(
        &fx,
        "POST",
        "/v1/pages",
        &body,
        "demo-editor",
        "page.draft",
        Some("reserve"),
    )
    .await;
    assert_eq!(status, 503);
    assert_eq!(page_count(&fx).await, 0);
    let (status, created) = authed(
        &fx,
        "POST",
        "/v1/pages",
        &body,
        "demo-editor",
        "page.draft",
        Some("reserve"),
    )
    .await;
    assert_eq!(status, 201, "{created}");
    assert_eq!(page_count(&fx).await, 1);
}

#[tokio::test]
async fn ua_n09_replay_stays_distinct_from_idempotent_retry() {
    let fx = rust_fixture("1.1.0").await;
    let body = json!({"title":"T","slug":format!("nonce-{}", &Uuid::new_v4().simple().to_string()[..8]),"body":"b"}).to_string();
    let stamp = now();
    let headers = signed(
        &fx.key,
        "POST",
        "/v1/pages",
        body.as_bytes(),
        "demo-editor",
        "page.draft",
        "once-nonce",
        stamp,
        stamp + 60,
        &authority_of(fx.addr),
        "retry-key",
    );
    let view: Vec<(&str, &str)> = headers
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let (status, first, _) = exchange(fx.addr, "POST", "/v1/pages", body.as_bytes(), &view).await;
    assert_eq!(status, 201, "{first}");
    let (status, _, _) = exchange(fx.addr, "POST", "/v1/pages", body.as_bytes(), &view).await;
    assert_eq!(status, 401);
    let (status, again) = authed(
        &fx,
        "POST",
        "/v1/pages",
        &body,
        "demo-editor",
        "page.draft",
        Some("retry-key"),
    )
    .await;
    assert_eq!(status, 201);
    assert_eq!(again, first);
    assert_eq!(page_count(&fx).await, 1);
}

fn synthetic_jpeg(pixel: u8) -> Vec<u8> {
    let side = 2 + u32::from(pixel % 7);
    let image = image::RgbImage::from_fn(side, 2, |x, _| image::Rgb([pixel, x as u8, 40]));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgb8(image)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Jpeg,
        )
        .unwrap();
    bytes
}

async fn media_fixtures() -> Vec<(&'static str, Fixture)> {
    let node = node_fixture_opts(
        "1.2.0",
        false,
        Some(vec![
            "page.read",
            "page.draft",
            "page.publish",
            "media.read",
            "media.upload",
            "media.archive",
        ]),
        0,
        0,
        false,
        false,
    )
    .await;
    vec![("rust", rust_fixture("1.2.0").await), ("node", node)]
}

async fn post_media(
    fx: &Fixture,
    bytes: &[u8],
    idem: &str,
    actor: &str,
    capability: &str,
) -> (u16, Value) {
    let sha = adapter_protocol::content_sha256(bytes);
    let path = format!("/v1/media?sha={sha}&w=2&h=2");
    let stamp = now();
    let nonce = Uuid::new_v4().to_string();
    let mut headers = signed(
        &fx.key,
        "POST",
        &path,
        bytes,
        actor,
        capability,
        &nonce,
        stamp,
        stamp + 60,
        &authority_of(fx.addr),
        idem,
    );
    for header in &mut headers {
        if header.0 == "content-type" {
            header.1 = "image/jpeg".into();
        }
    }
    let view: Vec<(&str, &str)> = headers
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let (status, value, _) = exchange(fx.addr, "POST", &path, bytes, &view).await;
    (status, value)
}

async fn raw_get(addr: SocketAddr, path: &str, headers: &[(&str, &str)]) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let mut head = format!(
        "GET {path} HTTP/1.1\r\nhost: {addr}\r\ncontent-length: 0\r\nconnection: close\r\n"
    );
    for (name, value) in headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let split = buf.windows(4).position(|mark| mark == b"\r\n\r\n").unwrap();
    let header_text = String::from_utf8_lossy(&buf[..split]).to_string();
    let status = header_text
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    (status, header_text, buf[split + 4..].to_vec())
}

#[tokio::test]
async fn ua2_p03_upload_list_archive_rust_and_node() {
    let bytes = synthetic_jpeg(9);
    for (name, fx) in media_fixtures().await {
        let (status, created) =
            post_media(&fx, &bytes, "ua2-p03", "demo-owner", "media.upload").await;
        assert_eq!(status, 201, "{name} {created}");
        assert_eq!(created["mime"], "image/jpeg");
        assert_eq!(created["width"], 2);
        assert_eq!(created["sha256"], adapter_protocol::content_sha256(&bytes));
        let (listed_status, listed) = authed(
            &fx,
            "GET",
            "/v1/media",
            "",
            "demo-owner",
            "media.read",
            None,
        )
        .await;
        assert_eq!(listed_status, 200, "{name} {listed}");
        assert_eq!(listed["media"].as_array().unwrap().len(), 1, "{name}");
        let id = created["id"].as_str().unwrap();
        let (archived, _) = authed(
            &fx,
            "POST",
            &format!("/v1/media/{id}/archive"),
            "",
            "demo-owner",
            "media.archive",
            Some("ua2-p03-arch"),
        )
        .await;
        assert_eq!(archived, 200, "{name}");
        let (_, after) = authed(
            &fx,
            "GET",
            "/v1/media",
            "",
            "demo-owner",
            "media.read",
            None,
        )
        .await;
        assert!(after["media"].as_array().unwrap().is_empty(), "{name}");
    }
}

#[tokio::test]
async fn ua2_c02_archive_beside_get_and_list() {
    let bytes = synthetic_jpeg(11);
    let rust = rust_fixture_opts("1.2.0", 0, demo_policy(), 2, false).await;
    let node = node_fixture_opts(
        "1.2.0",
        false,
        Some(vec![
            "page.read",
            "page.draft",
            "page.publish",
            "media.read",
            "media.upload",
            "media.archive",
        ]),
        0,
        2,
        false,
        false,
    )
    .await;
    for (name, fx) in [("rust", rust), ("node", node)] {
        let (status, created) =
            post_media(&fx, &bytes, "ua2-c02", "demo-owner", "media.upload").await;
        assert_eq!(status, 201, "{name} {created}");
        let id = created["id"].as_str().unwrap().to_owned();
        let path = format!("/v1/media/{id}/archive");
        let item = format!("/v1/media/{id}");
        let first = authed(
            &fx,
            "POST",
            &path,
            "",
            "demo-owner",
            "media.archive",
            Some("arch-a"),
        );
        let second = authed(
            &fx,
            "POST",
            &path,
            "",
            "demo-owner",
            "media.archive",
            Some("arch-b"),
        );
        let fetched = authed(&fx, "GET", &item, "", "demo-owner", "media.read", None);
        let listed = authed(
            &fx,
            "GET",
            "/v1/media",
            "",
            "demo-owner",
            "media.read",
            None,
        );
        let ((first_status, _), (second_status, _), (get_status, _), (list_status, _)) =
            tokio::join!(first, second, fetched, listed);
        assert_eq!(first_status, 200, "{name} distinct archive a");
        assert_eq!(second_status, 200, "{name} distinct archive b");
        assert_eq!(get_status, 200, "{name} get during archive");
        assert_eq!(list_status, 200, "{name} list during archive");
        let (again, _) = authed(
            &fx,
            "POST",
            &path,
            "",
            "demo-owner",
            "media.archive",
            Some("arch-a"),
        )
        .await;
        assert_eq!(again, 200, "{name} same key replays");
        let (_, after) = authed(
            &fx,
            "GET",
            "/v1/media",
            "",
            "demo-owner",
            "media.read",
            None,
        )
        .await;
        assert!(
            after["media"].as_array().unwrap().is_empty(),
            "{name} {after}"
        );
        let (still, _) = authed(&fx, "GET", &item, "", "demo-owner", "media.read", None).await;
        assert_eq!(still, 200, "{name} archived bytes stay readable");
    }
}

#[tokio::test]
async fn ua2_n01_upload_forbidden_unsigned_and_tampered() {
    let bytes = synthetic_jpeg(12);
    for (name, fx) in media_fixtures().await {
        let (viewer, _) =
            post_media(&fx, &bytes, "ua2-viewer", "demo-viewer", "media.upload").await;
        let (editor, _) =
            post_media(&fx, &bytes, "ua2-editor", "demo-editor", "media.upload").await;
        assert_eq!(viewer, 403, "{name}");
        assert_eq!(editor, 403, "{name}");
        let (open, _, _) = exchange(
            fx.addr,
            "POST",
            "/v1/media?sha=ab&w=2&h=2",
            &bytes,
            &[("content-type", "image/jpeg")],
        )
        .await;
        assert_eq!(open, 401, "{name}");
        let sha = adapter_protocol::content_sha256(&bytes);
        let path = format!("/v1/media?sha={sha}&w=2&h=2");
        let stamp = now();
        let mut headers = signed(
            &fx.key,
            "POST",
            &path,
            &bytes,
            "demo-owner",
            "media.upload",
            "ua2-tamper",
            stamp,
            stamp + 60,
            &authority_of(fx.addr),
            "ua2-tamper",
        );
        for header in &mut headers {
            if header.0 == "content-type" {
                header.1 = "image/jpeg".into();
            }
        }
        let view: Vec<(&str, &str)> = headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let mut tampered = bytes.clone();
        *tampered.last_mut().unwrap() ^= 0xff;
        let (status, _, _) = exchange(fx.addr, "POST", &path, &tampered, &view).await;
        assert_eq!(status, 401, "{name}");
        let (_, listed) = authed(
            &fx,
            "GET",
            "/v1/media",
            "",
            "demo-owner",
            "media.read",
            None,
        )
        .await;
        assert!(listed["media"].as_array().unwrap().is_empty(), "{name}");
    }
}

#[tokio::test]
async fn ua2_n06_media_get_nosniff_and_safe_name() {
    let bytes = synthetic_jpeg(13);
    for (name, fx) in media_fixtures().await {
        let (status, created) =
            post_media(&fx, &bytes, "ua2-n06", "demo-owner", "media.upload").await;
        assert_eq!(status, 201, "{name} {created}");
        let id = created["id"].as_str().unwrap().to_owned();
        let path = format!("/v1/media/{id}");
        let stamp = now();
        let headers = signed(
            &fx.key,
            "GET",
            &path,
            b"",
            "demo-owner",
            "media.read",
            "ua2-get",
            stamp,
            stamp + 60,
            &authority_of(fx.addr),
            "",
        );
        let view: Vec<(&str, &str)> = headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let (got, header_text, body) = raw_get(fx.addr, &path, &view).await;
        assert_eq!(got, 200, "{name} {header_text}");
        let lower = header_text.to_ascii_lowercase();
        assert!(
            lower.contains("x-content-type-options: nosniff"),
            "{name} {header_text}"
        );
        assert!(
            lower.contains(&format!("filename=\"{id}.jpg\"")),
            "{name} {header_text}"
        );
        assert!(!lower.contains("secret-name"));
        assert_eq!(body, bytes, "{name}");
    }
}

#[tokio::test]
async fn ua2_c01_parallel_same_key_one_object() {
    let bytes = synthetic_jpeg(14);
    for (name, fx) in media_fixtures().await {
        let first = post_media(&fx, &bytes, "ua2-c01", "demo-owner", "media.upload");
        let second = post_media(&fx, &bytes, "ua2-c01", "demo-owner", "media.upload");
        let ((s1, a), (s2, b)) = tokio::join!(first, second);
        assert_eq!(s1, 201, "{name} {a}");
        assert_eq!(s2, 201, "{name} {b}");
        assert_eq!(a["id"], b["id"], "{name}");
        let (_, listed) = authed(
            &fx,
            "GET",
            "/v1/media",
            "",
            "demo-owner",
            "media.read",
            None,
        )
        .await;
        assert_eq!(
            listed["media"].as_array().unwrap().len(),
            1,
            "{name} {listed}"
        );
    }
}

#[tokio::test]
async fn ua2_p04_same_key_same_body_one_object() {
    let first_bytes = synthetic_jpeg(15);
    let second_bytes = synthetic_jpeg(16);
    assert_ne!(first_bytes, second_bytes);
    for (name, fx) in media_fixtures().await {
        let (status, created) =
            post_media(&fx, &first_bytes, "ua2-p04", "demo-owner", "media.upload").await;
        assert_eq!(status, 201, "{name} {created}");
        let (replay, again) =
            post_media(&fx, &first_bytes, "ua2-p04", "demo-owner", "media.upload").await;
        assert_eq!(replay, 201, "{name} {again}");
        assert_eq!(again["id"], created["id"], "{name}");
        let (status, problem) =
            post_media(&fx, &second_bytes, "ua2-p04", "demo-owner", "media.upload").await;
        assert_eq!(status, 409, "{name} {problem}");
        assert_eq!(problem["code"], "idempotency_mismatch");
        let (_, listed) = authed(
            &fx,
            "GET",
            "/v1/media",
            "",
            "demo-owner",
            "media.read",
            None,
        )
        .await;
        assert_eq!(listed["media"].as_array().unwrap().len(), 1, "{name}");
        assert_eq!(listed["media"][0]["id"], created["id"], "{name}");
    }
}

#[tokio::test]
async fn ua2_n07_v11_fixture_hides_media() {
    for (name, fx) in [
        ("rust", rust_fixture("1.1.0").await),
        ("node", node_fixture("1.1.0").await),
    ] {
        let (status, manifest, _) =
            exchange(fx.addr, "GET", "/.well-known/admin-adapter", b"", &[]).await;
        assert_eq!(status, 200, "{name}");
        assert_eq!(manifest["protocol_version"], "1.1.0");
        let modules = manifest["modules"].as_array().unwrap();
        assert!(
            modules.iter().all(|module| module["id"] != "media"),
            "{name} {manifest}"
        );
        let (status, body) = post_media(
            &fx,
            &synthetic_jpeg(4),
            "ua2-old",
            "demo-owner",
            "media.upload",
        )
        .await;
        assert_ne!(status, 201, "{name} {body}");
        let (page_status, page) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &json!({"title":"T","slug":format!("still-{name}"),"body":"b"}).to_string(),
            "demo-editor",
            "page.draft",
            Some(&format!("ua2-page-{name}")),
        )
        .await;
        assert_eq!(page_status, 201, "{name} {page}");
    }
}

#[tokio::test]
async fn ua2_m02_pinned_ua1_admin_mutates_pages_on_v12_fixture() {
    if !pinned_available(
        "e87f5e8451c374216812edbab5cb2416c3639884",
        "ua2_m02_pinned_ua1_admin_mutates_pages_on_v12_fixture",
    ) {
        return;
    }
    let bin = pinned_ua1_bff();
    for (name, fx) in [
        ("rust", rust_fixture("1.2.0").await),
        ("node", node_fixture("1.2.0").await),
    ] {
        let (status, plain, _) =
            exchange(fx.addr, "GET", "/.well-known/admin-adapter", b"", &[]).await;
        assert_eq!(status, 200, "{name}");
        assert_eq!(
            plain["protocol_version"], "1.1.0",
            "{name} unnegotiated {plain}"
        );
        assert!(plain["modules"]
            .as_array()
            .unwrap()
            .iter()
            .all(|module| module["id"] != "media"));
        let (_status, negotiated, _) = exchange(
            fx.addr,
            "GET",
            "/.well-known/admin-adapter?ua-protocol=1.2",
            b"",
            &[],
        )
        .await;
        assert_eq!(
            negotiated["protocol_version"], "1.2.0",
            "{name} {negotiated}"
        );
        assert!(negotiated["modules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|module| module["id"] == "media"));
        let database_url = ephemeral_database("ua1pin").await;
        let sink = std::env::temp_dir().join(format!("ua1-pin-{}", Uuid::new_v4().simple()));
        let mut child = Command::new(&bin)
            .env("UA_PROFILE", "development")
            .env("UA_DEV_LOGIN", "1")
            .env("UA_FIXTURE_SOCKET", fx.addr.to_string())
            .env("UA_SIGNING_KEY_ID", "k")
            .env("UA_SIGNING_KEY", hex_key())
            .env("UA_DATABASE_URL", &database_url)
            .env("UA_BIND", "127.0.0.1:0")
            .env("UA_SHELL_ORIGIN", "https://staff.example")
            .env("UA_OTP_SINK", &sink)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let bff = read_listen_prefix(stdout, stderr, "ua-bff-listen ").await;
        let origin = "https://staff.example";
        let (status, _, _) = exchange(
            bff,
            "POST",
            "/api/dev/login/start",
            br#"{"actor":"demo-editor"}"#,
            &[("content-type", "application/json"), ("origin", origin)],
        )
        .await;
        assert_eq!(status, 202, "{name}");
        let code = read_sink_code(&sink);
        let (status, header, _) = exchange_headers(
            bff,
            "POST",
            "/api/dev/login",
            format!(r#"{{"actor":"demo-editor","code":"{code}"}}"#).as_bytes(),
            &[("content-type", "application/json"), ("origin", origin)],
        )
        .await;
        assert_eq!(status, 204, "{name} {header}");
        let cookie = header
            .lines()
            .find(|line| line.to_ascii_lowercase().starts_with("set-cookie:"))
            .unwrap()
            .split_once(':')
            .unwrap()
            .1
            .split(';')
            .next()
            .unwrap()
            .trim()
            .to_owned();
        let (status, session, _) =
            exchange(bff, "GET", "/api/session", b"", &[("cookie", &cookie)]).await;
        assert_eq!(status, 200, "{name} {session}");
        let csrf = session["csrf_token"].as_str().unwrap();
        let (status, manifest, _) =
            exchange(bff, "GET", "/api/manifest", b"", &[("cookie", &cookie)]).await;
        assert_eq!(status, 200, "{name} {manifest}");
        assert_eq!(manifest["compatible"], true, "{name}");
        assert_eq!(manifest["manifest"]["protocol_version"], "1.1.0", "{name}");
        let direct_slug = format!("direct-{name}");
        let direct =
            json!({"title":"T","slug":direct_slug,"body":"b","summary":"KEEP-ME"}).to_string();
        let (status, created) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &direct,
            "demo-editor",
            "page.draft",
            Some(&format!("direct-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name} direct create {created}");
        assert_eq!(
            created["summary"], "KEEP-ME",
            "{name} direct create dropped summary"
        );
        let direct_id = created["id"].as_str().unwrap();
        let (status, read) = authed(
            &fx,
            "GET",
            &format!("/v1/pages/{direct_id}"),
            "",
            "demo-editor",
            "page.read",
            None,
        )
        .await;
        assert_eq!(status, 200, "{name} direct get {read}");
        assert_eq!(
            read["summary"], "KEEP-ME",
            "{name} direct get dropped summary"
        );
        let patched = json!({"title":"T","slug":direct_slug,"body":"b","summary":"KEEP-ME-2","expected_revision":1}).to_string();
        let (status, updated) = authed(
            &fx,
            "PATCH",
            &format!("/v1/pages/{direct_id}"),
            &patched,
            "demo-editor",
            "page.draft",
            Some(&format!("direct-patch-{name}")),
        )
        .await;
        assert_eq!(status, 200, "{name} direct update {updated}");
        assert_eq!(
            updated["summary"], "KEEP-ME-2",
            "{name} direct update dropped summary"
        );
        let slug = format!("pin-{name}");
        let (status, page, _) = exchange(
            bff,
            "POST",
            "/api/pages",
            format!(r#"{{"title":"T","slug":"{slug}","body":"b","summary":"KEEP-ME"}}"#).as_bytes(),
            &[
                ("content-type", "application/json"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", csrf),
                ("idempotency-key", &format!("pin-{name}")),
            ],
        )
        .await;
        assert_eq!(status, 201, "{name} old admin page create {page}");
        assert_eq!(
            page["summary"], "KEEP-ME",
            "{name} frozen admin create dropped summary"
        );
        let page_id = page["id"].as_str().unwrap();
        let (status, loaded, _) = exchange(
            bff,
            "GET",
            &format!("/api/pages/{page_id}"),
            b"",
            &[("cookie", &cookie)],
        )
        .await;
        assert_eq!(status, 200, "{name} frozen admin get {loaded}");
        assert_eq!(
            loaded["summary"], "KEEP-ME",
            "{name} frozen admin get dropped summary"
        );
        let (status, revised, _) = exchange(
            bff,
            "PATCH",
            &format!("/api/pages/{page_id}"),
            format!(r#"{{"title":"T","slug":"{slug}","body":"b","summary":"KEEP-ME-2","expected_revision":1}}"#).as_bytes(),
            &[
                ("content-type", "application/json"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", csrf),
                ("idempotency-key", &format!("pin-patch-{name}")),
            ],
        )
        .await;
        assert_eq!(status, 200, "{name} frozen admin update {revised}");
        assert_eq!(
            revised["summary"], "KEEP-ME-2",
            "{name} frozen admin update dropped summary"
        );
        let _ = child.kill();
        let _ = child.wait();
        site_rust::drop_database(&database_url)
            .await
            .expect("database teardown");
    }
}

fn derive_caps() -> Vec<&'static str> {
    vec![
        "page.read",
        "page.draft",
        "page.publish",
        "media.read",
        "media.upload",
        "media.archive",
        "media.derive",
    ]
}

async fn derive_fixtures(race: bool) -> Vec<(&'static str, Fixture)> {
    let rust = rust_fixture_opts("1.3.0", 0, demo_policy(), 0, race).await;
    let node = node_fixture_opts("1.3.0", false, Some(derive_caps()), 0, 0, race, false).await;
    vec![("rust", rust), ("node", node)]
}

async fn post_derivative(
    fx: &Fixture,
    id: &str,
    bytes: &[u8],
    preset: &str,
    crop: (i32, i32, i32, i32),
    idem: &str,
) -> (u16, Value) {
    let path = format!(
        "/v1/media/{id}/derivatives?preset={preset}&cx={}&cy={}&cw={}&ch={}&w=2&h=2",
        crop.0, crop.1, crop.2, crop.3
    );
    let stamp = now();
    let nonce = Uuid::new_v4().to_string();
    let mut headers = signed(
        &fx.key,
        "POST",
        &path,
        bytes,
        "demo-owner",
        "media.derive",
        &nonce,
        stamp,
        stamp + 60,
        &authority_of(fx.addr),
        idem,
    );
    for header in &mut headers {
        if header.0 == "content-type" {
            header.1 = "image/jpeg".into();
        }
    }
    let view: Vec<(&str, &str)> = headers
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let (status, value, _) = exchange(fx.addr, "POST", &path, bytes, &view).await;
    (status, value)
}

#[tokio::test]
async fn ua2b_p02_crop_and_full_frame_both_fixtures() {
    let bytes = synthetic_jpeg(21);
    let full = (0, 0, 1_000_000, 1_000_000);
    let half = (0, 0, 500_000, 1_000_000);
    for (name, fx) in derive_fixtures(false).await {
        let (status, media) =
            post_media(&fx, &bytes, "ua2b-up", "demo-owner", "media.upload").await;
        assert_eq!(status, 201, "{name} {media}");
        let id = media["id"].as_str().unwrap();
        let (status, derived) =
            post_derivative(&fx, id, &bytes, "content", full, "ua2b-full").await;
        assert_eq!(status, 201, "{name} {derived}");
        let (status, cropped) =
            post_derivative(&fx, id, &bytes, "content", half, "ua2b-half").await;
        assert_eq!(status, 201, "{name} {cropped}");
        assert_ne!(derived["id"], cropped["id"], "{name}");
        let get_path = format!("/v1/media/{id}/derivatives/content");
        let owned = signed_get(&fx, &get_path);
        let view: Vec<(&str, &str)> = owned
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let (got, _, body) = raw_get(fx.addr, &get_path, &view).await;
        assert_eq!(got, 200, "{name}");
        assert_eq!(body, bytes);
    }
}

fn signed_get(fx: &Fixture, path: &str) -> Vec<(String, String)> {
    let stamp = now();
    signed(
        &fx.key,
        "GET",
        path,
        b"",
        "demo-owner",
        "media.read",
        "ua2b-get",
        stamp,
        stamp + 60,
        &authority_of(fx.addr),
        "",
    )
}

#[tokio::test]
async fn ua2b_p03_same_key_returns_one_derivative() {
    let bytes = synthetic_jpeg(22);
    for (name, fx) in derive_fixtures(false).await {
        let (_, media) = post_media(&fx, &bytes, "ua2b-p03-up", "demo-owner", "media.upload").await;
        let id = media["id"].as_str().unwrap();
        let crop = (0, 0, 1_000_000, 1_000_000);
        let (first, a) = post_derivative(&fx, id, &bytes, "thumb", crop, "ua2b-p03").await;
        let (second, b) = post_derivative(&fx, id, &bytes, "thumb", crop, "ua2b-p03").await;
        assert_eq!(first, 201, "{name} {a}");
        assert_eq!(second, 201, "{name} {b}");
        assert_eq!(a["id"], b["id"], "{name}");
    }
}

#[tokio::test]
async fn ua2b_n01_derive_requires_capability_and_signature() {
    let bytes = synthetic_jpeg(23);
    for (name, fx) in derive_fixtures(false).await {
        let (_, media) = post_media(&fx, &bytes, "ua2b-n01-up", "demo-owner", "media.upload").await;
        let id = media["id"].as_str().unwrap();
        let path = format!(
            "/v1/media/{id}/derivatives?preset=thumb&cx=0&cy=0&cw=1000000&ch=1000000&w=2&h=2"
        );
        let (open, _, _) = exchange(
            fx.addr,
            "POST",
            &path,
            &bytes,
            &[("content-type", "image/jpeg")],
        )
        .await;
        assert_eq!(open, 401, "{name}");
        let (editor, _) = post_derivative_as(&fx, id, &bytes, "demo-editor").await;
        assert_eq!(editor, 403, "{name}");
        let stamp = now();
        let mut headers = signed(
            &fx.key,
            "POST",
            &path,
            &bytes,
            "demo-owner",
            "media.derive",
            "n01b",
            stamp,
            stamp + 60,
            &authority_of(fx.addr),
            "ua2b-n01b",
        );
        for header in &mut headers {
            if header.0 == "content-type" {
                header.1 = "image/jpeg".into();
            }
        }
        let view: Vec<(&str, &str)> = headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let mut tampered = bytes.clone();
        *tampered.last_mut().unwrap() ^= 0xff;
        let (status, _, _) = exchange(fx.addr, "POST", &path, &tampered, &view).await;
        assert_eq!(status, 401, "{name} tampered body");
    }
}

async fn post_derivative_as(fx: &Fixture, id: &str, bytes: &[u8], actor: &str) -> (u16, Value) {
    let path =
        format!("/v1/media/{id}/derivatives?preset=thumb&cx=0&cy=0&cw=1000000&ch=1000000&w=2&h=2");
    let stamp = now();
    let mut headers = signed(
        &fx.key,
        "POST",
        &path,
        bytes,
        actor,
        "media.derive",
        "n01",
        stamp,
        stamp + 60,
        &authority_of(fx.addr),
        "ua2b-n01",
    );
    for header in &mut headers {
        if header.0 == "content-type" {
            header.1 = "image/jpeg".into();
        }
    }
    let view: Vec<(&str, &str)> = headers
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let (status, value, _) = exchange(fx.addr, "POST", &path, bytes, &view).await;
    (status, value)
}

#[tokio::test]
async fn ua2b_n02_unknown_preset_and_bad_crop_store_nothing() {
    let bytes = synthetic_jpeg(24);
    for (name, fx) in derive_fixtures(false).await {
        let (_, media) = post_media(&fx, &bytes, "ua2b-n02-up", "demo-owner", "media.upload").await;
        let id = media["id"].as_str().unwrap();
        let (status, _) = post_derivative(
            &fx,
            id,
            &bytes,
            "poster",
            (0, 0, 1_000_000, 1_000_000),
            "ua2b-bad-preset",
        )
        .await;
        assert_eq!(status, 422, "{name}");
        let (status, _) = post_derivative(
            &fx,
            id,
            &bytes,
            "thumb",
            (0, 0, 0, 1_000_000),
            "ua2b-bad-crop",
        )
        .await;
        assert_eq!(status, 422, "{name}");
        let (status, listed) = authed(
            &fx,
            "GET",
            &format!("/v1/media/{id}/derivatives"),
            "",
            "demo-owner",
            "media.read",
            None,
        )
        .await;
        assert_eq!(status, 200, "{name}");
        assert!(
            listed["derivatives"].as_array().unwrap().is_empty(),
            "{name}"
        );
    }
}

#[tokio::test]
async fn ua2b_n02_signed_overflow_crop_is_422_and_stores_nothing() {
    let bytes = synthetic_jpeg(29);
    let rejected = [
        (1_000_000, 0, 2_147_483_647, 1, "overflow-x"),
        (0, 1_000_000, 1, 2_147_483_647, "overflow-y"),
        (1, 0, 2_147_483_647, 1_000_000, "overflow-x-from-one"),
        (0, 1, 1_000_000, 2_147_483_647, "overflow-y-from-one"),
        (1_000_000, 0, 1, 1_000_000, "edge-x"),
        (0, 1_000_000, 1_000_000, 1, "edge-y"),
        (0, 0, 0, 1_000_000, "zero-w"),
        (0, 0, 1_000_000, 0, "zero-h"),
        (-1, 0, 1, 1, "negative"),
        (0, 0, 1_000_001, 1, "above-million-w"),
        (500_000, 0, 500_001, 1, "sum-x"),
        (0, 500_000, 1, 500_001, "sum-y"),
    ];
    for (name, fx) in derive_fixtures(false).await {
        let (_, media) = post_media(&fx, &bytes, "ua2b-ov-up", "demo-owner", "media.upload").await;
        let id = media["id"].as_str().unwrap();
        for (index, (cx, cy, cw, ch, label)) in rejected.iter().enumerate() {
            let (status, body) = post_derivative(
                &fx,
                id,
                &bytes,
                "thumb",
                (*cx, *cy, *cw, *ch),
                &format!("ua2b-ov-{name}-{index}"),
            )
            .await;
            assert_eq!(status, 422, "{name} {label} {body}");
            assert_eq!(body["code"], "invalid_crop", "{name} {label}");
        }
        let huge =
            format!("/v1/media/{id}/derivatives?preset=thumb&cx=0&cy=0&cw=2147483648&ch=1&w=2&h=2");
        let (status, body) = post_derivative_path(&fx, &huge, &bytes, "ua2b-ov-huge").await;
        assert_eq!(status, 422, "{name} unparsed {body}");
        let (status, listed) = authed(
            &fx,
            "GET",
            &format!("/v1/media/{id}/derivatives"),
            "",
            "demo-owner",
            "media.read",
            None,
        )
        .await;
        assert_eq!(status, 200, "{name}");
        assert!(
            listed["derivatives"].as_array().unwrap().is_empty(),
            "{name} {listed}"
        );
        let (status, kept) = post_derivative(
            &fx,
            id,
            &bytes,
            "content",
            (0, 0, 1_000_000, 1_000_000),
            "ua2b-ov-full",
        )
        .await;
        assert_eq!(status, 201, "{name} {kept}");
        let (status, half) = post_derivative(
            &fx,
            id,
            &bytes,
            "content",
            (999_999, 999_999, 1, 1),
            "ua2b-ov-edge",
        )
        .await;
        assert_eq!(status, 201, "{name} {half}");
        assert_ne!(kept["id"], half["id"], "{name}");
    }
}

async fn post_derivative_path(fx: &Fixture, path: &str, bytes: &[u8], idem: &str) -> (u16, Value) {
    let stamp = now();
    let nonce = Uuid::new_v4().to_string();
    let mut headers = signed(
        &fx.key,
        "POST",
        path,
        bytes,
        "demo-owner",
        "media.derive",
        &nonce,
        stamp,
        stamp + 60,
        &authority_of(fx.addr),
        idem,
    );
    for header in &mut headers {
        if header.0 == "content-type" {
            header.1 = "image/jpeg".into();
        }
    }
    let view: Vec<(&str, &str)> = headers
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let (status, value, _) = exchange(fx.addr, "POST", path, bytes, &view).await;
    (status, value)
}

#[tokio::test]
async fn ua2b_n03_archived_media_is_not_derived() {
    let bytes = synthetic_jpeg(25);
    for (name, fx) in derive_fixtures(false).await {
        let (_, media) = post_media(&fx, &bytes, "ua2b-n03-up", "demo-owner", "media.upload").await;
        let id = media["id"].as_str().unwrap();
        let (status, _) = authed(
            &fx,
            "POST",
            &format!("/v1/media/{id}/archive"),
            "",
            "demo-owner",
            "media.archive",
            Some("ua2b-arch"),
        )
        .await;
        assert_eq!(status, 200, "{name}");
        let (status, problem) = post_derivative(
            &fx,
            id,
            &bytes,
            "thumb",
            (0, 0, 1_000_000, 1_000_000),
            "ua2b-late",
        )
        .await;
        assert_eq!(status, 409, "{name} {problem}");
        assert_eq!(problem["code"], "media_archived");
        let (got, _) = authed(
            &fx,
            "GET",
            &format!("/v1/media/{id}"),
            "",
            "demo-owner",
            "media.read",
            None,
        )
        .await;
        assert_eq!(got, 200, "{name} original stays readable");
    }
}

#[tokio::test]
async fn ua2b_n07_v12_fixture_has_no_derive() {
    for (name, fx) in [
        ("rust", rust_fixture("1.2.0").await),
        ("node", node_fixture("1.2.0").await),
    ] {
        let (status, manifest, _) = exchange(
            fx.addr,
            "GET",
            "/.well-known/admin-adapter?ua-protocol=1.3",
            b"",
            &[],
        )
        .await;
        assert_eq!(status, 200, "{name}");
        assert_eq!(manifest["protocol_version"], "1.2.0", "{name}");
        let caps = manifest["capabilities"].as_array().unwrap();
        assert!(caps.iter().all(|cap| cap != "media.derive"), "{name}");
        let (page_status, page) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &json!({"title":"T","slug":format!("keep-{name}"),"body":"b","summary":"KEEP-ME"})
                .to_string(),
            "demo-editor",
            "page.draft",
            Some(&format!("keep-{name}")),
        )
        .await;
        assert_eq!(page_status, 201, "{name} {page}");
        assert_eq!(page["summary"], "KEEP-ME", "{name}");
    }
}

#[tokio::test]
async fn ua2b_c01_parallel_same_key_one_derivative() {
    let bytes = synthetic_jpeg(26);
    for (name, fx) in derive_fixtures(false).await {
        let (_, media) = post_media(&fx, &bytes, "ua2b-c01-up", "demo-owner", "media.upload").await;
        let id = media["id"].as_str().unwrap().to_owned();
        let crop = (0, 0, 1_000_000, 1_000_000);
        let first = post_derivative(&fx, &id, &bytes, "full", crop, "ua2b-c01");
        let second = post_derivative(&fx, &id, &bytes, "full", crop, "ua2b-c01");
        let ((s1, a), (s2, b)) = tokio::join!(first, second);
        assert_eq!(s1, 201, "{name} {a}");
        assert_eq!(s2, 201, "{name} {b}");
        assert_eq!(a["id"], b["id"], "{name}");
    }
}

#[tokio::test]
async fn ua2b_c02_derive_races_archive_without_resurrection() {
    let bytes = synthetic_jpeg(27);
    for (name, fx) in derive_fixtures(true).await {
        let (_, media) = post_media(&fx, &bytes, "ua2b-c02-up", "demo-owner", "media.upload").await;
        let id = media["id"].as_str().unwrap().to_owned();
        let derive = post_derivative(
            &fx,
            &id,
            &bytes,
            "thumb",
            (0, 0, 1_000_000, 1_000_000),
            "ua2b-c02-d",
        );
        let archive_path = format!("/v1/media/{id}/archive");
        let archive = authed(
            &fx,
            "POST",
            &archive_path,
            "",
            "demo-owner",
            "media.archive",
            Some("ua2b-c02-a"),
        );
        let ((derive_status, _), (archive_status, _)) = tokio::join!(derive, archive);
        assert!(
            derive_status == 201 || derive_status == 409,
            "{name} {derive_status}"
        );
        assert_eq!(archive_status, 200, "{name}");
        let (_, listed) = authed(
            &fx,
            "GET",
            "/v1/media",
            "",
            "demo-owner",
            "media.read",
            None,
        )
        .await;
        assert!(
            listed["media"].as_array().unwrap().is_empty(),
            "{name} master stayed archived"
        );
        let (still, _) = authed(
            &fx,
            "GET",
            &format!("/v1/media/{id}"),
            "",
            "demo-owner",
            "media.read",
            None,
        )
        .await;
        assert_eq!(still, 200, "{name} archived bytes stay readable");
    }
}

#[tokio::test]
async fn ua2b_c03_two_presets_both_succeed() {
    let bytes = synthetic_jpeg(28);
    for (name, fx) in derive_fixtures(false).await {
        let (_, media) = post_media(&fx, &bytes, "ua2b-c03-up", "demo-owner", "media.upload").await;
        let id = media["id"].as_str().unwrap().to_owned();
        let crop = (0, 0, 1_000_000, 1_000_000);
        let thumb = post_derivative(&fx, &id, &bytes, "thumb", crop, "ua2b-c03-t");
        let full = post_derivative(&fx, &id, &bytes, "full", crop, "ua2b-c03-f");
        let ((t_status, t_body), (f_status, f_body)) = tokio::join!(thumb, full);
        assert_eq!(t_status, 201, "{name} {t_body}");
        assert_eq!(f_status, 201, "{name} {f_body}");
        assert_ne!(t_body["id"], f_body["id"], "{name}");
    }
}

#[tokio::test]
async fn ua2b_m02_pinned_ua2a_runtime_keeps_page_and_media_on_v13_fixture() {
    if !pinned_available(
        "1f9b2148484e2db801b8b34d435a06db2e0e9404",
        "ua2b_m02_pinned_ua2a_runtime_keeps_page_and_media_on_v13_fixture",
    ) {
        return;
    }
    let sha = "1f9b2148484e2db801b8b34d435a06db2e0e9404";
    for relative in [
        "crates/admin-bff/migrations/0001_init.sql",
        "crates/admin-bff/migrations/0002_media_upload.sql",
    ] {
        let frozen = git_show(sha, relative);
        let current = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(relative),
        )
        .unwrap();
        assert_eq!(frozen, current, "{relative} drifted from {sha}");
    }
    let missing = git_show_status(sha, "crates/admin-bff/migrations/0003_media_derive.sql");
    assert!(!missing, "0003 must not exist on frozen UA-2a");
    let (bin, sanitizer) = pinned_ua2a_bins();
    let bytes = synthetic_jpeg(31);
    for (name, fx) in [
        ("rust", rust_fixture("1.3.0").await),
        (
            "node",
            node_fixture_opts("1.3.0", false, Some(derive_caps()), 0, 0, false, false).await,
        ),
    ] {
        let (status, plain, _) =
            exchange(fx.addr, "GET", "/.well-known/admin-adapter", b"", &[]).await;
        assert_eq!(status, 200, "{name}");
        assert_eq!(plain["protocol_version"], "1.1.0", "{name} {plain}");
        assert!(plain["modules"]
            .as_array()
            .unwrap()
            .iter()
            .all(|module| module["id"] != "media"));
        let (_, v12, _) = exchange(
            fx.addr,
            "GET",
            "/.well-known/admin-adapter?ua-protocol=1.2",
            b"",
            &[],
        )
        .await;
        assert_eq!(v12["protocol_version"], "1.2.0", "{name} {v12}");
        assert!(
            v12["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .all(|cap| cap != "media.derive"),
            "{name}"
        );
        assert!(
            v12["modules"]
                .as_array()
                .unwrap()
                .iter()
                .any(|module| module["id"] == "media"),
            "{name}"
        );
        let (_, v13, _) = exchange(
            fx.addr,
            "GET",
            "/.well-known/admin-adapter?ua-protocol=1.3",
            b"",
            &[],
        )
        .await;
        assert_eq!(v13["protocol_version"], "1.3.0", "{name} {v13}");
        assert!(
            v13["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|cap| cap == "media.derive"),
            "{name}"
        );
        let database_url = ephemeral_database("ua2pin").await;
        let sink = std::env::temp_dir().join(format!("ua2a-pin-{}", Uuid::new_v4().simple()));
        let mut child = Command::new(&bin)
            .env("UA_PROFILE", "development")
            .env("UA_DEV_LOGIN", "1")
            .env("UA_FIXTURE_SOCKET", fx.addr.to_string())
            .env("UA_SIGNING_KEY_ID", "k")
            .env("UA_SIGNING_KEY", hex_key())
            .env("UA_DATABASE_URL", &database_url)
            .env("UA_BIND", "127.0.0.1:0")
            .env("UA_SHELL_ORIGIN", "https://staff.example")
            .env("UA_OTP_SINK", &sink)
            .env("UA_SANITIZER_BIN", &sanitizer)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let bff = read_listen_prefix(stdout, stderr, "ua-bff-listen ").await;
        let origin = "https://staff.example";
        let (status, _, _) = exchange(
            bff,
            "POST",
            "/api/dev/login/start",
            br#"{"actor":"demo-owner"}"#,
            &[("content-type", "application/json"), ("origin", origin)],
        )
        .await;
        assert_eq!(status, 202, "{name}");
        let code = read_sink_code(&sink);
        let (status, header, _) = exchange_headers(
            bff,
            "POST",
            "/api/dev/login",
            format!(r#"{{"actor":"demo-owner","code":"{code}"}}"#).as_bytes(),
            &[("content-type", "application/json"), ("origin", origin)],
        )
        .await;
        assert_eq!(status, 204, "{name} {header}");
        let cookie = header
            .lines()
            .find(|line| line.to_ascii_lowercase().starts_with("set-cookie:"))
            .unwrap()
            .split_once(':')
            .unwrap()
            .1
            .split(';')
            .next()
            .unwrap()
            .trim()
            .to_owned();
        let (status, session, _) =
            exchange(bff, "GET", "/api/session", b"", &[("cookie", &cookie)]).await;
        assert_eq!(status, 200, "{name} {session}");
        let csrf = session["csrf_token"].as_str().unwrap();
        let slug = format!("pin13-{name}");
        let (status, page, _) = exchange(
            bff,
            "POST",
            "/api/pages",
            format!(r#"{{"title":"T","slug":"{slug}","body":"b","summary":"KEEP-ME"}}"#).as_bytes(),
            &[
                ("content-type", "application/json"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", csrf),
                ("idempotency-key", &format!("pin13-{name}")),
            ],
        )
        .await;
        assert_eq!(status, 201, "{name} frozen page {page}");
        assert_eq!(page["summary"], "KEEP-ME", "{name}");
        let page_id = page["id"].as_str().unwrap();
        let (status, loaded, _) = exchange(
            bff,
            "GET",
            &format!("/api/pages/{page_id}"),
            b"",
            &[("cookie", &cookie)],
        )
        .await;
        assert_eq!(status, 200, "{name} {loaded}");
        assert_eq!(loaded["summary"], "KEEP-ME", "{name}");
        let (status, revised, _) = exchange(
            bff,
            "PATCH",
            &format!("/api/pages/{page_id}"),
            format!(r#"{{"title":"T","slug":"{slug}","body":"b","summary":"KEEP-ME-2","expected_revision":1}}"#).as_bytes(),
            &[
                ("content-type", "application/json"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", csrf),
                ("idempotency-key", &format!("pin13-patch-{name}")),
            ],
        )
        .await;
        assert_eq!(status, 200, "{name} {revised}");
        assert_eq!(revised["summary"], "KEEP-ME-2", "{name}");
        let (status, uploaded, _) = exchange(
            bff,
            "POST",
            "/api/media",
            &bytes,
            &[
                ("content-type", "image/jpeg"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", csrf),
                ("idempotency-key", &format!("pin13-media-{name}")),
            ],
        )
        .await;
        assert_eq!(status, 201, "{name} frozen upload {uploaded}");
        let media_id = uploaded["id"].as_str().unwrap();
        let (status, listed, _) =
            exchange(bff, "GET", "/api/media", b"", &[("cookie", &cookie)]).await;
        assert_eq!(status, 200, "{name} {listed}");
        assert!(
            listed["media"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["id"] == media_id),
            "{name}"
        );
        let (status, archived, _) = exchange(
            bff,
            "POST",
            &format!("/api/media/{media_id}/archive"),
            b"{}",
            &[
                ("content-type", "application/json"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", csrf),
                ("idempotency-key", &format!("pin13-arch-{name}")),
            ],
        )
        .await;
        assert_eq!(status, 200, "{name} frozen archive {archived}");
        let (status, after, _) =
            exchange(bff, "GET", "/api/media", b"", &[("cookie", &cookie)]).await;
        assert_eq!(status, 200, "{name}");
        assert!(
            after["media"]
                .as_array()
                .unwrap()
                .iter()
                .all(|item| item["id"] != media_id),
            "{name} {after}"
        );
        let _ = child.kill();
        let _ = child.wait();
        site_rust::drop_database(&database_url)
            .await
            .expect("database teardown");
    }
}

/// Mixed-version tests build an older commit from this repository's git history.
/// A clean export without that history skips them with an explicit reason.
fn pinned_available(sha: &str, test: &str) -> bool {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let present = Command::new("git")
        .args(["cat-file", "-e", &format!("{sha}^{{commit}}")])
        .current_dir(&repo)
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if !present && std::env::var("UA_REQUIRE_PINNED").ok().as_deref() != Some("1") {
        eprintln!("SKIP {test}: pinned commit {sha} is not in this git history");
        return false;
    }
    true
}

fn git_show(sha: &str, path: &str) -> Vec<u8> {
    assert!(git_show_status(sha, path), "missing {sha}:{path}");
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    Command::new("git")
        .args(["show", &format!("{sha}:{path}")])
        .current_dir(repo)
        .output()
        .unwrap()
        .stdout
}

fn git_show_status(sha: &str, path: &str) -> bool {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let commit = Command::new("git")
        .args(["cat-file", "-e", sha])
        .current_dir(&repo)
        .status()
        .unwrap();
    if !commit.success() {
        let fetched = Command::new("git")
            .args(["fetch", "--depth", "1", "origin", sha])
            .current_dir(&repo)
            .status()
            .unwrap();
        assert!(fetched.success(), "could not fetch {sha}");
    }
    Command::new("git")
        .args(["cat-file", "-e", &format!("{sha}:{path}")])
        .current_dir(repo)
        .status()
        .unwrap()
        .success()
}

fn pinned_ua2a_bins() -> (std::path::PathBuf, std::path::PathBuf) {
    pinned_runtime(
        "1f9b2148484e2db801b8b34d435a06db2e0e9404",
        "ua2a-src-1f9b214",
    )
}

fn pinned_ua2b_bins() -> (std::path::PathBuf, std::path::PathBuf) {
    pinned_runtime(
        "8b03252a6d693d11db62476fd85ec5afeb7ea550",
        "ua2b-src-8b03252",
    )
}

fn pinned_ua3a_bins() -> (std::path::PathBuf, std::path::PathBuf) {
    pinned_runtime(
        "b755a2d08d74780ce3720fc592b834419d09bf01",
        "ua3a-src-b755a2d",
    )
}

fn pinned_runtime(sha: &str, label: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let src = std::env::temp_dir().join(label);
    let target = src.join("target");
    let bin = target.join("debug/admin-bff");
    let sanitizer = target.join("debug/admin-media-sanitizer");
    let stamp = target.join("SOURCE");
    if bin.is_file()
        && sanitizer.is_file()
        && std::fs::read_to_string(&stamp).ok().as_deref() == Some(sha)
    {
        return (bin, sanitizer);
    }
    let _ = std::fs::remove_dir_all(&src);
    std::fs::create_dir_all(&src).unwrap();
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut unpacked = Command::new("git")
        .args(["archive", sha])
        .current_dir(&repo)
        .output()
        .unwrap();
    if !unpacked.status.success() {
        let fetched = Command::new("git")
            .args(["fetch", "--depth", "1", "origin", sha])
            .current_dir(&repo)
            .status()
            .unwrap();
        assert!(fetched.success(), "could not fetch pinned UA-2a {sha}");
        unpacked = Command::new("git")
            .args(["archive", sha])
            .current_dir(&repo)
            .output()
            .unwrap();
    }
    assert!(
        unpacked.status.success(),
        "{}",
        String::from_utf8_lossy(&unpacked.stderr)
    );
    let mut tar = Command::new("tar")
        .args(["-x", "-C"])
        .arg(&src)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    tar.stdin
        .take()
        .unwrap()
        .write_all(&unpacked.stdout)
        .unwrap();
    assert!(tar.wait().unwrap().success(), "tar unpack failed");
    let built = Command::new("cargo")
        .args([
            "build",
            "-p",
            "admin-bff",
            "--features",
            "dev-login,test-resolver",
            "--bin",
            "admin-bff",
            "--offline",
            "--manifest-path",
        ])
        .arg(src.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target)
        .env_remove("CARGO_TARGET_DIR")
        .status()
        .unwrap();
    assert!(built.success(), "pinned UA-2a admin failed to build");
    let sanitizer_built = Command::new("cargo")
        .args([
            "build",
            "-p",
            "admin-media-sanitizer",
            "--bin",
            "admin-media-sanitizer",
            "--offline",
            "--manifest-path",
        ])
        .arg(src.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target)
        .env_remove("CARGO_TARGET_DIR")
        .status()
        .unwrap();
    assert!(
        sanitizer_built.success(),
        "pinned UA-2a sanitizer failed to build"
    );
    std::fs::write(&stamp, sha).unwrap();
    (bin, sanitizer)
}

fn pinned_ua1_bff() -> std::path::PathBuf {
    let sha = "e87f5e8451c374216812edbab5cb2416c3639884";
    let target = std::env::temp_dir().join("ua1-target-e87f5e84");
    let bin = target.join("debug/admin-bff");
    let stamp = target.join("SOURCE");
    if bin.is_file() && std::fs::read_to_string(&stamp).ok().as_deref() == Some(sha) {
        return bin;
    }
    let src = std::env::temp_dir().join("ua1-src-e87f5e84");
    let _ = std::fs::remove_dir_all(&src);
    std::fs::create_dir_all(&src).unwrap();
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut unpacked = Command::new("git")
        .args(["archive", sha])
        .current_dir(&repo)
        .output()
        .unwrap();
    if !unpacked.status.success() {
        let fetched = Command::new("git")
            .args(["fetch", "--depth", "1", "origin", sha])
            .current_dir(&repo)
            .status()
            .unwrap();
        assert!(fetched.success(), "could not fetch pinned UA-1 {sha}");
        unpacked = Command::new("git")
            .args(["archive", sha])
            .current_dir(&repo)
            .output()
            .unwrap();
    }
    assert!(
        unpacked.status.success(),
        "{}",
        String::from_utf8_lossy(&unpacked.stderr)
    );
    let mut tar = Command::new("tar")
        .args(["-x", "-C"])
        .arg(&src)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    tar.stdin
        .take()
        .unwrap()
        .write_all(&unpacked.stdout)
        .unwrap();
    assert!(tar.wait().unwrap().success(), "tar unpack failed");
    let built = Command::new("cargo")
        .args([
            "build",
            "-p",
            "admin-bff",
            "--features",
            "dev-login,test-resolver",
            "--manifest-path",
        ])
        .arg(src.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target)
        .env_remove("CARGO_TARGET_DIR")
        .status()
        .unwrap();
    assert!(built.success(), "pinned UA-1 admin failed to build");
    std::fs::write(&stamp, sha).unwrap();
    bin
}

fn read_sink_code(path: &std::path::Path) -> String {
    for _ in 0..50 {
        if let Ok(text) = std::fs::read_to_string(path) {
            if let Some(code) = text.split_whitespace().nth(1) {
                if code.len() >= 32 {
                    return code.to_owned();
                }
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("otp sink was not written at {}", path.display());
}

async fn read_listen_prefix(
    stdout: std::process::ChildStdout,
    stderr: std::process::ChildStderr,
    prefix: &'static str,
) -> SocketAddr {
    use std::io::{BufRead, BufReader, Read};
    let err_task = tokio::task::spawn_blocking(move || {
        let mut text = String::new();
        let mut reader = stderr;
        let _ = reader.read_to_string(&mut text);
        text
    });
    let handle = tokio::task::spawn_blocking(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            let line = line.expect("stdout");
            if let Some(rest) = line.strip_prefix(prefix) {
                return Ok(rest.parse().expect("addr"));
            }
        }
        Err(format!("stdout ended without {prefix}"))
    });
    match tokio::time::timeout(Duration::from_secs(30), handle).await {
        Ok(Ok(Ok(addr))) => addr,
        other => {
            let stderr = err_task.await.unwrap_or_default();
            panic!("pinned admin did not listen ({other:?}). stderr:\n{stderr}");
        }
    }
}

async fn exchange_headers(
    addr: SocketAddr,
    method: &str,
    path: &str,
    body: &[u8],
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
    stream.write_all(body).await.unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf).to_string();
    let status = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    let raw = text.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
    (status, text, raw)
}

fn document_caps() -> Vec<&'static str> {
    vec![
        "page.read",
        "page.draft",
        "page.publish",
        "page.document",
        "media.read",
        "media.upload",
        "media.archive",
        "media.derive",
    ]
}

async fn document_fixtures(race: bool, page_race: bool) -> Vec<(&'static str, Fixture)> {
    let rust = if page_race {
        let database_url = ephemeral_database("ua").await;
        let running = spawn(FixtureConfig {
            database_url: database_url.clone(),
            keys: vec![key()],
            policy: demo_policy(),
            protocol: "1.4.0".into(),
            publish_barrier: 0,
            fail_reservations: 0,
            media_barrier: 0,
            race_barrier: false,
            page_race: true,
            rate_limit: 3,
            captcha: "disabled".into(),
            submit_barrier: 0,
            decide_race: false,
        })
        .await;
        let addr = running.base.trim_start_matches("http://").parse().unwrap();
        std::mem::forget(running);
        Fixture {
            addr,
            key: key(),
            database_url: Some(database_url),
            child: None,
            root: None,
        }
    } else {
        rust_fixture_opts("1.4.0", 0, demo_policy(), 0, race).await
    };
    vec![
        ("rust", rust),
        (
            "node",
            node_fixture_opts("1.4.0", false, Some(document_caps()), 0, 0, race, page_race).await,
        ),
    ]
}

fn doc_page(slug: &str, blocks: Value) -> String {
    json!({"title":"T","slug":slug,"body":"","document":{"schema":"document/v1","blocks":blocks}})
        .to_string()
}

fn text_blocks() -> Value {
    json!([
        {"type":"heading","level":2,"text":"Title <script>"},
        {"type":"paragraph","text":"Hello","marks":["bold"]},
        {"type":"quote","text":"Said"},
        {"type":"toc"},
        {"type":"video","provider":"youtube","id":"dQw4w9WgXcQ"},
        {"type":"video","provider":"vk","id":"-123_456"},
        {"type":"video","provider":"rutube","id":"0123456789abcdef0123456789abcdef"}
    ])
}

async fn seed_full_frame(fx: &Fixture, bytes: &[u8], label: &str) -> String {
    let (status, media) = post_media(
        fx,
        bytes,
        &format!("{label}-up"),
        "demo-owner",
        "media.upload",
    )
    .await;
    assert_eq!(status, 201, "{label} {media}");
    let id = media["id"].as_str().unwrap().to_owned();
    let sha = media["sha256"].as_str().unwrap();
    let width = media["width"].as_i64().unwrap();
    let height = media["height"].as_i64().unwrap();
    if let Some(url) = &fx.database_url {
        let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        let sql = format!("INSERT INTO media_derivatives (id, media_id, preset, cx, cy, cw, ch, sha256, mime, width, height, bytes) VALUES ('{label}', '{id}', 'content', 0, 0, 1000000, 1000000, '{sha}', 'image/jpeg', {width}, {height}, decode('{hex}','hex'))");
        let seeded = std::process::Command::new("psql")
            .arg(url)
            .arg("-v")
            .arg("ON_ERROR_STOP=1")
            .arg("-c")
            .arg(sql)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(seeded.success(), "{label}");
    } else {
        let dir = fx.root.as_ref().unwrap().join("media").join("derivatives");
        std::fs::create_dir_all(&dir).unwrap();
        let meta = json!({"id": label, "mediaId": id, "preset": "content", "cx": 0, "cy": 0, "cw": 1000000, "ch": 1000000, "sha256": sha, "mime": "image/jpeg", "width": width, "height": height});
        let stored = json!({"meta": meta, "bytes": base64_encode(bytes)});
        std::fs::write(
            dir.join(format!("{id}-content-0-0-1000000-1000000.json")),
            stored.to_string(),
        )
        .unwrap();
    }
    id
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 63) as usize] as char);
        out.push(TABLE[((triple >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

async fn full_frame(fx: &Fixture, bytes: &[u8], label: &str) -> String {
    let (status, media) = post_media(
        fx,
        bytes,
        &format!("{label}-up"),
        "demo-owner",
        "media.upload",
    )
    .await;
    assert_eq!(status, 201, "{label} {media}");
    let id = media["id"].as_str().unwrap().to_owned();
    let (status, derived) = post_derivative(
        fx,
        &id,
        bytes,
        "content",
        (0, 0, 1_000_000, 1_000_000),
        &format!("{label}-d"),
    )
    .await;
    assert_eq!(status, 201, "{label} {derived}");
    id
}

#[tokio::test]
async fn ua3_p01_round_trip_and_p02_render_both_fixtures() {
    for (name, fx) in document_fixtures(false, false).await {
        let body = doc_page(&format!("doc-{name}"), text_blocks());
        let (status, created) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &body,
            "demo-owner",
            "page.document",
            Some(&format!("doc-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name} {created}");
        let id = created["id"].as_str().unwrap();
        assert_eq!(
            created["document"]["blocks"][0]["text"], "Title <script>",
            "{name}"
        );
        let (status, loaded) = authed(
            &fx,
            "GET",
            &format!("/v1/pages/{id}"),
            "",
            "demo-owner",
            "page.read",
            None,
        )
        .await;
        assert_eq!(status, 200, "{name} {loaded}");
        assert_eq!(loaded["document"], created["document"], "{name}");
        let stamp = now();
        let owned = signed(
            &fx.key,
            "POST",
            "/v1/pages/validate",
            body.as_bytes(),
            "demo-owner",
            "page.document",
            &Uuid::new_v4().to_string(),
            stamp,
            stamp + 60,
            &authority_of(fx.addr),
            "ua3-validate",
        );
        let view: Vec<(&str, &str)> = owned
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let (status, header, raw) = exchange_headers(
            fx.addr,
            "POST",
            "/v1/pages/validate",
            body.as_bytes(),
            &view,
        )
        .await;
        assert_eq!(status, 200, "{name} {raw}");
        let rendered: Value = serde_json::from_str(&raw).unwrap();
        assert!(
            rendered["rendered_html"]
                .as_str()
                .unwrap()
                .contains("<h2 id=\"h-0\">"),
            "{name}"
        );
        assert!(
            rendered["rendered_html"]
                .as_str()
                .unwrap()
                .contains("href=\"#h-0\""),
            "{name}"
        );
        assert!(
            rendered["rendered_html"]
                .as_str()
                .unwrap()
                .contains("&lt;script&gt;"),
            "{name}"
        );
        assert!(
            !rendered["rendered_html"]
                .as_str()
                .unwrap()
                .contains("<script"),
            "{name}"
        );
        let html = rendered["rendered_html"].as_str().unwrap();
        let csp = header.to_ascii_lowercase();
        assert!(
            csp.contains(
                "frame-src https://www.youtube-nocookie.com https://vk.com https://rutube.ru"
            ),
            "{name} {csp}"
        );
        assert!(
            html.contains("https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ"),
            "{name}"
        );
        assert!(
            html.contains("https://vk.com/video_ext.php?oid=-123&id=456"),
            "{name}"
        );
        assert!(
            html.contains("https://rutube.ru/play/embed/0123456789abcdef0123456789abcdef"),
            "{name}"
        );
        assert!(
            rendered["rendered_html"]
                .as_str()
                .unwrap()
                .contains("video_ext.php?oid=-123&id=456"),
            "{name}"
        );
    }
}

#[tokio::test]
async fn ua3_n01_n02_n07_rejected_documents_are_not_stored() {
    for (name, fx) in document_fixtures(false, false).await {
        let bad = json!({"title":"T","slug":format!("bad-{name}"),"body":"","document":{"schema":"document/v1","blocks":[{"type":"html","text":"<script>"}]}}).to_string();
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &bad,
            "demo-owner",
            "page.document",
            Some(&format!("bad-{name}")),
        )
        .await;
        assert_eq!(status, 422, "{name} {problem}");
        assert_eq!(problem["code"], "unknown_block");
        let mark = json!({"title":"T","slug":format!("mark-{name}"),"body":"","document":{"schema":"document/v1","blocks":[{"type":"paragraph","text":"a","marks":["font"]}]}}).to_string();
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &mark,
            "demo-owner",
            "page.document",
            Some(&format!("mark-{name}")),
        )
        .await;
        assert_eq!(status, 422, "{name} {problem}");
        assert_eq!(problem["code"], "invalid_mark");
        let url = json!({"title":"T","slug":format!("url-{name}"),"body":"","document":{"schema":"document/v1","blocks":[{"type":"video","provider":"youtube","id":"javascript:alert(1)"}]}}).to_string();
        let (status, _) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &url,
            "demo-owner",
            "page.document",
            Some(&format!("url-{name}")),
        )
        .await;
        assert_eq!(status, 422, "{name}");
        let width = json!({"title":"T","slug":format!("wide-{name}"),"body":"","document":{"schema":"document/v1","blocks":[{"type":"image","media_id":"abc","preset":"content","layout":"float","width_pct":33}]}}).to_string();
        let (status, _) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &width,
            "demo-owner",
            "page.document",
            Some(&format!("wide-{name}")),
        )
        .await;
        assert_eq!(status, 422, "{name}");
        let (status, listed) =
            authed(&fx, "GET", "/v1/pages", "", "demo-owner", "page.read", None).await;
        assert_eq!(status, 200, "{name}");
        assert!(
            listed["pages"].as_array().unwrap().is_empty(),
            "{name} {listed}"
        );
    }
}

#[tokio::test]
async fn ua3_p04_draft_and_published_refs_block_archive() {
    let bytes = synthetic_jpeg(41);
    for (name, fx) in document_fixtures(false, false).await {
        let media_id = full_frame(&fx, &bytes, &format!("p04-{name}")).await;
        let blocks = json!([{"type":"image","media_id":media_id,"preset":"content","layout":"center","width_pct":50}]);
        let (status, created) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &doc_page(&format!("use-{name}"), blocks),
            "demo-owner",
            "page.document",
            Some(&format!("use-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name} {created}");
        let id = created["id"].as_str().unwrap();
        let (status, problem) = authed(
            &fx,
            "POST",
            &format!("/v1/media/{media_id}/archive"),
            "{}",
            "demo-owner",
            "media.archive",
            Some(&format!("arch-{name}")),
        )
        .await;
        assert_eq!(status, 409, "{name} {problem}");
        assert_eq!(problem["code"], "media_in_use");
        let (status, published) = authed(
            &fx,
            "POST",
            &format!("/v1/pages/{id}/publish"),
            &json!({"expected_revision":1}).to_string(),
            "demo-owner",
            "page.publish",
            Some(&format!("pub-{name}")),
        )
        .await;
        assert_eq!(status, 200, "{name} {published}");
        let cleared = doc_page(
            &format!("use-{name}"),
            json!([{"type":"paragraph","text":"gone","marks":[]}]),
        );
        let update = json!({"title":"T","slug":format!("use-{name}"),"body":"","expected_revision":2,"document":{"schema":"document/v1","blocks":[{"type":"paragraph","text":"gone","marks":[]}]}}).to_string();
        let _ = cleared;
        let (status, drafted) = authed(
            &fx,
            "PATCH",
            &format!("/v1/pages/{id}"),
            &update,
            "demo-owner",
            "page.document",
            Some(&format!("unlink-{name}")),
        )
        .await;
        assert_eq!(status, 200, "{name} {drafted}");
        assert_eq!(drafted["status"], "published", "{name}");
        let (status, problem) = authed(
            &fx,
            "POST",
            &format!("/v1/media/{media_id}/archive"),
            "{}",
            "demo-owner",
            "media.archive",
            Some(&format!("arch2-{name}")),
        )
        .await;
        assert_eq!(status, 409, "{name} published ref remains {problem}");
        let (status, republished) = authed(
            &fx,
            "POST",
            &format!("/v1/pages/{id}/publish"),
            &json!({"expected_revision":3}).to_string(),
            "demo-owner",
            "page.publish",
            Some(&format!("pub2-{name}")),
        )
        .await;
        assert_eq!(status, 200, "{name} {republished}");
        let (status, archived) = authed(
            &fx,
            "POST",
            &format!("/v1/media/{media_id}/archive"),
            "{}",
            "demo-owner",
            "media.archive",
            Some(&format!("arch3-{name}")),
        )
        .await;
        assert_eq!(status, 200, "{name} {archived}");
    }
}

#[tokio::test]
async fn ua3_n03_missing_derivative_is_rejected() {
    let bytes = synthetic_jpeg(42);
    for (name, fx) in document_fixtures(false, false).await {
        let (status, media) = post_media(
            &fx,
            &bytes,
            &format!("n03-{name}"),
            "demo-owner",
            "media.upload",
        )
        .await;
        assert_eq!(status, 201, "{name}");
        let media_id = media["id"].as_str().unwrap();
        let blocks = json!([{"type":"image","media_id":media_id,"preset":"content","layout":"full","width_pct":100}]);
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &doc_page(&format!("miss-{name}"), blocks),
            "demo-owner",
            "page.document",
            Some(&format!("miss-{name}")),
        )
        .await;
        assert_eq!(status, 422, "{name} {problem}");
        assert_eq!(problem["code"], "invalid_media_ref");
    }
}

#[tokio::test]
async fn ua3_n04_viewer_and_unsigned_cannot_write_document() {
    for (name, fx) in document_fixtures(false, false).await {
        let body = doc_page(
            &format!("deny-{name}"),
            json!([{"type":"paragraph","text":"a","marks":[]}]),
        );
        let (status, _) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &body,
            "demo-viewer",
            "page.document",
            Some(&format!("deny-{name}")),
        )
        .await;
        assert_eq!(status, 403, "{name}");
        let (status, _, _) = exchange(
            fx.addr,
            "POST",
            "/v1/pages",
            body.as_bytes(),
            &[("content-type", "application/json")],
        )
        .await;
        assert_eq!(status, 401, "{name}");
        let stamp = now();
        let mut tampered = body.as_bytes().to_vec();
        *tampered.last_mut().unwrap() ^= 0xff;
        let owned = signed(
            &fx.key,
            "POST",
            "/v1/pages",
            body.as_bytes(),
            "demo-owner",
            "page.document",
            &Uuid::new_v4().to_string(),
            stamp,
            stamp + 60,
            &authority_of(fx.addr),
            &format!("tamper-{name}"),
        );
        let view: Vec<(&str, &str)> = owned
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let (status, _, _) = exchange(fx.addr, "POST", "/v1/pages", &tampered, &view).await;
        assert_eq!(status, 401, "{name} tampered document");
    }
}

#[tokio::test]
async fn ua3_n05_v13_fixture_rejects_document_and_keeps_summary() {
    for (name, fx) in [
        ("rust", rust_fixture("1.3.0").await),
        (
            "node",
            node_fixture_opts("1.3.0", false, Some(document_caps()), 0, 0, false, false).await,
        ),
    ] {
        let (status, manifest, _) = exchange(
            fx.addr,
            "GET",
            "/.well-known/admin-adapter?ua-protocol=1.4",
            b"",
            &[],
        )
        .await;
        assert_eq!(status, 200, "{name}");
        assert_eq!(manifest["protocol_version"], "1.3.0", "{name}");
        assert!(
            manifest["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .all(|cap| cap != "page.document"),
            "{name}"
        );
        let body = doc_page(
            &format!("old-{name}"),
            json!([{"type":"paragraph","text":"a","marks":[]}]),
        );
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &body,
            "demo-owner",
            "page.document",
            Some(&format!("old-{name}")),
        )
        .await;
        assert_eq!(status, 409, "{name} {problem}");
        assert_eq!(problem["code"], "incompatible_adapter");
        let (status, page) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &json!({"title":"T","slug":format!("sum-{name}"),"body":"b","summary":"KEEP-ME"})
                .to_string(),
            "demo-editor",
            "page.draft",
            Some(&format!("sum-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name} {page}");
        assert_eq!(page["summary"], "KEEP-ME", "{name}");
    }
}

#[tokio::test]
async fn ua3_n06_unknown_stored_block_is_not_dropped() {
    for (name, fx) in document_fixtures(false, false).await {
        let body = doc_page(
            &format!("oldjson-{name}"),
            json!([{"type":"paragraph","text":"a","marks":[]}]),
        );
        let (status, created) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &body,
            "demo-owner",
            "page.document",
            Some(&format!("oldjson-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name} {created}");
        let id = created["id"].as_str().unwrap();
        corrupt_document(&fx, id);
        let (status, problem) = authed(
            &fx,
            "GET",
            &format!("/v1/pages/{id}"),
            "",
            "demo-owner",
            "page.read",
            None,
        )
        .await;
        assert_eq!(status, 422, "{name} {problem}");
        assert_eq!(problem["code"], "unknown_block");
    }
}

fn corrupt_document(fx: &Fixture, id: &str) {
    let replacement = r#"{"schema":"document/v1","blocks":[{"type":"html","text":"x"}]}"#;
    if let Some(url) = &fx.database_url {
        let sql =
            format!("UPDATE pages SET body_document = '{replacement}'::jsonb WHERE id = '{id}'");
        let status = std::process::Command::new("psql")
            .arg(url)
            .arg("-v")
            .arg("ON_ERROR_STOP=1")
            .arg("-c")
            .arg(sql)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "psql");
    } else {
        let path = fx
            .root
            .as_ref()
            .unwrap()
            .join("content")
            .join(format!("{id}.json"));
        let mut page: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        page["document"] = serde_json::from_str(replacement).unwrap();
        std::fs::write(path, page.to_string()).unwrap();
    }
}

#[tokio::test]
async fn ua3_c01_second_publish_conflicts() {
    for (name, fx) in document_fixtures(false, false).await {
        let body = doc_page(
            &format!("cas-{name}"),
            json!([{"type":"paragraph","text":"a","marks":[]}]),
        );
        let (_, created) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &body,
            "demo-owner",
            "page.document",
            Some(&format!("cas-{name}")),
        )
        .await;
        let id = created["id"].as_str().unwrap();
        let publish = json!({"expected_revision":1}).to_string();
        let publish_path = format!("/v1/pages/{id}/publish");
        let first_key = format!("cas-a-{name}");
        let second_key = format!("cas-b-{name}");
        let first = authed(
            &fx,
            "POST",
            &publish_path,
            &publish,
            "demo-owner",
            "page.publish",
            Some(&first_key),
        );
        let second = authed(
            &fx,
            "POST",
            &publish_path,
            &publish,
            "demo-owner",
            "page.publish",
            Some(&second_key),
        );
        let ((s1, _), (s2, _)) = tokio::join!(first, second);
        let mut statuses = [s1, s2];
        statuses.sort_unstable();
        assert_eq!(statuses, [200, 409], "{name}");
    }
}

#[tokio::test]
async fn ua3_c02_archive_races_publish() {
    let bytes = synthetic_jpeg(43);
    for (name, fx) in document_fixtures(true, false).await {
        let media_id = seed_full_frame(&fx, &bytes, &format!("c02-{name}")).await;
        let blocks = json!([{"type":"image","media_id":media_id,"preset":"content","layout":"left","width_pct":25}]);
        let (_, created) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &doc_page(&format!("race-{name}"), blocks),
            "demo-owner",
            "page.document",
            Some(&format!("race-{name}")),
        )
        .await;
        let id = created["id"].as_str().unwrap().to_owned();
        let publish_body = json!({"expected_revision":1}).to_string();
        let publish_path = format!("/v1/pages/{id}/publish");
        let archive_path = format!("/v1/media/{media_id}/archive");
        let publish_key = format!("race-p-{name}");
        let archive_key = format!("race-a-{name}");
        let publish = authed(
            &fx,
            "POST",
            &publish_path,
            &publish_body,
            "demo-owner",
            "page.publish",
            Some(&publish_key),
        );
        let archive = authed(
            &fx,
            "POST",
            &archive_path,
            "{}",
            "demo-owner",
            "media.archive",
            Some(&archive_key),
        );
        let ((publish_status, _), (archive_status, _)) = tokio::join!(publish, archive);
        assert!(
            publish_status == 200 || publish_status == 422 || publish_status == 409,
            "{name} {publish_status}"
        );
        assert!(
            archive_status == 200 || archive_status == 409,
            "{name} {archive_status}"
        );
        let (page_status, page) = authed(
            &fx,
            "GET",
            &format!("/v1/pages/{id}"),
            "",
            "demo-owner",
            "page.read",
            None,
        )
        .await;
        assert_eq!(page_status, 200, "{name} {page}");
        let (_, listed) = authed(
            &fx,
            "GET",
            "/v1/media",
            "",
            "demo-owner",
            "media.read",
            None,
        )
        .await;
        let live = listed["media"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["id"] == media_id);
        if page["status"] == "published" && page["document"]["blocks"][0]["type"] == "image" {
            assert!(live, "{name} published image must stay stored");
        }
    }
}

#[tokio::test]
async fn ua3_c03_same_key_replays_one_revision() {
    for (name, fx) in document_fixtures(false, false).await {
        let body = doc_page(
            &format!("idem-{name}"),
            json!([{"type":"paragraph","text":"a","marks":[]}]),
        );
        let (first, a) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &body,
            "demo-owner",
            "page.document",
            Some("ua3-c03"),
        )
        .await;
        let (second, b) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &body,
            "demo-owner",
            "page.document",
            Some("ua3-c03"),
        )
        .await;
        assert_eq!(first, 201, "{name} {a}");
        assert_eq!(second, 201, "{name} {b}");
        assert_eq!(a["revision"], b["revision"], "{name}");
        assert_eq!(a["document"], b["document"], "{name}");
        let changed = doc_page(
            &format!("idem-{name}-2"),
            json!([{"type":"paragraph","text":"b","marks":[]}]),
        );
        let (status, _) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &changed,
            "demo-owner",
            "page.document",
            Some("ua3-c03"),
        )
        .await;
        assert_eq!(status, 409, "{name}");
        let id = a["id"].as_str().unwrap();
        let revision = a["revision"].as_i64().unwrap();
        let update = json!({"title":"T","slug":format!("idem-{name}"),"body":"","expected_revision":revision,"document":{"schema":"document/v1","blocks":[{"type":"paragraph","text":"a","marks":[]}]}}).to_string();
        let (u1, updated) = authed(
            &fx,
            "PATCH",
            &format!("/v1/pages/{id}"),
            &update,
            "demo-owner",
            "page.document",
            Some(&format!("ua3-c03-upd-{name}")),
        )
        .await;
        let (u2, replayed) = authed(
            &fx,
            "PATCH",
            &format!("/v1/pages/{id}"),
            &update,
            "demo-owner",
            "page.document",
            Some(&format!("ua3-c03-upd-{name}")),
        )
        .await;
        assert_eq!(u1, 200, "{name} {updated}");
        assert_eq!(u2, 200, "{name} {replayed}");
        assert_eq!(updated["revision"], replayed["revision"], "{name}");
        let other = json!({"title":"T","slug":format!("idem-{name}"),"body":"","expected_revision":revision,"document":{"schema":"document/v1","blocks":[{"type":"paragraph","text":"other","marks":[]}]}}).to_string();
        let (mismatch, _) = authed(
            &fx,
            "PATCH",
            &format!("/v1/pages/{id}"),
            &other,
            "demo-owner",
            "page.document",
            Some(&format!("ua3-c03-upd-{name}")),
        )
        .await;
        assert_eq!(mismatch, 409, "{name}");
        let publish =
            json!({"expected_revision": updated["revision"].as_i64().unwrap()}).to_string();
        let (p1, published) = authed(
            &fx,
            "POST",
            &format!("/v1/pages/{id}/publish"),
            &publish,
            "demo-owner",
            "page.publish",
            Some(&format!("ua3-c03-pub-{name}")),
        )
        .await;
        let (p2, published_again) = authed(
            &fx,
            "POST",
            &format!("/v1/pages/{id}/publish"),
            &publish,
            "demo-owner",
            "page.publish",
            Some(&format!("ua3-c03-pub-{name}")),
        )
        .await;
        assert_eq!(p1, 200, "{name} {published}");
        assert_eq!(p2, 200, "{name} {published_again}");
        assert_eq!(published["revision"], published_again["revision"], "{name}");
        let changed_publish = json!({"expected_revision": revision}).to_string();
        let (pm, _) = authed(
            &fx,
            "POST",
            &format!("/v1/pages/{id}/publish"),
            &changed_publish,
            "demo-owner",
            "page.publish",
            Some(&format!("ua3-c03-pub-{name}")),
        )
        .await;
        assert_eq!(pm, 409, "{name}");
    }
}

#[tokio::test]
async fn ua3_revision_cas_is_exclusive_on_both_fixtures() {
    for (name, fx) in document_fixtures(false, true).await {
        let (_, created) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &doc_page(
                &format!("cas-patch-{name}"),
                json!([{"type":"paragraph","text":"base","marks":[]}]),
            ),
            "demo-owner",
            "page.document",
            Some(&format!("cas-seed-{name}")),
        )
        .await;
        let id = created["id"].as_str().unwrap().to_owned();
        let left_body = json!({"title":"T","slug":format!("cas-patch-{name}"),"body":"","expected_revision":1,"document":{"schema":"document/v1","blocks":[{"type":"paragraph","text":"AAA","marks":[]}]}}).to_string();
        let right_body = json!({"title":"T","slug":format!("cas-patch-{name}"),"body":"","expected_revision":1,"document":{"schema":"document/v1","blocks":[{"type":"paragraph","text":"BBB","marks":[]}]}}).to_string();
        let left_key = format!("cas-left-{name}");
        let right_key = format!("cas-right-{name}");
        let path = format!("/v1/pages/{id}");
        let left = authed(
            &fx,
            "PATCH",
            &path,
            &left_body,
            "demo-owner",
            "page.document",
            Some(&left_key),
        );
        let right = authed(
            &fx,
            "PATCH",
            &path,
            &right_body,
            "demo-owner",
            "page.document",
            Some(&right_key),
        );
        let ((s1, a), (s2, b)) = tokio::join!(left, right);
        let mut outcomes = [(s1, a), (s2, b)];
        outcomes.sort_by_key(|(status, _)| *status);
        assert_eq!(outcomes[0].0, 200, "{name} {:?}", outcomes);
        assert_eq!(outcomes[1].0, 409, "{name} {:?}", outcomes);
        let (_, got) = authed(&fx, "GET", &path, "", "demo-owner", "page.read", None).await;
        assert_eq!(
            got["document"], outcomes[0].1["document"],
            "{name} stored the winner"
        );
        assert_eq!(got["revision"], outcomes[0].1["revision"], "{name}");

        let (_, second) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &doc_page(
                &format!("cas-pub-{name}"),
                json!([{"type":"paragraph","text":"base","marks":[]}]),
            ),
            "demo-owner",
            "page.document",
            Some(&format!("cas-pub-seed-{name}")),
        )
        .await;
        let id2 = second["id"].as_str().unwrap().to_owned();
        let patch_body = json!({"title":"T","slug":format!("cas-pub-{name}"),"body":"","expected_revision":1,"document":{"schema":"document/v1","blocks":[{"type":"paragraph","text":"CHANGED","marks":[]}]}}).to_string();
        let publish_body = json!({"expected_revision":1}).to_string();
        let patch_path = format!("/v1/pages/{id2}");
        let publish_path = format!("/v1/pages/{id2}/publish");
        let patch_key = format!("cas-pub-patch-{name}");
        let publish_key = format!("cas-pub-pub-{name}");
        let patch = authed(
            &fx,
            "PATCH",
            &patch_path,
            &patch_body,
            "demo-owner",
            "page.document",
            Some(&patch_key),
        );
        let publish = authed(
            &fx,
            "POST",
            &publish_path,
            &publish_body,
            "demo-owner",
            "page.publish",
            Some(&publish_key),
        );
        let ((ps, patch_body_out), (us, publish_body_out)) = tokio::join!(patch, publish);
        let winner = if ps == 200 {
            patch_body_out
        } else {
            publish_body_out
        };
        let loser = if ps == 200 { us } else { ps };
        assert_eq!(
            if ps == 200 { ps } else { us },
            200,
            "{name} patch {ps} publish {us}"
        );
        assert_eq!(loser, 409, "{name} patch {ps} publish {us}");
        let (_, final_page) =
            authed(&fx, "GET", &patch_path, "", "demo-owner", "page.read", None).await;
        assert_eq!(final_page["status"], winner["status"], "{name}");
        assert_eq!(
            final_page["document"]["blocks"][0]["text"], winner["document"]["blocks"][0]["text"],
            "{name}"
        );
        assert_eq!(final_page["revision"], winner["revision"], "{name}");
    }
}

#[tokio::test]
async fn ua3_p06_document_mutations_are_audited() {
    for (name, fx) in document_fixtures(false, false).await {
        let (_, created) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &doc_page(
                &format!("aud-{name}"),
                json!([{"type":"paragraph","text":"a","marks":[]}]),
            ),
            "demo-owner",
            "page.document",
            Some(&format!("aud-c-{name}")),
        )
        .await;
        let id = created["id"].as_str().unwrap();
        let update = json!({"title":"T","slug":format!("aud-{name}"),"body":"","expected_revision":1,"document":{"schema":"document/v1","blocks":[{"type":"paragraph","text":"b","marks":[]}]}}).to_string();
        let (status, _) = authed(
            &fx,
            "PATCH",
            &format!("/v1/pages/{id}"),
            &update,
            "demo-owner",
            "page.document",
            Some(&format!("aud-u-{name}")),
        )
        .await;
        assert_eq!(status, 200, "{name}");
        let (status, _) = authed(
            &fx,
            "POST",
            &format!("/v1/pages/{id}/publish"),
            &json!({"expected_revision":2}).to_string(),
            "demo-owner",
            "page.publish",
            Some(&format!("aud-p-{name}")),
        )
        .await;
        assert_eq!(status, 200, "{name}");
        let bad = json!({"title":"T","slug":format!("aud-bad-{name}"),"body":"","document":{"schema":"document/v1","blocks":[{"type":"html","text":"x"}]}}).to_string();
        let (status, _) = authed(
            &fx,
            "POST",
            "/v1/pages/validate",
            &bad,
            "demo-owner",
            "page.document",
            None,
        )
        .await;
        assert_eq!(status, 422, "{name}");
        let (_, audit) = authed(&fx, "GET", "/v1/audit", "", "demo-owner", "page.read", None).await;
        let results: Vec<_> = audit["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| event["result"].as_str().unwrap_or(""))
            .collect();
        assert!(results.contains(&"created"), "{name} {results:?}");
        assert!(results.contains(&"updated"), "{name} {results:?}");
        assert!(results.contains(&"published"), "{name} {results:?}");
        assert!(results.contains(&"unknown_block"), "{name} {results:?}");
    }
}

#[tokio::test]
async fn ua3_m02_pinned_ua2b_runtime_keeps_page_and_media_on_v14_fixture() {
    if !pinned_available(
        "8b03252a6d693d11db62476fd85ec5afeb7ea550",
        "ua3_m02_pinned_ua2b_runtime_keeps_page_and_media_on_v14_fixture",
    ) {
        return;
    }
    let sha = "8b03252a6d693d11db62476fd85ec5afeb7ea550";
    for relative in [
        "crates/admin-bff/migrations/0001_init.sql",
        "crates/admin-bff/migrations/0002_media_upload.sql",
        "crates/admin-bff/migrations/0003_media_derive.sql",
    ] {
        let frozen = git_show(sha, relative);
        let current = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(relative),
        )
        .unwrap();
        assert_eq!(frozen, current, "{relative}");
    }
    assert!(!git_show_status(
        sha,
        "crates/admin-bff/migrations/0004_document_check.sql"
    ));
    let (bin, sanitizer) = pinned_ua2b_bins();
    let bytes = synthetic_jpeg(44);
    for (name, fx) in document_fixtures(false, false).await {
        let (_, plain, _) = exchange(fx.addr, "GET", "/.well-known/admin-adapter", b"", &[]).await;
        assert_eq!(plain["protocol_version"], "1.1.0", "{name}");
        let (_, v12, _) = exchange(
            fx.addr,
            "GET",
            "/.well-known/admin-adapter?ua-protocol=1.2",
            b"",
            &[],
        )
        .await;
        assert_eq!(v12["protocol_version"], "1.2.0", "{name}");
        assert!(
            v12["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .all(|cap| cap != "media.derive"),
            "{name}"
        );
        let (_, v13, _) = exchange(
            fx.addr,
            "GET",
            "/.well-known/admin-adapter?ua-protocol=1.3",
            b"",
            &[],
        )
        .await;
        assert_eq!(v13["protocol_version"], "1.3.0", "{name}");
        assert!(
            v13["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .all(|cap| cap != "page.document"),
            "{name}"
        );
        assert!(
            v13["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|cap| cap == "media.derive"),
            "{name}"
        );
        assert!(
            v13["optional_capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|cap| cap == "page.export"),
            "{name} 1.3 keeps page.export"
        );
        let (_, v14, _) = exchange(
            fx.addr,
            "GET",
            "/.well-known/admin-adapter?ua-protocol=1.4",
            b"",
            &[],
        )
        .await;
        assert_eq!(v14["protocol_version"], "1.4.0", "{name}");
        assert!(
            v14["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|cap| cap == "page.document"),
            "{name}"
        );
        let database_url = ephemeral_database("ua3pin").await;
        let sink = std::env::temp_dir().join(format!("ua2b-pin-{}", Uuid::new_v4().simple()));
        let mut child = Command::new(&bin)
            .env("UA_PROFILE", "development")
            .env("UA_DEV_LOGIN", "1")
            .env("UA_FIXTURE_SOCKET", fx.addr.to_string())
            .env("UA_SIGNING_KEY_ID", "k")
            .env("UA_SIGNING_KEY", hex_key())
            .env("UA_DATABASE_URL", &database_url)
            .env("UA_BIND", "127.0.0.1:0")
            .env("UA_SHELL_ORIGIN", "https://staff.example")
            .env("UA_OTP_SINK", &sink)
            .env("UA_SANITIZER_BIN", &sanitizer)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let bff = read_listen_prefix(stdout, stderr, "ua-bff-listen ").await;
        let origin = "https://staff.example";
        let (status, _, _) = exchange(
            bff,
            "POST",
            "/api/dev/login/start",
            br#"{"actor":"demo-owner"}"#,
            &[("content-type", "application/json"), ("origin", origin)],
        )
        .await;
        assert_eq!(status, 202, "{name}");
        let code = read_sink_code(&sink);
        let (status, header, _) = exchange_headers(
            bff,
            "POST",
            "/api/dev/login",
            format!(r#"{{"actor":"demo-owner","code":"{code}"}}"#).as_bytes(),
            &[("content-type", "application/json"), ("origin", origin)],
        )
        .await;
        assert_eq!(status, 204, "{name}");
        let cookie = header
            .lines()
            .find(|line| line.to_ascii_lowercase().starts_with("set-cookie:"))
            .unwrap()
            .split_once(':')
            .unwrap()
            .1
            .split(';')
            .next()
            .unwrap()
            .trim()
            .to_owned();
        let (status, session, _) =
            exchange(bff, "GET", "/api/session", b"", &[("cookie", &cookie)]).await;
        let csrf = session["csrf_token"].as_str().unwrap();
        assert_eq!(status, 200, "{name}");
        let (status, manifest, _) =
            exchange(bff, "GET", "/api/manifest", b"", &[("cookie", &cookie)]).await;
        assert_eq!(status, 200, "{name} {manifest}");
        assert_eq!(manifest["manifest"]["protocol_version"], "1.3.0", "{name}");
        let negotiated = &manifest["manifest"];
        assert!(
            negotiated["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|cap| cap == "media.derive"),
            "{name}"
        );
        assert!(
            negotiated["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .all(|cap| cap != "page.document"),
            "{name}"
        );
        assert!(
            negotiated["optional_capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|cap| cap == "page.export"),
            "{name}"
        );
        let slug = format!("pin14-{name}");
        let (status, page, _) = exchange(
            bff,
            "POST",
            "/api/pages",
            format!(r#"{{"title":"T","slug":"{slug}","body":"b","summary":"KEEP-ME"}}"#).as_bytes(),
            &[
                ("content-type", "application/json"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", csrf),
                ("idempotency-key", &format!("pin14-{name}")),
            ],
        )
        .await;
        assert_eq!(status, 201, "{name} {page}");
        assert_eq!(page["summary"], "KEEP-ME", "{name}");
        let page_id = page["id"].as_str().unwrap();
        let (status, revised, _) = exchange(bff, "PATCH", &format!("/api/pages/{page_id}"), format!(r#"{{"title":"T","slug":"{slug}","body":"b","summary":"KEEP-ME-2","expected_revision":1}}"#).as_bytes(), &[("content-type", "application/json"), ("origin", origin), ("cookie", &cookie), ("x-csrf-token", csrf), ("idempotency-key", &format!("pin14-patch-{name}"))]).await;
        assert_eq!(status, 200, "{name} {revised}");
        assert_eq!(revised["summary"], "KEEP-ME-2", "{name}");
        let (status, uploaded, _) = exchange(
            bff,
            "POST",
            "/api/media",
            &bytes,
            &[
                ("content-type", "image/jpeg"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", csrf),
                ("idempotency-key", &format!("pin14-media-{name}")),
            ],
        )
        .await;
        assert_eq!(status, 201, "{name} {uploaded}");
        let media_id = uploaded["id"].as_str().unwrap();
        let (status, derived, _) = exchange(
            bff,
            "POST",
            &format!("/api/media/{media_id}/derivatives"),
            br#"{"preset":"thumb"}"#,
            &[
                ("content-type", "application/json"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", csrf),
                ("idempotency-key", &format!("pin14-derive-{name}")),
            ],
        )
        .await;
        assert_eq!(status, 201, "{name} frozen derive {derived}");
        assert_eq!(derived["preset"], "thumb", "{name}");
        let (status, archived, _) = exchange(
            bff,
            "POST",
            &format!("/api/media/{media_id}/archive"),
            b"{}",
            &[
                ("content-type", "application/json"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", csrf),
                ("idempotency-key", &format!("pin14-arch-{name}")),
            ],
        )
        .await;
        assert_eq!(status, 200, "{name} {archived}");
        let _ = child.kill();
        let _ = child.wait();
        site_rust::drop_database(&database_url)
            .await
            .expect("database teardown");
    }
}

#[tokio::test]
async fn ua3b_m01_migrations_match_frozen_ua3a() {
    if !pinned_available(
        "b755a2d08d74780ce3720fc592b834419d09bf01",
        "ua3b_m01_migrations_match_frozen_ua3a",
    ) {
        return;
    }
    let sha = "b755a2d08d74780ce3720fc592b834419d09bf01";
    for relative in [
        "crates/admin-bff/migrations/0001_init.sql",
        "crates/admin-bff/migrations/0002_media_upload.sql",
        "crates/admin-bff/migrations/0003_media_derive.sql",
        "crates/admin-bff/migrations/0004_document_check.sql",
    ] {
        let frozen = git_show(sha, relative);
        let current = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(relative),
        )
        .unwrap();
        assert_eq!(frozen, current, "{relative}");
    }
    assert!(!std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/admin-bff/migrations/0005_editor.sql")
        .exists());
}

#[tokio::test]
async fn ua3b_n04_v13_does_not_advertise_the_editor() {
    for (name, fx) in [
        ("rust", rust_fixture("1.3.0").await),
        (
            "node",
            node_fixture_opts("1.3.0", false, Some(document_caps()), 0, 0, false, false).await,
        ),
    ] {
        let (_, manifest, _) = exchange(
            fx.addr,
            "GET",
            "/.well-known/admin-adapter?ua-protocol=1.3",
            b"",
            &[],
        )
        .await;
        assert_eq!(manifest["protocol_version"], "1.3.0", "{name}");
        assert!(
            manifest["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .all(|cap| cap != "page.document"),
            "{name}"
        );
        assert!(
            manifest["modules"]
                .as_array()
                .unwrap()
                .iter()
                .all(|module| module["id"] != "document"),
            "{name}"
        );
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/pages",
            &doc_page(
                &format!("ua3b-n04-{name}"),
                json!([{"type":"paragraph","text":"a","marks":[]}]),
            ),
            "demo-owner",
            "page.document",
            Some(&format!("ua3b-n04-{name}")),
        )
        .await;
        assert_eq!(status, 409, "{name} {problem}");
        assert_eq!(problem["code"], "incompatible_adapter", "{name}");
    }
}

#[tokio::test]
async fn ua3b_m02_pinned_ua3a_runtime_keeps_document_and_media() {
    if !pinned_available(
        "b755a2d08d74780ce3720fc592b834419d09bf01",
        "ua3b_m02_pinned_ua3a_runtime_keeps_document_and_media",
    ) {
        return;
    }
    let (bin, sanitizer) = pinned_ua3a_bins();
    let bytes = synthetic_jpeg(48);
    for (name, fx) in document_fixtures(false, false).await {
        let database_url = ephemeral_database("ua3bpin").await;
        let sink = std::env::temp_dir().join(format!("ua3a-pin-{}", Uuid::new_v4().simple()));
        let mut child = Command::new(&bin)
            .env("UA_PROFILE", "development")
            .env("UA_DEV_LOGIN", "1")
            .env("UA_FIXTURE_SOCKET", fx.addr.to_string())
            .env("UA_SIGNING_KEY_ID", "k")
            .env("UA_SIGNING_KEY", hex_key())
            .env("UA_DATABASE_URL", &database_url)
            .env("UA_BIND", "127.0.0.1:0")
            .env("UA_SHELL_ORIGIN", "https://staff.example")
            .env("UA_OTP_SINK", &sink)
            .env("UA_SANITIZER_BIN", &sanitizer)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let bff = read_listen_prefix(stdout, stderr, "ua-bff-listen ").await;
        let origin = "https://staff.example";
        let (status, _, _) = exchange(
            bff,
            "POST",
            "/api/dev/login/start",
            br#"{"actor":"demo-owner"}"#,
            &[("content-type", "application/json"), ("origin", origin)],
        )
        .await;
        assert_eq!(status, 202, "{name}");
        let code = read_sink_code(&sink);
        let (status, header, _) = exchange_headers(
            bff,
            "POST",
            "/api/dev/login",
            format!(r#"{{"actor":"demo-owner","code":"{code}"}}"#).as_bytes(),
            &[("content-type", "application/json"), ("origin", origin)],
        )
        .await;
        assert_eq!(status, 204, "{name}");
        let cookie = header
            .lines()
            .find(|line| line.to_ascii_lowercase().starts_with("set-cookie:"))
            .unwrap()
            .split_once(':')
            .unwrap()
            .1
            .split(';')
            .next()
            .unwrap()
            .trim()
            .to_owned();
        let (_, session, _) =
            exchange(bff, "GET", "/api/session", b"", &[("cookie", &cookie)]).await;
        let csrf = session["csrf_token"].as_str().unwrap().to_owned();
        let document = format!(
            r#"{{"title":"T","slug":"pin-doc-{name}","body":"","document":{{"schema":"document/v1","blocks":[{{"type":"paragraph","text":"KEEP","marks":[]}}]}}}}"#
        );
        let validate_key = format!("ua3b-val-{name}");
        let (status, validated, _) = exchange(
            bff,
            "POST",
            "/api/pages/validate",
            document.as_bytes(),
            &[
                ("content-type", "application/json"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", &csrf),
                ("idempotency-key", &validate_key),
            ],
        )
        .await;
        assert_eq!(status, 200, "{name} {validated}");
        assert!(
            validated["rendered_html"]
                .as_str()
                .unwrap_or("")
                .contains("KEEP"),
            "{name}"
        );
        let create_key = format!("ua3b-create-{name}");
        let (status, page, _) = exchange(
            bff,
            "POST",
            "/api/pages",
            document.as_bytes(),
            &[
                ("content-type", "application/json"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", &csrf),
                ("idempotency-key", &create_key),
            ],
        )
        .await;
        assert_eq!(status, 201, "{name} {page}");
        let page_id = page["id"].as_str().unwrap();
        let publish = format!(r#"{{"expected_revision":{}}}"#, page["revision"]);
        let publish_key = format!("ua3b-pub-{name}");
        let (status, published, _) = exchange(
            bff,
            "POST",
            &format!("/api/pages/{page_id}/publish"),
            publish.as_bytes(),
            &[
                ("content-type", "application/json"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", &csrf),
                ("idempotency-key", &publish_key),
            ],
        )
        .await;
        assert_eq!(status, 200, "{name} {published}");
        assert_eq!(published["status"], "published", "{name}");
        let upload_key = format!("ua3b-up-{name}");
        let (status, uploaded, _) = exchange(
            bff,
            "POST",
            "/api/media",
            &bytes,
            &[
                ("content-type", "image/jpeg"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", &csrf),
                ("idempotency-key", &upload_key),
            ],
        )
        .await;
        assert_eq!(status, 201, "{name} {uploaded}");
        let media_id = uploaded["id"].as_str().unwrap();
        let derive_key = format!("ua3b-der-{name}");
        let (status, derived, _) = exchange(
            bff,
            "POST",
            &format!("/api/media/{media_id}/derivatives"),
            br#"{"preset":"content","crop":{"x":0,"y":0,"w":1,"h":1}}"#,
            &[
                ("content-type", "application/json"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", &csrf),
                ("idempotency-key", &derive_key),
            ],
        )
        .await;
        assert_eq!(status, 201, "{name} frozen derive {derived}");
        let image_key = format!("ua3b-img-{name}");
        let image = format!(
            r#"{{"title":"T","slug":"pin-img-{name}","body":"","document":{{"schema":"document/v1","blocks":[{{"type":"image","media_id":"{media_id}","preset":"content","layout":"center","width_pct":50}}]}}}}"#
        );
        let (status, image_page, _) = exchange(
            bff,
            "POST",
            "/api/pages",
            image.as_bytes(),
            &[
                ("content-type", "application/json"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", &csrf),
                ("idempotency-key", &image_key),
            ],
        )
        .await;
        assert_eq!(status, 201, "{name} {image_page}");
        let archive_key = format!("ua3b-arch-{name}");
        let (status, blocked, _) = exchange(
            bff,
            "POST",
            &format!("/api/media/{media_id}/archive"),
            b"{}",
            &[
                ("content-type", "application/json"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", &csrf),
                ("idempotency-key", &archive_key),
            ],
        )
        .await;
        assert_eq!(status, 409, "{name} {blocked}");
        assert_eq!(blocked["code"], "media_in_use", "{name}");
        let _ = child.kill();
        let _ = child.wait();
        site_rust::drop_database(&database_url)
            .await
            .expect("database teardown");
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

fn aged_form_token() -> String {
    let nonce = Uuid::new_v4().simple().to_string();
    site_rust::moderation_form_token(&key().secret, now_ms() - 5_000, &nonce)
}

fn moderation_submit(author: &str, body: &str, client: &str) -> String {
    json!({"author": author, "body": body, "filled_ms": 3000, "client_key": client, "form_token": aged_form_token()}).to_string()
}

async fn moderation_fixtures(
    rate: usize,
    captcha: &str,
    submit_barrier: usize,
    decide_race: bool,
) -> Vec<(&'static str, Fixture)> {
    let database_url = ephemeral_database("ua4").await;
    let running = spawn(FixtureConfig {
        database_url: database_url.clone(),
        keys: vec![key()],
        policy: demo_policy(),
        protocol: "1.5.0".into(),
        publish_barrier: 0,
        fail_reservations: 0,
        media_barrier: 0,
        race_barrier: false,
        page_race: false,
        rate_limit: rate,
        captcha: captcha.into(),
        submit_barrier,
        decide_race,
    })
    .await;
    let addr = running.base.trim_start_matches("http://").parse().unwrap();
    std::mem::forget(running);
    let rust = Fixture {
        addr,
        key: key(),
        database_url: Some(database_url),
        child: None,
        root: None,
    };
    let root = std::env::temp_dir().join(format!("ua4-node-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&root).unwrap();
    let policy = serde_json::to_string(&json!({
        "actors": {
            "demo-owner": ["page.read", "page.draft", "page.publish", "page.document", "media.read", "media.upload", "media.archive", "media.derive", "moderation.read", "moderation.decide", "moderation.submit"],
            "demo-editor": ["page.read", "page.draft", "moderation.read"],
            "demo-viewer": ["page.read"],
            "guest-1": ["moderation.submit"],
            "user-fixture": ["moderation.submit"]
        }
    })).unwrap();
    let keys = serde_json::to_string(
        &json!([{"id":"k","secret_hex":hex_key(),"not_before":0,"not_after":i64::MAX/2}]),
    )
    .unwrap();
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut child = Command::new("node")
        .arg("--experimental-strip-types")
        .arg("fixtures/site-node/src/server.ts")
        .current_dir(repo)
        .env("FIXTURE_ROOT", &root)
        .env("FIXTURE_PROTOCOL", "1.5.0")
        .env("FIXTURE_KEYS", keys)
        .env("FIXTURE_POLICY", policy)
        .env("PORT", "0")
        .env("FIXTURE_RATE_LIMIT", rate.to_string())
        .env("FIXTURE_CAPTCHA", captcha)
        .env("FIXTURE_SUBMIT_BARRIER", submit_barrier.to_string())
        .env(
            "FIXTURE_DECIDE_BARRIER",
            if decide_race { "2" } else { "0" },
        )
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let node_addr = read_listen(stdout, stderr).await;
    let node = Fixture {
        addr: node_addr,
        key: key(),
        database_url: None,
        child: Some(child),
        root: Some(root),
    };
    vec![("rust", rust), ("node", node)]
}

#[tokio::test]
async fn ua4_p01_pending_item_lists_and_gets() {
    for (name, fx) in moderation_fixtures(3, "disabled", 0, false).await {
        let body = moderation_submit("guest-1", "hello queue", "ip-fixture-1");
        let (status, created) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &body,
            "guest-1",
            "moderation.submit",
            Some(&format!("p01-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name} {created}");
        let id = created["id"].as_str().unwrap();
        let (status, listed) = authed(
            &fx,
            "GET",
            "/v1/moderation/items?status=pending",
            "",
            "demo-owner",
            "moderation.read",
            None,
        )
        .await;
        assert_eq!(status, 200, "{name}");
        assert!(
            listed["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["id"] == id),
            "{name}"
        );
        let (status, got) = authed(
            &fx,
            "GET",
            &format!("/v1/moderation/items/{id}"),
            "",
            "demo-owner",
            "moderation.read",
            None,
        )
        .await;
        assert_eq!(status, 200, "{name}");
        assert_eq!(got["body"], "hello queue");
        assert_eq!(got["status"], "pending");
    }
}

#[tokio::test]
async fn ua4_p02_approve_is_audited_and_public() {
    for (name, fx) in moderation_fixtures(3, "disabled", 0, false).await {
        let (status, created) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &moderation_submit("guest-1", "show me", "ip-fixture-1"),
            "guest-1",
            "moderation.submit",
            Some(&format!("p02-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name} {created}");
        let id = created["id"].as_str().unwrap();
        let decide = json!({"expected_revision": 1, "action": "approve", "reason_code": "other", "note": "note-1"}).to_string();
        let (status, decided) = authed(
            &fx,
            "POST",
            &format!("/v1/moderation/items/{id}/decide"),
            &decide,
            "demo-owner",
            "moderation.decide",
            Some(&format!("p02d-{name}")),
        )
        .await;
        assert_eq!(status, 200, "{name} {decided}");
        assert_eq!(decided["status"], "approved");
        let (status, public) = authed(
            &fx,
            "GET",
            &format!("/v1/moderation/items/{id}/public"),
            "",
            "demo-owner",
            "moderation.read",
            None,
        )
        .await;
        assert_eq!(status, 200, "{name} {public}");
        assert_eq!(public["body"], "show me");
        let (_, audit) = authed(&fx, "GET", "/v1/audit", "", "demo-owner", "page.read", None).await;
        let approved = audit["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| event["result"] == "approved")
            .count();
        assert_eq!(approved, 1, "{name}");
    }
}

#[tokio::test]
async fn ua4_p03_reject_hide_and_unknown_reason() {
    for (name, fx) in moderation_fixtures(3, "disabled", 0, false).await {
        let (status, first) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &moderation_submit("guest-1", "one", "ip-fixture-1"),
            "guest-1",
            "moderation.submit",
            Some(&format!("p03a-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name}");
        let id = first["id"].as_str().unwrap();
        let reject =
            json!({"expected_revision": 1, "action": "reject", "reason_code": "spam"}).to_string();
        let (status, decided) = authed(
            &fx,
            "POST",
            &format!("/v1/moderation/items/{id}/decide"),
            &reject,
            "demo-owner",
            "moderation.decide",
            Some(&format!("p03r-{name}")),
        )
        .await;
        assert_eq!(status, 200, "{name} {decided}");
        assert_eq!(decided["status"], "rejected");
        let (status, second) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &moderation_submit("user-fixture", "two", "ip-fixture-2"),
            "user-fixture",
            "moderation.submit",
            Some(&format!("p03b-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name}");
        let id2 = second["id"].as_str().unwrap();
        let hide = json!({"expected_revision": 1, "action": "hide", "reason_code": "abuse", "note": "note-1"}).to_string();
        let (status, hidden) = authed(
            &fx,
            "POST",
            &format!("/v1/moderation/items/{id2}/decide"),
            &hide,
            "demo-owner",
            "moderation.decide",
            Some(&format!("p03h-{name}")),
        )
        .await;
        assert_eq!(status, 200, "{name} {hidden}");
        assert_eq!(hidden["status"], "hidden");
        let unknown =
            json!({"expected_revision": 1, "action": "hide", "reason_code": "nope"}).to_string();
        let (status, problem) = authed(
            &fx,
            "POST",
            &format!("/v1/moderation/items/{id2}/decide"),
            &unknown,
            "demo-owner",
            "moderation.decide",
            Some(&format!("p03u-{name}")),
        )
        .await;
        assert_eq!(status, 422, "{name} {problem}");
        assert_eq!(problem["code"], "unknown_reason");
        let (status, got) = authed(
            &fx,
            "GET",
            &format!("/v1/moderation/items/{id2}"),
            "",
            "demo-owner",
            "moderation.read",
            None,
        )
        .await;
        assert_eq!(got["status"], "hidden", "{name} {status}");
    }
}

#[tokio::test]
async fn ua4_p05_rate_limit_stores_nothing() {
    for (name, fx) in moderation_fixtures(2, "disabled", 0, false).await {
        for index in 0..2 {
            let (status, _) = authed(
                &fx,
                "POST",
                "/v1/moderation/items",
                &moderation_submit("guest-1", &format!("ok-{index}"), "ip-fixture-1"),
                "guest-1",
                "moderation.submit",
                Some(&format!("p05-{name}-{index}")),
            )
            .await;
            assert_eq!(status, 201, "{name} {index}");
        }
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &moderation_submit("guest-1", "over", "ip-fixture-1"),
            "guest-1",
            "moderation.submit",
            Some(&format!("p05-over-{name}")),
        )
        .await;
        assert_eq!(status, 429, "{name} {problem}");
        assert_eq!(problem["code"], "rate_limited");
        let (_, listed) = authed(
            &fx,
            "GET",
            "/v1/moderation/items?status=all",
            "",
            "demo-owner",
            "moderation.read",
            None,
        )
        .await;
        assert_eq!(listed["items"].as_array().unwrap().len(), 2, "{name}");
        let (_, audit) = authed(&fx, "GET", "/v1/audit", "", "demo-owner", "page.read", None).await;
        assert!(
            audit["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|event| event["result"] == "rate_limited"),
            "{name}"
        );
    }
}

#[tokio::test]
async fn ua4_p06_honeypot_time_trap_and_stopword() {
    for (name, fx) in moderation_fixtures(5, "disabled", 0, false).await {
        let honeypot = json!({"author":"guest-1","body":"clean","filled_ms":3000,"client_key":"ip-fixture-1","company_website":"filled"}).to_string();
        let honeypot_key = format!("p06h-{name}");
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &honeypot,
            "guest-1",
            "moderation.submit",
            Some(&honeypot_key),
        )
        .await;
        assert_eq!(status, 422, "{name} {problem}");
        assert_eq!(problem["code"], "honeypot_triggered");
        let (status, again) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &honeypot,
            "guest-1",
            "moderation.submit",
            Some(&honeypot_key),
        )
        .await;
        assert_eq!(status, 422, "{name} replay {again}");
        assert_eq!(again["code"], "honeypot_triggered");
        let fast =
            json!({"author":"guest-1","body":"clean","filled_ms":10,"client_key":"ip-fixture-1"})
                .to_string();
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &fast,
            "guest-1",
            "moderation.submit",
            Some(&format!("p06t-{name}")),
        )
        .await;
        assert_eq!(status, 422, "{name} {problem}");
        assert_eq!(problem["code"], "time_trap");
        let word = moderation_submit("guest-1", "please buy-now", "ip-fixture-1");
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &word,
            "guest-1",
            "moderation.submit",
            Some(&format!("p06s-{name}")),
        )
        .await;
        assert_eq!(status, 422, "{name} {problem}");
        assert_eq!(problem["code"], "stopword_hit");
        for (label, text) in [
            ("case", "Please Buy-Now today"),
            ("dash", "buy\u{2010}now"),
            ("wide", "Ｃａｓｉｎｏ－ｌｉｎｋ"),
        ] {
            let (status, problem) = authed(
                &fx,
                "POST",
                "/v1/moderation/items",
                &moderation_submit("guest-1", text, "ip-fixture-1"),
                "guest-1",
                "moderation.submit",
                Some(&format!("p06{label}-{name}")),
            )
            .await;
            assert_eq!(status, 422, "{name} {label} {problem}");
            assert_eq!(problem["code"], "stopword_hit", "{name} {label}");
        }
        let (_, listed) = authed(
            &fx,
            "GET",
            "/v1/moderation/items?status=all",
            "",
            "demo-owner",
            "moderation.read",
            None,
        )
        .await;
        assert_eq!(listed["items"].as_array().unwrap().len(), 0, "{name}");
        let (_, audit) = authed(&fx, "GET", "/v1/audit", "", "demo-owner", "page.read", None).await;
        let honeypots = audit["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| event["result"] == "honeypot_triggered")
            .count();
        assert_eq!(honeypots, 1, "{name}");
    }
}

#[tokio::test]
async fn ua4_p07_captcha_stub_pass_fail_and_disabled() {
    for (name, fx) in moderation_fixtures(3, "disabled", 0, false).await {
        let (status, _) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &moderation_submit("guest-1", "no token", "ip-fixture-1"),
            "guest-1",
            "moderation.submit",
            Some(&format!("p07d-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name} disabled");
    }
    for (name, fx) in moderation_fixtures(3, "pass", 0, false).await {
        let missing = moderation_submit("guest-1", "needs token", "ip-fixture-1");
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &missing,
            "guest-1",
            "moderation.submit",
            Some(&format!("p07m-{name}")),
        )
        .await;
        assert_eq!(status, 422, "{name} {problem}");
        assert_eq!(problem["code"], "captcha_required");
        let bad = json!({"author":"guest-1","body":"needs token","filled_ms":3000,"client_key":"ip-fixture-1","captcha_token":"stub-fail"}).to_string();
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &bad,
            "guest-1",
            "moderation.submit",
            Some(&format!("p07f-{name}")),
        )
        .await;
        assert_eq!(status, 422, "{name} {problem}");
        assert_eq!(problem["code"], "captcha_failed");
        let good = json!({"author":"guest-1","body":"needs token","filled_ms":3000.5,"client_key":"ip-fixture-1","captcha_token":"stub-pass","form_token": aged_form_token()}).to_string();
        let (status, _) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &good,
            "guest-1",
            "moderation.submit",
            Some(&format!("p07p-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name} pass");
    }
    for (name, fx) in moderation_fixtures(3, "fail", 0, false).await {
        let good = json!({"author":"guest-1","body":"nope","filled_ms":3000,"client_key":"ip-fixture-1","captcha_token":"stub-pass"}).to_string();
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &good,
            "guest-1",
            "moderation.submit",
            Some(&format!("p07x-{name}")),
        )
        .await;
        assert_eq!(status, 422, "{name} {problem}");
        assert_eq!(problem["code"], "captcha_failed");
    }
}

#[tokio::test]
async fn ua4_n01_viewer_unsigned_and_csrf() {
    for (name, fx) in moderation_fixtures(3, "disabled", 0, false).await {
        let body = moderation_submit("guest-1", "secret", "ip-fixture-1");
        let (status, created) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &body,
            "guest-1",
            "moderation.submit",
            Some(&format!("n01-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name}");
        let id = created["id"].as_str().unwrap();
        let decide =
            json!({"expected_revision":1,"action":"approve","reason_code":"other"}).to_string();
        let (status, _) = authed(
            &fx,
            "POST",
            &format!("/v1/moderation/items/{id}/decide"),
            &decide,
            "demo-viewer",
            "moderation.decide",
            Some(&format!("n01v-{name}")),
        )
        .await;
        assert_eq!(status, 403, "{name}");
        let (status, _, _) = exchange(
            fx.addr,
            "POST",
            &format!("/v1/moderation/items/{id}/decide"),
            decide.as_bytes(),
            &[("content-type", "application/json")],
        )
        .await;
        assert_eq!(status, 401, "{name}");
        let (status, got) = authed(
            &fx,
            "GET",
            &format!("/v1/moderation/items/{id}"),
            "",
            "demo-owner",
            "moderation.read",
            None,
        )
        .await;
        assert_eq!(got["status"], "pending", "{name} {status}");
    }
}

#[tokio::test]
async fn ua4_n02_second_decide_is_already_decided() {
    for (name, fx) in moderation_fixtures(3, "disabled", 0, false).await {
        let (status, created) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &moderation_submit("guest-1", "once", "ip-fixture-1"),
            "guest-1",
            "moderation.submit",
            Some(&format!("n02-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name}");
        let id = created["id"].as_str().unwrap();
        let approve =
            json!({"expected_revision":1,"action":"approve","reason_code":"other"}).to_string();
        let (status, _) = authed(
            &fx,
            "POST",
            &format!("/v1/moderation/items/{id}/decide"),
            &approve,
            "demo-owner",
            "moderation.decide",
            Some(&format!("n02a-{name}")),
        )
        .await;
        assert_eq!(status, 200, "{name}");
        let hide = json!({"expected_revision":2,"action":"hide","reason_code":"spam"}).to_string();
        let (status, problem) = authed(
            &fx,
            "POST",
            &format!("/v1/moderation/items/{id}/decide"),
            &hide,
            "demo-owner",
            "moderation.decide",
            Some(&format!("n02h-{name}")),
        )
        .await;
        assert_eq!(status, 409, "{name} {problem}");
        assert_eq!(problem["code"], "already_decided");
        let (_, got) = authed(
            &fx,
            "GET",
            &format!("/v1/moderation/items/{id}"),
            "",
            "demo-owner",
            "moderation.read",
            None,
        )
        .await;
        assert_eq!(got["status"], "approved", "{name}");
    }
}

#[tokio::test]
async fn ua4_n03_v14_fixture_hides_moderation() {
    for (name, fx) in document_fixtures(false, false).await {
        let (_, manifest, _) = exchange(
            fx.addr,
            "GET",
            "/.well-known/admin-adapter?ua-protocol=1.4",
            b"",
            &[],
        )
        .await;
        assert!(
            manifest["modules"]
                .as_array()
                .unwrap()
                .iter()
                .all(|module| module["id"] != "moderation"),
            "{name}"
        );
        assert!(
            manifest["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .all(|cap| cap != "moderation.read"),
            "{name}"
        );
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/moderation/items/missing/decide",
            &json!({"expected_revision":1,"action":"approve","reason_code":"other"}).to_string(),
            "demo-owner",
            "moderation.decide",
            Some(&format!("n03-{name}")),
        )
        .await;
        assert_eq!(status, 409, "{name} {problem}");
        assert_eq!(problem["code"], "incompatible_adapter");
    }
}

#[tokio::test]
async fn ua4_n04_extra_field_and_wrong_type_store_nothing() {
    for (name, fx) in moderation_fixtures(3, "disabled", 0, false).await {
        let extra = json!({"author":"guest-1","body":"x","filled_ms":3000,"client_key":"ip-fixture-1","email":"nope"}).to_string();
        let (status, _) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &extra,
            "guest-1",
            "moderation.submit",
            Some(&format!("n04e-{name}")),
        )
        .await;
        assert_eq!(status, 422, "{name}");
        let stamp = now();
        let raw = moderation_submit("guest-1", "typed", "ip-fixture-1");
        let mut headers = signed(
            &fx.key,
            "POST",
            "/v1/moderation/items",
            raw.as_bytes(),
            "guest-1",
            "moderation.submit",
            &Uuid::new_v4().to_string(),
            stamp,
            stamp + 60,
            &authority_of(fx.addr),
            &format!("n04t-{name}"),
        );
        for header in &mut headers {
            if header.0 == "content-type" {
                header.1 = "text/plain".into();
            }
        }
        let view: Vec<(&str, &str)> = headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let (status, _, _) = exchange(
            fx.addr,
            "POST",
            "/v1/moderation/items",
            raw.as_bytes(),
            &view,
        )
        .await;
        assert_eq!(status, 422, "{name} type");
        let (_, listed) = authed(
            &fx,
            "GET",
            "/v1/moderation/items?status=all",
            "",
            "demo-owner",
            "moderation.read",
            None,
        )
        .await;
        assert_eq!(listed["items"].as_array().unwrap().len(), 0, "{name}");
    }
}

#[tokio::test]
async fn ua4_n06_captcha_stub_accepts_no_connection() {
    let source = include_str!("../../site-rust/src/moderation.rs");
    let node = include_str!("../../../fixtures/site-node/src/moderation.ts");
    for text in [source, node] {
        assert!(!text.contains("TcpStream"));
        assert!(!text.contains("reqwest"));
        assert!(!text.contains("http://"));
        assert!(!text.contains("https://"));
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    for (name, fx) in moderation_fixtures(3, "pass", 0, false).await {
        let missing = moderation_submit("guest-1", "needs token", "ip-fixture-1");
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &missing,
            "guest-1",
            "moderation.submit",
            Some(&format!("n06-{name}")),
        )
        .await;
        assert_eq!(status, 422, "{name} {problem}");
        assert_eq!(problem["code"], "captcha_required");
    }
    assert!(listener.accept().is_err());
}

#[tokio::test]
async fn ua4_c01_parallel_decide_has_one_winner() {
    for (name, fx) in moderation_fixtures(3, "disabled", 0, true).await {
        let (status, created) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &moderation_submit("guest-1", "race", "ip-fixture-1"),
            "guest-1",
            "moderation.submit",
            Some(&format!("c01-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name} {created}");
        let id = created["id"].as_str().unwrap().to_owned();
        let approve =
            json!({"expected_revision":1,"action":"approve","reason_code":"other"}).to_string();
        let hide = json!({"expected_revision":1,"action":"hide","reason_code":"spam"}).to_string();
        let path = format!("/v1/moderation/items/{id}/decide");
        let left_key = format!("c01a-{name}");
        let right_key = format!("c01b-{name}");
        let left = authed(
            &fx,
            "POST",
            &path,
            &approve,
            "demo-owner",
            "moderation.decide",
            Some(&left_key),
        );
        let right = authed(
            &fx,
            "POST",
            &path,
            &hide,
            "demo-owner",
            "moderation.decide",
            Some(&right_key),
        );
        let ((s1, a), (s2, b)) = tokio::join!(left, right);
        let mut statuses = [s1, s2];
        statuses.sort();
        assert_eq!(statuses, [200, 409], "{name} {a} {b}");
        let winner = if s1 == 200 { a } else { b };
        let (_, got) = authed(
            &fx,
            "GET",
            &format!("/v1/moderation/items/{id}"),
            "",
            "demo-owner",
            "moderation.read",
            None,
        )
        .await;
        assert_eq!(got["status"], winner["status"], "{name}");
        assert_eq!(got["revision"], winner["revision"], "{name}");
    }
}

#[tokio::test]
async fn ua4_c02_same_key_does_not_decide_twice() {
    for (name, fx) in moderation_fixtures(3, "disabled", 0, false).await {
        let (status, created) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &moderation_submit("guest-1", "idem", "ip-fixture-1"),
            "guest-1",
            "moderation.submit",
            Some(&format!("c02-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name}");
        let id = created["id"].as_str().unwrap();
        let decide =
            json!({"expected_revision":1,"action":"approve","reason_code":"duplicate"}).to_string();
        let (first, a) = authed(
            &fx,
            "POST",
            &format!("/v1/moderation/items/{id}/decide"),
            &decide,
            "demo-owner",
            "moderation.decide",
            Some(&format!("c02d-{name}")),
        )
        .await;
        let (second, b) = authed(
            &fx,
            "POST",
            &format!("/v1/moderation/items/{id}/decide"),
            &decide,
            "demo-owner",
            "moderation.decide",
            Some(&format!("c02d-{name}")),
        )
        .await;
        assert_eq!(first, 200, "{name} {a}");
        assert_eq!(second, 200, "{name} {b}");
        assert_eq!(a["revision"], b["revision"], "{name}");
        let other =
            json!({"expected_revision":1,"action":"reject","reason_code":"spam"}).to_string();
        let (status, _) = authed(
            &fx,
            "POST",
            &format!("/v1/moderation/items/{id}/decide"),
            &other,
            "demo-owner",
            "moderation.decide",
            Some(&format!("c02d-{name}")),
        )
        .await;
        assert_eq!(status, 409, "{name}");
        let (_, audit) = authed(&fx, "GET", "/v1/audit", "", "demo-owner", "page.read", None).await;
        let approved = audit["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| {
                event["result"] == "approved" && event["resource"] == format!("moderation:{id}")
            })
            .count();
        assert_eq!(approved, 1, "{name}");
    }
}

#[tokio::test]
async fn ua4_c03_parallel_submit_stops_at_the_limit() {
    for (name, fx) in moderation_fixtures(2, "disabled", 3, false).await {
        let one = moderation_submit("guest-1", "a", "ip-fixture-1");
        let two = moderation_submit("guest-1", "b", "ip-fixture-1");
        let three = moderation_submit("guest-1", "c", "ip-fixture-1");
        let k1 = format!("c03a-{name}");
        let k2 = format!("c03b-{name}");
        let k3 = format!("c03c-{name}");
        let a = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &one,
            "guest-1",
            "moderation.submit",
            Some(&k1),
        );
        let b = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &two,
            "guest-1",
            "moderation.submit",
            Some(&k2),
        );
        let c = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &three,
            "guest-1",
            "moderation.submit",
            Some(&k3),
        );
        let ((s1, _), (s2, _), (s3, _)) = tokio::join!(a, b, c);
        let mut statuses = [s1, s2, s3];
        statuses.sort();
        assert_eq!(statuses, [201, 201, 429], "{name} {statuses:?}");
        let (_, listed) = authed(
            &fx,
            "GET",
            "/v1/moderation/items?status=all",
            "",
            "demo-owner",
            "moderation.read",
            None,
        )
        .await;
        assert_eq!(listed["items"].as_array().unwrap().len(), 2, "{name}");
    }
}

#[tokio::test]
async fn ua4_m01_migrations_match_frozen_ua3b() {
    if !pinned_available(
        "eaa4f59980f23ee69957ca21f86a95177f980f0d",
        "ua4_m01_migrations_match_frozen_ua3b",
    ) {
        return;
    }
    let sha = "eaa4f59980f23ee69957ca21f86a95177f980f0d";
    for relative in [
        "crates/admin-bff/migrations/0001_init.sql",
        "crates/admin-bff/migrations/0002_media_upload.sql",
        "crates/admin-bff/migrations/0003_media_derive.sql",
        "crates/admin-bff/migrations/0004_document_check.sql",
    ] {
        let frozen = git_show(sha, relative);
        let current = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(relative),
        )
        .unwrap();
        assert_eq!(frozen, current, "{relative}");
    }
    let next = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/admin-bff/migrations/0005_moderation_mirror.sql"),
    )
    .unwrap();
    assert!(next.contains("moderation_mirror"));
    assert!(!next.contains("body"));
}

#[tokio::test]
async fn ua4_m02_pinned_ua3b_runtime_keeps_page_media_and_document() {
    if !pinned_available(
        "eaa4f59980f23ee69957ca21f86a95177f980f0d",
        "ua4_m02_pinned_ua3b_runtime_keeps_page_media_and_document",
    ) {
        return;
    }
    let (bin, sanitizer) = pinned_runtime(
        "eaa4f59980f23ee69957ca21f86a95177f980f0d",
        "ua3b-src-eaa4f59",
    );
    let bytes = synthetic_jpeg(40);
    for (name, fx) in moderation_fixtures(3, "disabled", 0, false).await {
        let (_, negotiated, _) = exchange(
            fx.addr,
            "GET",
            "/.well-known/admin-adapter?ua-protocol=1.4",
            b"",
            &[],
        )
        .await;
        assert_eq!(negotiated["protocol_version"], "1.4.0", "{name}");
        assert!(
            negotiated["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .all(|cap| cap != "moderation.read"),
            "{name}"
        );
        let database_url = ephemeral_database("ua4pin").await;
        let sink = std::env::temp_dir().join(format!("ua4-pin-{}", Uuid::new_v4().simple()));
        let mut child = Command::new(&bin)
            .env("UA_PROFILE", "development")
            .env("UA_DEV_LOGIN", "1")
            .env("UA_FIXTURE_SOCKET", fx.addr.to_string())
            .env("UA_SIGNING_KEY_ID", "k")
            .env("UA_SIGNING_KEY", hex_key())
            .env("UA_DATABASE_URL", &database_url)
            .env("UA_BIND", "127.0.0.1:0")
            .env("UA_SHELL_ORIGIN", "https://staff.example")
            .env("UA_OTP_SINK", &sink)
            .env("UA_SANITIZER_BIN", &sanitizer)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let bff = read_listen_prefix(stdout, stderr, "ua-bff-listen ").await;
        let origin = "https://staff.example";
        let (status, _, _) = exchange(
            bff,
            "POST",
            "/api/dev/login/start",
            br#"{"actor":"demo-owner"}"#,
            &[("content-type", "application/json"), ("origin", origin)],
        )
        .await;
        assert_eq!(status, 202, "{name}");
        let code = read_sink_code(&sink);
        let (status, header, _) = exchange_headers(
            bff,
            "POST",
            "/api/dev/login",
            format!(r#"{{"actor":"demo-owner","code":"{code}"}}"#).as_bytes(),
            &[("content-type", "application/json"), ("origin", origin)],
        )
        .await;
        assert_eq!(status, 204, "{name}");
        let cookie = header
            .lines()
            .find(|line| line.to_ascii_lowercase().starts_with("set-cookie:"))
            .unwrap()
            .split_once(':')
            .unwrap()
            .1
            .split(';')
            .next()
            .unwrap()
            .trim()
            .to_owned();
        let (_, session, _) =
            exchange(bff, "GET", "/api/session", b"", &[("cookie", &cookie)]).await;
        let csrf = session["csrf_token"].as_str().unwrap();
        let document = format!(
            r#"{{"title":"T","slug":"ua4-{name}","body":"","document":{{"schema":"document/v1","blocks":[{{"type":"paragraph","text":"KEEP","marks":[]}}]}}}}"#
        );
        let key = format!("ua4-val-{name}");
        let (status, validated, _) = exchange(
            bff,
            "POST",
            "/api/pages/validate",
            document.as_bytes(),
            &[
                ("content-type", "application/json"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", csrf),
                ("idempotency-key", &key),
            ],
        )
        .await;
        assert_eq!(status, 200, "{name} {validated}");
        assert!(
            validated["rendered_html"]
                .as_str()
                .unwrap_or("")
                .contains("KEEP"),
            "{name}"
        );
        let create_key = format!("ua4-c-{name}");
        let (status, page, _) = exchange(
            bff,
            "POST",
            "/api/pages",
            document.as_bytes(),
            &[
                ("content-type", "application/json"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", csrf),
                ("idempotency-key", &create_key),
            ],
        )
        .await;
        assert_eq!(status, 201, "{name} {page}");
        let upload_key = format!("ua4-up-{name}");
        let (status, uploaded, _) = exchange(
            bff,
            "POST",
            "/api/media",
            &bytes,
            &[
                ("content-type", "image/jpeg"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", csrf),
                ("idempotency-key", &upload_key),
            ],
        )
        .await;
        assert_eq!(status, 201, "{name} {uploaded}");
        let media_id = uploaded["id"].as_str().unwrap();
        let derive_key = format!("ua4-d-{name}");
        let (status, derived, _) = exchange(
            bff,
            "POST",
            &format!("/api/media/{media_id}/derivatives"),
            br#"{"preset":"thumb"}"#,
            &[
                ("content-type", "application/json"),
                ("origin", origin),
                ("cookie", &cookie),
                ("x-csrf-token", csrf),
                ("idempotency-key", &derive_key),
            ],
        )
        .await;
        assert_eq!(status, 201, "{name} {derived}");
        let _ = child.kill();
        let _ = child.wait();
        site_rust::drop_database(&database_url)
            .await
            .expect("database teardown");
    }
}

#[tokio::test]
async fn ua4_i1_server_form_token_ignores_client_duration() {
    for (name, fx) in moderation_fixtures(5, "disabled", 0, false).await {
        let forged = json!({"author":"guest-1","body":"fast","filled_ms":999999,"client_key":"ip-fixture-1"}).to_string();
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &forged,
            "guest-1",
            "moderation.submit",
            Some(&format!("i1f-{name}")),
        )
        .await;
        assert_eq!(status, 422, "{name} {problem}");
        assert_eq!(problem["code"], "time_trap");
        let (status, issued) = authed(
            &fx,
            "GET",
            "/v1/moderation/form-token",
            "",
            "guest-1",
            "moderation.submit",
            None,
        )
        .await;
        assert_eq!(status, 200, "{name} {issued}");
        let token = issued["token"].as_str().unwrap().to_owned();
        let immediate = json!({"author":"guest-1","body":"fast","filled_ms":999999,"client_key":"ip-fixture-1","form_token": token}).to_string();
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &immediate,
            "guest-1",
            "moderation.submit",
            Some(&format!("i1i-{name}")),
        )
        .await;
        assert_eq!(status, 422, "{name} {problem}");
        assert_eq!(problem["code"], "time_trap");
        tokio::time::sleep(Duration::from_millis(3200)).await;
        let waited = json!({"author":"guest-1","body":"waited","filled_ms":3000.5,"client_key":"ip-fixture-1","form_token": token}).to_string();
        let (status, created) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &waited,
            "guest-1",
            "moderation.submit",
            Some(&format!("i1w-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name} {created}");
        let (status, replay) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &waited,
            "guest-1",
            "moderation.submit",
            Some(&format!("i1r-{name}")),
        )
        .await;
        assert_eq!(status, 422, "{name} {replay}");
        assert_eq!(replay["code"], "time_trap");
        let mut tampered = token.clone();
        let replacement = if tampered.ends_with('a') { 'b' } else { 'a' };
        tampered.pop();
        tampered.push(replacement);
        let bad = json!({"author":"guest-1","body":"tamper","filled_ms":999999,"client_key":"ip-fixture-1","form_token": tampered}).to_string();
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &bad,
            "guest-1",
            "moderation.submit",
            Some(&format!("i1t-{name}")),
        )
        .await;
        assert_eq!(status, 422, "{name} {problem}");
        assert_eq!(problem["code"], "time_trap");
        let expired = site_rust::moderation_form_token(
            &key().secret,
            now_ms() - 900_001,
            &Uuid::new_v4().simple().to_string(),
        );
        let old = json!({"author":"guest-1","body":"old","filled_ms":999999,"client_key":"ip-fixture-1","form_token": expired}).to_string();
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &old,
            "guest-1",
            "moderation.submit",
            Some(&format!("i1e-{name}")),
        )
        .await;
        assert_eq!(status, 422, "{name} {problem}");
        assert_eq!(problem["code"], "time_trap");
        let (_, listed) = authed(
            &fx,
            "GET",
            "/v1/moderation/items?status=all",
            "",
            "demo-owner",
            "moderation.read",
            None,
        )
        .await;
        assert_eq!(listed["items"].as_array().unwrap().len(), 1, "{name}");
        assert_eq!(listed["items"][0]["body"], "waited");
    }
}

#[tokio::test]
async fn ua4_i2_honeypot_rejects_non_empty_values() {
    let bad = [
        ("space", json!(" ")),
        ("x", json!("x")),
        ("url", json!("https://spam.example")),
        ("array", json!([])),
        ("array-x", json!(["x"])),
        ("one", json!(1)),
        ("zero", json!(0)),
        ("true", json!(true)),
        ("false", json!(false)),
        ("null", json!(null)),
        ("object", json!({})),
    ];
    for (name, fx) in moderation_fixtures(5, "disabled", 0, false).await {
        for (label, value) in &bad {
            let body = json!({"author":"guest-1","body":"hello","filled_ms":999999,"client_key":"ip-fixture-1","company_website": value, "form_token": aged_form_token()}).to_string();
            let (status, problem) = authed(
                &fx,
                "POST",
                "/v1/moderation/items",
                &body,
                "guest-1",
                "moderation.submit",
                Some(&format!("i2{label}-{name}")),
            )
            .await;
            assert_eq!(status, 422, "{name} {label} {problem}");
            assert_eq!(problem["code"], "honeypot_triggered", "{name} {label}");
        }
        let (status, _) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &moderation_submit("guest-1", "absent", "ip-fixture-1"),
            "guest-1",
            "moderation.submit",
            Some(&format!("i2a-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name} absent");
        let empty = json!({"author":"guest-1","body":"empty","filled_ms":3000.5,"client_key":"ip-fixture-1","company_website":"","form_token": aged_form_token()}).to_string();
        let (status, created) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &empty,
            "guest-1",
            "moderation.submit",
            Some(&format!("i2e-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name} {created}");
        let (_, listed) = authed(
            &fx,
            "GET",
            "/v1/moderation/items?status=all",
            "",
            "demo-owner",
            "moderation.read",
            None,
        )
        .await;
        assert_eq!(listed["items"].as_array().unwrap().len(), 2, "{name}");
    }
}

#[tokio::test]
async fn ua4_i3_rotating_client_key_stops_at_the_actor_ceiling() {
    for (name, fx) in moderation_fixtures(1, "disabled", 0, false).await {
        for index in 0..4 {
            let (status, created) = authed(
                &fx,
                "POST",
                "/v1/moderation/items",
                &moderation_submit(
                    "guest-1",
                    &format!("n{index}"),
                    &format!("ip-fixture-{index}"),
                ),
                "guest-1",
                "moderation.submit",
                Some(&format!("i3-{name}-{index}")),
            )
            .await;
            assert_eq!(status, 201, "{name} {index} {created}");
        }
        let (status, problem) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &moderation_submit("guest-1", "over", "ip-fixture-9"),
            "guest-1",
            "moderation.submit",
            Some(&format!("i3-over-{name}")),
        )
        .await;
        assert_eq!(status, 429, "{name} {problem}");
        assert_eq!(problem["code"], "rate_limited");
        let (_, listed) = authed(
            &fx,
            "GET",
            "/v1/moderation/items?status=all",
            "",
            "demo-owner",
            "moderation.read",
            None,
        )
        .await;
        assert_eq!(listed["items"].as_array().unwrap().len(), 4, "{name}");
    }
}

#[tokio::test]
async fn ua41_c01_parallel_same_token_has_one_winner() {
    for (name, fx) in moderation_fixtures(5, "disabled", 2, false).await {
        let token = aged_form_token();
        let body = json!({"author":"guest-1","body":"same token","filled_ms":0,"client_key":"ip-fixture-1","form_token": token}).to_string();
        let left_key = format!("ua41a-{name}");
        let right_key = format!("ua41b-{name}");
        let left = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &body,
            "guest-1",
            "moderation.submit",
            Some(&left_key),
        );
        let right = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &body,
            "guest-1",
            "moderation.submit",
            Some(&right_key),
        );
        let ((left_status, left_body), (right_status, right_body)) = tokio::join!(left, right);
        let mut statuses = [left_status, right_status];
        statuses.sort();
        assert_eq!(statuses, [201, 422], "{name} {left_body} {right_body}");
        let loser = if left_status == 422 {
            left_body
        } else {
            right_body
        };
        assert_eq!(loser["code"], "time_trap", "{name}");
        let (_, listed) = authed(
            &fx,
            "GET",
            "/v1/moderation/items?status=all",
            "",
            "demo-owner",
            "moderation.read",
            None,
        )
        .await;
        assert_eq!(listed["items"].as_array().unwrap().len(), 1, "{name}");
    }
}

#[tokio::test]
async fn ua41_stopword_folds_whitespace_invisibles_and_nfkc() {
    let attacks = [
        "buy now",
        "buy\u{00A0}now",
        "buy\u{2003}now",
        "buy\u{200B}now",
        "b\u{200B}uy-now",
        "buy\u{200C}-now",
        "buy\u{200D}now",
        "\u{FEFF}buy-now",
        "buy\u{00AD}now",
        "buy\tnow",
        "Buy\u{00A0}Now",
        "ｂｕｙ－ｎｏｗ",
        "casino\u{200B} link",
        "casinolink",
    ];
    for (name, fx) in moderation_fixtures(5, "disabled", 0, false).await {
        for (index, text) in attacks.iter().enumerate() {
            let (status, problem) = authed(
                &fx,
                "POST",
                "/v1/moderation/items",
                &moderation_submit("guest-1", text, "ip-fixture-1"),
                "guest-1",
                "moderation.submit",
                Some(&format!("ua41w-{name}-{index}")),
            )
            .await;
            assert_eq!(status, 422, "{name} {text:?} {problem}");
            assert_eq!(problem["code"], "stopword_hit", "{name} {text:?}");
        }
        let (status, created) = authed(
            &fx,
            "POST",
            "/v1/moderation/items",
            &moderation_submit("guest-1", "buy later", "ip-fixture-2"),
            "guest-1",
            "moderation.submit",
            Some(&format!("ua41ok-{name}")),
        )
        .await;
        assert_eq!(status, 201, "{name} {created}");
        let (_, listed) = authed(
            &fx,
            "GET",
            "/v1/moderation/items?status=all",
            "",
            "demo-owner",
            "moderation.read",
            None,
        )
        .await;
        assert_eq!(
            listed["items"].as_array().unwrap().len(),
            1,
            "{name} {listed}"
        );
        assert_eq!(listed["items"][0]["body"], "buy later");
    }
}

#[tokio::test]
async fn ua41_shared_fold_vectors_agree_on_both_fixtures() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/moderation/fold-classes.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let cases = doc["cases"].as_array().unwrap();
    for (name, fx) in moderation_fixtures(5, "disabled", 0, false).await {
        for (index, case) in cases.iter().enumerate() {
            let label = case["name"].as_str().unwrap();
            let expect = case["expect"].as_str().unwrap();
            let payload = json!({
                "author": "guest-1",
                "body": case["body"].as_str().unwrap(),
                "filled_ms": 0,
                "client_key": "ip-fixture-1",
                "form_token": aged_form_token(),
            })
            .to_string();
            let (status, response) = authed(
                &fx,
                "POST",
                "/v1/moderation/items",
                &payload,
                "guest-1",
                "moderation.submit",
                Some(&format!("ua41v-{name}-{index}")),
            )
            .await;
            match expect {
                "created" => assert_eq!(status, 201, "{name} {label} {response}"),
                "stopword_hit" => {
                    assert_eq!(status, 422, "{name} {label} {response}");
                    assert_eq!(response["code"], "stopword_hit", "{name} {label}");
                }
                "invalid_payload" => {
                    assert_eq!(status, 422, "{name} {label} {response}");
                    assert_eq!(response["code"], "invalid_payload", "{name} {label}");
                }
                other => panic!("{other}"),
            }
        }
        let (_, listed) = authed(
            &fx,
            "GET",
            "/v1/moderation/items?status=all",
            "",
            "demo-owner",
            "moderation.read",
            None,
        )
        .await;
        let items = listed["items"].as_array().unwrap();
        let mut stored: Vec<&str> = items
            .iter()
            .map(|item| item["body"].as_str().unwrap())
            .collect();
        stored.sort_unstable();
        let mut expected: Vec<&str> = cases
            .iter()
            .filter(|case| case["expect"] == "created")
            .map(|case| case["body"].as_str().unwrap())
            .collect();
        expected.sort_unstable();
        assert_eq!(stored, expected, "{name} {listed}");
        assert!(stored.iter().all(|body| !body.contains('\u{0000}')));
    }
}

#[tokio::test]
async fn ua41_db_teardown_is_one_statement_per_call_and_leaves_nothing() {
    let url = ephemeral_database("ua41").await;
    let name = url.split('?').next().unwrap().rsplit('/').next().unwrap();
    assert!(name.starts_with("ua41_"), "{name}");
    site_rust::drop_database(&url)
        .await
        .expect("first teardown");
    site_rust::drop_database(&url)
        .await
        .expect("dropping an absent database still reports success and zero leftovers");
}

#[tokio::test]
async fn cat1_v16_lists_catalog_and_keeps_older_manifests_quiet() {
    let current = rust_fixture("1.6.0").await;
    let (_, plain, _) = exchange(current.addr, "GET", "/.well-known/admin-adapter", b"", &[]).await;
    assert_eq!(plain["protocol_version"], "1.1.0");
    assert!(plain["modules"]
        .as_array()
        .unwrap()
        .iter()
        .all(|module| module["id"] != "catalog"));
    let (_, manifest, _) = exchange(
        current.addr,
        "GET",
        "/.well-known/admin-adapter?ua-protocol=1.6",
        b"",
        &[],
    )
    .await;
    assert_eq!(manifest["protocol_version"], "1.6.0");
    assert!(manifest["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|cap| cap == "catalog.read"));
    assert!(manifest["modules"]
        .as_array()
        .unwrap()
        .iter()
        .any(|module| {
            module["id"] == "catalog"
                && module["title"] == "Products"
                && module["capability"] == "catalog.read"
        }));
    let (status, items) = authed(
        &current,
        "GET",
        "/v1/catalog/items",
        "",
        "demo-owner",
        "catalog.read",
        None,
    )
    .await;
    assert_eq!(status, 200, "{items}");
    let listed = items["items"].as_array().unwrap();
    assert_eq!(listed.len(), 36, "the fixture lists the whole demo catalog");
    let grinder = listed.iter().find(|item| item["sku"] == "04").unwrap();
    assert_eq!(grinder["price"], 31);
    let older = rust_fixture("1.5.0").await;
    let (_, negotiated, _) = exchange(
        older.addr,
        "GET",
        "/.well-known/admin-adapter?ua-protocol=1.6",
        b"",
        &[],
    )
    .await;
    assert_eq!(negotiated["protocol_version"], "1.5.0");
    assert!(negotiated["modules"]
        .as_array()
        .unwrap()
        .iter()
        .all(|module| module["id"] != "catalog"));
    let (status, problem) = authed(
        &older,
        "GET",
        "/v1/catalog/items",
        "",
        "demo-owner",
        "catalog.read",
        None,
    )
    .await;
    assert_eq!(status, 409, "{problem}");
    assert_eq!(problem["code"], "incompatible_adapter");
}

#[test]
fn ua4_b01_ci_runs_moderation_browser() {
    let ci = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows/ci.yml"),
    )
    .unwrap();
    assert!(ci.contains("scripts/moderation-evidence.mjs"));
    assert!(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/moderation-evidence.mjs")
        .is_file());
}

#[tokio::test]
async fn tpl1_v17_lists_templates_and_keeps_older_manifests_quiet() {
    let current = rust_fixture("1.7.0").await;
    let (_, plain, _) = exchange(current.addr, "GET", "/.well-known/admin-adapter", b"", &[]).await;
    assert_eq!(plain["protocol_version"], "1.1.0");
    assert!(plain["modules"]
        .as_array()
        .unwrap()
        .iter()
        .all(|module| module["id"] != "templates"));
    let (_, manifest, _) = exchange(
        current.addr,
        "GET",
        "/.well-known/admin-adapter?ua-protocol=1.7",
        b"",
        &[],
    )
    .await;
    assert_eq!(manifest["protocol_version"], "1.7.0");
    assert!(manifest["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|cap| cap == "template.read"));
    assert!(manifest["modules"]
        .as_array()
        .unwrap()
        .iter()
        .any(|module| module["id"] == "templates" && module["title"] == "Templates"));
    let (status, body) = authed(
        &current,
        "GET",
        "/v1/templates",
        "",
        "demo-owner",
        "template.read",
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let names: Vec<_> = body["templates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["name"].as_str())
        .collect();
    assert!(names.contains(&"Product card"));
    assert!(names.contains(&"Product: main"));
    let main = body["templates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == "main")
        .unwrap();
    assert_eq!(main["speed"]["total_kb"], 649);
    assert_eq!(main["speed"]["estimate_tenths"], 32);
    assert_eq!(main["speed"]["over_kb"], 149);
    let (status, blocked) = authed(
        &current,
        "POST",
        "/v1/templates/main/publications",
        r#"{"acknowledge_over_budget":false,"step_up_at":0}"#,
        "demo-owner",
        "template.publish",
        Some("tpl1-publish-1"),
    )
    .await;
    assert_eq!(status, 401, "{blocked}");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let (status, notice) = authed(
        &current,
        "POST",
        "/v1/templates/main/publications",
        &format!(r#"{{"acknowledge_over_budget":false,"step_up_at":{now}}}"#),
        "demo-owner",
        "template.publish",
        Some("tpl1-publish-2"),
    )
    .await;
    assert_eq!(status, 200, "{notice}");
    assert_eq!(notice["published"], false);
    assert_eq!(notice["can_publish"], true);
    assert_eq!(notice["over_kb"], 149);
    let (status, published) = authed(
        &current,
        "POST",
        "/v1/templates/main/publications",
        &format!(r#"{{"acknowledge_over_budget":true,"step_up_at":{now}}}"#),
        "demo-owner",
        "template.publish",
        Some("tpl1-publish-3"),
    )
    .await;
    assert_eq!(status, 200, "{published}");
    assert_eq!(published["published_over_budget"], true);
    let (status, denied) = authed(
        &current,
        "PUT",
        "/v1/design/draft/tokens",
        r##"{"name":"--ua-ink","value":"#000000"}"##,
        "demo-viewer",
        "design.write",
        Some("tpl1-viewer"),
    )
    .await;
    assert_eq!(status, 403, "{denied}");
    let older = rust_fixture("1.6.0").await;
    let (status, problem) = authed(
        &older,
        "GET",
        "/v1/templates",
        "",
        "demo-owner",
        "template.read",
        None,
    )
    .await;
    assert_eq!(status, 409, "{problem}");
    assert_eq!(problem["code"], "incompatible_adapter");
}
