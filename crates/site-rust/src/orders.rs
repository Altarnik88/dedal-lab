//! Local stand-in for a site adapter's request desk.
//!
//! This fixture answers the same routes as a production adapter and adds the
//! fields the cabinet shows (`request_number`, `submitted_at`) plus a line edit
//! that an adapter may not mount.

use axum::body::Bytes;
use axum::extract::{Path, Request, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

use super::App;

const STEP_UP_SECS: i64 = 300;

pub(super) fn new_store() -> Arc<Mutex<Desk>> {
    Arc::new(Mutex::new(Desk::seed()))
}

pub(super) async fn list(State(state): State<App>, request: Request) -> Response {
    if let Err(response) = prepare(&state, request, "orders.read").await {
        return response;
    }
    let desk = state.orders.lock().expect("orders");
    Json(json!({ "orders": desk.list() })).into_response()
}

pub(super) async fn card(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    if let Err(response) = prepare(&state, request, "orders.read").await {
        return response;
    }
    let desk = state.orders.lock().expect("orders");
    match desk.card(&id) {
        Ok(value) => Json(value).into_response(),
        Err(err) => fail(err),
    }
}

pub(super) async fn phase(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    mutate(&state, request, "orders.phase", |desk, body| {
        desk.phase(&id, body)
    })
    .await
}

pub(super) async fn assignee(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    mutate(&state, request, "orders.assign", |desk, body| {
        desk.assign(&id, body)
    })
    .await
}

pub(super) async fn messages(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    if let Err(response) = prepare(&state, request, "orders.read").await {
        return response;
    }
    let desk = state.orders.lock().expect("orders");
    match desk.messages(&id) {
        Ok(rows) => Json(json!({ "messages": rows })).into_response(),
        Err(err) => fail(err),
    }
}

pub(super) async fn post_message(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let (request, bytes) = super::read_body(request).await;
    let value = match object_body(&bytes) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let method = request.method().as_str().to_owned();
    let path = request.uri().to_string();
    let headers = request.headers().clone();
    drop(request);
    if let Err(response) =
        super::guard(&state, &method, &path, &headers, &bytes, "orders.message").await
    {
        return response;
    }
    let mut desk = state.orders.lock().expect("orders");
    match desk.message(&id, &value) {
        Ok(row) => (StatusCode::CREATED, Json(row)).into_response(),
        Err(err) => fail(err),
    }
}

pub(super) async fn journal(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    if let Err(response) = prepare(&state, request, "orders.read").await {
        return response;
    }
    let desk = state.orders.lock().expect("orders");
    match desk.journal(&id) {
        Ok(rows) => Json(json!({ "events": rows })).into_response(),
        Err(err) => fail(err),
    }
}

pub(super) async fn cancel(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    mutate(&state, request, "orders.cancel", |desk, body| {
        desk.cancel(&id, body)
    })
    .await
}

pub(super) async fn items(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let (request, bytes) = super::read_body(request).await;
    let value = match object_body(&bytes) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let method = request.method().as_str().to_owned();
    let path = request.uri().to_string();
    let headers = request.headers().clone();
    drop(request);
    let claims = match super::guard(&state, &method, &path, &headers, &bytes, "orders.phase").await
    {
        Ok(claims) => claims,
        Err(response) => return response,
    };
    if let Err(response) = require_step_up(&value) {
        return response;
    }
    let offers = match state.catalog.lock() {
        Ok(catalog) => catalog.offer_all(),
        Err(_) => return fail(Fail::Unavailable),
    };
    let (card, voided) = {
        let mut desk = state.orders.lock().expect("orders");
        match desk.replace_items(&id, &value, |sku| line_quote(sku, &offers)) {
            Ok(outcome) => outcome,
            Err(err) => return fail(err),
        }
    };
    for sku in voided {
        super::audit(
            &state,
            &claims.actor,
            "orders.phase",
            &format!("order-line:{sku}"),
            None,
            "void_line",
        )
        .await;
    }
    Json(card).into_response()
}

pub(super) async fn intake(State(state): State<App>, request: Request) -> Response {
    mutate(&state, request, "orders.phase", |desk, body| {
        desk.intake(body)
    })
    .await
}

async fn mutate<F>(state: &App, request: Request, capability: &str, op: F) -> Response
where
    F: FnOnce(&mut Desk, &Value) -> Result<Value, Fail>,
{
    let (request, bytes) = super::read_body(request).await;
    let value = match object_body(&bytes) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let method = request.method().as_str().to_owned();
    let path = request.uri().to_string();
    let headers = request.headers().clone();
    drop(request);
    if let Err(response) = super::guard(state, &method, &path, &headers, &bytes, capability).await {
        return response;
    }
    if let Err(response) = require_step_up(&value) {
        return response;
    }
    let mut desk = state.orders.lock().expect("orders");
    match op(&mut desk, &value) {
        Ok(row) => Json(row).into_response(),
        Err(err) => fail(err),
    }
}

async fn prepare(state: &App, request: Request, capability: &str) -> Result<(), Response> {
    let (request, bytes) = super::read_body(request).await;
    let method = request.method().as_str().to_owned();
    let path = request.uri().to_string();
    let headers = request.headers().clone();
    drop(request);
    super::guard(state, &method, &path, &headers, &bytes, capability)
        .await
        .map(|_| ())
}

fn require_step_up(body: &Value) -> Result<(), Response> {
    let Some(at) = body.get("step_up_at").and_then(Value::as_i64) else {
        return Err(reauth());
    };
    let now = now_secs();
    if at > now.saturating_add(30) || now.saturating_sub(at) > STEP_UP_SECS {
        return Err(reauth());
    }
    Ok(())
}

fn reauth() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(header::CONTENT_TYPE, "application/json")],
        json!({ "error": "reauth_required" }).to_string(),
    )
        .into_response()
}

fn object_body(bytes: &Bytes) -> Result<Value, Response> {
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| bad_request())?;
    if value.is_object() {
        Ok(value)
    } else {
        Err(bad_request())
    }
}

fn bad_request() -> Response {
    fail(Fail::BadRequest)
}

