//! `/api/editor/layout*`: the working layout draft. Every write is validated by
//! `model::parse_rule` (nothing outside the grammar is stored), checked against the draft revision
//! (stale writes are 409) and recorded as an op group with its inverse, so undo and redo live on the
//! server and survive reload. Consecutive writes of one group within `COALESCE_MS` are one step.
//! Publishing and restoring releases live in `release.rs`, the slot catalog in `slots.rs`.

use super::compile::compile;
use super::model::{parse_rule, Problem, Rule, RuleId, SlotCatalog};
use super::slots;
use crate::editor::{editor_mutation, ensure_edit, session};
use crate::{now_millis, problem, record, AppState, Staff};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Transaction};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Drafts the editor can write: product pages and Journal articles.
pub const DRAFTS: [&str; 2] = ["product", "journal"];
pub const DRAFT: &str = "product";
pub const COALESCE_MS: i64 = 800;
pub const MAX_OPS: usize = 64;
pub const MAX_RULES: usize = 400;
pub const HISTORY_ROWS: i64 = 100;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Op {
    Set(Rule),
    Unset(RuleId),
}

impl Op {
    pub(crate) fn key(&self) -> String {
        match self {
            Op::Set(rule) => rule.key(),
            Op::Unset(id) => id.key(),
        }
    }
    fn to_json(&self) -> Value {
        match self {
            Op::Set(rule) => json!({"op": "set", "rule": rule.to_json()}),
            Op::Unset(id) => json!({"op": "unset", "key": id.key()}),
        }
    }
}

fn parse_op(raw: &Value, catalog: &SlotCatalog) -> Result<Op, Problem> {
    match raw.get("op").and_then(Value::as_str) {
        Some("set") => parse_rule(raw.get("rule").unwrap_or(&Value::Null), catalog).map(Op::Set),
        Some("unset") => raw
            .get("key")
            .and_then(Value::as_str)
            .and_then(RuleId::parse)
            .filter(|id| catalog.slots.contains_key(id.node.as_str()))
            .map(Op::Unset)
            .ok_or(Problem {
                code: "key",
                node: "?".into(),
                detail: "rule key is not a known identity".into(),
            }),
        _ => Err(Problem {
            code: "shape",
            node: "?".into(),
            detail: "op is neither set nor unset".into(),
        }),
    }
}

pub(crate) fn reply(
    status: u16,
    code: &'static str,
    title: &'static str,
    detail: &str,
) -> Response {
    problem(adapter_protocol::Problem::new(status, code, title, detail))
}

pub(crate) fn store() -> Response {
    reply(
        500,
        "layout_store",
        "Layout store",
        "the layout draft was not saved",
    )
}

pub(crate) fn problem_json(status: StatusCode, body: Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/problem+json")],
        body.to_string(),
    )
        .into_response()
}

fn invalid(problems: &[Problem]) -> Response {
    problem_json(
        StatusCode::UNPROCESSABLE_ENTITY,
        json!({
            "type": "urn:ua:problem:layout_invalid",
            "title": "Invalid layout rule",
            "status": 422,
            "detail": problems.first().map(|p| p.detail.clone()).unwrap_or_default(),
            "problems": problems.iter().map(Problem::to_json).collect::<Vec<_>>(),
        }),
    )
}

pub(crate) fn sha256_hex(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// The draft named by `?draft=` or `{"draft": ...}`; product pages when absent.
pub(crate) fn draft_named(raw: Option<&str>) -> Result<&'static str, Response> {
    match raw {
        None => Ok(DRAFT),
        Some(name) => DRAFTS.iter().copied().find(|d| *d == name).ok_or_else(|| {
            reply(
                400,
                "layout_invalid",
                "Invalid layout rule",
                "unknown draft",
            )
        }),
    }
}

pub(crate) fn draft_of_body(body: &Value) -> Result<&'static str, Response> {
    draft_named(body.get("draft").and_then(Value::as_str))
}

type Row = (String, String, String, String, String, String, bool);

fn rule_from_row(row: Row, catalog: &SlotCatalog) -> Option<Rule> {
    let (node, prop, level, key, bp, value, advanced) = row;
    let value: Value = serde_json::from_str(&value).ok()?;
    let mut raw = json!({"node": node, "scope": {"level": level, "key": key}, "bp": bp, "set": {"prop": prop, "value": value}});
    if advanced {
        raw["advanced"] = json!(true);
    }
    parse_rule(&raw, catalog).ok()
}

