//! In-memory catalog 1.6. Cards come from the synthetic Acme Store demo catalog
//! (`fixtures/catalog/acme-catalog.json`) or from the JSON file named by
//! `FIXTURE_CATALOG`, which uses the same shape.

use super::{audit, guard, json_ok, problem, protocol_minor, read_body, App};
use adapter_protocol::Problem;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{json, Map, Value};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const STEP_UP_SECS: i64 = 300;

pub(super) struct CatalogStore {
    cards: Vec<Card>,
    drafts: Vec<Draft>,
    publications: Vec<Publication>,
    changes: Vec<Change>,
}

struct Card {
    sku: String,
    name: String,
    gas: String,
    condition: String,
    price: i64,
    revision: i64,
    poster_stale: bool,
    drift: bool,
    page: String,
    item: Value,
    specs: Vec<Spec>,
}

#[derive(Clone)]
struct Spec {
    field: String,
    label: String,
    labels: Value,
    value: String,
    tech: bool,
    locked: bool,
    numeric_for_drawing: bool,
    price: bool,
    group: String,
    source: String,
    status: String,
}

struct Draft {
    id: String,
    sku: String,
    base_revision: i64,
    fields: Map<String, Value>,
}

struct Publication {
    id: String,
    status: String,
    applied: bool,
    changes: Vec<Change>,
    reverses: Option<String>,
    error: Option<String>,
}

#[derive(Clone)]
struct Change {
    publication_id: String,
    sku: String,
    name: String,
    field: String,
    label: String,
    labels: Value,
    before: String,
    after: String,
    source: String,
    actor: String,
    at: i64,
}

pub(super) fn new_store() -> Arc<Mutex<CatalogStore>> {
    Arc::new(Mutex::new(CatalogStore::from_snapshot()))
}

impl CatalogStore {
    /// Public storefront view: each card's item with the current name and price.
    pub(super) fn public_products(&self) -> Vec<Value> {
        self.cards
            .iter()
            .map(|card| {
                let mut item = card.item.clone();
                if let Some(map) = item.as_object_mut() {
                    map.insert("sku".into(), json!(card.sku));
                    map.insert("name".into(), json!(card.name));
                    map.insert("price".into(), json!(card.price));
                    // Generic characteristics list for the public contract (docs/adapters.md §4).
                    let specs: Vec<Value> = card
                        .specs
                        .iter()
                        .filter(|spec| spec.group == "specs" && spec.field != "category")
                        .filter(|spec| !spec.value.trim().is_empty())
                        .map(|spec| json!({"label": spec.label, "value": spec.value}))
                        .collect();
                    map.insert("specs".into(), Value::Array(specs));
                }
                item
            })
            .collect()
    }

    pub(super) fn offer_all(&self) -> Vec<(String, String, i64)> {
        self.cards
            .iter()
            .map(|card| (card.sku.clone(), card.name.clone(), card.price))
            .collect()
    }
}

impl CatalogStore {
    fn from_snapshot() -> Self {
        let raw = catalog_source();
        let cards = raw["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(Card::from_json)
            .collect();
        Self {
            cards,
            drafts: Vec::new(),
            publications: Vec::new(),
            changes: Vec::new(),
        }
    }
}

/// Bundled synthetic demo catalog. A site adapter replaces it with real data.
pub const DEMO_CATALOG: &str = include_str!("../../../fixtures/catalog/acme-catalog.json");

/// The catalog document: `FIXTURE_CATALOG` (a path) wins over the bundled demo.
pub fn catalog_source() -> Value {
    if let Some(path) = std::env::var_os("FIXTURE_CATALOG").filter(|value| !value.is_empty()) {
        let raw = std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("FIXTURE_CATALOG {}: {err}", path.to_string_lossy()));
        return serde_json::from_str(&raw).expect("FIXTURE_CATALOG is not catalog JSON");
    }
    serde_json::from_str(DEMO_CATALOG).expect("demo catalog")
}