fn fail(err: Fail) -> Response {
    let (status, code) = match err {
        Fail::NotFound => (StatusCode::NOT_FOUND, "not_found"),
        Fail::BadRequest => (StatusCode::BAD_REQUEST, "bad_request"),
        Fail::Conflict(code) => (StatusCode::CONFLICT, code),
        Fail::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
    };
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        json!({ "error": code }).to_string(),
    )
        .into_response()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fail {
    NotFound,
    BadRequest,
    Conflict(&'static str),
    Unavailable,
}

pub(super) struct Desk {
    orders: Vec<Order>,
    commands: HashMap<Uuid, (Uuid, Value)>,
}

struct Order {
    id: Uuid,
    request_number: String,
    submitted_at: String,
    phase: String,
    version: i64,
    customer_id: Uuid,
    assignee_id: Option<Uuid>,
    contact_name: String,
    contact_phone: String,
    contact_email: String,
    organization: String,
    comment: String,
    company: Option<Company>,
    items: Vec<Item>,
    messages: Vec<Note>,
    journal: Vec<Event>,
}

struct Company {
    name: String,
    inn: String,
    kpp: String,
    address: String,
}

#[derive(Clone)]
struct Item {
    sku: String,
    qty: i32,
    title: String,
    unit_amount_minor: Option<i64>,
    confirmed_qty: i32,
    voided_qty: i32,
    returned_qty: i32,
}

struct Quote {
    title: String,
    unit_amount_minor: Option<i64>,
}

struct Note {
    id: Uuid,
    author_kind: String,
    body: String,
    created_at: String,
}

struct Event {
    kind: String,
    at: String,
    detail: Value,
}

impl Desk {
    fn seed() -> Self {
        let placed = "2026-11-24T08:14:00Z";
        let firm = "2026-11-24T07:40:00Z";
        let chat = "2026-11-24T06:20:00Z";
        let mut first = order(
            "11111111-1111-4111-8111-111111111041",
            "1041",
            placed,
            "placed",
            "Test Buyer",
            "+1 555 010-0011",
            "buyer.one@example.com",
            "",
            "",
            None,
            vec![seeded_item("07", 2), seeded_item("35", 2)],
        );
        first.journal.push(Event {
            kind: "status".into(),
            at: placed.into(),
            detail: json!({ "from": Value::Null, "to": "placed" }),
        });
        let mut second = order(
            "22222222-2222-4222-8222-222222222042",
            "1042",
            firm,
            "placed",
            "Anna Sample",
            "+1 555 010-0022",
            "buyer.firm@example.com",
            "Northwind Test LLC",
            "An invoice for the company is needed",
            Some(Company {
                name: "Northwind Test LLC".into(),
                inn: "GB123456789".into(),
                kpp: String::new(),
                address: "1 Sample Street, Springfield".into(),
            }),
            vec![seeded_item("32", 1)],
        );
        second.journal.push(Event {
            kind: "status".into(),
            at: firm.into(),
            detail: json!({ "from": Value::Null, "to": "placed" }),
        });
        let mut third = order(
            "33333333-3333-4333-8333-333333333043",
            "1043",
            chat,
            "accepted",
            "Peter Sample",
            "+1 555 010-0033",
            "buyer.chat@example.com",
            "",
            "",
            None,
            vec![seeded_item("14", 1), seeded_item("36", 1)],
        );
        third.version = 2;
        third.journal.push(Event {
            kind: "status".into(),
            at: chat.into(),
            detail: json!({ "from": Value::Null, "to": "placed" }),
        });
        third.journal.push(Event {
            kind: "status".into(),
            at: "2026-11-24T06:25:00Z".into(),
            detail: json!({ "from": "placed", "to": "accepted" }),
        });
        third.messages.push(Note {
            id: Uuid::parse_str("44444444-4444-4444-8444-444444444043").expect("note"),
            author_kind: "customer".into(),
            body: "When can I pick up the order?".into(),
            created_at: "2026-11-24T06:30:00Z".into(),
        });
        third.journal.push(Event {
            kind: "message".into(),
            at: "2026-11-24T06:30:00Z".into(),
            detail: json!({
                "message_id": "44444444-4444-4444-8444-444444444043",
                "author_kind": "customer",
            }),
        });
        let mut more: Vec<Order> = Vec::new();
        let mut extra = order(
            "55555555-5555-4555-8555-555555555555",
            "1044",
            "2026-11-24T09:05:00Z",
            "placed",
            "Maria Lopez",
            "+1 555 010-0044",
            "maria.lopez@example.com",
            "",
            "",
            None,
            vec![seeded_item("12", 1), seeded_item("22", 3)],
        );
        extra.journal.push(Event {
            kind: "status".into(),
            at: "2026-11-24T09:05:00Z".into(),
            detail: json!({ "from": Value::Null, "to": "placed" }),
        });
        more.push(extra);
        let mut extra = order(
            "66666666-6666-4666-8666-666666666666",
            "1045",
            "2026-11-23T15:30:00Z",
            "accepted",
            "James Carter",
            "+1 555 010-0045",
            "james.carter@example.com",
            "",
            "",
            None,
            vec![seeded_item("05", 1)],
        );
        extra.journal.push(Event {
            kind: "status".into(),
            at: "2026-11-23T15:30:00Z".into(),
            detail: json!({ "from": Value::Null, "to": "placed" }),
        });
        extra.phase = "accepted".into();
        extra.journal.push(Event {
            kind: "status".into(),
            at: "2026-11-23T15:30:00Z".into(),
            detail: json!({ "from": "placed", "to": "accepted" }),
        });
        more.push(extra);
        let mut extra = order(
            "77777777-7777-4777-8777-777777777777",
            "1046",
            "2026-11-23T11:12:00Z",
            "assembling",
            "Priya Nair",
            "+1 555 010-0046",
            "priya.nair@example.com",
            "",
            "",
            None,
            vec![seeded_item("10", 1), seeded_item("16", 2)],
        );
        extra.journal.push(Event {
            kind: "status".into(),
            at: "2026-11-23T11:12:00Z".into(),
            detail: json!({ "from": Value::Null, "to": "placed" }),
        });
        extra.phase = "assembling".into();
        extra.journal.push(Event {
            kind: "status".into(),
            at: "2026-11-23T11:12:00Z".into(),
            detail: json!({ "from": "placed", "to": "assembling" }),
        });
        more.push(extra);
        let mut extra = order(
            "88888888-8888-4888-8888-888888888888",
            "1047",
            "2026-11-22T17:48:00Z",
            "shipped",
            "Tom Becker",
            "+1 555 010-0047",
            "tom.becker@example.com",
            "",
            "",
            None,
            vec![seeded_item("19", 4)],
        );
        extra.journal.push(Event {
            kind: "status".into(),
            at: "2026-11-22T17:48:00Z".into(),
            detail: json!({ "from": Value::Null, "to": "placed" }),
        });
        extra.phase = "shipped".into();
        extra.journal.push(Event {
            kind: "status".into(),
            at: "2026-11-22T17:48:00Z".into(),
            detail: json!({ "from": "placed", "to": "shipped" }),
        });
        more.push(extra);
        let mut extra = order(
            "99999999-9999-4999-8999-999999999999",
            "1048",
            "2026-11-22T10:02:00Z",
            "delivered",
            "Lena Fischer",
            "+1 555 010-0048",
            "lena.fischer@example.com",
            "",
            "",
            None,
            vec![seeded_item("31", 1)],
        );
        extra.journal.push(Event {
            kind: "status".into(),
            at: "2026-11-22T10:02:00Z".into(),
            detail: json!({ "from": Value::Null, "to": "placed" }),
        });
        extra.phase = "delivered".into();
        extra.journal.push(Event {
            kind: "status".into(),
            at: "2026-11-22T10:02:00Z".into(),
            detail: json!({ "from": "placed", "to": "delivered" }),
        });
        more.push(extra);
        let mut extra = order(
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "1049",
            "2026-11-21T13:20:00Z",
            "delivered",
            "Omar Haddad",
            "+1 555 010-0049",
            "omar.haddad@example.com",
            "",
            "",
            None,
            vec![seeded_item("27", 2), seeded_item("29", 1)],
        );
        extra.journal.push(Event {
            kind: "status".into(),
            at: "2026-11-21T13:20:00Z".into(),
            detail: json!({ "from": Value::Null, "to": "placed" }),
        });
        extra.phase = "delivered".into();
        extra.journal.push(Event {
            kind: "status".into(),
            at: "2026-11-21T13:20:00Z".into(),
            detail: json!({ "from": "placed", "to": "delivered" }),
        });
        more.push(extra);
        let mut extra = order(
            "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
            "1050",
            "2026-11-21T09:41:00Z",
            "cancelled",
            "Sofia Rossi",
            "+1 555 010-0050",
            "sofia.rossi@example.com",
            "",
            "",
            None,
            vec![seeded_item("36", 1)],
        );
        extra.journal.push(Event {
            kind: "status".into(),
            at: "2026-11-21T09:41:00Z".into(),
            detail: json!({ "from": Value::Null, "to": "placed" }),
        });
        extra.phase = "cancelled".into();
        extra.journal.push(Event {
            kind: "status".into(),
            at: "2026-11-21T09:41:00Z".into(),
            detail: json!({ "from": "placed", "to": "cancelled" }),
        });
        more.push(extra);
        let mut orders = vec![first, second, third];
        orders.extend(more);
        Self {
            orders,
            commands: HashMap::new(),
        }
    }

    fn list(&self) -> Vec<Value> {
        let mut rows: Vec<&Order> = self.orders.iter().collect();
        rows.sort_by(|left, right| {
            right
                .submitted_at
                .cmp(&left.submitted_at)
                .then(right.id.cmp(&left.id))
        });
        rows.into_iter().map(Order::card).collect()
    }

    fn card(&self, id: &str) -> Result<Value, Fail> {
        Ok(self.find(id)?.card())
    }

    fn messages(&self, id: &str) -> Result<Vec<Value>, Fail> {
        Ok(self.find(id)?.messages.iter().map(Note::body).collect())
    }

    fn journal(&self, id: &str) -> Result<Vec<Value>, Fail> {
        Ok(self.find(id)?.journal.iter().map(Event::body).collect())
    }

    fn phase(&mut self, id: &str, body: &Value) -> Result<Value, Fail> {
        let to_phase = text(body, "to_phase")?;
        if !known_phase(&to_phase) {
            return Err(Fail::BadRequest);
        }
        self.transition(id, body, &to_phase)
    }

    fn cancel(&mut self, id: &str, body: &Value) -> Result<Value, Fail> {
        self.transition(id, body, "cancelled")
    }

    fn transition(&mut self, id: &str, body: &Value, to_phase: &str) -> Result<Value, Fail> {
        let command_id = command(body)?;
        let expected = version_of(body)?;
        if let Some(stored) = self.replay(command_id, id)? {
            return Ok(stored);
        }
        let order_id = parse_id(id)?;
        let index = self.position(order_id)?;
        if self.orders[index].version != expected {
            return Err(Fail::Conflict("cas_mismatch"));
        }
        let from = self.orders[index].phase.clone();
        if !legal(&from, to_phase) {
            return Err(Fail::Conflict("invalid_phase"));
        }
        if from != to_phase {
            self.orders[index].phase = to_phase.to_owned();
            self.orders[index].version += 1;
            self.orders[index].journal.push(Event {
                kind: "status".into(),
                at: utc_stamp(now_secs()),
                detail: json!({ "from": from, "to": to_phase }),
            });
        }
        let result = self.orders[index].phase_body();
        self.commands.insert(command_id, (order_id, result.clone()));
        Ok(result)
    }

    /// Full replacement of the position list. `quote` resolves a sku that is not
    /// already on the order. `None` is an unknown sku. `Err` means the catalog
    /// could not be read.
    fn replace_items<F>(
        &mut self,
        id: &str,
        body: &Value,
        mut quote: F,
    ) -> Result<(Value, Vec<String>), Fail>
    where
        F: FnMut(&str) -> Result<Option<Quote>, Fail>,
    {
        let command_id = command(body)?;
        let expected = version_of(body)?;
        if let Some(stored) = self.replay(command_id, id)? {
            return Ok((stored, Vec::new()));
        }
        let wishes = parse_wishes(body.get("items"))?;
        let order_id = parse_id(id)?;
        let index = self.position(order_id)?;
        if self.orders[index].version != expected {
            return Err(Fail::Conflict("cas_mismatch"));
        }
        if self.orders[index].phase == "draft" {
            return Err(Fail::BadRequest);
        }
        let current = self.orders[index].items.clone();
        let mut next = Vec::new();
        let mut added = Vec::new();
        let mut changed = Vec::new();
        for wish in &wishes {
            if let Some(old) = current.iter().find(|item| item.sku == wish.sku) {
                if wish.qty < old.net() {
                    return Err(Fail::Conflict("below_net_confirmed"));
                }
                if old.qty != wish.qty {
                    changed.push(json!({ "sku": old.sku, "from": old.qty, "to": wish.qty }));
                }
                let mut kept = old.clone();
                kept.qty = wish.qty;
                next.push(kept);
            } else {
                let priced = quote(&wish.sku)?.ok_or(Fail::BadRequest)?;
                added.push(wish.sku.clone());
                next.push(Item {
                    sku: wish.sku.clone(),
                    qty: wish.qty,
                    title: priced.title,
                    unit_amount_minor: priced.unit_amount_minor,
                    confirmed_qty: 0,
                    voided_qty: 0,
                    returned_qty: 0,
                });
            }
        }
        let mut voided = Vec::new();
        let mut audit_voids = Vec::new();
        for old in &current {
            if wishes.iter().any(|wish| wish.sku == old.sku) {
                continue;
            }
            if old.returned_qty > 0 {
                return Err(Fail::Conflict("below_net_confirmed"));
            }
            voided.push(old.sku.clone());
            if old.confirmed_qty > 0 {
                audit_voids.push(old.sku.clone());
            }
        }
        let same = added.is_empty()
            && voided.is_empty()
            && changed.is_empty()
            && wishes.len() == current.len();
        if !same {
            self.orders[index].items = next;
            self.orders[index].version += 1;
            let version = self.orders[index].version;
            self.orders[index].journal.push(Event {
                kind: "items".into(),
                at: utc_stamp(now_secs()),
                detail: json!({
                    "version": version,
                    "items": wishes.iter().map(|wish| json!({ "sku": wish.sku, "qty": wish.qty })).collect::<Vec<_>>(),
                    "added": added,
                    "voided": voided,
                    "changed": changed,
                }),
            });
        }
        let result = self.orders[index].card();
        self.commands.insert(command_id, (order_id, result.clone()));
        Ok((result, audit_voids))
    }

    fn message(&mut self, id: &str, body: &Value) -> Result<Value, Fail> {
        let command_id = command(body)?;
        if let Some(stored) = self.replay(command_id, id)? {
            return Ok(stored);
        }
        let text = clean_body(body.get("body").and_then(Value::as_str).unwrap_or(""))?;
        let order_id = parse_id(id)?;
        let index = self.position(order_id)?;
        if self.orders[index].phase == "draft" {
            return Err(Fail::BadRequest);
        }
        let note = Note {
            id: Uuid::new_v4(),
            author_kind: "staff".into(),
            body: text,
            created_at: utc_stamp(now_secs()),
        };
        let result = note.body();
        self.orders[index].journal.push(Event {
            kind: "message".into(),
            at: note.created_at.clone(),
            detail: json!({ "message_id": note.id, "author_kind": "staff" }),
        });
        self.orders[index].messages.push(note);
        self.commands.insert(command_id, (order_id, result.clone()));
        Ok(result)
    }

    fn assign(&mut self, id: &str, body: &Value) -> Result<Value, Fail> {
        let command_id = command(body)?;
        let expected = version_of(body)?;
        if let Some(stored) = self.replay(command_id, id)? {
            return Ok(stored);
        }
        let order_id = parse_id(id)?;
        let index = self.position(order_id)?;
        if self.orders[index].version != expected {
            return Err(Fail::Conflict("cas_mismatch"));
        }
        if self.orders[index].phase == "draft" {
            return Err(Fail::BadRequest);
        }
        let assignee = match body.get("assignee_id") {
            None | Some(Value::Null) => None,
            Some(Value::String(raw)) if raw.is_empty() => None,
            Some(Value::String(raw)) => Some(Uuid::parse_str(raw).map_err(|_| Fail::BadRequest)?),
            _ => return Err(Fail::BadRequest),
        };
        if self.orders[index].assignee_id != assignee {
            self.orders[index].assignee_id = assignee;
            self.orders[index].version += 1;
            self.orders[index].journal.push(Event {
                kind: "assignee".into(),
                at: utc_stamp(now_secs()),
                detail: json!({ "assignee_id": assignee }),
            });
        }
        let result = json!({ "order_id": order_id, "assignee_id": assignee });
        self.commands.insert(command_id, (order_id, result.clone()));
        Ok(result)
    }

    fn intake(&mut self, body: &Value) -> Result<Value, Fail> {
        let number = text(body, "request_number")?;
        if number.is_empty() || self.orders.iter().any(|row| row.request_number == number) {
            return Err(Fail::BadRequest);
        }
        let contact = body.get("contact").ok_or(Fail::BadRequest)?;
        let name = text(contact, "name")?;
        let phone = text(contact, "phone")?;
        let email = text(contact, "email")?;
        let items = parse_items(body.get("items"), &[])?;
        let id = Uuid::new_v4();
        let at = body
            .get("submitted_at")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| utc_stamp(now_secs()));
        let mut created = order(
            &id.to_string(),
            &number,
            &at,
            "placed",
            &name,
            &phone,
            &email,
            "",
            "",
            None,
            items,
        );
        created.journal.push(Event {
            kind: "status".into(),
            at: at.clone(),
            detail: json!({ "from": Value::Null, "to": "placed" }),
        });
        let card = created.card();
        self.orders.push(created);
        Ok(card)
    }

    fn replay(&self, command_id: Uuid, id: &str) -> Result<Option<Value>, Fail> {
        let Some((order_id, result)) = self.commands.get(&command_id) else {
            return Ok(None);
        };
        let wanted = parse_id(id)?;
        if *order_id != wanted {
            return Err(Fail::Conflict("duplicate_command"));
        }
        Ok(Some(result.clone()))
    }

    fn find(&self, id: &str) -> Result<&Order, Fail> {
        let order_id = parse_id(id)?;
        self.orders
            .iter()
            .find(|row| row.id == order_id)
            .ok_or(Fail::NotFound)
    }

    fn position(&self, id: Uuid) -> Result<usize, Fail> {
        self.orders
            .iter()
            .position(|row| row.id == id)
            .ok_or(Fail::NotFound)
    }
}