pub(crate) async fn rules_in(
    tx: &mut Transaction<'_, Postgres>,
    draft: &str,
    catalog: &SlotCatalog,
) -> Result<BTreeMap<String, Rule>, Response> {
    let rows = sqlx::query_as::<_, Row>(
        "SELECT node, prop, scope_level, scope_key, bp, value, advanced FROM ly_rules WHERE draft_id = $1",
    )
    .bind(draft)
    .fetch_all(&mut **tx)
    .await
    .map_err(|_| store())?;
    Ok(rows
        .into_iter()
        .filter_map(|row| rule_from_row(row, catalog))
        .map(|rule| (rule.key(), rule))
        .collect())
}

/// Rules stored as JSON (releases): each is parsed again, so nothing outside the grammar returns.
pub(crate) fn rules_from_json(text: &str, catalog: &SlotCatalog) -> Vec<Rule> {
    serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|raw| parse_rule(raw, catalog).ok())
        .collect()
}

pub(crate) fn rules_json(rules: &[Rule]) -> String {
    Value::Array(rules.iter().map(Rule::to_json).collect()).to_string()
}

pub(crate) struct Live {
    pub number: i32,
    pub sha256: String,
    pub rules: Vec<Rule>,
}

pub(crate) async fn live_release(
    tx: &mut Transaction<'_, Postgres>,
    draft: &str,
    catalog: &SlotCatalog,
) -> Result<Option<Live>, Response> {
    let row = sqlx::query_as::<_, (i32, String, String)>(
        "SELECT number, sha256, rules FROM ly_releases WHERE draft_id = $1 ORDER BY number DESC LIMIT 1",
    )
    .bind(draft)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| store())?;
    Ok(row.map(|(number, sha256, rules)| Live {
        number,
        sha256,
        rules: rules_from_json(&rules, catalog),
    }))
}

/// Rules, revision, history depth and live release of the draft, plus the compiled CSS.
/// Size of the compiled product layout draft (what `<link data-ua-layout>` would carry).
pub(crate) async fn draft_css_bytes(state: &AppState, staff: &Staff) -> Result<usize, Response> {
    let (catalog, _) = slots::catalog(state, staff, DRAFT).await?;
    let mut tx = state.pool.begin().await.map_err(|_| store())?;
    let rules = rules_in(&mut tx, DRAFT, &catalog).await?;
    tx.commit().await.map_err(|_| store())?;
    let list: Vec<Rule> = rules.into_values().collect();
    Ok(compile(&list).len())
}

pub(crate) async fn snapshot(
    state: &AppState,
    draft: &str,
    catalog: &SlotCatalog,
    source: &str,
) -> Result<Value, Response> {
    let mut tx = state.pool.begin().await.map_err(|_| store())?;
    let rules = rules_in(&mut tx, draft, catalog).await?;
    let rev: i64 = sqlx::query_scalar("SELECT rev FROM ly_drafts WHERE id = $1")
        .bind(draft)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| store())?;
    let (undo, redo): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*) FILTER (WHERE NOT undone), COUNT(*) FILTER (WHERE undone) FROM ly_ops WHERE draft_id = $1",
    )
    .bind(draft)
    .fetch_one(&mut *tx)
    .await
    .map_err(|_| store())?;
    let live = live_release(&mut tx, draft, catalog).await?;
    tx.commit().await.map_err(|_| store())?;
    let list: Vec<Rule> = rules.into_values().collect();
    let css = compile(&list);
    let touched = super::guard::touched(
        &list,
        live.as_ref()
            .map(|live| live.rules.as_slice())
            .unwrap_or(&[]),
    );
    let dirty = !touched.is_empty();
    Ok(json!({
        "draft": draft,
        "rev": rev,
        "rules": list.iter().map(Rule::to_json).collect::<Vec<_>>(),
        "css_sha256": sha256_hex(&css),
        "css": css,
        "history": {"undo": undo, "redo": redo},
        "live": live.map(|live| json!({"number": live.number, "sha256": live.sha256})),
        "dirty": dirty,
        "touched": touched
            .iter()
            .map(|(level, key)| json!({"level": level.as_str(), "key": key}))
            .collect::<Vec<_>>(),
        "slots_source": source,
    }))
}

