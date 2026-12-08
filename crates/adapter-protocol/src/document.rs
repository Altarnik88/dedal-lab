use serde_json::{Map, Value};

pub const DOCUMENT_CSP: &str = "default-src 'none'; img-src 'self'; style-src 'none'; script-src 'none'; frame-src https://www.youtube-nocookie.com https://vk.com https://rutube.ru";
const MAX_BLOCKS: usize = 40;
pub(crate) const MAX_TEXT: usize = 2000;
pub(crate) const MAX_TEXT_TOTAL: usize = 20_000;
const MAX_BYTES: usize = 24_000;
const MAX_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentError {
    pub code: &'static str,
    pub detail: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedDocument {
    pub value: Value,
    pub html: String,
    pub text: String,
    pub images: Vec<(String, String)>,
    /// Media stored as original bytes: `(id, "gif" | "raster")`.
    pub plain: Vec<(String, String)>,
}

pub fn validate_document(value: &Value) -> Result<CheckedDocument, DocumentError> {
    if depth(value, 1) > MAX_DEPTH {
        return Err(invalid("document nesting is too deep"));
    }
    if serde_json::to_vec(value)
        .map(|bytes| bytes.len())
        .unwrap_or(MAX_BYTES + 1)
        > MAX_BYTES
    {
        return Err(invalid("document is too large"));
    }
    let root = object(value)?;
    require_keys(root, &["schema", "blocks"])?;
    if root.get("schema").and_then(Value::as_str) != Some("document/v1") {
        return Err(invalid("document schema must be document/v1"));
    }
    let Some(blocks) = root.get("blocks").and_then(Value::as_array) else {
        return Err(invalid("blocks must be an array"));
    };
    if blocks.len() > MAX_BLOCKS {
        return Err(invalid("too many blocks"));
    }
    let mut total = 0usize;
    let mut images = Vec::new();
    let mut headings = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        let item = object(block)?;
        let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "paragraph" => {
                require_keys(item, &["type", "text", "marks"])?;
                let text = text_of(item)?;
                marks_of(item)?;
                total += text.chars().count();
            }
            "heading" => {
                require_keys(item, &["type", "level", "text"])?;
                let level = item.get("level").and_then(Value::as_u64).unwrap_or(0);
                if !(1..=3).contains(&level) {
                    return Err(invalid("heading level is not 1, 2, or 3"));
                }
                let text = text_of(item)?;
                total += text.chars().count();
                headings.push((index, text));
            }
            "quote" => {
                require_keys(item, &["type", "text"])?;
                total += text_of(item)?.chars().count();
            }
            "toc" => require_keys(item, &["type"])?,
            "image" => {
                require_keys(item, &["type", "media_id", "preset", "layout", "width_pct"])?;
                let media_id = item.get("media_id").and_then(Value::as_str).unwrap_or("");
                let preset = item.get("preset").and_then(Value::as_str).unwrap_or("");
                let layout = item.get("layout").and_then(Value::as_str).unwrap_or("");
                let width = item.get("width_pct").and_then(Value::as_u64).unwrap_or(0);
                if !safe_media_id(media_id) {
                    return Err(DocumentError {
                        code: "invalid_media_ref",
                        detail: "media id is not a safe id",
                    });
                }
                if !matches!(preset, "thumb" | "content" | "full") {
                    return Err(invalid("preset is not thumb, content, or full"));
                }
                if !matches!(layout, "left" | "center" | "right" | "full") {
                    return Err(invalid("layout is not in the allowlist"));
                }
                if !matches!(width, 25 | 50 | 75 | 100) {
                    return Err(invalid("width_pct is not in the allowlist"));
                }
                images.push((media_id.to_owned(), preset.to_owned()));
            }
            "video" => {
                require_keys(item, &["type", "provider", "id"])?;
                let provider = item.get("provider").and_then(Value::as_str).unwrap_or("");
                let id = item.get("id").and_then(Value::as_str).unwrap_or("");
                check_embed(provider, id)?;
            }
            "" => {
                return Err(DocumentError {
                    code: "unknown_block",
                    detail: "block type is missing",
                })
            }
            _ => {
                return Err(DocumentError {
                    code: "unknown_block",
                    detail: "block type is not in the allowlist",
                })
            }
        }
    }
    if total > MAX_TEXT_TOTAL {
        return Err(invalid("document text is too long"));
    }
    let html = render(blocks, &headings);
    let text = text_projection(blocks);
    Ok(CheckedDocument {
        value: value.clone(),
        html,
        text,
        images,
        plain: Vec::new(),
    })
}

pub fn embed_src(provider: &str, id: &str) -> Result<String, DocumentError> {
    check_embed(provider, id)?;
    Ok(match provider {
        "youtube" => format!("https://www.youtube-nocookie.com/embed/{id}"),
        "rutube" => format!("https://rutube.ru/play/embed/{id}"),
        "vk" => {
            let (oid, vid) = id.split_once('_').expect("vk id was checked");
            format!("https://vk.com/video_ext.php?oid={oid}&id={vid}")
        }
        _ => {
            return Err(DocumentError {
                code: "unknown_embed_provider",
                detail: "provider is not in the allowlist",
            })
        }
    })
}