impl Order {
    fn card(&self) -> Value {
        let mut value = json!({
            "id": self.id,
            "customer_id": self.customer_id,
            "phase": self.phase,
            "origin": "rfq",
            "phase_label": phase_label(&self.phase),
            "version": self.version,
            "source_legacy_rfq_id": Value::Null,
            "request_number": self.request_number,
            "submitted_at": self.submitted_at,
            "assignee_id": self.assignee_id,
            "buyer_kind": "registered",
            "buyer_label": "Registered buyer",
            "contact": {
                "name": self.contact_name,
                "phone": self.contact_phone,
                "email": self.contact_email,
            },
            "organization": self.organization,
            "comment": self.comment,
            "items": self.items.iter().map(Item::body).collect::<Vec<_>>(),
        });
        if let Some(company) = &self.company {
            value["company"] = json!({
                "name": company.name,
                "inn": company.inn,
                "kpp": company.kpp,
                "address": company.address,
            });
        }
        if let Some(amount) = amount_minor(&self.items) {
            value["amount_minor"] = json!(amount);
        }
        value
    }

    fn phase_body(&self) -> Value {
        json!({
            "order_id": self.id,
            "phase": self.phase,
            "phase_label": phase_label(&self.phase),
            "version": self.version,
            "origin": "rfq",
        })
    }
}

