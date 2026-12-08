use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CompatError {
    #[error("minor schema removes `{0}`")]
    Removed(String),
    #[error("minor schema renames or replaces `{0}`")]
    Renamed(String),
    #[error("minor schema changes the type of `{0}`")]
    TypeChanged(String),
    #[error("minor schema changes the requirement of `{0}`")]
    RequiredChanged(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdapterCompat {
    Compatible { minor: u64 },
    Incompatible { reason: &'static str },
}

pub fn assess_manifest(protocol_version: &str, capabilities: &[String]) -> AdapterCompat {
    let mut parts = protocol_version.split('.');
    let Some(major) = parts.next().and_then(|p| p.parse::<u64>().ok()) else {
        return AdapterCompat::Incompatible {
            reason: "protocol_version is not semver",
        };
    };
    let Some(minor) = parts.next().and_then(|p| p.parse::<u64>().ok()) else {
        return AdapterCompat::Incompatible {
            reason: "protocol_version is not semver",
        };
    };
    if parts.next().and_then(|p| p.parse::<u64>().ok()).is_none() || parts.next().is_some() {
        return AdapterCompat::Incompatible {
            reason: "protocol_version is not semver",
        };
    }
    if major != 1 {
        return AdapterCompat::Incompatible {
            reason: "protocol major is not 1",
        };
    }
    if minor > 7 {
        return AdapterCompat::Incompatible {
            reason: "admin supports protocol 1.0 through 1.7 only",
        };
    }
    for required in ["page.read", "page.draft", "page.publish"] {
        if !capabilities.iter().any(|cap| cap == required) {
            return AdapterCompat::Incompatible {
                reason: "required page capability is missing",
            };
        }
    }
    AdapterCompat::Compatible { minor }
}

pub fn mutations_allowed(compat: &AdapterCompat) -> bool {
    matches!(compat, AdapterCompat::Compatible { .. })
}

pub fn check_minor_additive(previous: &Value, next: &Value) -> Result<(), CompatError> {
    let prev_props = object(previous, "properties");
    let next_props = object(next, "properties");
    let prev_required = string_set(previous.get("required"));
    let next_required = string_set(next.get("required"));
    for name in &prev_required {
        if !next_required.contains(name) {
            return Err(CompatError::RequiredChanged(name.clone()));
        }
    }
    for name in &next_required {
        if !prev_required.contains(name) {
            return Err(CompatError::RequiredChanged(name.clone()));
        }
    }
    let mut removed = Vec::new();
    for (name, prev) in prev_props {
        let Some(next) = next_props.get(name) else {
            removed.push(name.clone());
            continue;
        };
        if prev.get("type") != next.get("type") {
            return Err(CompatError::TypeChanged(name.clone()));
        }
        if prev.get("pattern") != next.get("pattern") && prev.get("pattern").is_some() {
            return Err(CompatError::TypeChanged(name.clone()));
        }
    }
    let added: Vec<_> = next_props
        .keys()
        .filter(|name| !prev_props.contains_key(name.as_str()))
        .cloned()
        .collect();
    if let Some(name) = removed.first() {
        if added.is_empty() {
            return Err(CompatError::Removed(name.clone()));
        }
        return Err(CompatError::Renamed(name.clone()));
    }
    Ok(())
}

fn object<'a>(value: &'a Value, key: &str) -> &'a Map<String, Value> {
    value
        .get(key)
        .and_then(Value::as_object)
        .expect("schema object")
}

fn string_set(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ua_n05_major_and_missing_capability() {
        assert!(matches!(
            assess_manifest("2.0.0", &caps()),
            AdapterCompat::Incompatible { .. }
        ));
        let mut have = caps();
        have.pop();
        assert!(matches!(
            assess_manifest("1.1.0", &have),
            AdapterCompat::Incompatible { .. }
        ));
        assert_eq!(
            assess_manifest("1.0.0", &caps()),
            AdapterCompat::Compatible { minor: 0 }
        );
        assert_eq!(
            assess_manifest("1.1.3", &caps()),
            AdapterCompat::Compatible { minor: 1 }
        );
        assert!(!mutations_allowed(&assess_manifest("2.0.0", &caps())));
        assert_eq!(
            assess_manifest("1.2.0", &caps()),
            AdapterCompat::Compatible { minor: 2 }
        );
        assert_eq!(
            assess_manifest("1.3.0", &caps()),
            AdapterCompat::Compatible { minor: 3 }
        );
        assert_eq!(
            assess_manifest("1.4.0", &caps()),
            AdapterCompat::Compatible { minor: 4 }
        );
        assert_eq!(
            assess_manifest("1.5.0", &caps()),
            AdapterCompat::Compatible { minor: 5 }
        );
        assert_eq!(
            assess_manifest("1.6.0", &caps()),
            AdapterCompat::Compatible { minor: 6 }
        );
        assert_eq!(
            assess_manifest("1.7.0", &caps()),
            AdapterCompat::Compatible { minor: 7 }
        );
        assert!(matches!(
            assess_manifest("1.8.0", &caps()),
            AdapterCompat::Incompatible { .. }
        ));
        assert!(matches!(
            assess_manifest("2.0.0", &caps()),
            AdapterCompat::Incompatible { .. }
        ));
    }

    #[test]
    fn tpl1_16_to_17_only_adds() {
        let catalog: Value = serde_json::from_str(include_str!(
            "../../../protocol/schema/catalog-field-1.6.0.json"
        ))
        .unwrap();
        let mut next = catalog.clone();
        next["properties"]["note"] = json!({ "type": "string" });
        check_minor_additive(&catalog, &next).unwrap();
        let design: Value = serde_json::from_str(include_str!(
            "../../../protocol/schema/design-token-1.7.0.json"
        ))
        .unwrap();
        assert!(design["properties"]["name"].is_object());
        assert_eq!(
            assess_manifest("1.7.0", &caps()),
            AdapterCompat::Compatible { minor: 7 }
        );
    }

    #[test]
    fn ua2_m02_v12_is_additive_and_pages_still_pass() {
        assert_eq!(
            assess_manifest("1.1.0", &caps()),
            AdapterCompat::Compatible { minor: 1 }
        );
        assert_eq!(
            assess_manifest("1.2.0", &caps()),
            AdapterCompat::Compatible { minor: 2 }
        );
        assert!(matches!(
            assess_manifest("1.2.0", &["page.read".into()]),
            AdapterCompat::Incompatible { .. }
        ));
    }

    #[test]
    fn ua_m02_real_minor_is_additive_and_rename_is_rejected() {
        let v10 = crate::page_write_schema("1.0.0");
        let v11 = crate::page_write_schema("1.1.0");
        check_minor_additive(&v10, &v11).unwrap();
        let mut removed = v10.clone();
        removed["properties"]
            .as_object_mut()
            .unwrap()
            .remove("slug");
        assert!(matches!(
            check_minor_additive(&v10, &removed),
            Err(CompatError::Removed(_))
        ));
        let mut renamed = v10.clone();
        let title = renamed["properties"]["title"].clone();
        renamed["properties"]
            .as_object_mut()
            .unwrap()
            .remove("title");
        renamed["properties"]["headline"] = title;
        let req = renamed["required"].as_array_mut().unwrap();
        req.retain(|v| v != "title");
        req.push(json!("headline"));
        assert!(check_minor_additive(&v10, &renamed).is_err());
    }

    fn caps() -> Vec<String> {
        ["page.read", "page.draft", "page.publish"]
            .into_iter()
            .map(str::to_owned)
            .collect()
    }
}