impl Card {
    fn from_json(value: &Value) -> Self {
        let specs = value["specs"]
            .as_array()
            .expect("specs")
            .iter()
            .map(|spec| Spec {
                field: text(spec, "field"),
                label: if spec.get("label").is_some() {
                    text(spec, "label")
                } else {
                    text(spec, "label_ru")
                },
                labels: spec.get("labels").cloned().unwrap_or(Value::Null),
                value: {
                    let raw = text(spec, "value");
                    if spec["price"].as_bool().unwrap_or(false) {
                        parse_price(&raw).map(format_price).unwrap_or(raw)
                    } else {
                        raw
                    }
                },
                tech: spec["tech"].as_bool().unwrap_or(false),
                locked: spec["locked"].as_bool().unwrap_or(false),
                numeric_for_drawing: spec["numeric_for_drawing"].as_bool().unwrap_or(false),
                price: spec["price"].as_bool().unwrap_or(false),
                group: text(spec, "group"),
                source: text(spec, "source"),
                status: text(spec, "status"),
            })
            .collect();
        Self {
            sku: text(value, "sku"),
            name: text(value, "name"),
            gas: text(value, "gas"),
            condition: text(value, "condition"),
            price: value["price"].as_i64().expect("price"),
            revision: value["revision"].as_i64().unwrap_or(1),
            poster_stale: value["poster_stale"].as_bool().unwrap_or(false),
            drift: value["drift"].as_bool().unwrap_or(false),
            page: text(value, "page"),
            item: value["item"].clone(),
            specs,
        }
    }

    fn list_json(&self, has_draft: bool) -> Value {
        let photo = self
            .item
            .get("photos")
            .and_then(Value::as_array)
            .and_then(|photos| photos.first())
            .and_then(Value::as_str)
            .map(|path| path.trim_start_matches('/').to_owned());
        let mut gaps: Vec<&str> = Vec::new();
        if photo.is_none() {
            gaps.push("no_photo");
        }
        if self.price <= 0 {
            gaps.push("no_price");
        }
        if self.name.trim().is_empty() {
            gaps.push("no_name");
        }
        json!({
            "sku": self.sku,
            "name": self.name,
            "gas": self.gas,
            "condition": self.condition,
            "price": self.price,
            "revision": self.revision,
            "poster_stale": self.poster_stale,
            "drift": self.drift,
            "has_draft": has_draft,
            "photo": photo,
            "gaps": gaps,
        })
    }

    fn detail_json(&self, draft: Option<&Draft>) -> Value {
        let mut field_state = Map::new();
        for spec in &self.specs {
            field_state.insert(
                spec.field.clone(),
                json!({
                    "source": spec.source,
                    "status": spec.status,
                    "locked": spec.locked,
                }),
            );
        }
        json!({
            "sku": self.sku,
            "name": self.name,
            "item": self.item,
            "specs": self.specs.iter().map(Spec::json).collect::<Vec<_>>(),
            "field_state": field_state,
            "revision": self.revision,
            "draft": draft.map(Draft::json),
        })
    }
}

impl Spec {
    fn json(&self) -> Value {
        labelled(
            &self.label,
            &self.labels,
            json!({
                "field": self.field,
                "value": self.value,
                "tech": self.tech,
                "locked": self.locked,
                "numeric_for_drawing": self.numeric_for_drawing,
                "price": self.price,
                "group": self.group,
                "source": self.source,
                "status": self.status,
            }),
        )
    }
}

impl Draft {
    fn json(&self) -> Value {
        json!({
            "id": self.id,
            "sku": self.sku,
            "base_revision": self.base_revision,
            "fields": self.fields,
        })
    }
}