impl Item {
    fn body(&self) -> Value {
        let mut value = json!({
            "sku": self.sku,
            "qty": self.qty,
            "title": self.title,
        });
        if let Some(unit) = self.unit_amount_minor {
            value["unit_amount_minor"] = json!(unit);
        }
        value
    }
}

impl Note {
    fn body(&self) -> Value {
        json!({
            "id": self.id,
            "author_kind": self.author_kind,
            "body": self.body,
            "created_at": self.created_at,
        })
    }
}

impl Event {
    fn body(&self) -> Value {
        json!({
            "kind": self.kind,
            "at": self.at,
            "detail": self.detail,
        })
    }
}

fn order(
    id: &str,
    number: &str,
    at: &str,
    phase: &str,
    name: &str,
    phone: &str,
    email: &str,
    organization: &str,
    comment: &str,
    company: Option<Company>,
    items: Vec<Item>,
) -> Order {
    Order {
        id: Uuid::parse_str(id).expect("order id"),
        request_number: number.into(),
        submitted_at: at.into(),
        phase: phase.into(),
        version: 1,
        customer_id: Uuid::new_v4(),
        assignee_id: None,
        contact_name: name.into(),
        contact_phone: phone.into(),
        contact_email: email.into(),
        organization: organization.into(),
        comment: comment.into(),
        company,
        items,
        messages: Vec::new(),
        journal: Vec::new(),
    }
}