pub(crate) fn check_embed(provider: &str, id: &str) -> Result<(), DocumentError> {
    if !matches!(provider, "youtube" | "vk" | "rutube") {
        return Err(DocumentError {
            code: "unknown_embed_provider",
            detail: "provider is not in the allowlist",
        });
    }
    if id_is_unsafe(id) {
        return Err(DocumentError {
            code: "invalid_embed_id",
            detail: "embed id is not a provider id",
        });
    }
    let ok = match provider {
        "youtube" => {
            id.len() == 11
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        }
        "rutube" => id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "vk" => vk_id(id),
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(DocumentError {
            code: "invalid_embed_id",
            detail: "embed id is not a provider id",
        })
    }
}

fn vk_id(id: &str) -> bool {
    let Some((oid, vid)) = id.split_once('_') else {
        return false;
    };
    let oid_ok = oid
        .strip_prefix('-')
        .unwrap_or(oid)
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        && !oid.is_empty()
        && oid != "-";
    oid_ok
        && !vid.is_empty()
        && vid.bytes().all(|byte| byte.is_ascii_digit())
        && !id[oid.len() + 1..].contains('_')
}

fn id_is_unsafe(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    lower.contains("javascript")
        || id.contains(':')
        || id.contains('/')
        || id.contains('\\')
        || id.contains('"')
        || id.contains('\'')
        || id.contains('<')
        || id.contains('>')
        || id.chars().any(char::is_whitespace)
}

fn render(blocks: &[Value], headings: &[(usize, String)]) -> String {
    let mut html = String::from("<article>");
    for (index, block) in blocks.iter().enumerate() {
        let item = block.as_object().expect("checked");
        match item["type"].as_str().unwrap_or("") {
            "paragraph" => {
                let marks = string_list(item.get("marks"));
                html.push_str("<p>");
                html.push_str(&inline(item["text"].as_str().unwrap_or(""), &marks));
                html.push_str("</p>");
            }
            "heading" => {
                let level = item["level"].as_u64().unwrap_or(1);
                html.push_str(&format!("<h{level} id=\"h-{index}\">"));
                html.push_str(&escape(item["text"].as_str().unwrap_or("")));
                html.push_str(&format!("</h{level}>"));
            }
            "quote" => {
                html.push_str("<blockquote>");
                html.push_str(&escape(item["text"].as_str().unwrap_or("")));
                html.push_str("</blockquote>");
            }
            "toc" => {
                html.push_str("<nav class=\"toc\"><ol>");
                for (heading_index, text) in headings {
                    html.push_str(&format!("<li><a href=\"#h-{heading_index}\">"));
                    html.push_str(&escape(text));
                    html.push_str("</a></li>");
                }
                html.push_str("</ol></nav>");
            }
            "image" => {
                let id = item["media_id"].as_str().unwrap_or("");
                let preset = item["preset"].as_str().unwrap_or("");
                let layout = item["layout"].as_str().unwrap_or("");
                let width = item["width_pct"].as_u64().unwrap_or(100);
                html.push_str(&format!(
                    "<figure data-layout=\"{layout}\" data-preset=\"{preset}\"><img src=\"/v1/media/{id}/derivatives/{preset}\" alt=\"\" width=\"{width}%\"></figure>"
                ));
            }
            "video" => {
                let provider = item["provider"].as_str().unwrap_or("");
                let id = item["id"].as_str().unwrap_or("");
                let src = embed_src(provider, id).expect("checked");
                html.push_str(&format!(
                    "<iframe src=\"{src}\" title=\"video\" loading=\"lazy\" referrerpolicy=\"strict-origin\" allow=\"fullscreen\"></iframe>"
                ));
            }
            _ => {}
        }
    }
    html.push_str("</article>");
    html
}

fn text_projection(blocks: &[Value]) -> String {
    let mut parts = Vec::new();
    for block in blocks {
        if let Some(text) = block.get("text").and_then(Value::as_str) {
            parts.push(text);
        }
    }
    parts.join("\n")
}

fn inline(text: &str, marks: &[String]) -> String {
    let mut html = escape(text);
    if marks.iter().any(|mark| mark == "italic") {
        html = format!("<em>{html}</em>");
    }
    if marks.iter().any(|mark| mark == "bold") {
        html = format!("<strong>{html}</strong>");
    }
    html
}

pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn text_of(item: &Map<String, Value>) -> Result<String, DocumentError> {
    let Some(text) = item.get("text").and_then(Value::as_str) else {
        return Err(invalid("text must be a string"));
    };
    if text.chars().count() > MAX_TEXT {
        return Err(invalid("a text block is too long"));
    }
    Ok(text.to_owned())
}

