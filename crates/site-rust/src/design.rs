//! Design system, fonts and templates for protocol 1.7.
//! The fixture is the only writer. The BFF keeps a read mirror.

use adapter_protocol::{
    bytes_to_kb, check_text_on_white, contrast_ratio, estimate_tenths, lighten_hint, over_kb,
    parse_hex, speed_zone, ContrastError, SpeedBudget, SpeedParts,
};
use axum::body::Bytes;
use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use base64::Engine;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Transaction};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use super::{App, Claims};

const TEXT_TOKENS: &[&str] = &[
    "--ua-ink",
    "--ua-ink-body",
    "--ua-muted",
    "--ua-faint",
    "--ua-error-fg",
];

const USES: &[&str] = &[
    "--ua-ink",
    "--ua-font-sans",
    "--ua-accent",
    "--ua-white",
    "--ua-space-4",
];

#[derive(Clone)]
struct Token {
    version_id: String,
    name: String,
    group: String,
    value: String,
    role: String,
}

#[derive(Clone)]
struct Family {
    id: String,
    family: String,
    source: String,
    license: Option<String>,
    /// What an uploaded file says about its own license (name IDs 13/14, read by the intake);
    /// shown to the owner, never promoted to `license` (R6 n-3).
    declared_license: Option<String>,
}

#[derive(Clone)]
struct Face {
    id: String,
    font_id: String,
    weight: i64,
    style: String,
    unicode_range: String,
    media_id: String,
    bytes: i64,
    bytes_before: i64,
    sha256: String,
    original_format: String,
}

#[derive(Clone)]
struct Tpl {
    id: String,
    kind: String,
    name: String,
    origin: String,
    parent_id: Option<String>,
    applied: String,
}

#[derive(Clone)]
struct Ver {
    id: String,
    template_id: String,
    number: i64,
    status: String,
    layout: Value,
    speed: Option<Value>,
    published_over_budget: bool,
}

#[derive(Clone)]
struct Ds {
    id: String,
    number: i64,
    status: String,
    parent_id: Option<String>,
    published_at: Option<String>,
    published_by: Option<String>,
}

pub struct Store {
    versions: Vec<Ds>,
    tokens: Vec<Token>,
    fonts: Vec<Family>,
    faces: Vec<Face>,
    templates: Vec<Tpl>,
    vers: Vec<Ver>,
    budget: SpeedBudget,
    next: u64,
    bytes: BTreeMap<String, Vec<u8>>,
    fonts_dir: PathBuf,
}