/// Writes the touched identities and returns the inverse ops of `ops` against `before`.
pub(crate) async fn apply(
    tx: &mut Transaction<'_, Postgres>,
    draft: &str,
    before: &BTreeMap<String, Rule>,
    ops: &[Op],
    actor: &str,
) -> Result<(Vec<Op>, BTreeMap<String, Rule>), Response> {
    let mut after = before.clone();
    let mut inverse: Vec<Op> = Vec::new();
    let mut touched: Vec<String> = Vec::new();
    for op in ops {
        let key = op.key();
        if !touched.contains(&key) {
            touched.push(key.clone());
            inverse.push(match before.get(&key) {
                Some(rule) => Op::Set(rule.clone()),
                None => Op::Unset(RuleId::parse(&key).ok_or_else(store)?),
            });
        }
        match op {
            Op::Set(rule) => {
                after.insert(key, rule.clone());
            }
            Op::Unset(_) => {
                after.remove(&key);
            }
        }
    }
    let now = now_millis();
    for key in &touched {
        let id = RuleId::parse(key).ok_or_else(store)?;
        sqlx::query("DELETE FROM ly_rules WHERE draft_id = $1 AND node = $2 AND prop = $3 AND scope_level = $4 AND scope_key = $5 AND bp = $6")
            .bind(draft)
            .bind(id.node.as_str())
            .bind(id.prop.as_str())
            .bind(id.scope.level.as_str())
            .bind(id.scope.key.as_str())
            .bind(id.bp.as_str())
            .execute(&mut **tx)
            .await
            .map_err(|_| store())?;
        if let Some(rule) = after.get(key) {
            sqlx::query("INSERT INTO ly_rules (draft_id, node, prop, scope_level, scope_key, bp, value, advanced, updated_by, updated_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)")
                .bind(draft)
                .bind(rule.node.as_str())
                .bind(rule.set.prop().as_str())
                .bind(rule.scope.level.as_str())
                .bind(rule.scope.key.as_str())
                .bind(rule.bp.as_str())
                .bind(rule.set.value_json().to_string())
                .bind(rule.advanced)
                .bind(actor)
                .bind(now)
                .execute(&mut **tx)
                .await
                .map_err(|_| store())?;
        }
    }
    inverse.reverse();
    Ok((inverse, after))
}

/// Ops that turn `before` into exactly `target` (used by restore).
pub(crate) fn ops_to(before: &BTreeMap<String, Rule>, target: &[Rule]) -> Vec<Op> {
    let wanted: BTreeMap<String, &Rule> = target.iter().map(|rule| (rule.key(), rule)).collect();
    let mut out: Vec<Op> = Vec::new();
    for (key, rule) in before {
        if !wanted.contains_key(key) {
            out.push(Op::Unset(RuleId {
                node: rule.node.clone(),
                prop: rule.set.prop(),
                scope: rule.scope.clone(),
                bp: rule.bp,
            }));
        }
    }
    for (key, rule) in &wanted {
        if before.get(key) != Some(*rule) {
            out.push(Op::Set((*rule).clone()));
        }
    }
    out
}

pub(crate) async fn lock_rev(
    tx: &mut Transaction<'_, Postgres>,
    draft: &str,
) -> Result<i64, Response> {
    sqlx::query_scalar("SELECT rev FROM ly_drafts WHERE id = $1 FOR UPDATE")
        .bind(draft)
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| store())
}

pub(crate) async fn bump(
    tx: &mut Transaction<'_, Postgres>,
    draft: &str,
    actor: &str,
) -> Result<(), Response> {
    sqlx::query(
        "UPDATE ly_drafts SET rev = rev + 1, updated_by = $2, updated_at = $3 WHERE id = $1",
    )
    .bind(draft)
    .bind(actor)
    .bind(now_millis())
    .execute(&mut **tx)
    .await
    .map(|_| ())
    .map_err(|_| store())
}

