//! Guard reports, releases and restore (ARCH §5, §6, §9; ux-spec §6, §7).
//!
//! The shell measures the draft in the preview frame at 390 and 1440 for one page per touched scope
//! and posts the findings here, bound to the draft revision and the hash of the compiled CSS.
//! Publishing (owner only) re-checks the rules statically, requires such reports for every touched
//! scope at both widths, refuses on any error (a weight error can be confirmed), sends the CSS to the
//! adapter (`PUT /v1/design/layout`) and stores an immutable release. Restore of release N creates a
//! new release with N's rules and resets the draft to them as one undoable step.

use super::api::{
    apply, audited, bump, draft_named, draft_of_body, guard, live_release, lock_rev, need_rev,
    ops_to, problem_json, record_group, reply, rules_from_json, rules_in, rules_json, sha256_hex,
    snapshot, stale, store,
};
use super::compile::compile;
use super::guard::{
    decide, parse_findings, parse_sample, static_findings, touched, Report, WIDTHS,
};
use super::model::Rule;
use super::slots;
use crate::editor::ensure_publish;
use crate::{now_millis, AppState, Staff};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::collections::HashMap;

pub const MAX_CSS_BYTES: usize = 64 * 1024;

/// `POST /api/editor/layout/guard {draft?, rev, css_sha256, sample, width, findings[]}`.
pub async fn report(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let staff = match guard(&state, &headers, true).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    if body.len() > super::guard::MAX_REPORT_BYTES {
        return reply(
            413,
            "layout_guard",
            "Report too large",
            "the report is larger than 64 KB",
        );
    }
    let Ok(body) = serde_json::from_slice::<Value>(&body) else {
        return reply(
            400,
            "layout_guard",
            "Invalid report",
            "the report is not JSON",
        );
    };
    let draft = match draft_of_body(&body) {
        Ok(draft) => draft,
        Err(response) => return response,
    };
    let rev = match need_rev(&body) {
        Ok(rev) => rev,
        Err(response) => return response,
    };
    let Some(width) = body
        .get("width")
        .and_then(Value::as_i64)
        .filter(|w| WIDTHS.contains(w))
    else {
        return reply(
            400,
            "layout_guard",
            "Invalid report",
            "width is 390 or 1440",
        );
    };
    let Some(sample) = body
        .get("sample")
        .and_then(Value::as_str)
        .and_then(parse_sample)
    else {
        return reply(
            400,
            "layout_guard",
            "Invalid report",
            "sample is template|category|item",
        );
    };
    let findings = match parse_findings(body.get("findings").unwrap_or(&Value::Null), width) {
        Ok(findings) => findings,
        Err(detail) => return reply(400, "layout_guard", "Invalid report", detail),
    };
    let sha = body.get("css_sha256").and_then(Value::as_str).unwrap_or("");
    let (catalog, _) = match slots::catalog(&state, &staff, draft).await {
        Ok(found) => found,
        Err(response) => return response,
    };
    let result: Result<(), Response> = async {
        let mut tx = state.pool.begin().await.map_err(|_| store())?;
        let current = lock_rev(&mut tx, draft).await?;
        if current != rev {
            return Err(stale(current));
        }
        let rules: Vec<Rule> = rules_in(&mut tx, draft, &catalog).await?.into_values().collect();
        if sha256_hex(&compile(&rules)) != sha {
            return Err(reply(409, "layout_guard_stale", "Report is stale", "the report was measured on other CSS"));
        }
        sqlx::query("INSERT INTO ly_guard_reports (draft_id, rev, css_sha256, sample, width, findings, actor, at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT (draft_id, rev, css_sha256, sample, width) DO UPDATE SET findings = EXCLUDED.findings, actor = EXCLUDED.actor, at = EXCLUDED.at")
            .bind(draft)
            .bind(rev)
            .bind(sha)
            .bind(sample.key())
            .bind(width as i32)
            .bind(Value::Array(findings.iter().map(|f| f.to_json()).collect()).to_string())
            .bind(&staff.actor)
            .bind(now_millis())
            .execute(&mut *tx)
            .await
            .map_err(|_| store())?;
        tx.commit().await.map_err(|_| store())
    }
    .await;
    match result {
        Ok(()) => Json(json!({"stored": true, "findings": findings.len()})).into_response(),
        Err(response) => response,
    }
}