impl Store {
    pub fn load() -> Self {
        let mut tokens = parse_tokens(SHIPPED_TOKENS);
        if tokens.is_empty() {
            tokens.push(Token {
                version_id: "ds-v1".into(),
                name: "--ua-ink".into(),
                group: "color".into(),
                value: "#141413".into(),
                role: "text".into(),
            });
        }
        for token in &mut tokens {
            token.version_id = "ds-v1".into();
            if TEXT_TOKENS.contains(&token.name.as_str()) {
                token.role = "text".into();
            }
        }
        let fonts_dir = std::env::var_os("FIXTURE_FONTS_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../packages/shell/public/fonts")
            });
        let (fonts, faces) = load_builtin(&fonts_dir);
        let (templates, vers) = seed_templates();
        Self {
            versions: vec![Ds {
                id: "ds-v1".into(),
                number: 1,
                status: "draft".into(),
                parent_id: None,
                published_at: None,
                published_by: None,
            }],
            tokens,
            fonts,
            faces,
            templates,
            vers,
            budget: SpeedBudget::DEFAULT,
            next: 1,
            bytes: BTreeMap::new(),
            fonts_dir,
        }
    }

    /// Font stacks of the site for pages outside the shell (the Journal): `--ua-font-sans` and
    /// `--ua-font-mono` of the latest published design version, else of the shipped design (`ds-v1`).
    /// Values keep only font-family characters, so a token cannot break out of the declaration.
    pub fn site_fonts(&self) -> (String, String) {
        let live = self
            .versions
            .iter()
            .filter(|version| version.status == "published")
            .max_by_key(|version| version.number)
            .map(|version| version.id.clone());
        // Before the first Publish the only version is the draft (`ds-v1`), so the Journal reads
        // the shipped tokens, never the draft (R6: a draft text font must not reach the site).
        let shipped = if live.is_none() {
            parse_tokens(SHIPPED_TOKENS)
        } else {
            Vec::new()
        };
        let value = |name: &str| {
            match &live {
                Some(id) => self
                    .tokens
                    .iter()
                    .find(|token| &token.version_id == id && token.name == name),
                None => shipped.iter().find(|token| token.name == name),
            }
            .map(|token| safe_stack(&token.value))
            .unwrap_or_default()
        };
        let sans = self.site_font_after_upload(&value("--ua-font-sans"), "Manrope");
        let mono = self.site_font_after_upload(&value("--ua-font-mono"), "IBM Plex Mono");
        (
            with_system_fallback(&sans, "system-ui", "sans-serif"),
            with_system_fallback(&mono, "ui-monospace", "monospace"),
        )
    }

    /// The site's built-in family always comes right after the first family of the stack, whatever
    /// the token says (R6 n-5): a family that is not loaded (an upload still on its way, or a name
    /// set through the API that the library does not have) falls back to the site font, not to the
    /// system one. A stack that starts with a generic family gets the site family first.
    fn site_font_after_upload(&self, stack: &str, site: &str) -> String {
        let bare = |item: &str| item.trim_matches(|ch| ch == '\'' || ch == '"').to_owned();
        let items: Vec<String> = stack
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty() && bare(item) != site)
            .map(str::to_owned)
            .collect();
        let generic = |item: &str| {
            matches!(
                bare(item).as_str(),
                "system-ui"
                    | "sans-serif"
                    | "serif"
                    | "monospace"
                    | "ui-monospace"
                    | "ui-sans-serif"
                    | "-apple-system"
                    | "BlinkMacSystemFont"
            )
        };
        let quoted = format!("'{site}'");
        let mut out = Vec::with_capacity(items.len() + 1);
        match items.first() {
            Some(first) if !generic(first) => {
                out.push(first.clone());
                out.push(quoted);
                out.extend(items[1..].iter().cloned());
            }
            _ => {
                out.push(quoted);
                out.extend(items.iter().cloned());
            }
        }
        out.join(",")
    }

    /// Served name of an uploaded face: `u-` plus the first 16 hex of its sha256.
    fn upload_file(face: &Face) -> Option<String> {
        (face.media_id.is_empty() && face.sha256.len() >= 16)
            .then(|| format!("u-{}.woff2", &face.sha256[..16]))
    }

    /// `@font-face` rules for the built-in (OFL) families the site's stacks name, pointing at
    /// `/fonts/{file}`, plus `--uj-font` and `--uj-mono` for the Journal CSS. Uploaded faces are
    /// served the same way as `/fonts/u-{sha16}.woff2` from the bytes the upload stored.
    pub fn journal_font_css(&self) -> String {
        let (sans, mono) = self.site_fonts();
        let named: Vec<String> = [sans.as_str(), mono.as_str()]
            .iter()
            .flat_map(|stack| stack.split(','))
            .map(|item| {
                item.trim()
                    .trim_matches(|ch| ch == '\'' || ch == '"')
                    .to_owned()
            })
            .collect();
        let mut css = String::new();
        for face in &self.faces {
            let Some(file) = face
                .media_id
                .strip_prefix("builtin:")
                .map(str::to_owned)
                .or_else(|| Self::upload_file(face))
            else {
                continue;
            };
            let Some(font) = self.fonts.iter().find(|font| font.id == face.font_id) else {
                continue;
            };
            if !named.contains(&font.family) {
                continue;
            }
            css.push_str(&format!(
                "@font-face{{font-family:'{}';font-style:{};font-weight:{};font-display:swap;src:url(/fonts/{}) format('woff2');unicode-range:{}}}",
                safe_stack(&font.family),
                if face.style == "italic" { "italic" } else { "normal" },
                face.weight,
                file,
                face.unicode_range.chars().filter(|ch| ch.is_ascii_alphanumeric() || "+-, ?".contains(*ch)).collect::<String>(),
            ));
        }
        css.push_str(&format!(":root{{--uj-font:{sans};--uj-mono:{mono}}}"));
        css
    }

    /// Bytes of a font file named by one of the faces (never an arbitrary path): a built-in
    /// file from the fonts dir, or an uploaded face by its `u-{sha16}.woff2` name.
    pub fn builtin_font(&self, name: &str) -> Option<Vec<u8>> {
        if let Some(face) = self
            .faces
            .iter()
            .find(|face| Self::upload_file(face).as_deref() == Some(name))
        {
            return self.bytes.get(&face.id).cloned();
        }
        let known = self
            .faces
            .iter()
            .any(|face| face.media_id.strip_prefix("builtin:") == Some(name));
        if !known || name.contains('/') || name.contains("..") {
            return None;
        }
        std::fs::read(self.fonts_dir.join(name)).ok()
    }

    fn draft_id(&self) -> Option<String> {
        self.versions
            .iter()
            .filter(|version| version.status == "draft")
            .max_by_key(|version| version.number)
            .map(|version| version.id.clone())
    }

    pub fn draft_json(&self) -> Value {
        let id = self.draft_id().unwrap_or_default();
        json!({
            "version": self.version_json(&id),
            "tokens": self.tokens.iter().filter(|token| token.version_id == id).map(token_json).collect::<Vec<_>>(),
            "checks": self.checks(),
        })
    }

    pub fn set_token(
        &mut self,
        name: &str,
        value: &str,
        role: Option<&str>,
    ) -> Result<Value, String> {
        let id = self.draft_id().ok_or("no design system draft")?;
        if !valid_token_name(name) {
            return Err("token name must start with --ua-".into());
        }
        if value.trim().is_empty() || value.len() > 400 {
            return Err("empty or too long value".into());
        }
        let existing = self
            .tokens
            .iter()
            .find(|token| token.version_id == id && token.name == name);
        let role = role
            .map(str::to_owned)
            .or_else(|| existing.map(|token| token.role.clone()))
            .unwrap_or_else(|| "surface".into());
        let text = role == "text" || TEXT_TOKENS.contains(&name);
        if text {
            if let Err(error) = check_text_on_white(value) {
                return Err(match error {
                    ContrastError::BrassAsText => {
                        "accent #C89B3C cannot be used as text on white".into()
                    }
                    ContrastError::TooLow { tenths } => {
                        format!(
                            "contrast {}.{}:1, at least 4.5:1 is required",
                            tenths / 10,
                            tenths % 10
                        )
                    }
                    ContrastError::NotAColor => "text needs a #RRGGBB colour".into(),
                });
            }
        }
        if let Some(token) = self
            .tokens
            .iter_mut()
            .find(|token| token.version_id == id && token.name == name)
        {
            token.value = value.trim().to_owned();
            token.role = if text { "text".into() } else { role };
        } else {
            self.tokens.push(Token {
                version_id: id,
                name: name.to_owned(),
                group: group_of(name, value),
                value: value.trim().to_owned(),
                role: if text { "text".into() } else { role },
            });
        }
        Ok(self.draft_json())
    }

    pub fn delete_token(&mut self, name: &str) -> Result<Value, String> {
        let used = self.used_by(name);
        if !used.is_empty() {
            return Err(format!("token in use: {}", used.join(", ")));
        }
        let id = self.draft_id().ok_or("no design system draft")?;
        let before = self.tokens.len();
        self.tokens
            .retain(|token| !(token.version_id == id && token.name == name));
        if self.tokens.len() == before {
            return Err("no such token".into());
        }
        Ok(self.draft_json())
    }

    pub fn publish_design(&mut self, actor: &str) -> Result<Value, String> {
        let id = self.draft_id().ok_or("no design system draft")?;
        let number = self
            .versions
            .iter()
            .find(|version| version.id == id)
            .map(|version| version.number)
            .unwrap_or(1);
        if let Some(version) = self.versions.iter_mut().find(|version| version.id == id) {
            version.status = "published".into();
            version.published_by = Some(actor.to_owned());
            version.published_at = Some("published".into());
        }
        let next_id = format!("ds-v{}", number + 1);
        let cloned: Vec<Token> = self
            .tokens
            .iter()
            .filter(|token| token.version_id == id)
            .cloned()
            .map(|mut token| {
                token.version_id = next_id.clone();
                token
            })
            .collect();
        self.tokens.extend(cloned);
        self.versions.push(Ds {
            id: next_id,
            number: number + 1,
            status: "draft".into(),
            parent_id: Some(id.clone()),
            published_at: None,
            published_by: None,
        });
        Ok(json!({"published": true, "version_id": id}))
    }

    pub fn publish_template(&mut self, id: &str, acknowledge: bool) -> Result<Value, String> {
        let Some(template) = self.templates.iter().find(|item| item.id == id) else {
            return Err("template not found".into());
        };
        let name = template.name.clone();
        let draft = self
            .vers
            .iter()
            .filter(|version| version.template_id == id && version.status == "draft")
            .max_by_key(|version| version.number)
            .cloned();
        let Some(draft) = draft else {
            return Err("no draft".into());
        };
        let speed = draft.speed.clone().unwrap_or_else(|| json!({}));
        let total = speed.get("total_kb").and_then(Value::as_u64).unwrap_or(0);
        let budget = self.budget.page_kb;
        let over = over_kb(total, budget);
        if over > 0 && !acknowledge {
            return Ok(json!({
                "published": false,
                "can_publish": true,
                "template_id": id,
                "name": name,
                "over_kb": over,
                "hint": speed.get("hint").and_then(Value::as_str).unwrap_or(""),
                "notice": format!("The template is {over} KB over the budget. You can still publish."),
            }));
        }
        if let Some(version) = self.vers.iter_mut().find(|version| version.id == draft.id) {
            version.status = "published".into();
            version.published_over_budget = over > 0;
        }
        Ok(json!({
            "published": true,
            "published_over_budget": over > 0,
            "template_id": id,
            "version_id": draft.id,
            "over_kb": over,
        }))
    }

    pub fn copy_template(&mut self, id: &str, name: Option<&str>) -> Result<Value, String> {
        let source = self
            .templates
            .iter()
            .find(|item| item.id == id)
            .cloned()
            .ok_or("template not found")?;
        let new_id = format!("copy-{}", self.next);
        self.next += 1;
        let title = name
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(&source.name)
            .to_owned();
        self.templates.push(Tpl {
            id: new_id.clone(),
            kind: source.kind,
            name: title,
            origin: "copy".into(),
            parent_id: Some(source.id.clone()),
            applied: "draft".into(),
        });
        let layout = self
            .vers
            .iter()
            .filter(|version| version.template_id == id)
            .max_by_key(|version| version.number)
            .map(|version| version.layout.clone())
            .unwrap_or_else(|| json!({"uses": USES}));
        self.vers.push(Ver {
            id: format!("{new_id}-v1"),
            template_id: new_id.clone(),
            number: 1,
            status: "draft".into(),
            layout,
            speed: None,
            published_over_budget: false,
        });
        Ok(self.template_json(&new_id))
    }

    pub fn add_font(&mut self, body: &Value) -> Result<Value, String> {
        if body.get("license").is_some() {
            return Err("the uploaded font has no license field".into());
        }
        let family = text(body, "family")
            .filter(|value| !value.is_empty())
            .ok_or("no family name")?;
        let weight = body.get("weight").and_then(Value::as_i64).unwrap_or(400);
        let style = text(body, "style").unwrap_or_else(|| "normal".into());
        let range = text(body, "unicode_range").unwrap_or_else(|| "U+0000-007F".into());
        let format = text(body, "original_format").unwrap_or_else(|| "woff2".into());
        let sha = text(body, "sha256").unwrap_or_default();
        let encoded = text(body, "woff2_base64").ok_or("no woff2 file")?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded.trim())
            .map_err(|_| "the font file is damaged".to_owned())?;
        if bytes.len() < 4 || &bytes[0..4] != b"wOF2" {
            return Err("expected woff2".into());
        }
        let digest = hex_of(&Sha256::digest(&bytes));
        if !sha.is_empty() && sha != digest {
            return Err("checksum mismatch".into());
        }
        // The same file again is the same face (R6 n-2): nothing is added, the library is returned.
        if let Some(face) = self.faces.iter().find(|face| face.sha256 == digest) {
            let known = self
                .fonts
                .iter()
                .find(|font| font.id == face.font_id)
                .map(|font| font.family.clone())
                .unwrap_or(family);
            return Ok(self.with_upload(&known, true));
        }
        let declared = text(body, "declared_license")
            .map(|value| {
                value
                    .chars()
                    .filter(|ch| !ch.is_control())
                    .take(60)
                    .collect::<String>()
            })
            .filter(|value| !value.trim().is_empty());
        let font_id = if let Some(found) = self
            .fonts
            .iter()
            .find(|item| item.family == family && item.source == "upload")
        {
            found.id.clone()
        } else {
            let id = format!("font-{}", self.next);
            self.next += 1;
            self.fonts.push(Family {
                id: id.clone(),
                family,
                source: "upload".into(),
                license: None,
                declared_license: declared.clone(),
            });
            id
        };
        let file_id = format!(
            "{font_id}-{weight}{}",
            if style == "italic" { "i" } else { "" }
        );
        // A new file for a weight and style the family already has replaces that face.
        self.faces.retain(|face| face.id != file_id);
        let before = body
            .get("bytes_before")
            .and_then(Value::as_i64)
            .unwrap_or(bytes.len() as i64);
        self.bytes.insert(file_id.clone(), bytes.clone());
        let added = self
            .fonts
            .iter()
            .find(|font| font.id == font_id)
            .map(|font| font.family.clone())
            .unwrap_or_default();
        self.faces.push(Face {
            id: file_id,
            font_id,
            weight,
            style,
            unicode_range: range,
            media_id: String::new(),
            bytes: bytes.len() as i64,
            bytes_before: before,
            sha256: digest,
            original_format: format,
        });
        Ok(self.with_upload(&added, false))
    }

    /// The library plus what this upload did (R7 m-1): the family it belongs to and whether the
    /// same file was already there, so the admin can say so instead of reloading silently.
    fn with_upload(&self, family: &str, duplicate: bool) -> Value {
        let mut out = self.fonts_json();
        if let Some(map) = out.as_object_mut() {
            map.insert(
                "upload".into(),
                json!({ "family": family, "duplicate": duplicate }),
            );
        }
        out
    }

    /// Removes an uploaded family with its faces (R6 n-6). Built-in families stay; a family named
    /// by a font token of the draft or of the live design is in use and stays too.
    pub fn delete_font(&mut self, id: &str) -> Result<Value, String> {
        let font = self
            .fonts
            .iter()
            .find(|font| font.id == id)
            .cloned()
            .ok_or("font not found")?;
        if font.source != "upload" {
            return Err("a built-in font cannot be deleted".into());
        }
        let live = self
            .versions
            .iter()
            .filter(|version| version.status == "published")
            .max_by_key(|version| version.number)
            .map(|version| version.id.clone());
        let draft = self.draft_id();
        let mut uses = Vec::new();
        for (version, place) in [(draft, "the draft"), (live, "the live site")] {
            let Some(version) = version else { continue };
            for (token, role) in [("--ua-font-sans", "text"), ("--ua-font-mono", "captions")] {
                let named = self
                    .tokens
                    .iter()
                    .find(|item| item.version_id == version && item.name == token)
                    .is_some_and(|item| {
                        item.value.split(',').any(|part| {
                            part.trim().trim_matches(|ch| ch == '\'' || ch == '"') == font.family
                        })
                    });
                if named {
                    uses.push(format!("{role} in {place}"));
                }
            }
        }
        if !uses.is_empty() {
            return Err(format!("font in use: {}", uses.join(", ")));
        }
        let faces: Vec<String> = self
            .faces
            .iter()
            .filter(|face| face.font_id == id)
            .map(|face| face.id.clone())
            .collect();
        for face in &faces {
            self.bytes.remove(face);
        }
        self.faces.retain(|face| face.font_id != id);
        self.fonts.retain(|item| item.id != id);
        Ok(self.fonts_json())
    }

    pub fn set_budget(&mut self, body: &Value) -> Result<Value, String> {
        let page = num(body, "page_kb")?;
        let font = num(body, "font_kb")?;
        let css = num(body, "css_kb")?;
        let lcp = num(body, "lcp_ms")?;
        let good = body
            .get("good_kb")
            .and_then(Value::as_u64)
            .unwrap_or(SpeedBudget::DEFAULT.good_kb);
        let heavy = body
            .get("heavy_kb")
            .and_then(Value::as_u64)
            .unwrap_or(SpeedBudget::DEFAULT.heavy_kb);
        self.budget = SpeedBudget {
            page_kb: page,
            font_kb: font,
            css_kb: css,
            lcp_ms: lcp,
            good_kb: good,
            heavy_kb: heavy,
        };
        Ok(self.budget_json())
    }

    pub fn fonts_json(&self) -> Value {
        json!({
            "fonts": self.fonts.iter().map(|font| {
                json!({
                    "id": font.id,
                    "family": font.family,
                    "source": font.source,
                    "license": font.license,
                    "declared_license": font.declared_license,
                    "files": self.faces.iter().filter(|face| face.font_id == font.id).map(face_json).collect::<Vec<_>>(),
                })
            }).collect::<Vec<_>>(),
        })
    }

    pub fn templates_json(&self) -> Value {
        json!({
            "templates": self.templates.iter().map(|item| self.template_json(&item.id)).collect::<Vec<_>>(),
            "budget": self.budget_json(),
        })
    }

    pub fn budget_json(&self) -> Value {
        json!({
            "scope": "global",
            "page_kb": self.budget.page_kb,
            "font_kb": self.budget.font_kb,
            "css_kb": self.budget.css_kb,
            "lcp_ms": self.budget.lcp_ms,
            "good_kb": self.budget.good_kb,
            "heavy_kb": self.budget.heavy_kb,
        })
    }

    fn template_json(&self, id: &str) -> Value {
        let Some(item) = self.templates.iter().find(|item| item.id == id) else {
            return json!({});
        };
        let versions: Vec<&Ver> = self
            .vers
            .iter()
            .filter(|version| version.template_id == id)
            .collect();
        let live = versions
            .iter()
            .filter(|version| version.status == "published")
            .max_by_key(|version| version.number);
        let draft = versions
            .iter()
            .filter(|version| version.status == "draft")
            .max_by_key(|version| version.number);
        let parent = item
            .parent_id
            .as_deref()
            .and_then(|parent| self.templates.iter().find(|item| item.id == parent));
        let mut speed = draft
            .and_then(|version| version.speed.clone())
            .or_else(|| live.and_then(|version| version.speed.clone()));
        if let Some(value) = speed.as_mut() {
            let total = value.get("total_kb").and_then(Value::as_u64).unwrap_or(0);
            if let Some(object) = value.as_object_mut() {
                object.insert("zone".into(), json!(speed_zone(total, self.budget)));
            }
        }
        json!({
            "id": item.id,
            "kind": item.kind,
            "name": item.name,
            "origin": item.origin,
            "parent_id": item.parent_id,
            "applied": item.applied,
            "inherits": parent.map(|item| item.name.clone()),
            "live": live.map(|version| format!("v{} · live", version.number)),
            "draft_label": draft.map(|version| format!("v{} · draft", version.number)),
            "speed": speed,
            "published_over_budget": live.map(|version| version.published_over_budget).unwrap_or(false),
        })
    }

    fn checks(&self) -> Value {
        let id = self.draft_id().unwrap_or_default();
        let value_of = |name: &str, fallback: &str| {
            self.tokens
                .iter()
                .find(|token| token.version_id == id && token.name == name)
                .map(|token| token.value.clone())
                .unwrap_or_else(|| fallback.to_owned())
        };
        // Fonts loaded (R6 n-4): the first family of the text and mono stacks of the draft (what the
        // site loads) must be in the
        // library with at least one face; the detail names them.
        let mut named: Vec<(String, bool, bool)> = Vec::new();
        for name in ["--ua-font-sans", "--ua-font-mono"] {
            let stack = value_of(name, "");
            let Some(first) = stack
                .split(',')
                .map(|item| {
                    item.trim()
                        .trim_matches(|ch| ch == '\'' || ch == '"')
                        .to_owned()
                })
                .find(|item| !item.is_empty())
            else {
                continue;
            };
            if named.iter().any(|(family, _, _)| *family == first) {
                continue;
            }
            let font = self.fonts.iter().find(|font| font.family == first);
            let has_faces = font.is_some_and(|font| {
                self.faces
                    .iter()
                    .any(|face| face.font_id == font.id && face.bytes > 0)
            });
            let uploaded = font.is_some_and(|font| font.source == "upload");
            named.push((first, has_faces, uploaded));
        }
        let fonts_ok = !named.is_empty() && named.iter().all(|(_, ok, _)| *ok);
        let fonts_detail = named
            .iter()
            .map(|(family, ok, uploaded)| match (ok, uploaded) {
                (false, _) => format!("{family} (not in the library)"),
                (true, true) => format!("{family} (uploaded)"),
                (true, false) => family.clone(),
            })
            .collect::<Vec<_>>()
            .join(", ");
        json!([
            check("muted", "Text on white", &value_of("--ua-muted", "#666666"), "#FFFFFF"),
            check("ink", "Body text on white", &value_of("--ua-ink", "#141413"), "#FFFFFF"),
            check("brass-button", "Text on accent", "#141413", "#C89B3C"),
            {
                "id": "fonts",
                "label": "Fonts loaded",
                "status": if fonts_ok { "pass" } else { "fail" },
                "detail": fonts_detail,
            }
        ])
    }

    fn version_json(&self, id: &str) -> Value {
        let Some(version) = self.versions.iter().find(|version| version.id == id) else {
            return json!({});
        };
        json!({
            "id": version.id,
            "number": version.number,
            "status": version.status,
            "parent_id": version.parent_id,
            "published_at": version.published_at,
            "published_by": version.published_by,
        })
    }

    fn used_by(&self, name: &str) -> Vec<String> {
        let mut names = Vec::new();
        for version in &self.vers {
            let uses = version.layout.get("uses").and_then(Value::as_array);
            let hit =
                uses.is_some_and(|items| items.iter().any(|item| item.as_str() == Some(name)));
            if hit {
                if let Some(template) = self
                    .templates
                    .iter()
                    .find(|item| item.id == version.template_id)
                {
                    if !names.contains(&template.name) {
                        names.push(template.name.clone());
                    }
                }
            }
        }
        names
    }
}