fn marks_of(item: &Map<String, Value>) -> Result<Vec<String>, DocumentError> {
    let Some(marks) = item.get("marks").and_then(Value::as_array) else {
        return Err(invalid("marks must be an array"));
    };
    let mut seen = Vec::new();
    for mark in marks {
        let Some(name) = mark.as_str() else {
            return Err(DocumentError {
                code: "invalid_mark",
                detail: "a mark is not a string",
            });
        };
        if !matches!(name, "bold" | "italic") || seen.contains(&name) {
            return Err(DocumentError {
                code: "invalid_mark",
                detail: "mark is not in the allowlist",
            });
        }
        seen.push(name);
    }
    Ok(seen.into_iter().map(str::to_owned).collect())
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn object(value: &Value) -> Result<&Map<String, Value>, DocumentError> {
    value
        .as_object()
        .ok_or_else(|| invalid("expected an object"))
}

fn require_keys(map: &Map<String, Value>, allowed: &[&str]) -> Result<(), DocumentError> {
    if map.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(invalid("unknown field"));
    }
    for key in allowed {
        if !map.contains_key(*key) {
            return Err(invalid("required field is missing"));
        }
    }
    Ok(())
}

pub(crate) fn safe_media_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
}

pub(crate) fn invalid(detail: &'static str) -> DocumentError {
    DocumentError {
        code: "invalid_payload",
        detail,
    }
}

fn depth(value: &Value, level: usize) -> usize {
    match value {
        Value::Array(items) => items
            .iter()
            .map(|item| depth(item, level + 1))
            .max()
            .unwrap_or(level),
        Value::Object(map) => map
            .values()
            .map(|item| depth(item, level + 1))
            .max()
            .unwrap_or(level),
        _ => level,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({
            "schema": "document/v1",
            "blocks": [
                {"type": "heading", "level": 2, "text": "Title <script>"},
                {"type": "paragraph", "text": "Hello", "marks": ["bold", "italic"]},
                {"type": "quote", "text": "Said"},
                {"type": "toc"},
                {"type": "image", "media_id": "abc-1", "preset": "content", "layout": "center", "width_pct": 50},
                {"type": "video", "provider": "vk", "id": "-123_456"},
                {"type": "video", "provider": "youtube", "id": "dQw4w9WgXcQ"},
                {"type": "video", "provider": "rutube", "id": "0123456789abcdef0123456789abcdef"}
            ]
        })
    }

    #[test]
    fn ua3_p02_render_escapes_and_keeps_layout() {
        let checked = validate_document(&sample()).unwrap();
        assert!(checked
            .html
            .contains("<h2 id=\"h-0\">Title &lt;script&gt;</h2>"));
        assert!(checked
            .html
            .contains("<a href=\"#h-0\">Title &lt;script&gt;</a>"));
        assert!(checked.html.contains("<strong><em>Hello</em></strong>"));
        assert!(checked.html.contains("data-layout=\"center\""));
        assert!(checked
            .html
            .contains("src=\"/v1/media/abc-1/derivatives/content\""));
        assert!(!checked.html.contains("<script"));
        assert!(checked
            .html
            .contains("https://vk.com/video_ext.php?oid=-123&id=456"));
        assert_eq!(checked.images, vec![("abc-1".into(), "content".into())]);
    }

    #[test]
    fn ua3_n01_unknown_mark_and_html_field() {
        let mut doc = sample();
        doc["blocks"][1]["marks"] = json!(["font"]);
        assert_eq!(validate_document(&doc).unwrap_err().code, "invalid_mark");
        let mut html = sample();
        html["blocks"][1]["html"] = json!("<script>");
        assert_eq!(
            validate_document(&html).unwrap_err().code,
            "invalid_payload"
        );
        let mut block = sample();
        block["blocks"][0] = json!({"type": "html", "text": "x"});
        assert_eq!(validate_document(&block).unwrap_err().code, "unknown_block");
    }

    #[test]
    fn ua3_n02_embed_ids_are_not_urls() {
        for (provider, id) in [
            ("youtube", "javascript:alert(1)"),
            ("vk", "https://evil.example/1"),
            ("rutube", "abc://def"),
            ("vimeo", "0123456789a"),
        ] {
            let doc = json!({"schema":"document/v1","blocks":[{"type":"video","provider":provider,"id":id}]});
            let err = validate_document(&doc).unwrap_err();
            assert!(
                err.code == "unknown_embed_provider" || err.code == "invalid_embed_id",
                "{}",
                err.code
            );
        }
    }

    #[test]
    fn ua3_n07_width_and_layout() {
        let mut width = sample();
        width["blocks"][4]["width_pct"] = json!(33);
        assert_eq!(
            validate_document(&width).unwrap_err().code,
            "invalid_payload"
        );
        let mut layout = sample();
        layout["blocks"][4]["layout"] = json!("float");
        assert_eq!(
            validate_document(&layout).unwrap_err().code,
            "invalid_payload"
        );
    }
}