pub async fn list(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = guard(&state, &headers, false).await {
        return response;
    }
    let draft = match draft_named(query.get("draft").map(String::as_str)) {
        Ok(draft) => draft,
        Err(response) => return response,
    };
    let rows = sqlx::query_as::<_, (i32, String, i32, Option<i32>, bool, String, i64, String)>(
        "SELECT number, sha256, css_bytes, restored_from, delivered, published_by, published_at, rules FROM ly_releases WHERE draft_id = $1 ORDER BY number DESC LIMIT 50",
    )
    .bind(draft)
    .fetch_all(&state.pool)
    .await;
    let Ok(rows) = rows else {
        return store();
    };
    let live = rows.first().map(|row| row.0);
    let items: Vec<Value> = rows
        .into_iter()
        .map(
            |(number, sha256, css_bytes, restored_from, delivered, by, at, rules)| {
                let count = serde_json::from_str::<Value>(&rules)
                    .ok()
                    .and_then(|v| v.as_array().map(Vec::len))
                    .unwrap_or(0);
                json!({
                    "number": number,
                    "sha256": sha256,
                    "css_bytes": css_bytes,
                    "restored_from": restored_from,
                    "delivered": delivered,
                    "published_by": by,
                    "published_at": at,
                    "rules": count,
                    "live": Some(number) == live,
                })
            },
        )
        .collect();
    Json(json!({"items": items})).into_response()
}

/// Sends the release CSS to the adapter. `Ok(false)` when the adapter does not take layout CSS
/// (404/405: older adapters), an error for every other failure so nothing half-published is stored.
async fn deliver(
    state: &AppState,
    staff: &Staff,
    draft: &str,
    number: i32,
    sha: &str,
    css: &str,
) -> Result<bool, Response> {
    let body = json!({"page": draft, "number": number, "sha256": sha, "css": css}).to_string();
    let response = crate::call(
        state,
        staff,
        "PUT",
        "/v1/design/layout",
        body.into_bytes(),
        "layout.publish",
        Some(format!("layout-{draft}-{number}-{}", &sha[..16])),
        Vec::new(),
    )
    .await?;
    match response.status {
        200..=299 => Ok(true),
        404 | 405 => Ok(false),
        _ => Err(reply(
            502,
            "layout_delivery",
            "Site did not take the layout",
            "the site refused the layout stylesheet",
        )),
    }
}

async fn next_number(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    draft: &str,
) -> Result<i32, Response> {
    sqlx::query_scalar("SELECT COALESCE(MAX(number), 0) + 1 FROM ly_releases WHERE draft_id = $1")
        .bind(draft)
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| store())
}

#[allow(clippy::too_many_arguments)]
async fn insert_release(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    draft: &str,
    number: i32,
    rules: &[Rule],
    css: &str,
    guard: &Value,
    restored_from: Option<i32>,
    delivered: bool,
    actor: &str,
) -> Result<(), Response> {
    let op_id: Option<i64> =
        sqlx::query_scalar("SELECT MAX(id) FROM ly_ops WHERE draft_id = $1 AND NOT undone")
            .bind(draft)
            .fetch_one(&mut **tx)
            .await
            .map_err(|_| store())?;
    sqlx::query("INSERT INTO ly_releases (draft_id, number, rules, css, sha256, css_bytes, guard, op_id, restored_from, delivered, published_by, published_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)")
        .bind(draft)
        .bind(number)
        .bind(rules_json(rules))
        .bind(css)
        .bind(sha256_hex(css))
        .bind(css.len() as i32)
        .bind(guard.to_string())
        .bind(op_id)
        .bind(restored_from)
        .bind(delivered)
        .bind(actor)
        .bind(now_millis())
        .execute(&mut **tx)
        .await
        .map_err(|_| store())?;
    Ok(())
}