pub(crate) fn stale(current: i64) -> Response {
    problem_json(
        StatusCode::CONFLICT,
        json!({
            "type": "urn:ua:problem:layout_stale",
            "title": "Layout changed",
            "status": 409,
            "detail": "someone changed the layout; reload and try again",
            "rev": current,
        }),
    )
}

pub(crate) fn ops_json(ops: &[Op]) -> String {
    Value::Array(ops.iter().map(Op::to_json).collect()).to_string()
}

fn ops_from(text: &str, catalog: &SlotCatalog) -> Option<Vec<Op>> {
    let list: Value = serde_json::from_str(text).ok()?;
    list.as_array()?
        .iter()
        .map(|raw| parse_op(raw, catalog).ok())
        .collect()
}

/// Forward ops of a merged step: the last write of each identity, in first-touch order.
fn merge_forward(old: &[Op], new: &[Op]) -> Vec<Op> {
    let mut out: Vec<Op> = old.to_vec();
    for op in new {
        match out.iter_mut().find(|item| item.key() == op.key()) {
            Some(slot) => *slot = op.clone(),
            None => out.push(op.clone()),
        }
    }
    out
}

/// Inverse ops of a merged step: the state before the FIRST write of each identity.
fn merge_inverse(old: &[Op], new: &[Op]) -> Vec<Op> {
    let mut out: Vec<Op> = new
        .iter()
        .filter(|op| !old.iter().any(|item| item.key() == op.key()))
        .cloned()
        .collect();
    out.extend(old.iter().cloned());
    out
}

pub(crate) async fn guard(
    state: &AppState,
    headers: &HeaderMap,
    mutation: bool,
) -> Result<Staff, Response> {
    let staff = session(state, headers).await?;
    ensure_edit(state, &staff).await?;
    if mutation {
        editor_mutation(state, headers, &staff)?;
    }
    Ok(staff)
}

pub(crate) async fn audited(state: &AppState, actor: &str, result: &str) -> Result<(), Response> {
    record(state, actor, "template.write", "editor", None, result)
        .await
        .map_err(|_| {
            reply(
                503,
                "audit_unavailable",
                "Audit unavailable",
                "the layout change was not recorded",
            )
        })
}

/// Records one op group (a new edit truncates the undone branch) and returns nothing else.
pub(crate) async fn record_group(
    tx: &mut Transaction<'_, Postgres>,
    draft: &str,
    group: &str,
    label: &str,
    forward: &[Op],
    inverse: &[Op],
    actor: &str,
) -> Result<(), Response> {
    sqlx::query("DELETE FROM ly_ops WHERE draft_id = $1 AND undone")
        .bind(draft)
        .execute(&mut **tx)
        .await
        .map_err(|_| store())?;
    let now = now_millis();
    sqlx::query("INSERT INTO ly_ops (draft_id, group_key, label, forward, inverse, actor, started_at, at) VALUES ($1,$2,$3,$4,$5,$6,$7,$7)")
        .bind(draft)
        .bind(group)
        .bind(label)
        .bind(ops_json(forward))
        .bind(ops_json(inverse))
        .bind(actor)
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(|_| store())?;
    Ok(())
}

pub async fn layout(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let staff = match guard(&state, &headers, false).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    let draft = match draft_named(query.get("draft").map(String::as_str)) {
        Ok(draft) => draft,
        Err(response) => return response,
    };
    let (catalog, source) = match slots::catalog(&state, &staff, draft).await {
        Ok(found) => found,
        Err(response) => return response,
    };
    match snapshot(&state, draft, &catalog, source).await {
        Ok(body) => Json(body).into_response(),
        Err(response) => response,
    }
}

pub async fn slots(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let staff = match guard(&state, &headers, false).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    let draft = match draft_named(query.get("draft").map(String::as_str)) {
        Ok(draft) => draft,
        Err(response) => return response,
    };
    match slots::catalog(&state, &staff, draft).await {
        Ok((catalog, source)) => {
            Json(json!({"page": draft, "slots": catalog.to_json(), "source": source}))
                .into_response()
        }
        Err(response) => response,
    }
}

fn rev_of(body: &Value) -> Option<i64> {
    body.get("rev").and_then(Value::as_i64)
}

pub(crate) fn need_rev(body: &Value) -> Result<i64, Response> {
    rev_of(body).ok_or_else(|| {
        reply(
            400,
            "layout_invalid",
            "Invalid layout rule",
            "rev is required",
        )
    })
}