fn catalog_offers() -> Vec<(String, String, i64)> {
    crate::catalog::catalog_source()["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|item| {
            Some((
                item["sku"].as_str()?.to_owned(),
                item["name"].as_str()?.to_owned(),
                item["price"].as_i64()?,
            ))
        })
        .collect()
}

fn seeded_item(sku: &str, qty: i32) -> Item {
    let quoted = line_quote(sku, &catalog_offers())
        .ok()
        .flatten()
        .unwrap_or_else(|| panic!("sku {sku} is missing from the demo catalog"));
    item(
        sku,
        qty,
        &quoted.title,
        quoted
            .unit_amount_minor
            .unwrap_or_else(|| panic!("sku {sku} has no price")),
    )
}

fn item(sku: &str, qty: i32, title: &str, unit: i64) -> Item {
    Item {
        sku: sku.into(),
        qty,
        title: title.into(),
        unit_amount_minor: Some(unit),
        confirmed_qty: 0,
        voided_qty: 0,
        returned_qty: 0,
    }
}

impl Item {
    fn net(&self) -> i32 {
        self.confirmed_qty.saturating_sub(self.voided_qty)
    }
}

fn amount_minor(items: &[Item]) -> Option<i64> {
    if items.is_empty() {
        return None;
    }
    let mut total = 0_i64;
    for item in items {
        let unit = item.unit_amount_minor?;
        let qty = i64::from(item.qty);
        total = total.checked_add(unit.checked_mul(qty)?)?;
    }
    Some(total)
}

fn phase_label(phase: &str) -> &'static str {
    match phase {
        "draft" => "Draft",
        "placed" => "Request received",
        "accepted" => "In progress",
        "assembling" => "Invoice sent",
        "shipped" => "Ready for pickup",
        "delivered" | "completed" => "Handed over",
        "cancelled" => "Cancelled",
        _ => "Unknown phase",
    }
}

fn known_phase(phase: &str) -> bool {
    matches!(
        phase,
        "draft"
            | "placed"
            | "accepted"
            | "assembling"
            | "shipped"
            | "delivered"
            | "completed"
            | "cancelled"
    )
}

fn legal(from: &str, to: &str) -> bool {
    if from == to {
        return true;
    }
    matches!(
        (from, to),
        ("placed", "accepted" | "cancelled")
            | ("accepted", "assembling" | "cancelled")
            | ("assembling", "shipped" | "cancelled")
            | ("shipped", "delivered" | "cancelled")
            | ("delivered", "completed")
    )
}

struct Wish {
    sku: String,
    qty: i32,
}

