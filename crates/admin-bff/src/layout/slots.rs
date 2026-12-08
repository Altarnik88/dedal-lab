//! Slot catalog of a draft: what nodes exist and what kind they are. For product pages the adapter
//! is asked (`GET /v1/templates/product/slots`, protocol 1.7 optional `template.slots`), the answer
//! is cached for `CACHE_MS`, and the seed of migration 0013 is the fallback when the adapter is
//! unreachable or does not implement the route. A catalog is data, so it is checked like a rule:
//! node ids are `NodeId`s and kinds are the closed `Kind` list.

use super::api::store;
use super::model::{Kind, NodeId, SlotCatalog};
use crate::{now_millis, AppState, Staff};
use axum::response::Response;
use serde_json::Value;

pub const CACHE_MS: i64 = 60_000;
pub const MAX_SLOTS: usize = 400;
pub const PRODUCT_TEMPLATE: &str = "product";

/// Parse an adapter catalog `{"slots": {"pdp.hero": "row", ...}}`. Unknown kinds or bad ids refuse
/// the whole answer, so a broken adapter falls back to the seed instead of half a catalog.
pub fn parse_catalog(body: &Value) -> Option<SlotCatalog> {
    let slots = body.get("slots")?.as_object()?;
    if slots.is_empty() || slots.len() > MAX_SLOTS {
        return None;
    }
    let mut out = SlotCatalog::default();
    for (node, kind) in slots {
        let node = NodeId::parse(node)?;
        let kind = Kind::parse(kind.as_str()?)?;
        out.slots.insert(node.as_str().to_owned(), kind);
    }
    Some(out)
}

async fn seed(state: &AppState, page: &str) -> Result<SlotCatalog, Response> {
    let rows = sqlx::query_as::<_, (String, String)>(
        "SELECT node, kind FROM ly_slots WHERE page = $1 ORDER BY node",
    )
    .bind(page)
    .fetch_all(&state.pool)
    .await
    .map_err(|_| store())?;
    Ok(SlotCatalog {
        slots: rows
            .into_iter()
            .filter_map(|(node, kind)| Some((node, Kind::parse(&kind)?)))
            .collect(),
    })
}

async fn cached(state: &AppState, page: &str) -> Option<(SlotCatalog, i64)> {
    let (text, at): (String, i64) =
        sqlx::query_as("SELECT catalog, fetched_at FROM ly_slot_cache WHERE page = $1")
            .bind(page)
            .fetch_optional(&state.pool)
            .await
            .ok()??;
    let value: Value = serde_json::from_str(&text).ok()?;
    Some((parse_catalog(&value)?, at))
}

async fn from_adapter(state: &AppState, staff: &Staff) -> Option<SlotCatalog> {
    let path = format!("/v1/templates/{PRODUCT_TEMPLATE}/slots");
    let response = crate::call(
        state,
        staff,
        "GET",
        &path,
        Vec::new(),
        "template.read",
        None,
        Vec::new(),
    )
    .await
    .ok()?;
    if response.status != 200 {
        return None;
    }
    let body: Value = serde_json::from_slice(&response.body).ok()?;
    let catalog = parse_catalog(&body)?;
    let stored = serde_json::json!({"slots": catalog.to_json()}).to_string();
    let _ = sqlx::query(
        "INSERT INTO ly_slot_cache (page, template, catalog, fetched_at) VALUES ($1,$2,$3,$4) ON CONFLICT (page) DO UPDATE SET template = EXCLUDED.template, catalog = EXCLUDED.catalog, fetched_at = EXCLUDED.fetched_at",
    )
    .bind("product")
    .bind(PRODUCT_TEMPLATE)
    .bind(stored)
    .bind(now_millis())
    .execute(&state.pool)
    .await;
    Some(catalog)
}

/// Catalog and where it came from: `adapter`, `adapter-cache` (stale, adapter down) or `seed`.
pub(crate) async fn catalog(
    state: &AppState,
    staff: &Staff,
    draft: &str,
) -> Result<(SlotCatalog, &'static str), Response> {
    if draft != "product" {
        return Ok((super::journal::catalog(state, draft).await?, "documents"));
    }
    let hit = cached(state, draft).await;
    if let Some((catalog, at)) = &hit {
        if now_millis() - at < CACHE_MS {
            return Ok((catalog.clone(), "adapter"));
        }
    }
    if let Some(catalog) = from_adapter(state, staff).await {
        return Ok((catalog, "adapter"));
    }
    if let Some((catalog, _)) = hit {
        return Ok((catalog, "adapter-cache"));
    }
    Ok((seed(state, draft).await?, "seed"))
}

pub(crate) async fn seed_catalog(state: &AppState, page: &str) -> Result<SlotCatalog, Response> {
    seed(state, page).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn adapter_catalog_is_checked_like_rules() {
        let good =
            parse_catalog(&json!({"slots": {"pdp.hero": "row", "pdp.buy": "action"}})).unwrap();
        assert_eq!(good.slots.len(), 2);
        assert!(parse_catalog(&json!({"slots": {"pdp.hero": "grid"}})).is_none());
        assert!(parse_catalog(&json!({"slots": {"PDP\"]{x}": "row"}})).is_none());
        assert!(parse_catalog(&json!({"slots": {}})).is_none());
        assert!(parse_catalog(&json!({"nodes": []})).is_none());
    }
}