pub async fn ops(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let staff = match guard(&state, &headers, true).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    let draft = match draft_of_body(&body) {
        Ok(draft) => draft,
        Err(response) => return response,
    };
    let (catalog, source) = match slots::catalog(&state, &staff, draft).await {
        Ok(found) => found,
        Err(response) => return response,
    };
    let rev = match need_rev(&body) {
        Ok(rev) => rev,
        Err(response) => return response,
    };
    let Some(list) = body.get("ops").and_then(Value::as_array) else {
        return reply(
            400,
            "layout_invalid",
            "Invalid layout rule",
            "ops is required",
        );
    };
    if list.is_empty() || list.len() > MAX_OPS {
        return reply(
            400,
            "layout_invalid",
            "Invalid layout rule",
            "1 to 64 ops per request",
        );
    }
    let group = body.get("group").and_then(Value::as_str).unwrap_or("");
    if group.len() > 160 || group.chars().any(|c| c.is_control()) {
        return reply(
            400,
            "layout_invalid",
            "Invalid layout rule",
            "group is not a group key",
        );
    }
    let label = body
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or("layout");
    let label: String = label.chars().filter(|c| !c.is_control()).take(80).collect();
    let mut problems = Vec::new();
    let mut parsed = Vec::new();
    for raw in list {
        match parse_op(raw, &catalog) {
            Ok(op) => parsed.push(op),
            Err(found) => problems.push(found),
        }
    }
    if !problems.is_empty() {
        return invalid(&problems);
    }
    let result: Result<(), Response> = async {
        let mut tx = state.pool.begin().await.map_err(|_| store())?;
        let current = lock_rev(&mut tx, draft).await?;
        if current != rev {
            return Err(stale(current));
        }
        let before = rules_in(&mut tx, draft, &catalog).await?;
        let (inverse, after) = apply(&mut tx, draft, &before, &parsed, &staff.actor).await?;
        if after.len() > MAX_RULES {
            return Err(invalid(&[Problem {
                code: "budget",
                node: "*".into(),
                detail: format!("more than {MAX_RULES} layout rules"),
            }]));
        }
        let dropped = sqlx::query("DELETE FROM ly_ops WHERE draft_id = $1 AND undone")
            .bind(draft)
            .execute(&mut *tx)
            .await
            .map_err(|_| store())?
            .rows_affected();
        let now = now_millis();
        let last = sqlx::query_as::<_, (i64, String, String, String, String, i64)>(
            "SELECT id, group_key, actor, forward, inverse, at FROM ly_ops WHERE draft_id = $1 ORDER BY id DESC LIMIT 1",
        )
        .bind(draft)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| store())?;
        let merge = last.filter(|(_, key, actor, _, _, at)| {
            dropped == 0 && !group.is_empty() && key == group && *actor == staff.actor && now - at <= COALESCE_MS
        });
        match merge {
            Some((id, _, _, forward, old_inverse, _)) => {
                let old_forward = ops_from(&forward, &catalog).ok_or_else(store)?;
                let old_inverse = ops_from(&old_inverse, &catalog).ok_or_else(store)?;
                sqlx::query("UPDATE ly_ops SET forward = $2, inverse = $3, at = $4 WHERE id = $1")
                    .bind(id)
                    .bind(ops_json(&merge_forward(&old_forward, &parsed)))
                    .bind(ops_json(&merge_inverse(&old_inverse, &inverse)))
                    .bind(now)
                    .execute(&mut *tx)
                    .await
                    .map_err(|_| store())?;
            }
            None => {
                record_group(&mut tx, draft, group, &label, &parsed, &inverse, &staff.actor).await?;
            }
        }
        bump(&mut tx, draft, &staff.actor).await?;
        tx.commit().await.map_err(|_| store())
    }
    .await;
    if let Err(response) = result {
        return response;
    }
    if let Err(response) = audited(&state, &staff.actor, "layout").await {
        return response;
    }
    match snapshot(&state, draft, &catalog, source).await {
        Ok(body) => Json(body).into_response(),
        Err(response) => response,
    }
}

fn keys_of(ops: &[Op]) -> BTreeSet<String> {
    ops.iter().map(Op::key).collect()
}

