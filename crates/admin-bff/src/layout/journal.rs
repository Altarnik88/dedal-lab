//! Journal layout (stage 3): the block ids of `document/v3` articles are the layout nodes.
//! Catalog = article presets' skeleton nodes (`ly_slots` page `journal`, migration 0015) plus the
//! nodes of every saved v3 article (`jr_blocks`, refreshed on each v3 write through the admin).
//! Article presets are skeleton documents here and template-scope rules in the `journal` draft,
//! so improving a preset re-lays every article on it (ARCH §8, docs/journal.md).

use super::model::{Kind, SlotCatalog};
use crate::{load_session, problem, AppState};
use adapter_protocol::Problem;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::collections::HashMap;

pub async fn catalog(state: &AppState, draft: &str) -> Result<SlotCatalog, Response> {
    let mut catalog = super::slots::seed_catalog(state, draft).await?;
    let rows = sqlx::query_as::<_, (String, String)>(
        "SELECT DISTINCT node, kind FROM jr_blocks ORDER BY node",
    )
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    for (node, kind) in rows {
        if let Some(kind) = Kind::parse(&kind) {
            catalog.slots.entry(node).or_insert(kind);
        }
    }
    Ok(catalog)
}

pub fn is_v3(document: &Value) -> bool {
    document.get("schema").and_then(Value::as_str) == Some(adapter_protocol::SCHEMA_V3)
}

/// Replaces any client `luma*` on heroes with the grid measured at upload (`media_luma`).
pub async fn stamp_luma(state: &AppState, document: &mut Value) {
    let Some(blocks) = document.get_mut("blocks").and_then(Value::as_array_mut) else {
        return;
    };
    for block in blocks.iter_mut() {
        let Some(object) = block.as_object_mut() else {
            continue;
        };
        if object.get("type").and_then(Value::as_str) != Some("hero") {
            continue;
        }
        object.remove("luma");
        object.remove("luma_w");
        object.remove("luma_h");
        let Some(media) = object
            .get("media_id")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            continue;
        };
        let row = sqlx::query_as::<_, (String, i32, i32)>(
            "SELECT grid, width, height FROM media_luma WHERE media_id = $1",
        )
        .bind(&media)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();
        if let Some((grid, width, height)) = row {
            object.insert("luma".into(), json!(grid));
            object.insert("luma_w".into(), json!(width));
            object.insert("luma_h".into(), json!(height));
        }
    }
}

/// Layout nodes of a saved v3 article. Old nodes of the article are replaced.
pub async fn note_blocks(state: &AppState, article: &str, document: &Value) {
    if !is_v3(document) {
        return;
    }
    let Ok(nodes) = adapter_protocol::v3_nodes(document) else {
        return;
    };
    let Ok(mut tx) = state.pool.begin().await else {
        return;
    };
    if sqlx::query("DELETE FROM jr_blocks WHERE article = $1")
        .bind(article)
        .execute(&mut *tx)
        .await
        .is_err()
    {
        return;
    }
    for (node, kind) in nodes {
        if sqlx::query(
            "INSERT INTO jr_blocks (article, node, kind) VALUES ($1,$2,$3) ON CONFLICT DO NOTHING",
        )
        .bind(article)
        .bind(&node)
        .bind(kind)
        .execute(&mut *tx)
        .await
        .is_err()
        {
            return;
        }
    }
    let _ = tx.commit().await;
}

/// `(preset, label, pictures it needs)`.
pub const PRESETS: [(&str, &str, usize); 5] = [
    ("longread", "Longread", 3),
    ("guide", "Guide in steps", 1),
    ("photo", "Photo story", 4),
    ("review", "Review", 2),
    ("blank", "Blank", 0),
];

const P1: [&str; 3] = [
    "Short days change how a room is used. The light arrives late and low, and it is gone before dinner. Most homes answer with one bright ceiling lamp, which flattens everything it touches.",
    "A better answer is several small sources at different heights. A lamp at eye level by the sofa, a strip of light along a shelf, a candle on the table: each makes a pool, and the room reads as warmer even when the thermostat has not moved.",
    "Air matters as much as light. Heating dries a room fast, and dry air feels colder than it is. Keeping humidity near forty percent makes the same temperature feel softer on the skin.",
];
const P2: [&str; 3] = [
    "Start with the place you sit most in the evening and light that first. Then add one source behind you, so the window is not the brightest thing in the room after dark.",
    "Warm white bulbs around 2700 K read as evening light. Cooler bulbs belong in the kitchen and the hallway, where you want to see clearly rather than settle in.",
    "Finally, give the eye somewhere to rest. A single lit object on a dark wall does more for a room than a brighter ceiling ever will.",
];

