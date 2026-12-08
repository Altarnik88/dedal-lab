use adapter_protocol::CheckedDocument;
use axum::response::Response;
use serde_json::Value;
use sqlx::PgConnection;

use crate::{problem, Problem};

pub async fn ensure_full_frame(
    tx: &mut PgConnection,
    images: &[(String, String)],
) -> Result<(), Response> {
    let mut ids: Vec<&str> = images.iter().map(|(id, _)| id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    for id in ids {
        let status =
            sqlx::query_as::<_, (String,)>("SELECT status FROM media WHERE id = $1 FOR UPDATE")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|_| media_ref())?;
        if status.as_ref().map(|row| row.0.as_str()) != Some("stored") {
            return Err(media_ref());
        }
    }
    for (id, preset) in images {
        let found = sqlx::query_as::<_, (i32,)>("SELECT 1 FROM media_derivatives WHERE media_id = $1 AND preset = $2 AND cx = 0 AND cy = 0 AND cw = 1000000 AND ch = 1000000")
            .bind(id)
            .bind(preset)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| media_ref())?;
        if found.is_none() {
            return Err(media_ref());
        }
    }
    Ok(())
}

pub async fn ensure_plain(
    tx: &mut PgConnection,
    plain: &[(String, String)],
) -> Result<(), Response> {
    for (id, kind) in plain {
        let row = sqlx::query_as::<_, (String, String)>(
            "SELECT status, mime FROM media WHERE id = $1 FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| media_ref())?;
        let Some((status, mime)) = row else {
            return Err(media_ref());
        };
        if status != "stored" {
            return Err(media_ref());
        }
        let mime_ok = match kind.as_str() {
            "gif" => mime == "image/gif",
            "raster" => matches!(mime.as_str(), "image/jpeg" | "image/png" | "image/webp"),
            _ => false,
        };
        if !mime_ok {
            return Err(media_ref());
        }
    }
    Ok(())
}

pub async fn replace_refs(
    tx: &mut PgConnection,
    page_id: &str,
    source: &str,
    images: &[(String, String)],
) -> Result<(), ()> {
    sqlx::query("DELETE FROM media_refs WHERE page_id = $1 AND source = $2")
        .bind(page_id)
        .bind(source)
        .execute(&mut *tx)
        .await
        .map_err(|_| ())?;
    for (id, preset) in images {
        sqlx::query("INSERT INTO media_refs (page_id, source, media_id, preset) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING")
            .bind(page_id)
            .bind(source)
            .bind(id)
            .bind(preset)
            .execute(&mut *tx)
            .await
            .map_err(|_| ())?;
    }
    Ok(())
}

pub async fn ref_count(tx: &mut PgConnection, media_id: &str) -> Result<i64, ()> {
    sqlx::query_scalar("SELECT count(*) FROM media_refs WHERE media_id = $1")
        .bind(media_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| ())
}

pub async fn store_draft(
    tx: &mut PgConnection,
    page_id: &str,
    checked: &CheckedDocument,
) -> Result<(), ()> {
    let format = match checked.value.get("schema").and_then(|value| value.as_str()) {
        Some("document/v2") => "document_v2",
        Some("document/v3") => "document_v3",
        _ => "document_v1",
    };
    sqlx::query("UPDATE pages SET body = $1, body_format = $2, body_document = $3 WHERE id = $4")
        .bind(&checked.text)
        .bind(format)
        .bind(&checked.value)
        .bind(page_id)
        .execute(&mut *tx)
        .await
        .map_err(|_| ())?;
    replace_refs(tx, page_id, "draft", &checked.images).await
}

pub async fn publish_document(
    tx: &mut PgConnection,
    page_id: &str,
) -> Result<Option<(&'static str, &'static str)>, ()> {
    let row = sqlx::query_as::<_, (String, Option<Value>)>(
        "SELECT body_format, body_document FROM pages WHERE id = $1 FOR UPDATE",
    )
    .bind(page_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|_| ())?;
    if !matches!(
        row.0.as_str(),
        "document_v1" | "document_v2" | "document_v3"
    ) {
        return Ok(None);
    }
    let Some(document) = row.1 else {
        return Ok(Some(("invalid_payload", "stored document is missing")));
    };
    let checked = match adapter_protocol::validate_for_write(&document, true) {
        Ok(checked) => checked,
        Err(err) => return Ok(Some((err.code, err.detail))),
    };
    if ensure_full_frame(tx, &checked.images).await.is_err()
        || ensure_plain(tx, &checked.plain).await.is_err()
    {
        return Ok(Some((
            "invalid_media_ref",
            "the full-frame derivative is not stored",
        )));
    }
    sqlx::query("UPDATE pages SET published_document = body_document WHERE id = $1")
        .bind(page_id)
        .execute(&mut *tx)
        .await
        .map_err(|_| ())?;
    replace_refs(tx, page_id, "published", &checked.images).await?;
    Ok(None)
}

pub async fn load_document(pool: &sqlx::PgPool, id: &str) -> Option<Value> {
    sqlx::query_scalar(
        "SELECT body_document FROM pages WHERE id = $1 AND body_format IN ('document_v1', 'document_v2', 'document_v3')",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
    .flatten()
}

fn media_ref() -> Response {
    problem(Problem::new(
        422,
        "invalid_media_ref",
        "Invalid media ref",
        "the full-frame derivative is not stored",
    ))
}

pub fn media_in_use() -> Value {
    Problem::new(
        409,
        "media_in_use",
        "Media in use",
        "a draft or published document still references this media",
    )
    .to_json()
}
