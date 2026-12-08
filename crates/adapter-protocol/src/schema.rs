use serde_json::{json, Map, Value};

#[derive(Debug, thiserror::Error)]
pub enum SchemaError {
    #[error("schema is not a valid JSON Schema document: {0}")]
    InvalidSchema(String),
    #[error("payload rejected: {0}")]
    Invalid(String),
    #[error("secret property `{0}` is missing secret_ref")]
    SecretWithoutRef(String),
}

pub fn validate_instance(schema: &Value, instance: &Value) -> Result<(), SchemaError> {
    let validator = jsonschema::draft202012::options()
        .build(schema)
        .map_err(|err| SchemaError::InvalidSchema(err.to_string()))?;
    if validator.is_valid(instance) {
        Ok(())
    } else {
        let detail = validator
            .iter_errors(instance)
            .map(|err| err.to_string())
            .collect::<Vec<_>>()
            .join("; ");
        Err(SchemaError::Invalid(detail))
    }
}

pub fn reject_secret_fields(schema: &Value) -> Result<(), SchemaError> {
    walk_secret(schema, schema)
}

fn walk_secret(node: &Value, root: &Value) -> Result<(), SchemaError> {
    if let Some(props) = node.get("properties").and_then(Value::as_object) {
        for (name, spec) in props {
            let secret = spec.get("x-ua-secret").and_then(Value::as_bool) == Some(true)
                || spec.get("format").and_then(Value::as_str) == Some("password");
            let as_ref = spec.get("x-ua-secret-ref").and_then(Value::as_bool) == Some(true);
            if secret && !as_ref {
                return Err(SchemaError::SecretWithoutRef(name.clone()));
            }
            walk_secret(spec, root)?;
        }
    }
    if let Some(items) = node.get("items") {
        walk_secret(items, root)?;
    }
    let _ = root;
    Ok(())
}

pub fn secret_projection(configured: bool) -> Value {
    json!({ "configured": configured })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageDocument {
    pub id: String,
    pub title: String,
    pub slug: String,
    pub body: String,
    pub summary: Option<String>,
    pub status: String,
    pub revision: i64,
}

pub fn parse_page_document(value: &Value) -> Result<PageDocument, SchemaError> {
    let schema = crate::page_document_schema();
    validate_instance(&schema, value)?;
    Ok(PageDocument {
        id: value["id"].as_str().unwrap_or_default().to_owned(),
        title: value["title"].as_str().unwrap_or_default().to_owned(),
        slug: value["slug"].as_str().unwrap_or_default().to_owned(),
        body: value["body"].as_str().unwrap_or_default().to_owned(),
        summary: value
            .get("summary")
            .and_then(Value::as_str)
            .map(str::to_owned),
        status: value["status"].as_str().unwrap_or_default().to_owned(),
        revision: value["revision"].as_i64().unwrap_or(0),
    })
}

pub fn project_write(minor: u64, write: &Map<String, Value>) -> Value {
    let mut out = Map::new();
    for key in ["title", "slug", "body"] {
        if let Some(value) = write.get(key) {
            out.insert(key.to_owned(), value.clone());
        }
    }
    if minor >= 1 {
        if let Some(summary) = write.get("summary") {
            out.insert("summary".to_owned(), summary.clone());
        }
    }
    if minor >= 4 {
        if let Some(document) = write.get("document") {
            out.insert("document".to_owned(), document.clone());
        }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ua_n03_empty_slug_extra_field_and_length() {
        let schema = crate::page_write_schema("1.0.0");
        assert!(validate_instance(&schema, &json!({"title":"T","slug":"","body":""})).is_err());
        assert!(validate_instance(
            &schema,
            &json!({"title":"T","slug":"ok","body":"","extra":1})
        )
        .is_err());
        let long = "a".repeat(201);
        assert!(
            validate_instance(&schema, &json!({"title": long, "slug":"ok","body":""})).is_err()
        );
        assert!(
            validate_instance(&schema, &json!({"title":"T","slug":"ok","body":"hi <b>"})).is_err()
        );
        validate_instance(&schema, &json!({"title":"T","slug":"ok","body":"hi"})).unwrap();
    }

    #[test]
    fn ua4_m02_v15_page_schema_keeps_document() {
        let write = json!({"title":"T","slug":"ok","body":"","document":{"schema":"document/v1","blocks":[]}});
        validate_instance(&crate::page_write_schema("1.5.0"), &write).unwrap();
        validate_instance(&crate::page_write_schema("1.4.0"), &write).unwrap();
        assert!(validate_instance(&crate::page_write_schema("1.3.0"), &write).is_err());
    }

    #[test]
    fn ua_n06_secret_without_ref_rejected() {
        let bad =
            json!({"type":"object","properties":{"api_key":{"type":"string","x-ua-secret":true}}});
        assert!(matches!(
            reject_secret_fields(&bad),
            Err(SchemaError::SecretWithoutRef(_))
        ));
        let good = json!({"type":"object","properties":{"api_key":{"type":"string","x-ua-secret":true,"x-ua-secret-ref":true}}});
        reject_secret_fields(&good).unwrap();
        assert_eq!(secret_projection(true), json!({"configured": true}));
    }

    #[test]
    fn ua_m02_v10_projection_omits_summary_and_v11_keeps_it() {
        let mut write = Map::new();
        write.insert("title".into(), json!("T"));
        write.insert("slug".into(), json!("ok"));
        write.insert("body".into(), json!("b"));
        write.insert("summary".into(), json!("s"));
        write.insert("extra".into(), json!(1));
        let v10 = project_write(0, &write);
        assert!(v10.get("summary").is_none());
        assert!(v10.get("extra").is_none());
        let v11 = project_write(1, &write);
        assert_eq!(v11["summary"], json!("s"));
    }

    #[test]
    fn unknown_response_field_ignored() {
        let doc = parse_page_document(&json!({
            "id":"1","title":"T","slug":"ok","body":"b","status":"draft","revision":1,"future":true,"summary":"s"
        }))
        .unwrap();
        assert_eq!(doc.title, "T");
        assert_eq!(doc.summary.as_deref(), Some("s"));
    }
}