/// Skeleton document of a preset with the given pictures (in order). Fixed ids, so the
/// preset's template-scope rules place every article made from it.
pub fn skeleton(
    preset: &str,
    title: &str,
    rubric: Option<&str>,
    media: &[String],
) -> Option<Value> {
    let need = PRESETS.iter().find(|p| p.0 == preset)?.2;
    if media.len() < need {
        return None;
    }
    let pic = |i: usize| media[i].clone();
    let blocks = match preset {
        "longread" => json!([
            {"id":"lr_hero","type":"hero","media_id":pic(0),"alt":"Abstract dawn: a light sky over a dark horizon","title":title,"dek":"Short days, long evenings, and four quiet ways to make a room feel warmer without turning up the heat."},
            {"id":"lr_lede","type":"run","paragraphs":P1,"figures":[{"id":"lr_lede.fig","type":"figure","media_id":pic(1),"alt":"Abstract room with two lamps","caption":"Two lamps at two heights. Placeholder illustration."}]},
            {"id":"lr_quote","type":"quote","text":"A lamp at eye level does more for a room than a brighter ceiling ever will.","cite":"Mira Holt, lighting designer (fictional)"},
            {"id":"lr_body","type":"run","paragraphs":P2},
            {"id":"lr_wide","type":"figure","media_id":pic(2),"alt":"Abstract field at the end of the day","caption":"The last light of a January afternoon. Placeholder illustration."}
        ]),
        "guide" => json!([
            {"id":"gd_head","type":"heading","title":title,"dek":"Before a kettle reaches a shelf it boils a thousand times, falls off a counter and sits in a cold van overnight."},
            {"id":"gd_row","type":"row","children":[
                {"id":"gd_row.media","type":"figure","media_id":pic(0),"alt":"Abstract steam over a kettle"},
                {"id":"gd_row.steps","type":"steps","items":[
                    {"title":"1,000 boils","text":"Each sample runs a thousand full cycles. The lab logs the time to boil and the switch-off point on every one."},
                    {"title":"The drop","text":"A full kettle is pushed off a 90 cm counter onto tiles, three times. The lid must stay shut and the base must still click in."},
                    {"title":"The cold van","text":"Samples spend a night at minus 20 °C, then boil straight away. Seals and the gauge window are checked for cracks."},
                    {"title":"The quiet test","text":"A panel of five people rate the sound at the end of the boil. Anything with a whistle above 50 dB goes back to the bench."}
                ]}
            ]},
            {"id":"gd_quote","type":"quote","text":"We are not trying to prove it works. We are trying to find the day it stops.","cite":"Acme test lab (fictional)"}
        ]),
        "photo" => json!([
            {"id":"ph_open","type":"figure","media_id":pic(0),"alt":"Abstract repair bench","caption":"The repair bench on a Saturday morning. Placeholder illustration."},
            {"id":"ph_head","type":"heading","title":title,"dek":"Once a month the Acme workshop opens its doors. Bring something that stopped working; we fix it with you."},
            {"id":"ph_row","type":"row","children":[
                {"id":"ph_row.text","type":"run","paragraphs":["The repair café started with a box of fans nobody wanted to throw away. Two years later it fills the room every second Saturday.","Most fixes take under twenty minutes: a worn switch, a loose wire, a belt that slipped. The rest leave with a clear note of what to order and how to fit it."]},
                {"id":"ph_row.aside","type":"aside","title":"This month at the workshop","items":[
                    {"when":"Sat 14 Feb","title":"Repair café","text":"Lamps, fans, kettles. Free."},
                    {"when":"Thu 19 Feb","title":"Filters 101","text":"How often to change them, and why."},
                    {"when":"Sat 28 Feb","title":"Open bench","text":"Bring a project, borrow the tools."}
                ]}
            ]},
            {"id":"ph_gal","type":"gallery","arrangement":"strip","items":[
                {"media_id":pic(1),"alt":"Abstract arcs: the soldering corner"},
                {"media_id":pic(2),"alt":"Abstract room: the parts wall"},
                {"media_id":pic(3),"alt":"Abstract steam: the kettle shelf"}
            ],"caption":"From left: the soldering corner, the parts wall, the kettle shelf. Placeholder illustrations."}
        ]),
        "review" => json!([
            {"id":"rv_head","type":"heading","title":title,"dek":"Three weeks with the Acme desk lamp: what it does well, and where it falls short."},
            {"id":"rv_fig","type":"figure","media_id":pic(0),"alt":"Abstract lamp on a desk","caption":"Placeholder illustration."},
            {"id":"rv_body","type":"run","paragraphs":["The lamp arrives flat-packed and takes five minutes to assemble. The arm holds its position at any angle without drifting.","The light is even across an A3 sheet. The dimmer has four steps; the lowest one is still bright enough to read by."],"figures":[{"id":"rv_body.fig","type":"figure","media_id":pic(1),"alt":"Abstract close-up of the lamp head"}]},
            {"id":"rv_aside","type":"aside","title":"At a glance","items":[{"title":"Good","text":"Steady arm, even light."},{"title":"Less good","text":"The switch is on the cable."}]}
        ]),
        _ => json!([{"id":"bl_body","type":"run","paragraphs":["Start writing here."]}]),
    };
    let mut doc =
        json!({"schema": adapter_protocol::SCHEMA_V3, "preset": preset, "blocks": blocks});
    if let Some(rubric) = rubric {
        doc["rubric"] = json!(rubric);
    }
    adapter_protocol::validate_v3(&doc).ok()?;
    Some(doc)
}