pub(super) async fn fields(State(state): State<App>, request: Request) -> Response {
    let (method, path, headers) = owned_parts(request);
    if let Err(response) = prepare(&state, &method, &path, &headers, "catalog.read").await {
        return response;
    }
    let store = state.catalog.lock().expect("catalog");
    let mut seen = Vec::new();
    let mut fields = Vec::new();
    for card in &store.cards {
        for spec in &card.specs {
            if seen.contains(&spec.field) {
                continue;
            }
            seen.push(spec.field.clone());
            fields.push(labelled(&spec.label, &spec.labels, json!({
                "field": spec.field,
                "kind": "product",
                "value_type": if spec.price || spec.numeric_for_drawing { "number" } else { "string" },
                "tech": spec.tech,
                "poster_bound": spec.numeric_for_drawing,
                "price": spec.price,
                "numeric_for_drawing": spec.numeric_for_drawing,
            })));
        }
    }
    json_ok(StatusCode::OK, json!({ "fields": fields }))
}

pub(super) async fn items(State(state): State<App>, request: Request) -> Response {
    let (method, path, headers) = owned_parts(request);
    if let Err(response) = prepare(&state, &method, &path, &headers, "catalog.read").await {
        return response;
    }
    let store = state.catalog.lock().expect("catalog");
    let items: Vec<_> = store
        .cards
        .iter()
        .map(|card| {
            let has_draft = store.drafts.iter().any(|draft| draft.sku == card.sku);
            card.list_json(has_draft)
        })
        .collect();
    json_ok(StatusCode::OK, json!({ "items": items }))
}

pub(super) async fn item(
    State(state): State<App>,
    Path(sku): Path<String>,
    request: Request,
) -> Response {
    let (method, path, headers) = owned_parts(request);
    if let Err(response) = prepare(&state, &method, &path, &headers, "catalog.read").await {
        return response;
    }
    let store = state.catalog.lock().expect("catalog");
    let Some(card) = store.cards.iter().find(|card| card.sku == sku) else {
        return missing();
    };
    let draft = store.drafts.iter().find(|draft| draft.sku == sku);
    json_ok(StatusCode::OK, card.detail_json(draft))
}

pub(super) async fn put_draft(
    State(state): State<App>,
    Path(sku): Path<String>,
    request: Request,
) -> Response {
    let (request, bytes) = read_body(request).await;
    let value = match parse_object(&bytes) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let capability = draft_capability(&value);
    let (method, path, headers) = owned_parts(request);
    let claims = match guard_request(&state, &method, &path, &headers, &bytes, capability).await {
        Ok(claims) => claims,
        Err(response) => return response,
    };
    if let Err(response) = ensure_protocol(&state).await {
        return response;
    }
    if matches!(capability, "catalog.price" | "catalog.unlock") {
        if let Err(response) = require_step_up(&value) {
            return response;
        }
    }
    let mut store = state.catalog.lock().expect("catalog");
    match store.save_draft(&sku, &claims.actor, &value) {
        Ok(draft) => json_ok(StatusCode::OK, draft),
        Err(response) => response,
    }
}

pub(super) async fn preview(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let (method, path, headers) = owned_parts(request);
    if let Err(response) = prepare(&state, &method, &path, &headers, "catalog.read").await {
        return response;
    }
    let store = state.catalog.lock().expect("catalog");
    match store.preview_json(&id) {
        Some(value) => json_ok(StatusCode::OK, value),
        None => missing(),
    }
}

pub(super) async fn delete_draft(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let (request, bytes) = read_body(request).await;
    let (method, path, headers) = owned_parts(request);
    if let Err(response) =
        guard_request(&state, &method, &path, &headers, &bytes, "catalog.draft").await
    {
        return response;
    }
    if let Err(response) = ensure_protocol(&state).await {
        return response;
    }
    let mut store = state.catalog.lock().expect("catalog");
    let before = store.drafts.len();
    store.drafts.retain(|draft| draft.id != id);
    if store.drafts.len() == before {
        return missing();
    }
    json_ok(StatusCode::OK, json!({ "deleted": true }))
}