/// Undo takes this person's latest step; redo their most recently undone one. A step whose rules
/// someone else changed afterwards is not undone behind their back (409 with their names).
async fn step(state: AppState, headers: HeaderMap, body: Value, undo: bool) -> Response {
    let staff = match guard(&state, &headers, true).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    let draft = match draft_of_body(&body) {
        Ok(draft) => draft,
        Err(response) => return response,
    };
    let (catalog, source) = match slots::catalog(&state, &staff, draft).await {
        Ok(found) => found,
        Err(response) => return response,
    };
    let rev = match need_rev(&body) {
        Ok(rev) => rev,
        Err(response) => return response,
    };
    let result: Result<(), Response> = async {
        let mut tx = state.pool.begin().await.map_err(|_| store())?;
        let current = lock_rev(&mut tx, draft).await?;
        if current != rev {
            return Err(stale(current));
        }
        let query = if undo {
            "SELECT id, forward, inverse FROM ly_ops WHERE draft_id = $1 AND actor = $2 AND NOT undone ORDER BY id DESC LIMIT 1"
        } else {
            "SELECT id, forward, inverse FROM ly_ops WHERE draft_id = $1 AND actor = $2 AND undone ORDER BY id ASC LIMIT 1"
        };
        let Some((id, forward, inverse)) = sqlx::query_as::<_, (i64, String, String)>(query)
            .bind(draft)
            .bind(&staff.actor)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| store())?
        else {
            return Err(reply(409, "layout_history_empty", "Nothing to undo", if undo { "nothing to undo" } else { "nothing to redo" }));
        };
        let forward = ops_from(&forward, &catalog).ok_or_else(store)?;
        let inverse = ops_from(&inverse, &catalog).ok_or_else(store)?;
        if undo {
            let mine = keys_of(&forward);
            let later = sqlx::query_as::<_, (String, String)>(
                "SELECT actor, forward FROM ly_ops WHERE draft_id = $1 AND id > $2 AND NOT undone ORDER BY id",
            )
            .bind(draft)
            .bind(id)
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| store())?;
            let names: BTreeSet<String> = later
                .into_iter()
                .filter(|(_, ops)| {
                    ops_from(ops, &catalog)
                        .map(|ops| !keys_of(&ops).is_disjoint(&mine))
                        .unwrap_or(true)
                })
                .map(|(actor, _)| actor)
                .collect();
            if !names.is_empty() {
                let names: Vec<String> = names.into_iter().collect();
                return Err(problem_json(
                    StatusCode::CONFLICT,
                    json!({
                        "type": "urn:ua:problem:layout_touched",
                        "title": "Changed since",
                        "status": 409,
                        "detail": format!("changed since by {}", names.join(", ")),
                        "names": names,
                    }),
                ));
            }
        }
        let before = rules_in(&mut tx, draft, &catalog).await?;
        apply(&mut tx, draft, &before, if undo { &inverse } else { &forward }, &staff.actor).await?;
        sqlx::query("UPDATE ly_ops SET undone = $2 WHERE id = $1")
            .bind(id)
            .bind(undo)
            .execute(&mut *tx)
            .await
            .map_err(|_| store())?;
        bump(&mut tx, draft, &staff.actor).await?;
        tx.commit().await.map_err(|_| store())
    }
    .await;
    if let Err(response) = result {
        return response;
    }
    if let Err(response) = audited(
        &state,
        &staff.actor,
        if undo { "layout.undo" } else { "layout.redo" },
    )
    .await
    {
        return response;
    }
    match snapshot(&state, draft, &catalog, source).await {
        Ok(body) => Json(body).into_response(),
        Err(response) => response,
    }
}

pub async fn undo(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    step(state, headers, body, true).await
}

pub async fn redo(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    step(state, headers, body, false).await
}