fn token_json(token: &Token) -> Value {
    json!({
        "name": token.name,
        "group": token.group,
        "value": token.value,
        "role": token.role,
    })
}

fn face_json(face: &Face) -> Value {
    // Where the site serves the file, site-relative, so the admin can load the face in its own
    // pages through its asset proxy and draw each family in itself (R6 WF-A).
    let file = face
        .media_id
        .strip_prefix("builtin:")
        .map(|name| format!("fonts/{name}"))
        .or_else(|| Store::upload_file(face).map(|name| format!("fonts/{name}")));
    json!({
        "id": face.id,
        "file": file,
        "font_id": face.font_id,
        "weight": face.weight,
        "style": face.style,
        "unicode_range": face.unicode_range,
        "media_id": face.media_id,
        "bytes": face.bytes,
        "bytes_before": face.bytes_before,
        "sha256": face.sha256,
        "original_format": face.original_format,
        "kb": bytes_to_kb(face.bytes as u64),
    })
}

fn check(id: &str, label: &str, fg: &str, bg: &str) -> Value {
    let ok = check_text_on_white(fg).is_ok() || bg != "#FFFFFF";
    let status = if bg == "#FFFFFF" {
        if check_text_on_white(fg).is_ok() {
            "pass"
        } else {
            "fail"
        }
    } else if contrast_ratio(
        parse_hex(fg).unwrap_or(adapter_protocol::Rgb { r: 0, g: 0, b: 0 }),
        parse_hex(bg).unwrap_or(adapter_protocol::Rgb {
            r: 255,
            g: 255,
            b: 255,
        }),
    ) >= 4.5
    {
        "pass"
    } else {
        "fail"
    };
    let _ = ok;
    json!({
        "id": id,
        "label": label,
        "status": status,
        "detail": format!("{} : 1", ratio_text(fg, bg)),
        // The number itself, so the admin writes it with the decimal mark of its language (R6 n-7).
        "ratio": ratio_value(fg, bg),
    })
}