pub(super) async fn create_publication(State(state): State<App>, request: Request) -> Response {
    let (request, bytes) = read_body(request).await;
    let value = match parse_object(&bytes) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let (method, path, headers) = owned_parts(request);
    let claims =
        match guard_request(&state, &method, &path, &headers, &bytes, "catalog.publish").await {
            Ok(claims) => claims,
            Err(response) => return response,
        };
    if let Err(response) = ensure_protocol(&state).await {
        return response;
    }
    if let Err(response) = require_step_up(&value) {
        return response;
    }
    let mut store = state.catalog.lock().expect("catalog");
    match store.queue_publication(&claims.actor, &value) {
        Ok(body) => json_ok(StatusCode::ACCEPTED, body),
        Err(response) => response,
    }
}

pub(super) async fn publications(State(state): State<App>, request: Request) -> Response {
    let (method, path, headers) = owned_parts(request);
    if let Err(response) = prepare(&state, &method, &path, &headers, "catalog.read").await {
        return response;
    }
    let store = state.catalog.lock().expect("catalog");
    let items: Vec<_> = store.publications.iter().map(publication_json).collect();
    json_ok(StatusCode::OK, json!({ "publications": items }))
}

pub(super) async fn publication(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let (method, path, headers) = owned_parts(request);
    if let Err(response) = prepare(&state, &method, &path, &headers, "catalog.read").await {
        return response;
    }
    let mut store = state.catalog.lock().expect("catalog");
    let Some(index) = store.publications.iter().position(|item| item.id == id) else {
        return missing();
    };
    store.advance(index);
    json_ok(StatusCode::OK, publication_json(&store.publications[index]))
}

pub(super) async fn rollback(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let (request, bytes) = read_body(request).await;
    let value = match parse_object(&bytes) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let (method, path, headers) = owned_parts(request);
    let claims =
        match guard_request(&state, &method, &path, &headers, &bytes, "catalog.rollback").await {
            Ok(claims) => claims,
            Err(response) => return response,
        };
    if let Err(response) = ensure_protocol(&state).await {
        return response;
    }
    if let Err(response) = require_step_up(&value) {
        return response;
    }
    let mut store = state.catalog.lock().expect("catalog");
    match store.queue_rollback(&claims.actor, &id) {
        Ok(body) => json_ok(StatusCode::ACCEPTED, body),
        Err(response) => response,
    }
}

pub(super) async fn changes(State(state): State<App>, request: Request) -> Response {
    let query = request.uri().query().unwrap_or("").to_owned();
    let (method, path, headers) = owned_parts(request);
    if let Err(response) = prepare(&state, &method, &path, &headers, "catalog.read").await {
        return response;
    }
    let sku = query_value(&query, "sku");
    let format = query_value(&query, "format");
    let store = state.catalog.lock().expect("catalog");
    let rows: Vec<_> = store
        .changes
        .iter()
        .filter(|change| sku.as_ref().is_none_or(|wanted| &change.sku == wanted))
        .map(Change::json)
        .collect();
    if format.as_deref() == Some("md") {
        let markdown = store.markdown(&rows);
        return (
            StatusCode::OK,
            [("content-type", "text/markdown; charset=utf-8")],
            markdown,
        )
            .into_response();
    }
    json_ok(StatusCode::OK, json!({ "changes": rows }))
}

pub(super) async fn upsert_staff(State(state): State<App>, request: Request) -> Response {
    let (request, bytes) = read_body(request).await;
    let value = match parse_object(&bytes) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let (method, path, headers) = owned_parts(request);
    if let Err(response) =
        guard_request(&state, &method, &path, &headers, &bytes, "staff.upsert").await
    {
        return response;
    }
    if let Err(response) = require_step_up(&value) {
        return response;
    }
    remember_staff(&state, &value);
    json_ok(StatusCode::OK, json!({ "ok": true }))
}