/// History rows, newest first: label, who, when, undone or not, and which step is live.
pub async fn history(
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
    let rows = sqlx::query_as::<_, (i64, String, String, i64, bool, String)>(
        "SELECT id, label, actor, at, undone, forward FROM ly_ops WHERE draft_id = $1 ORDER BY id DESC LIMIT $2",
    )
    .bind(draft)
    .bind(HISTORY_ROWS)
    .fetch_all(&state.pool)
    .await;
    let live: Result<Option<(i32, Option<i64>)>, _> = sqlx::query_as(
        "SELECT number, op_id FROM ly_releases WHERE draft_id = $1 ORDER BY number DESC LIMIT 1",
    )
    .bind(draft)
    .fetch_optional(&state.pool)
    .await;
    let (Ok(rows), Ok(live)) = (rows, live) else {
        return store();
    };
    let current = rows.iter().find(|row| !row.4).map(|row| row.0);
    let items: Vec<Value> = rows
        .iter()
        .map(|(id, label, actor, at, undone, forward)| {
            let count = serde_json::from_str::<Value>(forward)
                .ok()
                .and_then(|v| v.as_array().map(Vec::len))
                .unwrap_or(0);
            json!({
                "id": id,
                "label": label,
                "actor": actor,
                "at": at,
                "undone": undone,
                "current": Some(*id) == current,
                "live": live.as_ref().and_then(|(_, op)| *op) == Some(*id),
                "rules": count,
            })
        })
        .collect();
    Json(json!({
        "items": items,
        "live": live.map(|(number, op)| json!({"number": number, "op_id": op})),
    }))
    .into_response()
}

/// "Roll back here" / "Restore" on a history row: every later done step is undone (newest first),
/// every undone step up to the row is redone (oldest first). One revision, one audit entry.
/// `id = 0` goes back to before the first step.
pub async fn goto(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let staff = match guard(&state, &headers, true).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    let draft = match draft_of_body(&body) {
        Ok(draft) => draft,
        Err(response) => return response,
    };
    let (catalog, source) = match slots::catalog(&state, &staff, draft).await {
        Ok(found) => found,
        Err(response) => return response,
    };
    let rev = match need_rev(&body) {
        Ok(rev) => rev,
        Err(response) => return response,
    };
    let Some(target) = body.get("id").and_then(Value::as_i64).filter(|id| *id >= 0) else {
        return reply(
            400,
            "layout_invalid",
            "Invalid layout rule",
            "id is required",
        );
    };
    let result: Result<(), Response> = async {
        let mut tx = state.pool.begin().await.map_err(|_| store())?;
        let current = lock_rev(&mut tx, draft).await?;
        if current != rev {
            return Err(stale(current));
        }
        if target > 0 {
            let known: Option<i64> =
                sqlx::query_scalar("SELECT id FROM ly_ops WHERE draft_id = $1 AND id = $2")
                    .bind(draft)
                    .bind(target)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(|_| store())?;
            if known.is_none() {
                return Err(reply(404, "layout_history_row", "No such step", "no such history step"));
            }
        }
        let later = sqlx::query_as::<_, (i64, String)>(
            "SELECT id, inverse FROM ly_ops WHERE draft_id = $1 AND id > $2 AND NOT undone ORDER BY id DESC",
        )
        .bind(draft)
        .bind(target)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| store())?;
        let earlier = sqlx::query_as::<_, (i64, String)>(
            "SELECT id, forward FROM ly_ops WHERE draft_id = $1 AND id <= $2 AND undone ORDER BY id ASC",
        )
        .bind(draft)
        .bind(target)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| store())?;
        for (id, ops, undone) in later
            .into_iter()
            .map(|(id, ops)| (id, ops, true))
            .chain(earlier.into_iter().map(|(id, ops)| (id, ops, false)))
        {
            let ops = ops_from(&ops, &catalog).ok_or_else(store)?;
            let before = rules_in(&mut tx, draft, &catalog).await?;
            apply(&mut tx, draft, &before, &ops, &staff.actor).await?;
            sqlx::query("UPDATE ly_ops SET undone = $2 WHERE id = $1")
                .bind(id)
                .bind(undone)
                .execute(&mut *tx)
                .await
                .map_err(|_| store())?;
        }
        bump(&mut tx, draft, &staff.actor).await?;
        tx.commit().await.map_err(|_| store())
    }
    .await;
    if let Err(response) = result {
        return response;
    }
    if let Err(response) = audited(&state, &staff.actor, "layout.goto").await {
        return response;
    }
    match snapshot(&state, draft, &catalog, source).await {
        Ok(body) => Json(body).into_response(),
        Err(response) => response,
    }
}