fn blocked(verdict: &super::guard::Verdict) -> Response {
    let mut reasons: Vec<String> = verdict
        .blocking
        .iter()
        .map(|f| format!("{}: {}", f.code, f.detail))
        .collect();
    reasons.extend(verdict.missing.iter().map(|m| format!("not checked: {m}")));
    let mut body = verdict.to_json();
    body["type"] = json!("urn:ua:problem:layout_blocked");
    body["title"] = json!("Publishing is blocked");
    body["status"] = json!(422);
    body["detail"] = json!(reasons.join("; "));
    problem_json(StatusCode::UNPROCESSABLE_ENTITY, body)
}

async fn reports_for(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    draft: &str,
    rev: i64,
    sha: &str,
) -> Result<Vec<Report>, Response> {
    let rows = sqlx::query_as::<_, (String, i32, String)>(
        "SELECT sample, width, findings FROM ly_guard_reports WHERE draft_id = $1 AND rev = $2 AND css_sha256 = $3",
    )
    .bind(draft)
    .bind(rev)
    .bind(sha)
    .fetch_all(&mut **tx)
    .await
    .map_err(|_| store())?;
    Ok(rows
        .into_iter()
        .filter_map(|(sample, width, findings)| {
            let findings: Value = serde_json::from_str(&findings).ok()?;
            Some(Report {
                sample: parse_sample(&sample)?,
                width: i64::from(width),
                findings: parse_findings(&findings, i64::from(width)).ok()?,
            })
        })
        .collect())
}

async fn publisher(state: &AppState, headers: &HeaderMap) -> Result<Staff, Response> {
    let staff = guard(state, headers, true).await?;
    ensure_publish(state, &staff).await?;
    Ok(staff)
}

/// `POST /api/editor/layout/releases {draft?, rev, confirm_weight?}` (owner).
pub async fn publish(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let staff = match publisher(&state, &headers).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    let draft = match draft_of_body(&body) {
        Ok(draft) => draft,
        Err(response) => return response,
    };
    let rev = match need_rev(&body) {
        Ok(rev) => rev,
        Err(response) => return response,
    };
    let confirm_weight = body.get("confirm_weight").and_then(Value::as_bool) == Some(true);
    let (catalog, source) = match slots::catalog(&state, &staff, draft).await {
        Ok(found) => found,
        Err(response) => return response,
    };
    let result: Result<(i32, String, bool, Value), Response> = async {
        let mut tx = state.pool.begin().await.map_err(|_| store())?;
        let current = lock_rev(&mut tx, draft).await?;
        if current != rev {
            return Err(stale(current));
        }
        let rules: Vec<Rule> = rules_in(&mut tx, draft, &catalog)
            .await?
            .into_values()
            .collect();
        let css = compile(&rules);
        if css.len() > MAX_CSS_BYTES {
            return Err(reply(
                422,
                "layout_budget",
                "Layout too large",
                "the layout stylesheet is larger than 64 KB",
            ));
        }
        let sha = sha256_hex(&css);
        let live = live_release(&mut tx, draft, &catalog).await?;
        let scopes = touched(
            &rules,
            live.as_ref().map(|l| l.rules.as_slice()).unwrap_or(&[]),
        );
        if scopes.is_empty() {
            return Err(reply(
                409,
                "layout_unchanged",
                "Nothing to publish",
                "the draft equals the live release",
            ));
        }
        let reports = reports_for(&mut tx, draft, rev, &sha).await?;
        let verdict = decide(
            static_findings(&rules, &catalog),
            &scopes,
            &reports,
            confirm_weight,
        );
        if !verdict.ok() {
            return Err(blocked(&verdict));
        }
        let number = next_number(&mut tx, draft).await?;
        let delivered = deliver(&state, &staff, draft, number, &sha, &css).await?;
        let summary = verdict.to_json();
        insert_release(
            &mut tx,
            draft,
            number,
            &rules,
            &css,
            &summary,
            None,
            delivered,
            &staff.actor,
        )
        .await?;
        tx.commit().await.map_err(|_| store())?;
        Ok((number, sha, delivered, summary))
    }
    .await;
    let (number, sha, delivered, summary) = match result {
        Ok(found) => found,
        Err(response) => return response,
    };
    if let Err(response) = audited(&state, &staff.actor, &format!("layout.release.{number}")).await
    {
        return response;
    }
    let snapshot = match snapshot(&state, draft, &catalog, source).await {
        Ok(snapshot) => snapshot,
        Err(response) => return response,
    };
    Json(json!({"number": number, "sha256": sha, "delivered": delivered, "guard": summary, "draft": snapshot}))
        .into_response()
}