/// The live adapter authorizes the storefront user id. Remember the role here
/// so a staff session signed with that id keeps the same grants as the login.
fn remember_staff(state: &App, body: &Value) {
    let Some(user_id) = body.get("user_id").and_then(Value::as_str) else {
        return;
    };
    if user_id.is_empty() {
        return;
    }
    let mut policy = state.policy.write().unwrap_or_else(|err| err.into_inner());
    if body.get("revoke").and_then(Value::as_bool).unwrap_or(false) {
        policy.remove(user_id);
        return;
    }
    let Some(role) = body.get("role").and_then(Value::as_str) else {
        return;
    };
    let template = match role {
        "owner" => "owner",
        "admin" => "admin-1",
        "manager" => "manager-1",
        _ => return,
    };
    let mut grants = policy.get(template).cloned().unwrap_or_default();
    if role == "owner" || role == "admin" {
        grants.insert("staff.upsert".to_owned());
    }
    policy.insert(user_id.to_owned(), grants);
}

pub(super) async fn drift(State(state): State<App>, request: Request) -> Response {
    let (method, path, headers) = owned_parts(request);
    if let Err(response) = prepare(&state, &method, &path, &headers, "catalog.read").await {
        return response;
    }
    json_ok(StatusCode::OK, json!({ "drift": [] }))
}

impl CatalogStore {
    fn save_draft(&mut self, sku: &str, _actor: &str, body: &Value) -> Result<Value, Response> {
        let Some(card) = self.cards.iter().find(|card| card.sku == sku) else {
            return Err(missing());
        };
        let base = body
            .get("base_revision")
            .and_then(Value::as_i64)
            .unwrap_or(-1);
        if base != card.revision {
            return Err(problem(Problem::new(
                409,
                "stale_revision",
                "Stale revision",
                "the card changed before this draft",
            )));
        }
        let fields = body
            .get("fields")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if fields.is_empty() {
            return Err(problem(Problem::new(
                422,
                "invalid_payload",
                "Invalid payload",
                "the draft has no fields",
            )));
        }
        let mut missing_source = Vec::new();
        for (name, edit) in &fields {
            let Some(spec) = card.specs.iter().find(|spec| spec.field == *name) else {
                return Err(problem(Problem::new(
                    422,
                    "invalid_payload",
                    "Invalid payload",
                    "unknown field",
                )));
            };
            let value = edit.get("value").unwrap_or(&Value::Null);
            let rendered = render_value(spec, value);
            if rendered.to_lowercase().contains("approx") {
                return Err(problem(Problem::new(
                    422,
                    "invalid_payload",
                    "Invalid payload",
                    "approximate values are not allowed",
                )));
            }
            if spec.numeric_for_drawing && rendered.to_lowercase().contains("ask us") {
                return Err(problem(Problem::new(
                    422,
                    "invalid_payload",
                    "Invalid payload",
                    "a drawing field cannot say \"ask us\"",
                )));
            }
            if spec.field != "condition_display" && rendered.contains("Used") {
                return Err(problem(Problem::new(
                    422,
                    "invalid_payload",
                    "Invalid payload",
                    "\"Used\" is only allowed in condition",
                )));
            }
            let unlock = edit
                .get("unlock_reason")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if spec.locked && unlock.is_empty() {
                return Err(problem(Problem::new(
                    409,
                    "locked",
                    "Locked",
                    "a locked field needs unlock_reason",
                )));
            }
            let source = edit
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if spec.tech && source.is_empty() && rendered != spec.value {
                missing_source.push(spec.field.clone());
            }
        }
        if !missing_source.is_empty() {
            return Err(problem(Problem::new(
                422,
                "source_required",
                "Source required",
                format!("source_required: {}", missing_source.join(",")),
            )));
        }
        self.drafts.retain(|draft| draft.sku != sku);
        let draft = Draft {
            id: Uuid::new_v4().to_string(),
            sku: sku.to_owned(),
            base_revision: base,
            fields,
        };
        let body = draft.json();
        self.drafts.push(draft);
        Ok(body)
    }

