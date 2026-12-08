use serde_json::Value;

pub fn render_page_writes() -> String {
    let mut out =
        String::from("// @generated from protocol/schema/page-write-*.json. Do not edit.\n\n");
    out.push_str(&render_struct(
        "PageWriteV10",
        &crate::page_write_schema("1.0.0"),
    ));
    out.push('\n');
    out.push_str(&render_struct(
        "PageWriteV11",
        &crate::page_write_schema("1.1.0"),
    ));
    out
}

fn render_struct(name: &str, schema: &Value) -> String {
    let required = schema["required"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut body = format!(
        "#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]\npub struct {name} {{\n"
    );
    let props = schema["properties"].as_object().expect("properties");
    for (field, spec) in props {
        let ty = match spec["type"].as_str() {
            Some("string") => "String",
            Some("integer") => "i64",
            Some("boolean") => "bool",
            _ => "serde_json::Value",
        };
        if required.iter().any(|item| item == field) {
            body.push_str(&format!("    pub {field}: {ty},\n"));
        } else {
            body.push_str("    #[serde(default, skip_serializing_if = \"Option::is_none\")]\n");
            body.push_str(&format!("    pub {field}: Option<{ty}>,\n"));
        }
    }
    body.push_str("}\n");
    body
}
