use adapter_protocol::SigningKey;
use site_rust::{demo_policy, drop_database, ephemeral_database, spawn, FixtureConfig};

#[tokio::main]
async fn main() {
    let protocol = std::env::var("FIXTURE_PROTOCOL").unwrap_or_else(|_| "1.1.0".into());
    let mut policy = demo_policy();
    if let Ok(actor) = std::env::var("FIXTURE_STAFF_ACTOR") {
        let mut grants = policy.get("owner").cloned().unwrap_or_default();
        grants.insert("staff.upsert".into());
        policy.insert(actor, grants);
    }
    // FIXTURE_DATABASE_URL names a database the caller owns (kept). Without it the fixture creates
    // a fresh `browser_<uuid>` database and drops it again on SIGTERM or Ctrl+C, so restarts do not
    // leave one database behind each time.
    let (database_url, owned) = match std::env::var("FIXTURE_DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => (url, false),
        _ => (ephemeral_database("browser").await, true),
    };
    let running = spawn(FixtureConfig {
        database_url: database_url.clone(),
        keys: vec![SigningKey {
            id: "k".into(),
            secret: vec![0x11; 32],
            not_before: 0,
            not_after: i64::MAX / 2,
        }],
        policy,
        protocol,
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
    let addr = running.base.trim_start_matches("http://");
    println!("ua-fixture-listen {addr}");
    let _ = std::io::Write::flush(&mut std::io::stdout());
    let mut terminate =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signal");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate.recv() => {}
    }
    drop(running);
    if owned {
        if let Err(err) = drop_database(&database_url).await {
            eprintln!("ua-fixture-teardown {err:?}");
        }
    }
}