    fn preview_json(&self, id: &str) -> Option<Value> {
        let draft = self.drafts.iter().find(|draft| draft.id == id)?;
        let card = self.cards.iter().find(|card| card.sku == draft.sku)?;
        let mut rows = Vec::new();
        for (name, edit) in &draft.fields {
            let spec = card.specs.iter().find(|spec| spec.field == *name)?;
            let after = render_value(spec, edit.get("value").unwrap_or(&Value::Null));
            if after == spec.value {
                continue;
            }
            rows.push(labelled(
                &spec.label,
                &spec.labels,
                json!({
                    "field": spec.field,
                    "before": spec.value,
                    "after": after,
                    "source": edit.get("source").and_then(Value::as_str).unwrap_or(""),
                }),
            ));
        }
        let pages = vec![card.page.clone(), "/api/catalog/products".to_owned()];
        Some(json!({
            "sku": card.sku,
            "name": card.name,
            "rows": rows,
            "pages": pages,
        }))
    }

    fn queue_publication(&mut self, actor: &str, body: &Value) -> Result<Value, Response> {
        if self.busy() {
            return Err(busy());
        }
        let ids = body
            .get("draft_ids")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if ids.is_empty() {
            return Err(problem(Problem::new(
                422,
                "invalid_payload",
                "Invalid payload",
                "draft_ids is required",
            )));
        }
        let mut changes = Vec::new();
        for id in &ids {
            let Some(id) = id.as_str() else {
                return Err(problem(Problem::new(
                    422,
                    "invalid_payload",
                    "Invalid payload",
                    "draft_ids must be strings",
                )));
            };
            let Some(draft) = self.drafts.iter().find(|draft| draft.id == id) else {
                return Err(missing());
            };
            let Some(card) = self.cards.iter().find(|card| card.sku == draft.sku) else {
                return Err(missing());
            };
            if draft.base_revision != card.revision {
                return Err(problem(Problem::new(
                    409,
                    "stale_revision",
                    "Stale revision",
                    "the card changed before publication",
                )));
            }
            for (name, edit) in &draft.fields {
                let Some(spec) = card.specs.iter().find(|spec| spec.field == *name) else {
                    continue;
                };
                let after = render_value(spec, edit.get("value").unwrap_or(&Value::Null));
                if after == spec.value {
                    continue;
                }
                changes.push(Change {
                    publication_id: String::new(),
                    sku: card.sku.clone(),
                    name: card.name.clone(),
                    field: spec.field.clone(),
                    label: spec.label.clone(),
                    labels: spec.labels.clone(),
                    before: spec.value.clone(),
                    after,
                    source: edit
                        .get("source")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    actor: actor.to_owned(),
                    at: now_secs(),
                });
            }
        }
        let id = Uuid::new_v4().to_string();
        for change in &mut changes {
            change.publication_id = id.clone();
        }
        let draft_ids: Vec<_> = ids
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        self.drafts
            .retain(|draft| !draft_ids.iter().any(|id| id == &draft.id));
        let publication = Publication {
            id: id.clone(),
            status: "queued".into(),
            applied: false,
            changes,
            reverses: None,
            error: None,
        };
        let body = json!({ "publication_id": id, "status": "queued" });
        self.publications.push(publication);
        Ok(body)
    }

    fn queue_rollback(&mut self, actor: &str, id: &str) -> Result<Value, Response> {
        if self.busy() {
            return Err(busy());
        }
        let Some(current) = self.publications.iter().find(|item| item.id == id) else {
            return Err(missing());
        };
        if current.status != "live" {
            return Err(problem(Problem::new(
                409,
                "not_live",
                "Not live",
                "only a live publication can be rolled back",
            )));
        }
        let mut changes = Vec::new();
        for change in &current.changes {
            changes.push(Change {
                publication_id: String::new(),
                sku: change.sku.clone(),
                name: change.name.clone(),
                field: change.field.clone(),
                label: change.label.clone(),
                labels: change.labels.clone(),
                before: change.after.clone(),
                after: change.before.clone(),
                source: "rollback".into(),
                actor: actor.to_owned(),
                at: now_secs(),
            });
        }
        let new_id = Uuid::new_v4().to_string();
        for change in &mut changes {
            change.publication_id = new_id.clone();
        }
        let publication = Publication {
            id: new_id.clone(),
            status: "queued".into(),
            applied: false,
            changes,
            reverses: Some(id.to_owned()),
            error: None,
        };
        let body = json!({ "publication_id": new_id, "status": "queued" });
        self.publications.push(publication);
        Ok(body)
    }