/// `GET /api/journal/presets`: presets, their labels and how many pictures each needs.
pub async fn presets(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if load_session(&state, &headers).await.is_none() {
        return problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        ));
    }
    let list: Vec<Value> = PRESETS
        .iter()
        .map(|(id, label, pictures)| json!({"id": id, "label": label, "pictures": pictures}))
        .collect();
    Json(json!({"presets": list})).into_response()
}

/// `GET /api/journal/skeleton?preset=&title=&rubric=&media=a,b,c`: the document a new article
/// starts from. The shell saves it through the normal page write (header `x-ua-document: v3`).
pub async fn skeleton_doc(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if load_session(&state, &headers).await.is_none() {
        return problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        ));
    }
    let preset = query.get("preset").map(String::as_str).unwrap_or("");
    let title = query
        .get("title")
        .map(String::as_str)
        .unwrap_or("Untitled article");
    let rubric = query
        .get("rubric")
        .map(String::as_str)
        .filter(|r| !r.is_empty());
    let media: Vec<String> = query
        .get("media")
        .map(|list| {
            list.split(',')
                .filter(|m| !m.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    match skeleton(preset, title, rubric, &media) {
        Some(doc) => Json(json!({"document": doc})).into_response(),
        None => problem(Problem::new(
            422,
            "invalid_payload",
            "Invalid preset",
            "unknown preset, bad title or too few pictures",
        )),
    }
}

/// `POST /api/journal/upgrade` `{document}`: a v2 document as v3 (ids assigned once) plus the
/// item-scope `place` rules its images need. The shell saves both: the document through the page
/// write, the rules as one history step through the layout ops.
pub async fn upgrade(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if load_session(&state, &headers).await.is_none() {
        return problem(Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        ));
    }
    let preset = body
        .get("preset")
        .and_then(Value::as_str)
        .unwrap_or("blank");
    let Some(document) = body.get("document") else {
        return problem(Problem::new(
            422,
            "invalid_payload",
            "Invalid payload",
            "document is missing",
        ));
    };
    let next = || adapter_protocol::new_block_id(rand::random::<[u8; 5]>());
    match adapter_protocol::upgrade_v2_to_v3(document, preset, next) {
        Ok((doc, rules)) => {
            let rules: Vec<Value> = rules
                .into_iter()
                .map(|(node, prop, value)| json!({"node": node, "prop": prop, "value": value}))
                .collect();
            Json(json!({"document": doc, "rules": rules})).into_response()
        }
        Err(err) => problem(Problem::new(422, err.code, "Rejected document", err.detail)),
    }
}

/// `GET /api/editor/journal/preview/{id}`: the storefront's render of the article draft, with the
/// journal bridge (selection by block id, guard facts, live draft CSS).
pub async fn preview(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    crate::editor::journal_preview(state, id, headers).await
}