fn ratio_text(fg: &str, bg: &str) -> String {
    let Some(fore) = parse_hex(fg) else {
        return "not a colour".into();
    };
    let Some(back) = parse_hex(bg) else {
        return "not a colour".into();
    };
    let hundredths = (contrast_ratio(fore, back) * 100.0).round() as u64;
    format!("{}.{:02}", hundredths / 100, hundredths % 100)
}

fn ratio_value(fg: &str, bg: &str) -> Option<f64> {
    let fore = parse_hex(fg)?;
    let back = parse_hex(bg)?;
    Some((contrast_ratio(fore, back) * 100.0).round() / 100.0)
}

fn journal_page() -> Value {
    let parts = SpeedParts {
        scripts_kb: 80,
        fonts_kb: 40,
        images_kb: 160,
        css_kb: 40,
        document_kb: 20,
        data_kb: 20,
    };
    let total = 360u64;
    let budget = SpeedBudget::DEFAULT.page_kb;
    json!({
        "scripts_kb": parts.scripts_kb,
        "fonts_kb": parts.fonts_kb,
        "images_kb": parts.images_kb,
        "css_kb": parts.css_kb,
        "document_kb": parts.document_kb,
        "data_kb": parts.data_kb,
        "total_kb": total,
        "estimate_tenths": estimate_tenths(total),
        "budget_kb": budget,
        "over_kb": over_kb(total, budget),
        "hint": lighten_hint(parts),
    })
}

fn demo_speed() -> Value {
    let parts = SpeedParts {
        scripts_kb: 190,
        fonts_kb: 188,
        images_kb: 172,
        css_kb: 57,
        document_kb: 28,
        data_kb: 13,
    };
    // The rounded parts sum to 648 KB. The live measurement total is 649 KB.
    let total = 649u64;
    let budget = SpeedBudget::DEFAULT.page_kb;
    let product = demo_product();
    json!({
        "scripts_kb": parts.scripts_kb,
        "fonts_kb": parts.fonts_kb,
        "images_kb": parts.images_kb,
        "css_kb": parts.css_kb,
        "document_kb": parts.document_kb,
        "data_kb": parts.data_kb,
        "total_kb": total,
        "estimate_tenths": estimate_tenths(total),
        "budget_kb": budget,
        "over_kb": over_kb(total, budget),
        "hint": lighten_hint(parts),
        "name": product["name"].as_str().unwrap_or(""),
        "price_amount": product["price"].as_u64().unwrap_or(0),
        "standard": product["item"]["material"].as_str().unwrap_or(""),
        "zone": speed_zone(total, SpeedBudget::DEFAULT),
    })
}

fn demo_product() -> Value {
    let catalog = crate::catalog::catalog_source();
    catalog["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["sku"] == "03"))
        .cloned()
        .unwrap_or_else(|| json!({}))
}

fn seed_templates() -> (Vec<Tpl>, Vec<Ver>) {
    let uses = json!({"uses": USES});
    let speed = demo_speed();
    let templates = vec![
        tpl(
            "card",
            "product",
            "Product card",
            "live",
            None,
            "36 cards via inheritance",
        ),
        tpl(
            "catalog",
            "category",
            "Catalog",
            "live",
            None,
            "Pages /catalog/ and 6 categories",
        ),
        tpl(
            "journal",
            "article",
            "Journal article",
            "live",
            None,
            "Section /journal",
        ),
        tpl("home", "page", "Home", "live", None, "Page /"),
        tpl("reviews", "page", "Reviews", "live", None, "Page /reviews"),
        tpl(
            "contacts",
            "page",
            "Contacts",
            "live",
            None,
            "Page /contacts",
        ),
        tpl(
            "main",
            "product",
            "Product: main",
            "copy",
            Some("card"),
            "30 cards",
        ),
        tpl(
            "accessory",
            "product",
            "Product: accessory",
            "copy",
            Some("card"),
            "6 cards",
        ),
        tpl(
            "blank-product",
            "product",
            "Empty product",
            "blank",
            None,
            "",
        ),
        tpl(
            "blank-article",
            "article",
            "Empty article",
            "blank",
            None,
            "",
        ),
        tpl("blank-page", "page", "Empty page", "blank", None, ""),
    ];
    let vers = vec![
        ver(
            "card-v2",
            "card",
            2,
            "published",
            uses.clone(),
            Some(speed.clone()),
        ),
        ver("catalog-v1", "catalog", 1, "published", json!({}), None),
        ver("journal-v1", "journal", 1, "published", json!({}), None),
        ver(
            "journal-v2",
            "journal",
            2,
            "draft",
            json!({}),
            Some(journal_page()),
        ),
        ver("home-v5", "home", 5, "published", json!({}), None),
        ver("reviews-v1", "reviews", 1, "published", json!({}), None),
        ver("contacts-v1", "contacts", 1, "published", json!({}), None),
        ver(
            "main-v2",
            "main",
            2,
            "published",
            uses.clone(),
            Some(speed.clone()),
        ),
        ver("main-v3", "main", 3, "draft", uses.clone(), Some(speed)),
        ver("accessory-v1", "accessory", 1, "published", uses, None),
        ver(
            "blank-product-v1",
            "blank-product",
            1,
            "draft",
            json!({}),
            None,
        ),
        ver(
            "blank-article-v1",
            "blank-article",
            1,
            "draft",
            json!({}),
            None,
        ),
        ver("blank-page-v1", "blank-page", 1, "draft", json!({}), None),
    ];
    (templates, vers)
}

fn tpl(id: &str, kind: &str, name: &str, origin: &str, parent: Option<&str>, applied: &str) -> Tpl {
    Tpl {
        id: id.into(),
        kind: kind.into(),
        name: name.into(),
        origin: origin.into(),
        parent_id: parent.map(str::to_owned),
        applied: applied.into(),
    }
}

fn ver(
    id: &str,
    template: &str,
    number: i64,
    status: &str,
    layout: Value,
    speed: Option<Value>,
) -> Ver {
    Ver {
        id: id.into(),
        template_id: template.into(),
        number,
        status: status.into(),
        layout,
        speed,
        published_over_budget: false,
    }
}

fn safe_stack(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || " ,'\"-_".contains(*ch))
        .collect::<String>()
        .trim()
        .to_owned()
}

/// A stack with the system font as fallback: `system` goes before the trailing generic family.
fn with_system_fallback(stack: &str, system: &str, generic: &str) -> String {
    let stack = stack.trim().trim_end_matches(',').trim();
    if stack.is_empty() {
        return format!("{system},{generic}");
    }
    if stack.split(',').any(|item| item.trim() == system) {
        return stack.to_owned();
    }
    match stack.rsplit_once(',') {
        Some((head, last)) if last.trim() == generic => format!("{head},{system},{generic}"),
        _ => format!("{stack},{system},{generic}"),
    }
}