    fn busy(&self) -> bool {
        self.publications
            .iter()
            .any(|item| matches!(item.status.as_str(), "queued" | "running" | "verified"))
    }

    fn advance(&mut self, index: usize) {
        let next = match self.publications[index].status.as_str() {
            "queued" => "running",
            "running" => "verified",
            "verified" => "live",
            _ => return,
        };
        self.publications[index].status = next.to_owned();
        if next == "live" {
            self.apply(index);
        }
    }

    fn apply(&mut self, index: usize) {
        if self.publications[index].applied {
            return;
        }
        let changes = self.publications[index].changes.clone();
        let reverses = self.publications[index].reverses.clone();
        for change in &changes {
            if let Some(card) = self.cards.iter_mut().find(|card| card.sku == change.sku) {
                if let Some(spec) = card
                    .specs
                    .iter_mut()
                    .find(|spec| spec.field == change.field)
                {
                    spec.value = change.after.clone();
                    spec.source = change.source.clone();
                    if spec.price {
                        if let Some(price) = parse_price(&change.after) {
                            card.price = price;
                            if let Some(map) = card.item.as_object_mut() {
                                map.insert("price".into(), json!(price));
                            }
                        }
                    } else if let Some(map) = card.item.as_object_mut() {
                        if map.contains_key(&change.field) {
                            map.insert(change.field.clone(), json!(change.after));
                        }
                    }
                    if change.field == "condition_display" {
                        card.condition = change.after.clone();
                    }
                }
                card.revision = card.revision.saturating_add(1);
            }
            self.changes.push(change.clone());
        }
        self.publications[index].applied = true;
        if let Some(previous) = reverses {
            if let Some(item) = self
                .publications
                .iter_mut()
                .find(|item| item.id == previous)
            {
                item.status = "rolled_back".into();
            }
        }
    }

    fn markdown(&self, rows: &[Value]) -> String {
        let mut out = String::from("# Journal\n\n");
        out.push_str("| Product | Field | Before | After | Source |\n");
        out.push_str("| --- | --- | --- | --- | --- |\n");
        let mut weakened = Vec::new();
        for row in rows {
            let name = row["name"].as_str().unwrap_or("");
            let label = row["label"].as_str().unwrap_or("");
            let before = row["before"].as_str().unwrap_or("");
            let after = row["after"].as_str().unwrap_or("");
            let source = row["source"].as_str().unwrap_or("");
            out.push_str(&format!(
                "| {name} | {label} | {before} | {after} | {source} |\n"
            ));
            if after.trim().is_empty() || after.chars().count() < before.chars().count() {
                weakened.push((name, label, before, after));
            }
        }
        out.push_str("\n## Removed or weakened\n\n");
        if weakened.is_empty() {
            out.push_str("None.\n");
        } else {
            for (name, label, before, after) in weakened {
                out.push_str(&format!("- {name}, {label}: {before} -> {after}\n"));
            }
        }
        out
    }
}

impl Change {
    fn json(&self) -> Value {
        labelled(
            &self.label,
            &self.labels,
            json!({
                "publication_id": self.publication_id,
                "sku": self.sku,
                "name": self.name,
                "field": self.field,
                "before": self.before,
                "after": self.after,
                "source": self.source,
                "actor": self.actor,
                "at": self.at,
            }),
        )
    }
}