fn parse_wishes(raw: Option<&Value>) -> Result<Vec<Wish>, Fail> {
    let Some(rows) = raw.and_then(Value::as_array) else {
        return Err(Fail::BadRequest);
    };
    if rows.len() > 40 {
        return Err(Fail::BadRequest);
    }
    let mut seen = Vec::new();
    let mut wishes = Vec::new();
    for row in rows {
        let sku = text(row, "sku")?;
        if sku.len() != 2 || !sku.chars().all(|ch| ch.is_ascii_digit()) || seen.contains(&sku) {
            return Err(Fail::BadRequest);
        }
        seen.push(sku.clone());
        let qty = row
            .get("qty")
            .and_then(Value::as_i64)
            .ok_or(Fail::BadRequest)?;
        if !(1..=999).contains(&qty) {
            return Err(Fail::BadRequest);
        }
        wishes.push(Wish {
            sku,
            qty: i32::try_from(qty).map_err(|_| Fail::BadRequest)?,
        });
    }
    Ok(wishes)
}

/// Catalog price, unless a sku override exists. The override wins on name and price.
fn line_quote(sku: &str, offers: &[(String, String, i64)]) -> Result<Option<Quote>, Fail> {
    if let Some(over) = sku_override(sku) {
        return Ok(Some(over));
    }
    Ok(offers
        .iter()
        .find(|(id, _, _)| id == sku)
        .map(|(_, name, rubles)| Quote {
            title: name.clone(),
            unit_amount_minor: rubles.checked_mul(100),
        }))
}

fn sku_override(sku: &str) -> Option<Quote> {
    match sku {
        "11" => Some(Quote {
            title: "Acme Tower Fan (warehouse price)".into(),
            unit_amount_minor: Some(6_800),
        }),
        _ => None,
    }
}

fn parse_items(raw: Option<&Value>, previous: &[Item]) -> Result<Vec<Item>, Fail> {
    let Some(rows) = raw.and_then(Value::as_array) else {
        return Err(Fail::BadRequest);
    };
    if rows.is_empty() || rows.len() > 40 {
        return Err(Fail::BadRequest);
    }
    let mut seen = Vec::new();
    let mut items = Vec::new();
    for row in rows {
        let sku = text(row, "sku")?;
        if sku.len() != 2 || !sku.chars().all(|ch| ch.is_ascii_digit()) || seen.contains(&sku) {
            return Err(Fail::BadRequest);
        }
        seen.push(sku.clone());
        let qty = row
            .get("qty")
            .and_then(Value::as_i64)
            .ok_or(Fail::BadRequest)?;
        if !(1..=999).contains(&qty) {
            return Err(Fail::BadRequest);
        }
        let title = text(row, "title")?;
        if title.chars().count() > 160
            || title
                .chars()
                .any(|ch| ch.is_control() || ch == '<' || ch == '>')
        {
            return Err(Fail::BadRequest);
        }
        let unit = match row.get("unit_amount_minor") {
            Some(Value::Number(number)) => number.as_i64(),
            _ => previous
                .iter()
                .find(|item| item.sku == sku)
                .and_then(|item| item.unit_amount_minor),
        };
        items.push(Item {
            sku,
            qty: i32::try_from(qty).map_err(|_| Fail::BadRequest)?,
            title,
            unit_amount_minor: unit,
            confirmed_qty: 0,
            voided_qty: 0,
            returned_qty: 0,
        });
    }
    Ok(items)
}

fn command(body: &Value) -> Result<Uuid, Fail> {
    let raw = body
        .get("command_id")
        .and_then(Value::as_str)
        .ok_or(Fail::BadRequest)?;
    Uuid::parse_str(raw).map_err(|_| Fail::BadRequest)
}

fn version_of(body: &Value) -> Result<i64, Fail> {
    body.get("expected_version")
        .and_then(Value::as_i64)
        .ok_or(Fail::BadRequest)
}

fn text(body: &Value, key: &str) -> Result<String, Fail> {
    let raw = body
        .get(key)
        .and_then(Value::as_str)
        .ok_or(Fail::BadRequest)?;
    let trimmed = raw.trim();
    if trimmed
        .chars()
        .any(|ch| ch.is_control() || ch == '<' || ch == '>')
    {
        return Err(Fail::BadRequest);
    }
    Ok(trimmed.to_owned())
}

fn clean_body(raw: &str) -> Result<String, Fail> {
    let trimmed = raw.trim();
    let count = trimmed.chars().count();
    if !(1..=2000).contains(&count) {
        return Err(Fail::BadRequest);
    }
    if trimmed
        .chars()
        .any(|ch| ch.is_control() || ch == '<' || ch == '>')
    {
        return Err(Fail::BadRequest);
    }
    Ok(trimmed.to_owned())
}