fn load_builtin(dir: &std::path::Path) -> (Vec<Family>, Vec<Face>) {
    let css = std::fs::read_to_string(dir.join("fonts.css")).unwrap_or_default();
    let allowed = ["Manrope", "IBM Plex Mono", "Unbounded"];
    let mut fonts = Vec::new();
    let mut faces = Vec::new();
    for block in css.split("@font-face").skip(1) {
        let Some(family) = quoted(block, "font-family") else {
            continue;
        };
        if !allowed.contains(&family.as_str()) {
            continue;
        }
        let weight: i64 = capture(block, "font-weight:")
            .and_then(|value| value.parse().ok())
            .unwrap_or(400);
        let style = capture(block, "font-style:").unwrap_or_else(|| "normal".into());
        let range = capture(block, "unicode-range:").unwrap_or_else(|| "U+0000-007F".into());
        let Some(file) = block
            .split("url(")
            .nth(1)
            .and_then(|rest| rest.split(')').next())
        else {
            continue;
        };
        let file = file.trim().trim_matches(|ch| ch == '\'' || ch == '"');
        let name = file.rsplit('/').next().unwrap_or(file);
        let bytes = std::fs::read(dir.join(name)).unwrap_or_default();
        if bytes.is_empty() {
            continue;
        }
        let font_id = format!("builtin-{}", slug(&family));
        if !fonts.iter().any(|font: &Family| font.id == font_id) {
            fonts.push(Family {
                id: font_id.clone(),
                family: family.clone(),
                source: "builtin".into(),
                license: Some("OFL-1.1".into()),
                declared_license: None,
            });
        }
        faces.push(Face {
            id: format!("{font_id}-{weight}-{}", faces.len()),
            font_id,
            weight,
            style,
            unicode_range: range,
            media_id: format!("builtin:{name}"),
            bytes: bytes.len() as i64,
            bytes_before: bytes.len() as i64,
            sha256: hex_of(&Sha256::digest(&bytes)),
            original_format: "woff2".into(),
        });
    }
    (fonts, faces)
}

fn strip_block_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("*/") {
            rest = &after[end + 2..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn parse_tokens(css: &str) -> Vec<Token> {
    let css = strip_block_comments(css);
    let mut tokens = Vec::new();
    for chunk in css.split(';') {
        let Some(start) = chunk.find("--ua-") else {
            continue;
        };
        let rest = &chunk[start + "--ua-".len()..];
        let Some((name_tail, raw)) = rest.split_once(':') else {
            continue;
        };
        let name_tail = name_tail.trim();
        if name_tail.is_empty() || name_tail.chars().any(char::is_whitespace) {
            continue;
        }
        let name = format!("--ua-{name_tail}");
        if !valid_token_name(&name) || tokens.iter().any(|token: &Token| token.name == name) {
            continue;
        }
        let value = raw.split("/*").next().unwrap_or(raw).trim();
        let value = value.lines().next().unwrap_or(value).trim();
        if value.is_empty() {
            continue;
        }
        tokens.push(Token {
            version_id: "ds-v1".into(),
            name,
            group: group_of(name_tail, value),
            value: value.to_owned(),
            role: "surface".into(),
        });
    }
    tokens
}

fn valid_token_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("--ua-") else {
        return false;
    };
    !rest.is_empty()
        && rest
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
}

fn group_of(name: &str, value: &str) -> String {
    let value = value.trim();
    let color = value.starts_with('#')
        || value.starts_with("rgb")
        || value.starts_with("hsl")
        || value.starts_with("oklch");
    if color {
        return "color".into();
    }
    if name.contains("radius") {
        "radius"
    } else if name.contains("shadow") {
        "shadow"
    } else if name.contains("ease") || name.contains("dur") {
        "motion"
    } else if name.contains("font") {
        "font"
    } else if name == "space"
        || name.starts_with("space-")
        || name.contains("edge")
        || name.contains("section-y")
        || name.contains("grid-gap")
        || name.contains("header-h")
        || name.contains("footer")
        || name.contains("content-max")
        || name.contains("shell-max")
        || name.contains("form-max")
        || name.contains("drawer")
    {
        "space"
    } else if name.contains("fs-") || name.contains("lh-") || name.contains("fw-") {
        "size"
    } else {
        "other"
    }
    .into()
}

fn quoted(block: &str, key: &str) -> Option<String> {
    let rest = block.split(key).nth(1)?;
    let rest = rest.split(':').nth(1).unwrap_or(rest);
    let quote = rest.trim_start().chars().next()?;
    if quote != '\'' && quote != '"' {
        return None;
    }
    rest.trim_start()[1..]
        .split(quote)
        .next()
        .map(str::to_owned)
}

fn capture(block: &str, key: &str) -> Option<String> {
    let rest = block.split(key).nth(1)?;
    Some(rest.split([';', '\n']).next()?.trim().to_owned())
}

fn slug(value: &str) -> String {
    value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

fn text(body: &Value, key: &str) -> Option<String> {
    body.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn num(body: &Value, key: &str) -> Result<u64, String> {
    let value = body
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("missing {key}"))?;
    if value == 0 || value > 1_000_000 {
        return Err(format!("{key} out of range"));
    }
    Ok(value)
}

fn hex_of(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0F) as usize] as char);
    }
    out
}

/// The design tokens the shell ships with: the site before its first Publish.
const SHIPPED_TOKENS: &str = include_str!("../../../packages/shell/src/theme/tokens.css");

pub fn new_store() -> Arc<Mutex<Store>> {
    Arc::new(Mutex::new(Store::load()))
}

fn ensure_protocol(state: &App) -> Result<(), Response> {
    if super::protocol_minor(&state.protocol) >= 7 {
        Ok(())
    } else {
        Err(super::problem(adapter_protocol::Problem::new(
            409,
            "incompatible_adapter",
            "Adapter incompatible",
            "design requires protocol 1.7",
        )))
    }
}

fn require_step_up(body: &Value) -> Result<(), Response> {
    let Some(at) = body.get("step_up_at").and_then(Value::as_i64) else {
        return Err(reauth());
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_secs() as i64)
        .unwrap_or(0);
    if at > now.saturating_add(30) || now.saturating_sub(at) > 300 {
        return Err(reauth());
    }
    Ok(())
}

fn reauth() -> Response {
    super::problem(adapter_protocol::Problem::new(
        401,
        "reauth_required",
        "Reauthentication required",
        "a recent step-up is required",
    ))
}

async fn begin(
    state: &App,
    request: Request,
    capability: &str,
    limit: usize,
) -> Result<
    (
        Claims,
        Value,
        Transaction<'static, Postgres>,
        String,
        String,
        String,
    ),
    Response,
> {
    let (parts, body) = request.into_parts();
    let bytes = match axum::body::to_bytes(body, limit.saturating_add(1)).await {
        Ok(bytes) if bytes.len() > limit => {
            return Err(super::problem(adapter_protocol::Problem::new(
                413,
                "too_large",
                "Too large",
                "file is larger than 5 MB",
            )));
        }
        Ok(bytes) => bytes,
        Err(_) => {
            return Err(super::problem(adapter_protocol::Problem::new(
                413,
                "too_large",
                "Too large",
                "file is larger than 5 MB",
            )));
        }
    };
    let request = Request::from_parts(parts, axum::body::Body::empty());
    let (method, path, headers) = super::parts_of(&request);
    ensure_protocol(state)?;
    let claims = super::guard(state, &method, &path, &headers, &bytes, capability).await?;
    let key = super::idempotency_key(&headers)
        .filter(|key| !key.is_empty())
        .ok_or_else(|| {
            super::problem(adapter_protocol::Problem::new(
                400,
                "idempotency_required",
                "Idempotency key required",
                "Idempotency-Key is required",
            ))
        })?;
    let value = if bytes.is_empty() {
        json!({})
    } else {
        super::parse_json(&bytes)?
    };
    let hash = adapter_protocol::content_sha256(&bytes);
    match super::hold_idempotency(state, &claims, &method, &path, &key, &hash).await {
        super::Hold::Replay(response) => Err(response),
        super::Hold::Mismatch => Err(super::problem(adapter_protocol::Problem::new(
            409,
            "idempotency_mismatch",
            "Idempotency mismatch",
            "key was reused with a different body",
        ))),
        super::Hold::Unavailable => Err(super::idempotency_unavailable()),
        super::Hold::Ready(tx) => Ok((claims, value, tx, key, path, method)),
    }
}