fn publication_json(item: &Publication) -> Value {
    json!({
        "id": item.id,
        "publication_id": item.id,
        "status": item.status,
        "diff": item.changes.iter().map(Change::json).collect::<Vec<_>>(),
        "error": item.error,
    })
}

fn draft_capability(body: &Value) -> &'static str {
    let Some(fields) = body.get("fields").and_then(Value::as_object) else {
        return "catalog.draft";
    };
    let mut price = false;
    let mut unlock = false;
    for (name, edit) in fields {
        if name == "price" || edit.get("price").and_then(Value::as_bool) == Some(true) {
            price = true;
        }
        if edit
            .get("unlock_reason")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty())
        {
            unlock = true;
        }
    }
    if unlock {
        "catalog.unlock"
    } else if price {
        "catalog.price"
    } else {
        "catalog.draft"
    }
}

fn render_value(spec: &Spec, value: &Value) -> String {
    if spec.price {
        let number = value
            .as_i64()
            .or_else(|| value.as_str().and_then(|text| text.parse().ok()));
        if let Some(number) = number {
            return format_price(number);
        }
    }
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn format_price(price: i64) -> String {
    crate::store::format_money(price)
}

fn parse_price(value: &str) -> Option<i64> {
    let digits: String = value.chars().filter(|ch| ch.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn owned_parts(request: Request) -> (String, String, HeaderMap) {
    let method = request.method().as_str().to_owned();
    let path = request.uri().to_string();
    let headers = request.headers().clone();
    (method, path, headers)
}

async fn prepare(
    state: &App,
    method: &str,
    path: &str,
    headers: &HeaderMap,
    capability: &str,
) -> Result<(), Response> {
    guard_request(
        state,
        method,
        path,
        headers,
        &axum::body::Bytes::new(),
        capability,
    )
    .await?;
    ensure_protocol(state).await
}

async fn guard_request(
    state: &App,
    method: &str,
    path: &str,
    headers: &HeaderMap,
    body: &axum::body::Bytes,
    capability: &str,
) -> Result<super::Claims, Response> {
    guard(state, method, path, headers, body, capability).await
}

async fn ensure_protocol(state: &App) -> Result<(), Response> {
    if protocol_minor(&state.protocol) >= 6 {
        Ok(())
    } else {
        audit(
            state,
            "anonymous",
            "catalog.read",
            "catalog",
            None,
            "incompatible",
        )
        .await;
        Err(problem(Problem::new(
            409,
            "incompatible_adapter",
            "Adapter incompatible",
            "catalog requires protocol 1.6",
        )))
    }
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
    problem(Problem::new(
        401,
        "reauth_required",
        "Reauthentication required",
        "a recent step-up is required",
    ))
}

fn missing() -> Response {
    problem(Problem::new(
        404,
        "not_found",
        "Not found",
        "that record was not found",
    ))
}

fn busy() -> Response {
    problem(Problem::new(
        409,
        "busy",
        "Busy",
        "another publication is still running",
    ))
}

fn parse_object(bytes: &axum::body::Bytes) -> Result<Value, Response> {
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| {
        problem(Problem::new(
            400,
            "invalid_json",
            "Invalid JSON",
            "body is not json",
        ))
    })?;
    if value.is_object() {
        Ok(value)
    } else {
        Err(problem(Problem::new(
            422,
            "invalid_payload",
            "Invalid payload",
            "body must be an object",
        )))
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

fn query_value(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then(|| value.to_owned())
    })
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Adds the neutral `label`, the per-locale `labels` map and, when a Russian
/// label exists, the deprecated `label_ru` alias that protocol 1.6 clients read.
fn labelled(label: &str, labels: &Value, mut value: Value) -> Value {
    let object = value.as_object_mut().expect("object");
    object.insert("label".into(), json!(label));
    if labels.as_object().is_some_and(|map| !map.is_empty()) {
        object.insert("labels".into(), labels.clone());
    }
    if let Some(ru) = labels.get("ru") {
        object.insert("label_ru".into(), ru.clone());
    }
    value
}