fn parse_id(id: &str) -> Result<Uuid, Fail> {
    Uuid::parse_str(id).map_err(|_| Fail::NotFound)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn utc_stamp(secs: i64) -> String {
    let z = u64::try_from(secs).unwrap_or(0);
    let days = z / 86_400;
    let tod = z % 86_400;
    let (year, month, day) = civil(days);
    let hour = tod / 3600;
    let minute = (tod % 3600) / 60;
    let second = tod % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn civil(days: u64) -> (i32, u32, u32) {
    let z = days as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let mut year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }
    (year as i32, month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_quote(sku: &str) -> Result<Option<Quote>, Fail> {
        line_quote(
            sku,
            &[
                ("01".into(), "Acme Electric Kettle 1.7 L".into(), 72),
                ("11".into(), "Acme Tower Fan".into(), 72),
                ("14".into(), "Acme Floor Lamp".into(), 89),
            ],
        )
    }

    #[test]
    fn epoch_stamp_is_utc() {
        assert_eq!(utc_stamp(0), "1970-01-01T00:00:00Z");
    }

    #[test]
    fn seeded_order_prices_match_the_catalog() {
        let desk = Desk::seed();
        let offers = catalog_offers();
        let rows = desk.list();
        assert!(!rows.is_empty());
        for row in &rows {
            let number = row["request_number"].as_str().unwrap();
            let id = row["id"].as_str().unwrap();
            let card = desk.card(id).expect("card");
            for line in card["items"].as_array().expect("items") {
                let sku = line["sku"].as_str().unwrap();
                let quoted = line_quote(sku, &offers)
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| panic!("order {number} sku {sku} is not in the catalog"));
                assert_eq!(
                    line["title"], quoted.title,
                    "order {number} sku {sku} title"
                );
                assert_eq!(
                    line["unit_amount_minor"],
                    quoted.unit_amount_minor.expect("price"),
                    "order {number} sku {sku} price"
                );
            }
        }
    }

    #[test]
    fn ten_seeded_requests_are_newest_first() {
        let desk = Desk::seed();
        let rows = desk.list();
        assert_eq!(rows.len(), 10);
        let numbers: Vec<&str> = rows
            .iter()
            .map(|row| row["request_number"].as_str().unwrap())
            .collect();
        assert_eq!(
            numbers,
            ["1044", "1041", "1042", "1043", "1045", "1046", "1047", "1048", "1049", "1050"]
        );
        assert_eq!(rows[1]["phase"], "placed");
        assert_eq!(rows[1]["amount_minor"], 7_000);
        assert_eq!(rows[2]["contact"]["name"], "Anna Sample");
        assert_eq!(rows[2]["company"]["inn"], "GB123456789");
        assert_eq!(rows[3]["phase"], "accepted");
        let phases: Vec<&str> = rows
            .iter()
            .map(|row| row["phase"].as_str().unwrap())
            .collect();
        for phase in [
            "placed",
            "accepted",
            "assembling",
            "shipped",
            "delivered",
            "cancelled",
        ] {
            assert!(phases.contains(&phase), "no seeded order in phase {phase}");
        }
        assert!(rows
            .iter()
            .all(|row| row["contact"]["name"].as_str().unwrap().is_ascii()));
    }

    #[test]
    fn one_request_walks_to_issued_and_another_is_cancelled() {
        let mut desk = Desk::seed();
        let mut version = 1;
        for phase in ["accepted", "assembling", "shipped", "delivered"] {
            let body = json!({
                "command_id": Uuid::new_v4(),
                "expected_version": version,
                "to_phase": phase,
            });
            let changed = desk
                .phase("11111111-1111-4111-8111-111111111041", &body)
                .expect("phase");
            version = changed["version"].as_i64().expect("version");
            assert_eq!(changed["phase"], phase);
        }
        assert_eq!(version, 5);
        let cancelled = desk
            .cancel(
                "22222222-2222-4222-8222-222222222042",
                &json!({ "command_id": Uuid::new_v4(), "expected_version": 1 }),
            )
            .expect("cancel");
        assert_eq!(cancelled["phase"], "cancelled");
    }

    #[test]
    fn a_second_manager_gets_a_conflict() {
        let mut desk = Desk::seed();
        let id = "11111111-1111-4111-8111-111111111041";
        desk.phase(
            id,
            &json!({
                "command_id": Uuid::new_v4(),
                "expected_version": 1,
                "to_phase": "accepted",
            }),
        )
        .expect("first");
        let err = desk
            .phase(
                id,
                &json!({
                    "command_id": Uuid::new_v4(),
                    "expected_version": 1,
                    "to_phase": "cancelled",
                }),
            )
            .expect_err("stale");
        assert_eq!(err, Fail::Conflict("cas_mismatch"));
    }

    #[test]
    fn assign_sets_the_executor_and_rejects_a_stale_card() {
        let mut desk = Desk::seed();
        let id = "11111111-1111-4111-8111-111111111041";
        let manager = Uuid::new_v4();
        let assigned = desk
            .assign(
                id,
                &json!({
                    "command_id": Uuid::new_v4(),
                    "expected_version": 1,
                    "assignee_id": manager,
                }),
            )
            .expect("assign");
        assert_eq!(assigned["assignee_id"], json!(manager));
        assert_eq!(desk.card(id).expect("card")["version"], 2);
        let stale = desk
            .assign(
                id,
                &json!({
                    "command_id": Uuid::new_v4(),
                    "expected_version": 1,
                    "assignee_id": Value::Null,
                }),
            )
            .expect_err("stale");
        assert_eq!(stale, Fail::Conflict("cas_mismatch"));
        let cleared = desk
            .assign(
                id,
                &json!({
                    "command_id": Uuid::new_v4(),
                    "expected_version": 2,
                    "assignee_id": Value::Null,
                }),
            )
            .expect("clear");
        assert!(cleared["assignee_id"].is_null());
        assert_eq!(desk.card(id).expect("card")["assignee_id"], Value::Null);
    }

    #[test]
    fn staff_reply_lands_in_the_thread() {
        let mut desk = Desk::seed();
        let id = "33333333-3333-4333-8333-333333333043";
        let note = desk
            .message(
                id,
                &json!({
                    "command_id": Uuid::new_v4(),
                    "body": "You can pick it up tomorrow after 10:00.",
                }),
            )
            .expect("message");
        assert_eq!(note["author_kind"], "staff");
        let thread = desk.messages(id).expect("thread");
        assert_eq!(thread.len(), 2);
        assert_eq!(thread[0]["author_kind"], "customer");
        assert_eq!(
            thread[1]["body"],
            "You can pick it up tomorrow after 10:00."
        );
    }

    #[test]
    fn line_edit_bumps_the_version() {
        let mut desk = Desk::seed();
        let id = "33333333-3333-4333-8333-333333333043";
        let (card, voided) = desk
            .replace_items(
                id,
                &json!({
                    "command_id": Uuid::new_v4(),
                    "expected_version": 2,
                    "items": [{
                        "sku": "14",
                        "qty": 3,
                        "title": "foreign title",
                        "unit_amount_minor": 1
                    }],
                }),
                fixture_quote,
            )
            .expect("items");
        assert!(voided.is_empty());
        assert_eq!(card["version"], 3);
        assert_eq!(card["items"][0]["qty"], 3);
        assert_eq!(card["items"][0]["title"], "Acme Floor Lamp");
        assert_eq!(card["items"][0]["unit_amount_minor"], 7_800);
        assert_eq!(card["amount_minor"], 23_400);
    }

    #[test]
    fn replacing_the_list_adds_from_the_catalog_and_drops_the_rest() {
        let mut desk = Desk::seed();
        let id = "33333333-3333-4333-8333-333333333043";
        let (card, _) = desk
            .replace_items(
                id,
                &json!({
                    "command_id": Uuid::new_v4(),
                    "expected_version": 2,
                    "items": [
                        { "sku": "14", "qty": 1 },
                        { "sku": "01", "qty": 2 }
                    ],
                }),
                fixture_quote,
            )
            .expect("replace");
        assert_eq!(card["items"].as_array().expect("items").len(), 2);
        assert_eq!(card["items"][1]["title"], "Acme Electric Kettle 1.7 L");
        assert_eq!(card["items"][1]["unit_amount_minor"], 7_200);
        let events = desk.journal(id).expect("journal");
        let last = events.last().expect("event");
        assert_eq!(last["kind"], "items");
        assert_eq!(last["detail"]["added"][0], "01");
        assert_eq!(last["detail"]["voided"][0], "36");
    }

    #[test]
    fn an_override_price_wins_over_the_catalog() {
        let mut desk = Desk::seed();
        let (card, _) = desk
            .replace_items(
                "33333333-3333-4333-8333-333333333043",
                &json!({
                    "command_id": Uuid::new_v4(),
                    "expected_version": 2,
                    "items": [{ "sku": "11", "qty": 1 }],
                }),
                fixture_quote,
            )
            .expect("override");
        assert_eq!(
            card["items"][0]["title"],
            "Acme Tower Fan (warehouse price)"
        );
        assert_eq!(card["items"][0]["unit_amount_minor"], 6_800);
    }

    #[test]
    fn a_stale_list_and_a_short_quantity_are_conflicts() {
        let mut desk = Desk::seed();
        let id = "33333333-3333-4333-8333-333333333043";
        desk.orders[2].items[0].confirmed_qty = 2;
        let short = desk
            .replace_items(
                id,
                &json!({
                    "command_id": Uuid::new_v4(),
                    "expected_version": 2,
                    "items": [{ "sku": "14", "qty": 1 }, { "sku": "36", "qty": 1 }],
                }),
                fixture_quote,
            )
            .expect_err("net");
        assert_eq!(short, Fail::Conflict("below_net_confirmed"));
        assert_eq!(desk.orders[2].version, 2);
        let stale = desk
            .replace_items(
                id,
                &json!({
                    "command_id": Uuid::new_v4(),
                    "expected_version": 1,
                    "items": [{ "sku": "14", "qty": 2 }, { "sku": "36", "qty": 1 }],
                }),
                fixture_quote,
            )
            .expect_err("version");
        assert_eq!(stale, Fail::Conflict("cas_mismatch"));
    }

    #[test]
    fn a_confirmed_line_is_voided_and_a_return_blocks_it() {
        let mut desk = Desk::seed();
        let id = "33333333-3333-4333-8333-333333333043";
        desk.orders[2].items[1].returned_qty = 1;
        let blocked = desk
            .replace_items(
                id,
                &json!({
                    "command_id": Uuid::new_v4(),
                    "expected_version": 2,
                    "items": [{ "sku": "14", "qty": 1 }],
                }),
                fixture_quote,
            )
            .expect_err("return");
        assert_eq!(blocked, Fail::Conflict("below_net_confirmed"));
        assert_eq!(desk.orders[2].items.len(), 2);

        desk.orders[2].items[1].returned_qty = 0;
        desk.orders[2].items[1].confirmed_qty = 1;
        let (_, voided) = desk
            .replace_items(
                id,
                &json!({
                    "command_id": Uuid::new_v4(),
                    "expected_version": 2,
                    "items": [{ "sku": "14", "qty": 1 }],
                }),
                fixture_quote,
            )
            .expect("void");
        assert_eq!(voided, vec!["36".to_string()]);
        assert_eq!(desk.orders[2].items.len(), 1);
    }

    #[test]
    fn an_empty_list_clears_the_order_and_a_repeat_does_not() {
        let mut desk = Desk::seed();
        let id = "33333333-3333-4333-8333-333333333043";
        let command_id = Uuid::new_v4();
        let (card, _) = desk
            .replace_items(
                id,
                &json!({ "command_id": command_id, "expected_version": 2, "items": [] }),
                fixture_quote,
            )
            .expect("empty");
        assert_eq!(card["items"].as_array().expect("items").len(), 0);
        assert!(card.get("amount_minor").is_none());
        let version = card["version"].as_i64().expect("version");
        let (again, voided) = desk
            .replace_items(
                id,
                &json!({
                    "command_id": command_id,
                    "expected_version": version,
                    "items": [{ "sku": "01", "qty": 1 }],
                }),
                fixture_quote,
            )
            .expect("replay");
        assert!(voided.is_empty());
        assert_eq!(again["version"], version);
        assert_eq!(again["items"].as_array().expect("items").len(), 0);
    }

    #[test]
    fn an_unknown_sku_or_a_closed_catalog_keeps_the_list() {
        let mut desk = Desk::seed();
        let id = "33333333-3333-4333-8333-333333333043";
        let unknown = desk
            .replace_items(
                id,
                &json!({
                    "command_id": Uuid::new_v4(),
                    "expected_version": 2,
                    "items": [{ "sku": "99", "qty": 1 }],
                }),
                fixture_quote,
            )
            .expect_err("sku");
        assert_eq!(unknown, Fail::BadRequest);
        let down = desk
            .replace_items(
                id,
                &json!({
                    "command_id": Uuid::new_v4(),
                    "expected_version": 2,
                    "items": [{ "sku": "01", "qty": 1 }],
                }),
                |_| Err(Fail::Unavailable),
            )
            .expect_err("catalog");
        assert_eq!(down, Fail::Unavailable);
        assert_eq!(desk.orders[2].version, 2);
        assert_eq!(desk.orders[2].items.len(), 2);
    }

    #[test]
    fn phase_labels_match_the_pickup_sale() {
        assert_eq!(phase_label("placed"), "Request received");
        assert_eq!(phase_label("accepted"), "In progress");
        assert_eq!(phase_label("assembling"), "Invoice sent");
        assert_eq!(phase_label("shipped"), "Ready for pickup");
        assert_eq!(phase_label("delivered"), "Handed over");
        assert_eq!(phase_label("completed"), "Handed over");
        assert_eq!(phase_label("cancelled"), "Cancelled");
    }
}