async fn commit(
    tx: Transaction<'static, Postgres>,
    claims: &Claims,
    method: &str,
    path: &str,
    key: &str,
    status: StatusCode,
    body: &Value,
    capability: &str,
    resource: &str,
    result: &str,
) -> Result<(), Response> {
    super::commit_idempotent(
        tx, claims, method, path, key, status, body, capability, resource, None, result,
    )
    .await
    .map_err(|_| {
        super::problem(adapter_protocol::Problem::new(
            503,
            "audit_unavailable",
            "Audit unavailable",
            "the result was not recorded",
        ))
    })
}

fn fail(status: u16, code: &'static str, detail: String) -> Response {
    super::problem(adapter_protocol::Problem::new(
        status, code, "Rejected", &detail,
    ))
}

async fn finish(
    started: (
        Claims,
        Value,
        Transaction<'static, Postgres>,
        String,
        String,
        String,
    ),
    capability: &str,
    resource: &str,
    result: &str,
    body: Value,
) -> Response {
    let (claims, _, tx, key, path, method) = started;
    if commit(
        tx,
        &claims,
        &method,
        &path,
        &key,
        StatusCode::OK,
        &body,
        capability,
        resource,
        result,
    )
    .await
    .is_err()
    {
        return super::problem(adapter_protocol::Problem::new(
            503,
            "audit_unavailable",
            "Audit unavailable",
            "the result was not recorded",
        ));
    }
    super::json_ok(StatusCode::OK, body)
}

pub async fn draft(State(state): State<App>, request: Request) -> Response {
    read_json(&state, request, "design.read", |store| store.draft_json()).await
}

pub async fn fonts(State(state): State<App>, request: Request) -> Response {
    read_json(&state, request, "design.read", |store| store.fonts_json()).await
}

pub async fn templates(State(state): State<App>, request: Request) -> Response {
    read_json(&state, request, "template.read", |store| {
        store.templates_json()
    })
    .await
}

pub async fn template(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    read_json(&state, request, "template.read", move |store| {
        store.template_json(&id)
    })
    .await
}

pub async fn budget(State(state): State<App>, request: Request) -> Response {
    read_json(&state, request, "design.read", |store| store.budget_json()).await
}

async fn read_json<F>(state: &App, request: Request, capability: &str, read: F) -> Response
where
    F: FnOnce(&Store) -> Value,
{
    let (method, path, headers) = super::parts_of(&request);
    if let Err(response) = ensure_protocol(state) {
        return response;
    }
    if let Err(response) =
        super::guard(state, &method, &path, &headers, &Bytes::new(), capability).await
    {
        return response;
    }
    let store = state.design.lock().expect("design");
    super::json_ok(StatusCode::OK, read(&store))
}

pub async fn put_token(State(state): State<App>, request: Request) -> Response {
    let started = match begin(&state, request, "design.write", 65_536).await {
        Ok(started) => started,
        Err(response) => return response,
    };
    let outcome = {
        let mut store = state.design.lock().expect("design");
        let name = text(&started.1, "name").unwrap_or_default();
        let value = text(&started.1, "value").unwrap_or_default();
        store.set_token(&name, &value, started.1.get("role").and_then(Value::as_str))
    };
    match outcome {
        Ok(body) => finish(started, "design.write", "design:draft", "ok", body).await,
        Err(detail) => {
            drop_tx(started).await;
            let code = if detail.contains("accent") || detail.contains("contrast") {
                "contrast"
            } else {
                "invalid_token"
            };
            fail(422, code, detail)
        }
    }
}

pub async fn delete_token(State(state): State<App>, request: Request) -> Response {
    let started = match begin(&state, request, "design.write", 65_536).await {
        Ok(started) => started,
        Err(response) => return response,
    };
    let outcome = {
        let mut store = state.design.lock().expect("design");
        let name = text(&started.1, "name").unwrap_or_default();
        store.delete_token(&name)
    };
    match outcome {
        Ok(body) => finish(started, "design.write", "design:draft", "ok", body).await,
        Err(detail) => {
            drop_tx(started).await;
            let status = if detail.contains("in use") { 409 } else { 404 };
            let code = if status == 409 {
                "token_in_use"
            } else {
                "not_found"
            };
            fail(status, code, detail)
        }
    }
}

pub async fn publish_design(State(state): State<App>, request: Request) -> Response {
    let started = match begin(&state, request, "design.publish", 65_536).await {
        Ok(started) => started,
        Err(response) => return response,
    };
    if let Err(response) = require_step_up(&started.1) {
        drop_tx(started).await;
        return response;
    }
    let actor = started.0.actor.clone();
    let outcome = {
        let mut store = state.design.lock().expect("design");
        store.publish_design(&actor)
    };
    match outcome {
        Ok(body) => finish(started, "design.publish", "design:publication", "ok", body).await,
        Err(detail) => {
            drop_tx(started).await;
            fail(409, "no_draft", detail)
        }
    }
}

pub async fn publish_template(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let started = match begin(&state, request, "template.publish", 65_536).await {
        Ok(started) => started,
        Err(response) => return response,
    };
    if let Err(response) = require_step_up(&started.1) {
        drop_tx(started).await;
        return response;
    }
    let acknowledge = started
        .1
        .get("acknowledge_over_budget")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let outcome = {
        let mut store = state.design.lock().expect("design");
        store.publish_template(&id, acknowledge)
    };
    match outcome {
        Ok(body) => {
            let over = body
                .get("published_over_budget")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let result = if over {
                "published_over_budget"
            } else if body.get("published").and_then(Value::as_bool) == Some(false) {
                "over_budget_notice"
            } else {
                "ok"
            };
            finish(
                started,
                "template.publish",
                &format!("template:{id}"),
                result,
                body,
            )
            .await
        }
        Err(detail) => {
            drop_tx(started).await;
            fail(409, "no_draft", detail)
        }
    }
}

pub async fn copy_template(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let started = match begin(&state, request, "template.write", 65_536).await {
        Ok(started) => started,
        Err(response) => return response,
    };
    let name = text(&started.1, "name");
    let outcome = {
        let mut store = state.design.lock().expect("design");
        store.copy_template(&id, name.as_deref())
    };
    match outcome {
        Ok(body) => {
            finish(
                started,
                "template.write",
                &format!("template:{id}"),
                "ok",
                body,
            )
            .await
        }
        Err(detail) => {
            drop_tx(started).await;
            fail(404, "not_found", detail)
        }
    }
}

pub async fn create_font(State(state): State<App>, request: Request) -> Response {
    let started = match begin(&state, request, "design.write", 8 * 1024 * 1024).await {
        Ok(started) => started,
        Err(response) => return response,
    };
    let outcome = {
        let mut store = state.design.lock().expect("design");
        store.add_font(&started.1)
    };
    match outcome {
        Ok(body) => finish(started, "design.write", "font:upload", "ok", body).await,
        Err(detail) => {
            drop_tx(started).await;
            fail(422, "invalid_font", detail)
        }
    }
}

pub async fn delete_font(
    State(state): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    let started = match begin(&state, request, "design.write", 65_536).await {
        Ok(started) => started,
        Err(response) => return response,
    };
    let outcome = {
        let mut store = state.design.lock().expect("design");
        store.delete_font(&id)
    };
    match outcome {
        Ok(body) => finish(started, "design.write", "font:delete", "ok", body).await,
        Err(detail) => {
            drop_tx(started).await;
            let (status, code) = if detail.contains("not found") {
                (404, "not_found")
            } else if detail.contains("in use") {
                (409, "font_in_use")
            } else {
                (409, "font_builtin")
            };
            fail(status, code, detail)
        }
    }
}

pub async fn put_budget(State(state): State<App>, request: Request) -> Response {
    let started = match begin(&state, request, "design.write", 65_536).await {
        Ok(started) => started,
        Err(response) => return response,
    };
    let outcome = {
        let mut store = state.design.lock().expect("design");
        store.set_budget(&started.1)
    };
    match outcome {
        Ok(body) => finish(started, "design.write", "speed:budget", "ok", body).await,
        Err(detail) => {
            drop_tx(started).await;
            fail(422, "invalid_budget", detail)
        }
    }
}

async fn drop_tx(
    started: (
        Claims,
        Value,
        Transaction<'static, Postgres>,
        String,
        String,
        String,
    ),
) {
    let _ = started.2.rollback().await;
}

/// Product page slots the reference storefront renders (`data-ua-node`). Every product template
/// of the demo (`main`, `accessory`, and the page kind `product`) uses the same product page.
pub const PRODUCT_SLOTS: [(&str, &str); 8] = [
    ("pdp.hero", "row"),
    ("pdp.gallery", "media"),
    ("pdp.info", "stack"),
    ("pdp.title", "text"),
    ("pdp.desc", "text"),
    ("pdp.price", "text"),
    ("pdp.buy", "action"),
    ("pdp.specs", "block"),
];