/// `POST /api/editor/layout/releases/{n}/restore {draft?, rev}` (owner). Forward-only: release N's
/// rules become a new release (same CSS, same hash) and the draft is reset to them in one step.
/// Restoring the release that is already live returns it unchanged.
pub async fn restore(
    State(state): State<AppState>,
    Path(number): Path<i32>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let staff = match publisher(&state, &headers).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    let draft = match draft_of_body(&body) {
        Ok(draft) => draft,
        Err(response) => return response,
    };
    let rev = match need_rev(&body) {
        Ok(rev) => rev,
        Err(response) => return response,
    };
    let (catalog, source) = match slots::catalog(&state, &staff, draft).await {
        Ok(found) => found,
        Err(response) => return response,
    };
    let result: Result<(i32, String, bool, bool), Response> = async {
        let mut tx = state.pool.begin().await.map_err(|_| store())?;
        let current = lock_rev(&mut tx, draft).await?;
        if current != rev {
            return Err(stale(current));
        }
        let Some((rules_text, sha)) = sqlx::query_as::<_, (String, String)>(
            "SELECT rules, sha256 FROM ly_releases WHERE draft_id = $1 AND number = $2",
        )
        .bind(draft)
        .bind(number)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| store())?
        else {
            return Err(reply(
                404,
                "layout_release",
                "No such release",
                "no such release",
            ));
        };
        let rules = rules_from_json(&rules_text, &catalog);
        let live = live_release(&mut tx, draft, &catalog).await?;
        let before = rules_in(&mut tx, draft, &catalog).await?;
        let reset = ops_to(&before, &rules);
        let label = format!("Restore release {number}");
        if !reset.is_empty() {
            let (inverse, _) = apply(&mut tx, draft, &before, &reset, &staff.actor).await?;
            record_group(&mut tx, draft, "", &label, &reset, &inverse, &staff.actor).await?;
            bump(&mut tx, draft, &staff.actor).await?;
        }
        if let Some(live) = live.filter(|live| live.sha256 == sha) {
            tx.commit().await.map_err(|_| store())?;
            return Ok((live.number, sha, true, false));
        }
        let css = compile(&rules);
        let new_sha = sha256_hex(&css);
        let next = next_number(&mut tx, draft).await?;
        let delivered = deliver(&state, &staff, draft, next, &new_sha, &css).await?;
        insert_release(
            &mut tx,
            draft,
            next,
            &rules,
            &css,
            &json!({"restored_from": number}),
            Some(number),
            delivered,
            &staff.actor,
        )
        .await?;
        tx.commit().await.map_err(|_| store())?;
        Ok((next, new_sha, delivered, true))
    }
    .await;
    let (number_now, sha, delivered, created) = match result {
        Ok(found) => found,
        Err(response) => return response,
    };
    if created {
        if let Err(response) =
            audited(&state, &staff.actor, &format!("layout.restore.{number}")).await
        {
            return response;
        }
    }
    let snapshot = match snapshot(&state, draft, &catalog, source).await {
        Ok(snapshot) => snapshot,
        Err(response) => return response,
    };
    Json(json!({"number": number_now, "sha256": sha, "delivered": delivered, "created": created, "restored_from": number, "draft": snapshot}))
        .into_response()
}