/// `GET /v1/templates/{id}/slots`: the slot catalog of a page template (optional `template.slots`).
pub async fn slots(State(state): State<App>, Path(id): Path<String>, request: Request) -> Response {
    let (method, path, headers) = super::parts_of(&request);
    if let Err(response) = ensure_protocol(&state) {
        return response;
    }
    if let Err(response) = super::guard(
        &state,
        &method,
        &path,
        &headers,
        &Bytes::new(),
        "template.read",
    )
    .await
    {
        return response;
    }
    if !matches!(id.as_str(), "product" | "main" | "accessory") {
        return fail(
            404,
            "not_found",
            format!("template {id} has no slot catalog"),
        );
    }
    let slots: serde_json::Map<String, Value> = PRODUCT_SLOTS
        .iter()
        .map(|(node, kind)| ((*node).to_owned(), json!(kind)))
        .collect();
    super::json_ok(
        StatusCode::OK,
        json!({"template": id, "page": "product", "version": 1, "slots": slots}),
    )
}

pub const MAX_LAYOUT_BYTES: usize = 64 * 1024;

/// The admin compiles layout CSS from a closed grammar; the site still refuses anything that could
/// load, script or escape a stylesheet, so a compromised admin cannot ship more than layout values.
pub fn layout_css_ok(css: &str) -> bool {
    let lower = css.to_ascii_lowercase();
    css.len() <= MAX_LAYOUT_BYTES
        && css.is_ascii()
        && !css.contains(['\\', '<', '>', '`'])
        && ![
            "url(",
            "@import",
            "expression(",
            "!important",
            "javascript:",
            "@font-face",
            "@namespace",
        ]
        .iter()
        .any(|bad| lower.contains(bad))
}

/// `PUT /v1/design/layout {page, number, sha256, css}` (capability `layout.publish`): stores the
/// release; the storefront links `/layout/<sha256>.css`, served as an immutable file.
pub async fn put_layout(State(state): State<App>, request: Request) -> Response {
    let mut started = match begin(&state, request, "layout.publish", MAX_LAYOUT_BYTES + 4096).await
    {
        Ok(started) => started,
        Err(response) => return response,
    };
    let body = started.1.clone();
    let page = body.get("page").and_then(Value::as_str).unwrap_or("");
    let number = body.get("number").and_then(Value::as_i64).unwrap_or(0);
    let sha = body.get("sha256").and_then(Value::as_str).unwrap_or("");
    let css = body.get("css").and_then(Value::as_str).unwrap_or("");
    let real: String = Sha256::digest(css.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let problem = if !matches!(page, "product" | "journal") {
        Some("page is product or journal")
    } else if !(1..=i64::from(i32::MAX)).contains(&number) {
        Some("number is a positive release number")
    } else if real != sha {
        Some("sha256 does not match the stylesheet")
    } else if !layout_css_ok(css) {
        Some("the stylesheet is not layout CSS")
    } else {
        None
    };
    if let Some(detail) = problem {
        drop_tx(started).await;
        return fail(422, "layout_invalid", detail.into());
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0);
    let stored = sqlx::query("INSERT INTO layout_releases (page, number, sha256, css, at) VALUES ($1,$2,$3,$4,$5) ON CONFLICT (page, number) DO UPDATE SET sha256 = EXCLUDED.sha256, css = EXCLUDED.css, at = EXCLUDED.at")
        .bind(page)
        .bind(number as i32)
        .bind(sha)
        .bind(css)
        .bind(now)
        .execute(&mut *started.2)
        .await;
    if stored.is_err() {
        drop_tx(started).await;
        return fail(503, "layout_store", "the layout was not stored".into());
    }
    let resource = format!("layout:{page}");
    let out = json!({"page": page, "number": number, "sha256": sha, "href": format!("/layout/{sha}.css")});
    finish(started, "layout.publish", &resource, "ok", out).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_do_not_swallow_the_white_token() {
        let css = "/* --ua-* chosen on purpose: do not confuse; */\n  --ua-white: #FFFFFF;";
        let tokens = parse_tokens(css);
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].name, "--ua-white");
        assert_eq!(tokens[0].value, "#FFFFFF");
        assert_eq!(tokens[0].group, "color");
        let store = Store::load();
        for name in [
            "--ua-ink",
            "--ua-ink-body",
            "--ua-muted",
            "--ua-accent",
            "--ua-plate",
            "--ua-paper",
            "--ua-gallery",
            "--ua-white",
        ] {
            assert!(
                store
                    .tokens
                    .iter()
                    .any(|token| token.name == name && token.group == "color"),
                "{name}"
            );
        }
    }

    #[test]
    fn space_steps_stay_separate_and_scrim_is_a_color() {
        let store = Store::load();
        let spaces: Vec<&str> = store
            .tokens
            .iter()
            .filter(|token| {
                token.name.strip_prefix("--ua-space-").is_some_and(|step| {
                    !step.is_empty() && step.chars().all(|ch| ch.is_ascii_digit())
                })
            })
            .map(|token| token.name.as_str())
            .collect();
        assert_eq!(spaces.len(), 18, "{spaces:?}");
        for step in 1..=18 {
            let name = format!("--ua-space-{step}");
            assert!(spaces.iter().any(|item| *item == name), "{name}");
        }
        let seven = store
            .tokens
            .iter()
            .find(|token| token.name == "--ua-space-7")
            .expect("space-7");
        assert_eq!(seven.value, "16px");
        assert_eq!(seven.group, "space");
        let scrim = store
            .tokens
            .iter()
            .find(|token| token.name == "--ua-scrim-drawer")
            .expect("scrim");
        assert_eq!(scrim.group, "color");
        assert!(scrim.value.starts_with("rgba"));
    }

    #[test]
    fn imports_live_tokens_and_blocks_a_used_delete_and_brass_text() {
        let mut store = Store::load();
        assert!(store
            .tokens
            .iter()
            .any(|token| token.name == "--ua-ink" && token.value.eq_ignore_ascii_case("#141413")));
        assert!(store.tokens.iter().any(|token| token.name == "--ua-accent"));
        let err = store.delete_token("--ua-ink").unwrap_err();
        assert!(err.contains("Product card"), "{err}");
        assert!(store
            .set_token("--ua-ink", "#C89B3C", None)
            .unwrap_err()
            .contains("accent"));
        assert!(store
            .set_token("--ua-custom-note", "#EFEFEF", Some("text"))
            .is_err());
        assert!(store
            .set_token("--ua-custom-plate", "#EFEFEF", Some("surface"))
            .is_ok());
        store.delete_token("--ua-custom-plate").unwrap();
    }

    #[test]
    fn journal_takes_the_site_fonts_with_system_fallback() {
        let store = Store::load();
        let (sans, mono) = store.site_fonts();
        assert!(sans.starts_with("'Manrope'"), "{sans}");
        assert!(
            sans.contains("system-ui,sans-serif") || sans.ends_with("system-ui,sans-serif"),
            "{sans}"
        );
        assert!(
            mono.starts_with("'IBM Plex Mono'") && mono.ends_with("ui-monospace,monospace"),
            "{mono}"
        );
        let css = store.journal_font_css();
        assert!(
            css.contains("@font-face{font-family:'Manrope'"),
            "faces for Manrope"
        );
        assert!(
            css.contains("@font-face{font-family:'IBM Plex Mono'"),
            "faces for Plex Mono"
        );
        assert!(
            !css.contains("Unbounded"),
            "only the families the stacks name"
        );
        assert!(css.contains("src:url(/fonts/"));
        let file = css
            .split("src:url(/fonts/")
            .nth(1)
            .and_then(|rest| rest.split(')').next())
            .unwrap();
        assert!(store
            .builtin_font(file)
            .is_some_and(|bytes| !bytes.is_empty()));
        assert!(store.builtin_font("../Cargo.toml").is_none());
        assert!(store.builtin_font("fonts.css").is_none());
    }

    #[test]
    fn font_stack_fallback_goes_before_the_generic() {
        assert_eq!(
            with_system_fallback("'A', sans-serif", "system-ui", "sans-serif"),
            "'A',system-ui,sans-serif"
        );
        assert_eq!(
            with_system_fallback("'A'", "system-ui", "sans-serif"),
            "'A',system-ui,sans-serif"
        );
        assert_eq!(
            with_system_fallback("", "system-ui", "sans-serif"),
            "system-ui,sans-serif"
        );
        assert_eq!(safe_stack("'A';}body{color:red"), "'A'bodycolorred");
    }

    #[test]
    fn an_uploaded_font_reaches_the_journal_with_manrope_behind_it() {
        let mut store = Store::load();
        let file = b"wOF2acme-display".to_vec();
        let tiny = base64::engine::general_purpose::STANDARD.encode(&file);
        store
            .add_font(&json!({"family": "Acme Display", "woff2_base64": tiny}))
            .unwrap();
        store
            .set_token("--ua-font-sans", "'Acme Display', sans-serif", None)
            .unwrap();
        store.publish_design("owner").unwrap();
        let (sans, _) = store.site_fonts();
        assert_eq!(sans, "'Acme Display','Manrope',system-ui,sans-serif");
        let css = store.journal_font_css();
        assert!(css.contains("@font-face{font-family:'Manrope'"), "{css}");
        let face = css
            .split("@font-face{font-family:'Acme Display'")
            .nth(1)
            .unwrap_or_else(|| panic!("no uploaded face: {css}"));
        let name = face
            .split("src:url(/fonts/")
            .nth(1)
            .and_then(|rest| rest.split(')').next())
            .unwrap();
        assert!(name.starts_with("u-") && name.ends_with(".woff2"), "{name}");
        assert_eq!(store.builtin_font(name), Some(file));
        assert!(store.builtin_font("u-0000000000000000.woff2").is_none());
    }

    #[test]
    fn fonts_loaded_names_the_families_of_the_draft() {
        let mut store = Store::load();
        let fonts = |store: &Store| {
            store
                .checks()
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["id"] == "fonts")
                .unwrap()
                .clone()
        };
        let first = fonts(&store);
        assert_eq!(first["status"], "pass");
        assert_eq!(first["detail"], "Manrope, IBM Plex Mono");
        store
            .set_token("--ua-font-sans", "'Liberation Serif', sans-serif", None)
            .unwrap();
        let missing = fonts(&store);
        assert_eq!(missing["status"], "fail");
        assert_eq!(
            missing["detail"],
            "Liberation Serif (not in the library), IBM Plex Mono"
        );
        let tiny = base64::engine::general_purpose::STANDARD.encode(b"wOF2liberation");
        store
            .add_font(&json!({"family": "Liberation Serif", "woff2_base64": tiny}))
            .unwrap();
        let uploaded = fonts(&store);
        assert_eq!(uploaded["status"], "pass");
        assert_eq!(
            uploaded["detail"],
            "Liberation Serif (uploaded), IBM Plex Mono"
        );
    }

    #[test]
    fn an_uploaded_font_is_deleted_only_when_nothing_uses_it() {
        let mut store = Store::load();
        let tiny = base64::engine::general_purpose::STANDARD.encode(b"wOF2acme-delete");
        let fonts = store
            .add_font(&json!({"family": "Acme Delete", "woff2_base64": tiny}))
            .unwrap();
        let id = fonts["fonts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|font| font["family"] == "Acme Delete")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let manrope = store
            .fonts
            .iter()
            .find(|font| font.family == "Manrope")
            .unwrap()
            .id
            .clone();
        assert!(store
            .delete_font(&manrope)
            .unwrap_err()
            .contains("built-in"));
        store
            .set_token("--ua-font-sans", "'Acme Delete', sans-serif", None)
            .unwrap();
        assert_eq!(
            store.delete_font(&id).unwrap_err(),
            "font in use: text in the draft"
        );
        store.publish_design("owner").unwrap();
        let err = store.delete_font(&id).unwrap_err();
        assert!(err.contains("text in the live site"), "{err}");
        store
            .set_token("--ua-font-sans", "'Manrope', sans-serif", None)
            .unwrap();
        store.publish_design("owner").unwrap();
        let left = store.delete_font(&id).unwrap();
        assert!(left["fonts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|font| font["family"] != "Acme Delete"));
        assert!(store.faces.iter().all(|face| face.font_id != id));
        assert!(store.delete_font(&id).unwrap_err().contains("not found"));
    }

    #[test]
    fn a_draft_text_font_stays_off_the_site_until_publish() {
        let mut store = Store::load();
        store
            .set_token("--ua-font-sans", "'Pridi', sans-serif", None)
            .expect("draft token");
        assert!(
            store.site_fonts().0.starts_with("'Manrope'"),
            "{}",
            store.site_fonts().0
        );
        store.publish_design("demo-owner").expect("publish");
        assert!(
            store.site_fonts().0.starts_with("'Pridi','Manrope'"),
            "{}",
            store.site_fonts().0
        );
    }

    #[test]
    fn manrope_always_follows_the_first_family() {
        let mut store = Store::load();
        for (token, want) in [
            (
                "'Liberation Serif', sans-serif",
                "'Liberation Serif','Manrope',system-ui,sans-serif",
            ),
            (
                "'Manrope', -apple-system, sans-serif",
                "'Manrope',-apple-system,system-ui,sans-serif",
            ),
            ("sans-serif", "'Manrope',system-ui,sans-serif"),
            (
                "'Acme', 'Manrope', serif",
                "'Acme','Manrope',serif,system-ui,sans-serif",
            ),
        ] {
            store.set_token("--ua-font-sans", token, None).unwrap();
            store.publish_design("owner").unwrap();
            assert_eq!(store.site_fonts().0, want, "{token}");
        }
    }

    #[test]
    fn the_same_font_file_uploaded_twice_is_one_face() {
        let mut store = Store::load();
        let tiny = base64::engine::general_purpose::STANDARD.encode(b"wOF2acme-twice");
        let body =
            json!({"family": "Acme Twice", "woff2_base64": tiny, "declared_license": "OFL-1.1"});
        let first = store.add_font(&body).unwrap();
        assert_eq!(
            first["upload"],
            json!({"family": "Acme Twice", "duplicate": false})
        );
        let again = store.add_font(&body).unwrap();
        assert_eq!(
            again["upload"],
            json!({"family": "Acme Twice", "duplicate": true})
        );
        let family = again["fonts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|font| font["family"] == "Acme Twice")
            .unwrap();
        assert_eq!(family["files"].as_array().unwrap().len(), 1);
        assert_eq!(family["declared_license"], "OFL-1.1");
        assert!(family["license"].is_null());
        let newer = base64::engine::general_purpose::STANDARD.encode(b"wOF2acme-twice-v2");
        let replaced = store
            .add_font(&json!({"family": "Acme Twice", "woff2_base64": newer}))
            .unwrap();
        let family = replaced["fonts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|font| font["family"] == "Acme Twice")
            .unwrap();
        assert_eq!(
            family["files"].as_array().unwrap().len(),
            1,
            "same weight and style: replaced"
        );
        let css_faces = store.journal_font_css().matches("Acme Twice").count();
        assert_eq!(css_faces, 0, "not named by the stack, so not emitted");
    }

    #[test]
    fn builtin_fonts_are_ofl_and_upload_has_no_license() {
        let mut store = Store::load();
        for family in ["Manrope", "IBM Plex Mono", "Unbounded"] {
            let font = store
                .fonts
                .iter()
                .find(|font| font.family == family)
                .unwrap_or_else(|| panic!("{family}"));
            assert_eq!(font.source, "builtin");
            assert_eq!(font.license.as_deref(), Some("OFL-1.1"));
            assert!(store
                .faces
                .iter()
                .any(|face| face.font_id == font.id && face.bytes > 0));
        }
        assert!(store
            .fonts
            .iter()
            .all(|font| font.family != "JetBrains Mono"));
        let tiny = base64::engine::general_purpose::STANDARD.encode(b"wOF2demo");
        let err = store
            .add_font(&json!({"family": "Custom", "license": "OFL-1.1", "woff2_base64": tiny}))
            .unwrap_err();
        assert!(err.contains("license"));
    }

    #[test]
    fn journal_draft_is_inside_the_budget() {
        let mut store = Store::load();
        let journal = store.template_json("journal");
        assert_eq!(journal["speed"]["total_kb"], 360);
        assert_eq!(journal["speed"]["over_kb"], 0);
        assert_eq!(journal["speed"]["zone"], "heavy");
        assert_eq!(journal["speed"]["estimate_tenths"], 18);
        assert!(journal["draft_label"]
            .as_str()
            .unwrap_or("")
            .contains("draft"));
        let done = store.publish_template("journal", false).unwrap();
        assert_eq!(done["published"], true);
        assert_eq!(done["published_over_budget"], false);
    }

    #[test]
    fn product_template_warns_then_publishes_over_budget() {
        let mut store = Store::load();
        let main = store.template_json("main");
        let speed = &main["speed"];
        assert_eq!(speed["total_kb"], 649);
        assert_eq!(speed["estimate_tenths"], 32);
        assert_eq!(speed["over_kb"], 149);
        assert_eq!(speed["zone"], "heavy");
        assert_eq!(speed["price_amount"], 39);
        assert!(speed["standard"]
            .as_str()
            .unwrap_or("")
            .contains("Stainless steel"));
        assert!(!speed["name"].as_str().unwrap_or("").is_empty());
        let notice = store.publish_template("main", false).unwrap();
        assert_eq!(notice["published"], false);
        assert_eq!(notice["can_publish"], true);
        assert_eq!(notice["over_kb"], 149);
        assert!(notice["notice"]
            .as_str()
            .unwrap()
            .contains("You can still publish"));
        let done = store.publish_template("main", true).unwrap();
        assert_eq!(done["published"], true);
        assert_eq!(done["published_over_budget"], true);
        assert!(store
            .vers
            .iter()
            .any(|version| version.id == "main-v3" && version.published_over_budget));
    }
}
