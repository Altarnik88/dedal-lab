//! Visual editor drafts for buttons, headings and descriptions.
//! Rules are scoped to a product, a template or a category. Publication
//! compiles them to CSS and keeps the previous sheet for rollback.
//! The storefront is not written.

use crate::{deny, load_session, now_millis, problem, record, require_origin, AppState, Staff};
use adapter_protocol::{speed_zone, SpeedBudget};
use admin_core::Role;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::Json;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::Write;
use uuid::Uuid;

/// Sum of the Unbounded woff2 files already in the shell. Manrope and
/// IBM Plex Mono are on every page, so choosing them adds nothing.
pub const UNBOUNDED_EXTRA_BYTES: u64 = 649_200;

const CARDS: &str = include_str!("../../../fixtures/editor/cards.json");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Element {
    Button,
    Heading,
    Description,
    Photo,
    Section,
    Header,
}

impl Element {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "button" => Some(Self::Button),
            "heading" => Some(Self::Heading),
            "description" => Some(Self::Description),
            "photo" => Some(Self::Photo),
            "section" => Some(Self::Section),
            "header" => Some(Self::Header),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Button => "button",
            Self::Heading => "heading",
            Self::Description => "description",
            Self::Photo => "photo",
            Self::Section => "section",
            Self::Header => "header",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Product,
    Template,
    Category,
}

impl Scope {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "product" => Some(Self::Product),
            "template" => Some(Self::Template),
            "category" => Some(Self::Category),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Product => "product",
            Self::Template => "template",
            Self::Category => "category",
        }
    }

    fn rank(self) -> u8 {
        match self {
            Self::Template => 0,
            Self::Category => 1,
            Self::Product => 2,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleRule {
    pub element: Element,
    pub scope: Scope,
    pub scope_key: String,
    pub props: Props,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Props {
    pub model: String,
    pub motion: String,
    pub curtain_color: String,
    pub curtain_dir: String,
    pub duration_ms: u32,
    pub hover_text: String,
    pub font: String,
    pub font_size: u32,
    pub text_color: String,
    pub width_390: Option<u32>,
    pub height_390: Option<u32>,
    pub width_1440: Option<u32>,
    pub height_1440: Option<u32>,
    pub layout: String,
    pub pad: u32,
    pub gap: u32,
    pub surface: String,
    pub extra: Extras,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extras {
    pub font_weight: u16,
    pub font_size_390: u16,
    pub font_size_1440: u16,
    pub line_height: u16,
    pub tracking: i16,
    pub text_case: String,
    pub font_resource: Option<String>,
    pub font_bytes: u64,
    pub delay_ms: u16,
    pub ease: [u8; 4],
    pub trigger: String,
    pub repeat_loop: bool,
    pub anim_resource: Option<String>,
    pub anim_body: String,
    pub radius: u8,
    pub pad_x: u8,
    pub pad_y: u8,
    pub border_width: u8,
    pub icon: String,
    pub variant: String,
    pub bg_color: String,
    pub bg_image: Option<String>,
    /// Roles stored for `bg_image`. Hydrated when the sheet is compiled, not saved on the document.
    pub bg_variants: Vec<String>,
    pub bg_dim: u8,
    pub bg_overlay: String,
    pub bg_x: u8,
    pub bg_y: u8,
    pub bg_scale: u16,
    pub grad_from: String,
    pub grad_to: String,
    pub grad_at: u8,
}

impl Default for Extras {
    fn default() -> Self {
        Self {
            font_weight: 400,
            font_size_390: 12,
            font_size_1440: 12,
            line_height: 120,
            tracking: 0,
            text_case: "none".into(),
            font_resource: None,
            font_bytes: 0,
            delay_ms: 0,
            ease: [20, 80, 20, 100],
            trigger: "hover".into(),
            repeat_loop: false,
            anim_resource: None,
            anim_body: String::new(),
            radius: 0,
            pad_x: 16,
            pad_y: 8,
            border_width: 1,
            icon: "none".into(),
            variant: "primary".into(),
            bg_color: "#FFFFFF".into(),
            bg_image: None,
            bg_variants: Vec::new(),
            bg_dim: 0,
            bg_overlay: "#141413".into(),
            bg_x: 50,
            bg_y: 50,
            bg_scale: 100,
            grad_from: String::new(),
            grad_to: String::new(),
            grad_at: 100,
        }
    }
}

pub fn may_edit(role: Role) -> bool {
    role.is_administrator()
}

pub fn may_publish(role: Role) -> bool {
    role == Role::Owner
}

pub fn cards_document() -> Value {
    serde_json::from_str(CARDS).expect("editor cards")
}

pub fn parse_rule(value: &Value) -> Result<StyleRule, &'static str> {
    let element = value
        .get("element")
        .and_then(Value::as_str)
        .and_then(Element::parse)
        .ok_or("unknown element")?;
    let scope = value
        .get("scope")
        .and_then(Value::as_str)
        .and_then(Scope::parse)
        .ok_or("unknown area")?;
    let scope_key = value
        .get("scope_key")
        .and_then(Value::as_str)
        .ok_or("no area key")?;
    css_token(scope_key)?;
    let props = parse_props(value.get("props").ok_or("no properties")?)?;
    Ok(StyleRule {
        element,
        scope,
        scope_key: scope_key.to_owned(),
        props,
    })
}

fn parse_props(value: &Value) -> Result<Props, &'static str> {
    let model = one_of(value, "model", &["solid", "outline", "arrow"])?;
    let motion = one_of(value, "motion", &["curtain", "lift", "line", "none"])?;
    let curtain_dir = one_of(value, "curtain_dir", &["right", "left", "down", "up"])?;
    let font = one_of(value, "font", &["Manrope", "IBM Plex Mono", "Unbounded"])?;
    let duration_ms = value
        .get("duration_ms")
        .and_then(Value::as_u64)
        .ok_or("no duration")?;
    if !(100..=1200).contains(&duration_ms) {
        return Err("duration outside 100–1200 ms");
    }
    let font_size = value
        .get("font_size")
        .and_then(Value::as_u64)
        .ok_or("no size")?;
    if !(12..=72).contains(&font_size) {
        return Err("font size outside 12–72");
    }
    let layout = value
        .get("layout")
        .and_then(Value::as_str)
        .unwrap_or("photo-left");
    if !["photo-left", "price-top", "wide-photo"].contains(&layout) {
        return Err("unknown layout");
    }
    Ok(Props {
        model: model.to_owned(),
        motion: motion.to_owned(),
        curtain_color: hex_field(value, "curtain_color")?,
        curtain_dir: curtain_dir.to_owned(),
        duration_ms: u32::try_from(duration_ms).unwrap_or(450),
        hover_text: hex_field(value, "hover_text")?,
        font: font.to_owned(),
        font_size: u32::try_from(font_size).unwrap_or(12),
        text_color: hex_field(value, "text_color")?,
        width_390: grid(value, "width_390")?,
        height_390: grid(value, "height_390")?,
        width_1440: grid(value, "width_1440")?,
        height_1440: grid(value, "height_1440")?,
        layout: layout.to_owned(),
        pad: step(value, "pad", 16)?,
        gap: step(value, "gap", 16)?,
        surface: optional_hex(value, "surface").unwrap_or_else(|| "#FFFFFF".to_owned()),
        extra: parse_extras(value, u16::try_from(font_size).unwrap_or(12))?,
    })
}

#[allow(clippy::field_reassign_with_default)]
fn parse_extras(value: &Value, font_size: u16) -> Result<Extras, &'static str> {
    let mut extra = Extras::default();
    extra.font_weight = clamp_u16(value, "font_weight", 400, 100, 900)?;
    extra.font_size_390 = clamp_u16(value, "font_size_390", font_size, 12, 72)?;
    extra.font_size_1440 = clamp_u16(value, "font_size_1440", font_size, 12, 72)?;
    extra.line_height = clamp_u16(value, "line_height", 120, 80, 200)?;
    extra.tracking = clamp_i16(value, "tracking", 0, -200, 400)?;
    extra.text_case = choice(value, "text_case", "none", &["none", "upper", "lower"])?;
    extra.font_resource = resource_id(value, "font_resource")?;
    extra.delay_ms = clamp_u16(value, "delay_ms", 0, 0, 2000)?;
    extra.ease = [
        clamp_u8(value, "ease_x1", 20)?,
        clamp_u8(value, "ease_y1", 80)?,
        clamp_u8(value, "ease_x2", 20)?,
        clamp_u8(value, "ease_y2", 100)?,
    ];
    extra.trigger = choice(value, "trigger", "hover", &["hover", "enter", "press"])?;
    extra.repeat_loop = value
        .get("repeat_loop")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    extra.anim_resource = resource_id(value, "anim_resource")?;
    if let Some(raw) = value.get("anim_body").and_then(Value::as_str) {
        if !raw.is_empty() {
            extra.anim_body = crate::editor_resources::sanitize_keyframes(&format!(
                "@keyframes ed-user {{ {raw} }}"
            ))
            .or_else(|_| crate::editor_resources::sanitize_keyframes(raw))?;
        }
    }
    extra.radius = match clamp_u16(value, "radius", 0, 0, 4)? {
        0 => 0,
        1 | 2 => 2,
        _ => 4,
    };
    extra.pad_x = u8::try_from(clamp_u16(value, "pad_x", 16, 0, 48)?).unwrap_or(16);
    extra.pad_y = u8::try_from(clamp_u16(value, "pad_y", 8, 0, 48)?).unwrap_or(8);
    extra.border_width = u8::try_from(clamp_u16(value, "border_width", 1, 0, 2)?).unwrap_or(1);
    extra.icon = choice(value, "icon", "none", &["none", "arrow"])?;
    extra.variant = choice(
        value,
        "variant",
        "primary",
        &["primary", "secondary", "text"],
    )?;
    extra.bg_color = optional_hex(value, "bg_color").unwrap_or_else(|| "#FFFFFF".into());
    extra.bg_image = resource_id(value, "bg_image")?;
    extra.bg_dim = u8::try_from(clamp_u16(value, "bg_dim", 0, 0, 80)?).unwrap_or(0);
    extra.bg_overlay = optional_hex(value, "bg_overlay").unwrap_or_else(|| "#141413".into());
    extra.bg_x = u8::try_from(clamp_u16(value, "bg_x", 50, 0, 100)?).unwrap_or(50);
    extra.bg_y = u8::try_from(clamp_u16(value, "bg_y", 50, 0, 100)?).unwrap_or(50);
    extra.bg_scale = clamp_u16(value, "bg_scale", 100, 100, 200)?;
    extra.grad_from = optional_hex(value, "grad_from").unwrap_or_default();
    extra.grad_to = optional_hex(value, "grad_to").unwrap_or_default();
    extra.grad_at = u8::try_from(clamp_u16(value, "grad_at", 100, 0, 100)?).unwrap_or(100);
    Ok(extra)
}

fn clamp_u16(
    value: &Value,
    key: &str,
    default: u16,
    min: u16,
    max: u16,
) -> Result<u16, &'static str> {
    let Some(raw) = value.get(key) else {
        return Ok(default);
    };
    if raw.is_null() {
        return Ok(default);
    }
    let number = raw.as_u64().ok_or("number out of range")?;
    if number > u64::from(u16::MAX) {
        return Err("number out of range");
    }
    let number = u16::try_from(number).unwrap_or(default);
    if !(min..=max).contains(&number) {
        return Err("number out of range");
    }
    Ok(number)
}

fn clamp_u8(value: &Value, key: &str, default: u8) -> Result<u8, &'static str> {
    Ok(u8::try_from(clamp_u16(value, key, u16::from(default), 0, 100)?).unwrap_or(default))
}

fn clamp_i16(
    value: &Value,
    key: &str,
    default: i16,
    min: i16,
    max: i16,
) -> Result<i16, &'static str> {
    let Some(raw) = value.get(key) else {
        return Ok(default);
    };
    if raw.is_null() {
        return Ok(default);
    }
    let number = raw.as_i64().ok_or("number out of range")?;
    if number < i64::from(min) || number > i64::from(max) {
        return Err("number out of range");
    }
    Ok(i16::try_from(number).unwrap_or(default))
}

fn choice(
    value: &Value,
    key: &str,
    default: &str,
    allowed: &[&str],
) -> Result<String, &'static str> {
    let Some(raw) = value.get(key).and_then(Value::as_str) else {
        return Ok(default.to_owned());
    };
    if allowed.contains(&raw) {
        Ok(raw.to_owned())
    } else {
        Err("invalid value")
    }
}

fn resource_id(value: &Value, key: &str) -> Result<Option<String>, &'static str> {
    let Some(raw) = value.get(key) else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(None);
    }
    let raw = raw.as_str().ok_or("invalid resource")?;
    if raw.is_empty() {
        return Ok(None);
    }
    if raw.len() > 80
        || !raw
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
    {
        return Err("invalid resource");
    }
    Ok(Some(raw.to_owned()))
}

fn step(value: &Value, key: &str, default: u32) -> Result<u32, &'static str> {
    let Some(raw) = value.get(key) else {
        return Ok(default);
    };
    let number = raw.as_u64().ok_or("step is not a number")?;
    if number > 80 || number % 8 != 0 {
        return Err("spacing must be a multiple of 8 and at most 80");
    }
    Ok(u32::try_from(number).unwrap_or(default))
}

fn optional_hex(value: &Value, key: &str) -> Option<String> {
    let raw = value.get(key).and_then(Value::as_str)?;
    if raw.len() == 7
        && raw.starts_with('#')
        && raw.chars().skip(1).all(|ch| ch.is_ascii_hexdigit())
    {
        Some(raw.to_owned())
    } else {
        None
    }
}

fn one_of<'a>(value: &'a Value, key: &str, allowed: &[&str]) -> Result<&'a str, &'static str> {
    let found = value.get(key).and_then(Value::as_str).unwrap_or("");
    if allowed.contains(&found) {
        Ok(found)
    } else {
        Err("invalid value")
    }
}

fn hex_field(value: &Value, key: &str) -> Result<String, &'static str> {
    let raw = value.get(key).and_then(Value::as_str).unwrap_or("");
    if raw.len() == 7
        && raw.starts_with('#')
        && raw.chars().skip(1).all(|ch| ch.is_ascii_hexdigit())
    {
        Ok(raw.to_owned())
    } else {
        Err("colour must be #RRGGBB")
    }
}

fn grid(value: &Value, key: &str) -> Result<Option<u32>, &'static str> {
    let Some(raw) = value.get(key) else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(None);
    }
    let number = raw.as_u64().ok_or("size is not a number")?;
    if !(48..=800).contains(&number) || number % 8 != 0 {
        return Err("size must be a multiple of 8 within 48–800");
    }
    Ok(Some(u32::try_from(number).unwrap_or(48)))
}

fn css_token(value: &str) -> Result<(), &'static str> {
    if value.is_empty()
        || value.chars().count() > 80
        || value.chars().any(|ch| {
            matches!(
                ch,
                '"' | '\'' | '\\' | '{' | '}' | ';' | '<' | '>' | '\n' | '\r'
            )
        })
    {
        Err("invalid key")
    } else {
        Ok(())
    }
}

pub struct Compiled {
    pub css: String,
    pub css_bytes: u64,
    pub font_extra_bytes: u64,
    pub background_html: String,
}

pub fn compile(rules: &[StyleRule]) -> Compiled {
    let mut ordered = rules.to_vec();
    ordered.sort_by_key(|rule| {
        (
            rule.scope.rank(),
            rule.element.as_str(),
            rule.scope_key.clone(),
        )
    });
    let mut css = font_faces(&ordered);
    let mut font_extra = 0u64;
    for rule in &ordered {
        if rule.props.font == "Unbounded" && rule.props.extra.font_resource.is_none() {
            font_extra = UNBOUNDED_EXTRA_BYTES;
        }
        font_extra = font_extra.saturating_add(rule.props.extra.font_bytes);
        css.push_str(&rule_css(rule));
    }
    css.push_str("@media (prefers-reduced-motion: reduce) {\n");
    for rule in &ordered {
        let sel = selector(rule);
        css.push_str(&format!(
            "{sel} {{ transition: none; animation: none; }}\n{sel}:hover {{ background-size: var(--ed-rest-size, 0% 100%); color: var(--ed-rest, currentColor); transform: none; }}\n"
        ));
    }
    css.push_str("}\n");
    Compiled {
        css_bytes: gzip_len(css.as_bytes()),
        background_html: background_markup(&ordered),
        css,
        font_extra_bytes: font_extra,
    }
}

fn rule_css(rule: &StyleRule) -> String {
    let sel = selector(rule);
    let font = if let Some(id) = &rule.props.extra.font_resource {
        format!("'ed-{id}', 'Manrope', sans-serif")
    } else {
        match rule.props.font.as_str() {
            "IBM Plex Mono" => "'IBM Plex Mono', monospace".to_owned(),
            "Unbounded" => "'Unbounded', sans-serif".to_owned(),
            _ => "'Manrope', sans-serif".to_owned(),
        }
    };
    let case = match rule.props.extra.text_case.as_str() {
        "upper" => "uppercase",
        "lower" => "lowercase",
        _ => "none",
    };
    let mut block = format!(
        "{sel} {{ font-family: {font} !important; font-size: {size}px !important; line-height: {line} !important; color: {color} !important; --ed-rest: {color};",
        size = rule.props.font_size,
        line = hundredths(rule.props.extra.line_height),
        color = rule.props.text_color,
    );
    if rule.props.extra.font_weight > 0 {
        block.push_str(&format!(
            " font-weight: {} !important;",
            rule.props.extra.font_weight
        ));
    }
    if rule.props.extra.tracking != 0 {
        block.push_str(&format!(
            " letter-spacing: {}em !important;",
            thousandths(rule.props.extra.tracking)
        ));
    }
    if rule.props.extra.text_case != "none" {
        block.push_str(&format!(" text-transform: {case} !important;"));
    }
    block.push_str(&surface_css(&rule.props.extra));
    if let Some(width) = rule.props.width_390 {
        block.push_str(&format!(" --ed-w390: {width}px;"));
    }
    if let Some(height) = rule.props.height_390 {
        block.push_str(&format!(" --ed-h390: {height}px;"));
    }
    if let Some(width) = rule.props.width_1440 {
        block.push_str(&format!(" --ed-w1440: {width}px;"));
    }
    if let Some(height) = rule.props.height_1440 {
        block.push_str(&format!(" --ed-h1440: {height}px;"));
    }
    if rule.element == Element::Button {
        block.push_str(&button_rest(rule));
    }
    if rule.element == Element::Section {
        block.push_str(&format!(
            " background: {surface}; padding: {pad}px; gap: {gap}px;",
            surface = rule.props.surface,
            pad = rule.props.pad,
            gap = rule.props.gap,
        ));
    }
    block.push_str(" }\n");
    if rule.element == Element::Button {
        block.push_str(&button_hover(rule, &sel));
        if rule.props.model == "arrow" {
            block.push_str(&format!("{sel}::after {{ content: \" →\"; }}\n"));
        }
    }
    block.push_str(&size_media(&sel, &rule.props));
    block.push_str(&user_motion(rule, &sel));
    if rule.element == Element::Button {
        block.push_str(&force_states(&sel));
    }
    block
}

fn hundredths(value: u16) -> String {
    format!("{:.2}", f64::from(value) / 100.0)
}

fn thousandths(value: i16) -> String {
    format!("{:.3}", f64::from(value) / 1000.0)
}

fn font_faces(rules: &[StyleRule]) -> String {
    let mut seen = Vec::new();
    let mut css = String::new();
    for rule in rules {
        let Some(id) = &rule.props.extra.font_resource else {
            continue;
        };
        if seen.contains(id) {
            continue;
        }
        seen.push(id.clone());
        css.push_str(&format!(
            "@font-face {{ font-family: 'ed-{id}'; src: url('/api/editor/resources/{id}/file') format('woff2'); font-display: swap; }}\n"
        ));
    }
    css
}

fn surface_css(extra: &Extras) -> String {
    let alpha = f64::from(extra.bg_dim) / 100.0;
    let veil = format!(" box-shadow: inset 0 0 0 100vmax rgba(20,20,19,{alpha:.2});");
    if let Some(id) = &extra.bg_image {
        let image = background_image_value(id, &extra.bg_variants);
        if image.is_empty() {
            if extra.bg_dim > 0 {
                return veil;
            }
            return String::new();
        }
        return format!(
            " position: relative; background-color: {color}; background-image: {image}; background-position: {x}% {y}%; background-size: {scale}% auto; background-repeat: no-repeat;{veil}",
            color = extra.bg_color,
            x = extra.bg_x,
            y = extra.bg_y,
            scale = extra.bg_scale,
        );
    }
    if !extra.grad_from.is_empty() && !extra.grad_to.is_empty() {
        return format!(
            " background-image: linear-gradient(90deg, {from} 0%, {to} {at}%); background-color: {from}; background-size: 100% 100%;{veil}",
            from = extra.grad_from,
            to = extra.grad_to,
            at = extra.grad_at,
        );
    }
    if extra.bg_dim > 0 {
        return veil;
    }
    String::new()
}

fn background_markup(rules: &[StyleRule]) -> String {
    let mut html = String::new();
    for rule in rules {
        let Some(id) = &rule.props.extra.bg_image else {
            continue;
        };
        html.push_str(&background_picture(id, &rule.props.extra.bg_variants));
    }
    html
}

fn background_image_value(id: &str, variants: &[String]) -> String {
    if !safe_resource_id(id) {
        return String::new();
    }
    let webp = format!("url('{}')", variant_url(id, "webp-1440"));
    if !variants.iter().any(|role| role == "avif-1440") {
        return webp;
    }
    let avif = format!("url('{}')", variant_url(id, "avif-1440"));
    format!("image-set({avif} type('image/avif'), {webp} type('image/webp'))")
}

fn background_picture(id: &str, variants: &[String]) -> String {
    if !safe_resource_id(id) {
        return String::new();
    }
    let avif = srcset(
        id,
        variants,
        &[("avif-1440", "1440w"), ("avif-390", "390w")],
    );
    let webp = srcset(
        id,
        variants,
        &[("webp-1440", "1440w"), ("webp-390", "390w")],
    );
    let img = first_url(
        id,
        variants,
        &[
            "png-1440",
            "webp-1440",
            "png-390",
            "webp-390",
            "avif-1440",
            "avif-390",
        ],
    );
    if avif.is_none() && webp.is_none() && img.is_none() {
        return String::new();
    }
    let mut html = String::from("<picture>");
    if let Some(srcset) = avif {
        html.push_str(&format!(r#"<source type="image/avif" srcset="{srcset}">"#));
    }
    if let Some(srcset) = webp {
        html.push_str(&format!(r#"<source type="image/webp" srcset="{srcset}">"#));
    }
    if let Some(src) = img {
        html.push_str(&format!(r#"<img src="{src}" alt="">"#));
    }
    html.push_str("</picture>");
    html
}

fn srcset(id: &str, variants: &[String], roles: &[(&str, &str)]) -> Option<String> {
    let parts: Vec<String> = roles
        .iter()
        .filter(|(role, _)| variants.iter().any(|item| item == *role))
        .map(|(role, width)| format!("{} {width}", variant_url(id, role)))
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(", "))
    }
}

fn first_url(id: &str, variants: &[String], roles: &[&str]) -> Option<String> {
    roles
        .iter()
        .find(|role| variants.iter().any(|item| item == **role))
        .map(|role| variant_url(id, role))
}

fn variant_url(id: &str, role: &str) -> String {
    format!("/api/editor/resources/{id}/file?role={role}")
}

fn safe_resource_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 80
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
}

fn user_motion(rule: &StyleRule, sel: &str) -> String {
    if rule.props.extra.anim_body.is_empty() {
        return String::new();
    }
    let id = rule.props.extra.anim_resource.as_deref().unwrap_or("local");
    let name = format!("ed-u-{id}");
    let count = if rule.props.extra.repeat_loop {
        "infinite"
    } else {
        "1"
    };
    let ease = format!(
        "cubic-bezier({:.2},{:.2},{:.2},{:.2})",
        f64::from(rule.props.extra.ease[0]) / 100.0,
        f64::from(rule.props.extra.ease[1]) / 100.0,
        f64::from(rule.props.extra.ease[2]) / 100.0,
        f64::from(rule.props.extra.ease[3]) / 100.0,
    );
    let decl = format!(
        "animation: {name} {ms}ms {ease} {delay}ms {count} both;",
        ms = rule.props.duration_ms,
        delay = rule.props.extra.delay_ms,
    );
    let target = match rule.props.extra.trigger.as_str() {
        "enter" => sel.to_owned(),
        "press" => format!("{sel}:active, {sel}.ed-force-active"),
        _ => format!("{sel}:hover, {sel}.ed-force-hover"),
    };
    format!(
        "@keyframes {name} {{ {} }}\n{target} {{ {decl} }}\n",
        rule.props.extra.anim_body
    )
}

fn button_rest(rule: &StyleRule) -> String {
    let (bg, border) = match rule.props.extra.variant.as_str() {
        "secondary" => ("#FFFFFF", "#141413"),
        "text" => ("transparent", "transparent"),
        _ => match rule.props.model.as_str() {
            "outline" => ("#FFFFFF", "#141413"),
            _ => ("#141413", "#141413"),
        },
    };
    let (position, rest_size) = curtain_geometry(&rule.props.curtain_dir);
    let transition = if rule.props.motion == "none" {
        "none".to_owned()
    } else {
        format!(
            "background-size {ms}ms cubic-bezier(.785,.135,.15,.86), color {ms}ms cubic-bezier(.785,.135,.15,.86), transform {ms}ms cubic-bezier(.785,.135,.15,.86)",
            ms = rule.props.duration_ms
        )
    };
    let hover_fill = &rule.props.curtain_color;
    let mut css = format!(
        " background-color: {bg} !important; background-image: linear-gradient({bg}, {bg}), linear-gradient({hover_fill}, {hover_fill}) !important; background-size: 100% 100%, 0% 100% !important; background-repeat: no-repeat !important; border: {border_width}px solid {border} !important; border-radius: {radius}px !important; min-height: 48px; padding: {pad_y}px {pad_x}px !important; background-position: {position}; --ed-rest-size: {rest_size}; transition: {transition};",
        border_width = rule.props.extra.border_width,
        radius = rule.props.extra.radius,
        pad_x = rule.props.extra.pad_x,
        pad_y = rule.props.extra.pad_y,
    );
    if rule.props.model == "arrow" || rule.props.extra.icon == "arrow" {
        css.push_str(" --ed-arrow: 1;");
    }
    css
}

fn force_states(sel: &str) -> String {
    format!(
        "{sel}.ed-force-active {{ transform: scale(.98); }}\n{sel}.ed-force-focus {{ outline: 1px solid #C89B3C; outline-offset: 3px; }}\n{sel}.ed-force-disabled {{ opacity: .45; }}\n"
    )
}

fn button_hover(rule: &StyleRule, sel: &str) -> String {
    match rule.props.motion.as_str() {
        "curtain" => format!(
            "{sel}:hover, {sel}.ed-force-hover {{ background-size: 0% 100%, 100% 100% !important; color: {hover} !important; }}\n",
            hover = rule.props.hover_text
        ),
        "line" => format!("{sel}:hover {{ background-size: 100% 2px; }}\n"),
        "lift" => format!("{sel}:hover {{ transform: translateY(-4px); }}\n"),
        _ => String::new(),
    }
}

fn curtain_geometry(dir: &str) -> (&'static str, &'static str) {
    match dir {
        "left" => ("right center", "0% 100%"),
        "down" => ("center top", "100% 0%"),
        "up" => ("center bottom", "100% 0%"),
        _ => ("left center", "0% 100%"),
    }
}

fn size_media(sel: &str, props: &Props) -> String {
    let mut css = String::new();
    css.push_str(&format!("@media (max-width: 767px) {{ {sel} {{"));
    css.push_str(&format!(" font-size: {}px;", props.extra.font_size_390));
    if let Some(width) = props.width_390 {
        css.push_str(&format!(" width: {width}px;"));
    }
    if let Some(height) = props.height_390 {
        css.push_str(&format!(" height: {height}px;"));
    }
    css.push_str(" } }\n");
    css.push_str(&format!("@media (min-width: 768px) {{ {sel} {{"));
    css.push_str(&format!(" font-size: {}px;", props.extra.font_size_1440));
    if let Some(width) = props.width_1440 {
        css.push_str(&format!(" width: {width}px;"));
    }
    if let Some(height) = props.height_1440 {
        css.push_str(&format!(" height: {height}px;"));
    }
    css.push_str(" } }\n");
    css
}

fn selector(rule: &StyleRule) -> String {
    let element = rule.element.as_str();
    let id = match rule.element {
        Element::Button => "#view-product #pdpAddToCartBtn",
        Element::Heading => "#pdpTitle",
        Element::Description => "#pdpShortDesc",
        Element::Photo => "#pdpGallery",
        Element::Section => "#view-product",
        Element::Header => "#siteHeader",
    };
    match rule.scope {
        Scope::Product => format!(
            r#"{id}[data-ed="{element}"][data-sku="{key}"]"#,
            key = rule.scope_key
        ),
        Scope::Category => format!(
            r#"{id}[data-ed="{element}"][data-category="{key}"]"#,
            key = rule.scope_key
        ),
        Scope::Template if rule.scope_key == "products" => format!(r#"{id}[data-ed="{element}"]"#),
        Scope::Template => {
            format!(
                r#"{id}[data-ed="{element}"][data-template="{key}"]"#,
                key = rule.scope_key
            )
        }
    }
}

fn gzip_len(bytes: &[u8]) -> u64 {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes).ok();
    encoder.finish().map(|out| out.len() as u64).unwrap_or(0)
}

fn sha256_hex(css: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(css.as_bytes());
    hex::encode(hasher.finalize())
}

/// The gauge counts every byte the storefront adds for this editor: the style CSS, extra fonts and the
/// layout stylesheet (`<link data-ua-layout>`, compiled from the draft rules), stage 2 leftover.
pub fn zones_with_layout(compiled: &Compiled, layout_bytes: usize) -> Value {
    let doc = cards_document();
    let font_kb = compiled.font_extra_bytes / 1024;
    let css_kb = (compiled.css_bytes + layout_bytes as u64) / 1024;
    let budget = SpeedBudget::DEFAULT;
    let cards = doc["cards"].as_array().cloned().unwrap_or_default();
    let zones: Vec<_> = cards
        .iter()
        .map(|card| {
            let first = card["first_kb"].as_u64().unwrap_or(0) + font_kb + css_kb;
            let repeat = card["repeat_kb"].as_u64().unwrap_or(0) + font_kb + css_kb;
            json!({
                "id": card["id"],
                "sku": card["sku"],
                "first_kb": card["first_kb"],
                "repeat_kb": card["repeat_kb"],
                "with_extra_first_kb": first,
                "with_extra_repeat_kb": repeat,
                "zone_first": speed_zone(first, budget),
                "zone_repeat": speed_zone(repeat, budget),
            })
        })
        .collect();
    json!({
        "css": compiled.css,
        "css_bytes": compiled.css_bytes,
        "font_extra_bytes": compiled.font_extra_bytes,
        "layout_css_bytes": layout_bytes,
        "background_html": compiled.background_html,
        "good_kb": budget.good_kb,
        "heavy_kb": budget.heavy_kb,
        "zones": zones,
    })
}

fn rule_json(rule: &StyleRule, updated_by: &str, updated_at: i64) -> Value {
    json!({
        "element": rule.element.as_str(),
        "scope": rule.scope.as_str(),
        "scope_key": rule.scope_key,
        "props": props_json(&rule.props),
        "updated_by": updated_by,
        "updated_at": updated_at,
    })
}

fn props_json(props: &Props) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("model".into(), json!(props.model));
    map.insert("motion".into(), json!(props.motion));
    map.insert("curtain_color".into(), json!(props.curtain_color));
    map.insert("curtain_dir".into(), json!(props.curtain_dir));
    map.insert("duration_ms".into(), json!(props.duration_ms));
    map.insert("hover_text".into(), json!(props.hover_text));
    map.insert("font".into(), json!(props.font));
    map.insert("font_size".into(), json!(props.font_size));
    map.insert("text_color".into(), json!(props.text_color));
    map.insert("width_390".into(), json!(props.width_390));
    map.insert("height_390".into(), json!(props.height_390));
    map.insert("width_1440".into(), json!(props.width_1440));
    map.insert("height_1440".into(), json!(props.height_1440));
    map.insert("layout".into(), json!(props.layout));
    map.insert("pad".into(), json!(props.pad));
    map.insert("gap".into(), json!(props.gap));
    map.insert("surface".into(), json!(props.surface));
    let extra = &props.extra;
    map.insert("font_weight".into(), json!(extra.font_weight));
    map.insert("font_size_390".into(), json!(extra.font_size_390));
    map.insert("font_size_1440".into(), json!(extra.font_size_1440));
    map.insert("line_height".into(), json!(extra.line_height));
    map.insert("tracking".into(), json!(extra.tracking));
    map.insert("text_case".into(), json!(extra.text_case));
    map.insert("font_resource".into(), json!(extra.font_resource));
    map.insert("delay_ms".into(), json!(extra.delay_ms));
    map.insert("ease_x1".into(), json!(extra.ease[0]));
    map.insert("ease_y1".into(), json!(extra.ease[1]));
    map.insert("ease_x2".into(), json!(extra.ease[2]));
    map.insert("ease_y2".into(), json!(extra.ease[3]));
    map.insert("trigger".into(), json!(extra.trigger));
    map.insert("repeat_loop".into(), json!(extra.repeat_loop));
    map.insert("anim_resource".into(), json!(extra.anim_resource));
    map.insert("anim_body".into(), json!(extra.anim_body));
    map.insert("radius".into(), json!(extra.radius));
    map.insert("pad_x".into(), json!(extra.pad_x));
    map.insert("pad_y".into(), json!(extra.pad_y));
    map.insert("border_width".into(), json!(extra.border_width));
    map.insert("icon".into(), json!(extra.icon));
    map.insert("variant".into(), json!(extra.variant));
    map.insert("bg_color".into(), json!(extra.bg_color));
    map.insert("bg_image".into(), json!(extra.bg_image));
    map.insert("bg_dim".into(), json!(extra.bg_dim));
    map.insert("bg_overlay".into(), json!(extra.bg_overlay));
    map.insert("bg_x".into(), json!(extra.bg_x));
    map.insert("bg_y".into(), json!(extra.bg_y));
    map.insert("bg_scale".into(), json!(extra.bg_scale));
    map.insert("grad_from".into(), json!(extra.grad_from));
    map.insert("grad_to".into(), json!(extra.grad_to));
    map.insert("grad_at".into(), json!(extra.grad_at));
    Value::Object(map)
}

pub(crate) async fn session(state: &AppState, headers: &HeaderMap) -> Result<Staff, Response> {
    match load_session(state, headers).await {
        Some(staff) => Ok(staff),
        None => Err(problem(adapter_protocol::Problem::new(
            401,
            "unauthenticated",
            "Unauthenticated",
            "no staff session",
        ))),
    }
}

pub(crate) async fn ensure_edit(state: &AppState, staff: &Staff) -> Result<(), Response> {
    if may_edit(staff.role) {
        return Ok(());
    }
    Err(deny(
        state,
        staff,
        "template.write",
        "editor",
        None,
        403,
        "forbidden",
        "Forbidden",
        "a manager cannot see the editor",
    )
    .await)
}

pub(crate) async fn ensure_publish(state: &AppState, staff: &Staff) -> Result<(), Response> {
    if may_publish(staff.role) {
        return Ok(());
    }
    Err(deny(
        state,
        staff,
        "template.publish",
        "editor",
        None,
        403,
        "forbidden",
        "Forbidden",
        "only the owner can publish",
    )
    .await)
}

pub(crate) fn editor_mutation(
    state: &AppState,
    headers: &HeaderMap,
    staff: &Staff,
) -> Result<(), Response> {
    require_origin(state, headers)?;
    let token = headers
        .get("x-csrf-token")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if !crate::csrf_matches(token, &staff.csrf) {
        return Err(problem(adapter_protocol::Problem::new(
            403,
            "csrf",
            "CSRF rejected",
            "missing or foreign CSRF token or Origin",
        )));
    }
    Ok(())
}

async fn load_rules(state: &AppState) -> Result<Vec<StyleRule>, Response> {
    let rows = sqlx::query_as::<_, (String, String, String, String)>(
        "SELECT element, scope, scope_key, props FROM ed_drafts ORDER BY updated_at",
    )
    .fetch_all(&state.pool)
    .await
    .map_err(|_| store_problem())?;
    let mut rules = Vec::new();
    for (element, scope, scope_key, props) in rows {
        let parsed: Value =
            serde_json::from_str(&props).map_err(|_| bad("the draft is damaged"))?;
        let rule = parse_rule(&json!({
            "element": element,
            "scope": scope,
            "scope_key": scope_key,
            "props": parsed,
        }))
        .map_err(bad)?;
        rules.push(rule);
    }
    Ok(rules)
}

async fn hydrate_resources(state: &AppState, rules: &mut [StyleRule]) -> Result<(), Response> {
    for rule in rules.iter_mut() {
        if let Some(id) = rule.props.extra.font_resource.clone() {
            let (status, bytes, kind, _) =
                crate::editor_resources::resource_status(state, &id).await?;
            if kind != "font" {
                return Err(bad("this is not a font"));
            }
            if status == "blocked" {
                return Err(bad("the font has no Cyrillic"));
            }
            rule.props.extra.font_bytes = u64::try_from(bytes).unwrap_or(0);
        }
        if let Some(id) = rule.props.extra.bg_image.clone() {
            let (_, _, kind, variants) =
                crate::editor_resources::resource_status(state, &id).await?;
            if kind != "background" {
                return Err(bad("this is not a background"));
            }
            rule.props.extra.bg_variants = variants;
        }
    }
    Ok(())
}

async fn reconcile_uses(state: &AppState, rules: &[StyleRule]) -> Result<(), Response> {
    sqlx::query("DELETE FROM ed_resource_uses")
        .execute(&state.pool)
        .await
        .map_err(|_| store_problem())?;
    for rule in rules {
        let mut ids = Vec::new();
        if let Some(id) = &rule.props.extra.font_resource {
            ids.push(id.clone());
        }
        if let Some(id) = &rule.props.extra.bg_image {
            ids.push(id.clone());
        }
        if let Some(id) = &rule.props.extra.anim_resource {
            ids.push(id.clone());
        }
        for id in ids {
            sqlx::query(
                "INSERT INTO ed_resource_uses (resource_id, element, scope, scope_key) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING",
            )
            .bind(&id)
            .bind(rule.element.as_str())
            .bind(rule.scope.as_str())
            .bind(&rule.scope_key)
            .execute(&state.pool)
            .await
            .map_err(|_| store_problem())?;
        }
    }
    Ok(())
}

async fn snapshot_document(state: &AppState, actor: &str, status: &str) -> Result<(), Response> {
    let rules = load_rules(state).await?;
    let palette = crate::editor_resources::palette(state).await?;
    let overrides: Vec<_> = rules
        .iter()
        .map(|rule| {
            json!({
                "element": rule.element.as_str(),
                "scope": rule.scope.as_str(),
                "scope_key": rule.scope_key,
                "tokens": props_json(&rule.props),
            })
        })
        .collect();
    let body = json!({
        "schema": "ua.editor.overrides",
        "version": 1,
        "overrides": overrides,
        "palette": palette,
    })
    .to_string();
    let number =
        sqlx::query_scalar::<_, i32>("SELECT COALESCE(MAX(number), 0) + 1 FROM ed_documents")
            .fetch_one(&state.pool)
            .await
            .map_err(|_| store_problem())?;
    sqlx::query(
        "INSERT INTO ed_documents (id, schema_version, number, status, body, sha256, saved_by, saved_at) VALUES ($1,1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(number)
    .bind(status)
    .bind(&body)
    .bind(sha256_hex(&body))
    .bind(actor)
    .bind(now_millis())
    .execute(&state.pool)
    .await
    .map_err(|_| store_problem())?;
    Ok(())
}

fn bad(detail: &'static str) -> Response {
    problem(adapter_protocol::Problem::new(
        400,
        "editor_invalid",
        "Invalid style",
        detail,
    ))
}

fn store_problem() -> Response {
    problem(adapter_protocol::Problem::new(
        500,
        "editor_store",
        "Editor store",
        "the draft was not saved",
    ))
}

fn overlay(rules: &mut Vec<StyleRule>, rule: StyleRule) {
    if let Some(found) = rules.iter_mut().find(|item| {
        item.element == rule.element && item.scope == rule.scope && item.scope_key == rule.scope_key
    }) {
        *found = rule;
    } else {
        rules.push(rule);
    }
}

pub async fn cards(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let staff = match session(&state, &headers).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    if !staff.role.allows("template.read") {
        return deny(
            &state,
            &staff,
            "template.read",
            "editor",
            None,
            403,
            "forbidden",
            "Forbidden",
            "the role cannot do that",
        )
        .await;
    }
    let mut doc = cards_document();
    let budget = SpeedBudget::DEFAULT;
    doc["budget"] = json!({
        "page_kb": budget.page_kb,
        "font_kb": budget.font_kb,
        "css_kb": budget.css_kb,
        "lcp_ms": budget.lcp_ms,
        "good_kb": budget.good_kb,
        "heavy_kb": budget.heavy_kb,
    });
    doc["fonts"] = json!([
        {"family": "Manrope", "extra_bytes": 0},
        {"family": "IBM Plex Mono", "extra_bytes": 0},
        {"family": "Unbounded", "extra_bytes": UNBOUNDED_EXTRA_BYTES},
    ]);
    Json(doc).into_response()
}

pub async fn drafts(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let staff = match session(&state, &headers).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    if let Err(response) = ensure_edit(&state, &staff).await {
        return response;
    }
    match draft_body(&state).await {
        Ok(body) => Json(body).into_response(),
        Err(response) => response,
    }
}

async fn draft_body(state: &AppState) -> Result<Value, Response> {
    let rows = sqlx::query_as::<_, (String, String, String, String, String, i64)>(
        "SELECT element, scope, scope_key, props, updated_by, updated_at FROM ed_drafts ORDER BY updated_at",
    )
    .fetch_all(&state.pool)
    .await
    .map_err(|_| store_problem())?;
    let mut drafts = Vec::new();
    for (element, scope, scope_key, props, updated_by, updated_at) in rows {
        let parsed: Value =
            serde_json::from_str(&props).map_err(|_| bad("the draft is damaged"))?;
        let rule = parse_rule(&json!({
            "element": element,
            "scope": scope,
            "scope_key": scope_key,
            "props": parsed,
        }))
        .map_err(bad)?;
        drafts.push(rule_json(&rule, &updated_by, updated_at));
    }
    let live = sqlx::query_as::<_, (i32, String, i32, String, String, i64)>(
        "SELECT number, css, css_bytes, status, sha256, published_at FROM ed_publications WHERE status = 'published' ORDER BY number DESC LIMIT 1",
    )
    .fetch_optional(&state.pool)
    .await
    .map_err(|_| store_problem())?;
    let pending = pending_changes(state, live.as_ref().map(|row| (row.4.as_str(), row.5))).await?;
    let publication = live.map(|(number, css, css_bytes, status, _, _)| {
        json!({"number": number, "css": css, "css_bytes": css_bytes, "status": status})
    });
    let palette = crate::editor_resources::palette(state).await?;
    Ok(
        json!({"drafts": drafts, "publication": publication, "palette": palette, "pending": pending}),
    )
}

/// Saved style drafts the live site does not show yet (spec 3.3 dirty signal): 0 when the drafts
/// compile to the live stylesheet, else the drafts changed since that publication (at least 1).
async fn pending_changes(state: &AppState, live: Option<(&str, i64)>) -> Result<i64, Response> {
    let mut rules = load_rules(state).await?;
    if rules.is_empty() {
        return Ok(0);
    }
    hydrate_resources(state, &mut rules).await?;
    let sha = sha256_hex(&compile(&rules).css);
    let Some((live_sha, at)) = live else {
        return Ok(i64::try_from(rules.len()).unwrap_or(i64::MAX));
    };
    if sha == live_sha {
        return Ok(0);
    }
    let newer: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ed_drafts WHERE updated_at > $1")
        .bind(at)
        .fetch_one(&state.pool)
        .await
        .map_err(|_| store_problem())?;
    Ok(newer.max(1))
}

pub async fn put_draft(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let staff = match session(&state, &headers).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    if let Err(response) = ensure_edit(&state, &staff).await {
        return response;
    }
    if let Err(response) = editor_mutation(&state, &headers, &staff) {
        return response;
    }
    let mut rule = match parse_rule(&body) {
        Ok(rule) => rule,
        Err(detail) => return bad(detail),
    };
    if let Err(response) = hydrate_resources(&state, std::slice::from_mut(&mut rule)).await {
        return response;
    }
    let props = props_json(&rule.props).to_string();
    let saved = sqlx::query(
        "INSERT INTO ed_drafts (id, element, scope, scope_key, props, updated_by, updated_at) VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT (element, scope, scope_key) DO UPDATE SET props = EXCLUDED.props, updated_by = EXCLUDED.updated_by, updated_at = EXCLUDED.updated_at",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(rule.element.as_str())
    .bind(rule.scope.as_str())
    .bind(&rule.scope_key)
    .bind(&props)
    .bind(&staff.actor)
    .bind(now_millis())
    .execute(&state.pool)
    .await;
    if saved.is_err() {
        return store_problem();
    }
    if record(
        &state,
        &staff.actor,
        "template.write",
        "editor",
        None,
        "draft",
    )
    .await
    .is_err()
    {
        return problem(adapter_protocol::Problem::new(
            503,
            "audit_unavailable",
            "Audit unavailable",
            "the draft was not recorded",
        ));
    }
    let mut rules = match load_rules(&state).await {
        Ok(rules) => rules,
        Err(response) => return response,
    };
    if let Err(response) = hydrate_resources(&state, &mut rules).await {
        return response;
    }
    if let Err(response) = reconcile_uses(&state, &rules).await {
        return response;
    }
    if let Err(response) = snapshot_document(&state, &staff.actor, "draft").await {
        return response;
    }
    let layout = layout_css_bytes(&state, &staff).await;
    Json(zones_with_layout(&compile(&rules), layout)).into_response()
}

pub async fn weigh(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let staff = match session(&state, &headers).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    if let Err(response) = ensure_edit(&state, &staff).await {
        return response;
    }
    if let Err(response) = editor_mutation(&state, &headers, &staff) {
        return response;
    }
    let mut rules = match load_rules(&state).await {
        Ok(rules) => rules,
        Err(response) => return response,
    };
    if let Some(extra) = body.get("overlay") {
        match parse_rule(extra) {
            Ok(rule) => overlay(&mut rules, rule),
            Err(detail) => return bad(detail),
        }
    }
    if let Err(response) = hydrate_resources(&state, &mut rules).await {
        return response;
    }
    let layout = layout_css_bytes(&state, &staff).await;
    Json(zones_with_layout(&compile(&rules), layout)).into_response()
}

/// Bytes of the product layout draft as the storefront would load it; 0 when it cannot be read (the
/// gauge then shows the style weight only, as before).
async fn layout_css_bytes(state: &AppState, staff: &Staff) -> usize {
    crate::layout::api::draft_css_bytes(state, staff)
        .await
        .unwrap_or(0)
}

pub async fn publish(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let staff = match session(&state, &headers).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    if let Err(response) = ensure_publish(&state, &staff).await {
        return response;
    }
    if let Err(response) = editor_mutation(&state, &headers, &staff) {
        return response;
    }
    let rules = match load_rules(&state).await {
        Ok(rules) => rules,
        Err(response) => return response,
    };
    if rules.is_empty() {
        return bad("nothing to publish");
    }
    let mut rules = rules;
    if let Err(response) = hydrate_resources(&state, &mut rules).await {
        return response;
    }
    if let Err(response) = snapshot_document(&state, &staff.actor, "published").await {
        return response;
    }
    let compiled = compile(&rules);
    // Publishing the live stylesheet again only made version noise (design acceptance W8).
    let live_sha = sqlx::query_scalar::<_, String>(
        "SELECT sha256 FROM ed_publications WHERE status = 'published' ORDER BY number DESC LIMIT 1",
    )
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    if live_sha.as_deref() == Some(sha256_hex(&compiled.css).as_str()) {
        return problem(adapter_protocol::Problem::new(
            409,
            "nothing_to_publish",
            "Nothing to publish",
            "the live site already shows these styles",
        ));
    }
    let number =
        sqlx::query_scalar::<_, i32>("SELECT COALESCE(MAX(number), 0) + 1 FROM ed_publications")
            .fetch_one(&state.pool)
            .await
            .unwrap_or(1);
    let css_bytes = i32::try_from(compiled.css_bytes).unwrap_or(i32::MAX);
    let saved = sqlx::query(
        "INSERT INTO ed_publications (id, number, css, sha256, css_bytes, status, published_by, published_at) VALUES ($1,$2,$3,$4,$5,'published',$6,$7)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(number)
    .bind(&compiled.css)
    .bind(sha256_hex(&compiled.css))
    .bind(css_bytes)
    .bind(&staff.actor)
    .bind(now_millis())
    .execute(&state.pool)
    .await;
    if saved.is_err() {
        return store_problem();
    }
    if record(
        &state,
        &staff.actor,
        "template.publish",
        "editor",
        None,
        "published",
    )
    .await
    .is_err()
    {
        return problem(adapter_protocol::Problem::new(
            503,
            "audit_unavailable",
            "Audit unavailable",
            "the publication was not recorded",
        ));
    }
    let layout = layout_css_bytes(&state, &staff).await;
    let mut body = zones_with_layout(&compiled, layout);
    body["number"] = json!(number);
    body["status"] = json!("published");
    Json(body).into_response()
}

pub async fn rollback(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let staff = match session(&state, &headers).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    if let Err(response) = ensure_publish(&state, &staff).await {
        return response;
    }
    if let Err(response) = editor_mutation(&state, &headers, &staff) {
        return response;
    }
    let current = match sqlx::query_as::<_, (String, i32)>(
        "SELECT id, number FROM ed_publications WHERE status = 'published' ORDER BY number DESC LIMIT 1",
    )
    .fetch_optional(&state.pool)
    .await
    {
        Ok(row) => row,
        Err(_) => return store_problem(),
    };
    let Some((id, number)) = current else {
        return bad("no publication");
    };
    let updated = sqlx::query("UPDATE ed_publications SET status = 'rolled_back' WHERE id = $1")
        .bind(&id)
        .execute(&state.pool)
        .await;
    if updated.is_err() {
        return store_problem();
    }
    let _ = sqlx::query(
        "UPDATE ed_documents SET status = 'rolled_back' WHERE id = (SELECT id FROM ed_documents WHERE status = 'published' ORDER BY number DESC LIMIT 1)",
    )
    .execute(&state.pool)
    .await;
    if record(
        &state,
        &staff.actor,
        "template.publish",
        "editor",
        None,
        "rolled_back",
    )
    .await
    .is_err()
    {
        return problem(adapter_protocol::Problem::new(
            503,
            "audit_unavailable",
            "Audit unavailable",
            "the rollback was not recorded",
        ));
    }
    Json(json!({"rolled_back": number})).into_response()
}

/// Storefront slug of a preview card (`fixtures/editor/cards.json`).
pub fn product_slug(sku: &str) -> Option<String> {
    card_field(sku, "slug")
}

fn card_field(sku: &str, field: &str) -> Option<String> {
    cards_document()["cards"]
        .as_array()?
        .iter()
        .find(|card| card["sku"] == sku)?
        .get(field)?
        .as_str()
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// Where the preview page loads storefront assets from. A public site is used
/// directly. A loopback or private demo site (not reachable by the browser) goes
/// through the admin's `/api/site/assets` proxy. `UA_SITE_ASSET_BASE` overrides.
pub fn asset_base(origin: &str) -> String {
    if let Ok(base) = std::env::var("UA_SITE_ASSET_BASE") {
        if !base.trim().is_empty() {
            return base.trim().trim_end_matches('/').to_owned();
        }
    }
    if crate::site::origin_is_private(origin) {
        "/api/site/assets".to_owned()
    } else {
        origin.trim_end_matches('/').to_owned()
    }
}

/// Drops the published layout stylesheet (`<link ... data-ua-layout>`): the preview shows the
/// draft rules through the bridge, so the live release must not stack under them.
fn strip_layout_link(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find("<link ") {
        let Some(end) = rest[at..].find('>') else {
            break;
        };
        let tag = &rest[at..at + end + 1];
        out.push_str(&rest[..at]);
        if !tag.contains("data-ua-layout") {
            out.push_str(tag);
        }
        rest = &rest[at + end + 1..];
    }
    out.push_str(rest);
    out
}

pub fn rewrite_preview(html: &str, slug: &str, sku: &str, base: &str) -> String {
    rewrite_with(html, &format!("/product/{slug}"), base, &bridge_script(sku))
}

/// Journal article preview: same rewrite, the journal bridge (select by block id).
pub fn rewrite_journal_preview(html: &str, id: &str, base: &str) -> String {
    rewrite_with(
        html,
        "/journal/preview",
        base,
        &JOURNAL_BRIDGE.replace("__ARTICLE__", &scope_safe(id)),
    )
}

fn scope_safe(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .take(48)
        .collect()
}

fn rewrite_with(html: &str, path: &str, base: &str, bridge: &str) -> String {
    let html = strip_csp(&strip_layout_link(html));
    let mut page = String::with_capacity(html.len() + 2048);
    let chars: Vec<char> = html.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let quote = chars.get(index + 1).copied();
        if chars[index] == '='
            && matches!(quote, Some('"' | '\''))
            && chars.get(index + 2) == Some(&'/')
        {
            page.push('=');
            page.push(quote.unwrap_or('"'));
            page.push_str(base);
            index += 2;
            continue;
        }
        page.push(chars[index]);
        index += 1;
    }
    page = page.replace(", /", &format!(", {base}/"));
    page = page.replace("url(/", &format!("url({base}/"));
    let base_js = serde_json::to_string(base).unwrap_or_else(|_| "\"\"".into());
    let token = crate::preview_token::PLACEHOLDER;
    let boot = format!(
        r##"<script>
(function () {{
  var origin = {base_js};
  var token = "{token}";
  function done(value) {{
    return value.indexOf(origin + "/") === 0 || value.indexOf(location.origin + origin + "/") === 0;
  }}
  function needsToken(value) {{
    return value.indexOf("/api/site/assets/") !== -1 || value.indexOf("/api/editor/resources/") !== -1;
  }}
  function withToken(value) {{
    if (typeof value !== "string" || !token || !needsToken(value)) return value;
    if (/(?:^|[?&])pt=/.test(value)) return value;
    var hash = "";
    var cut = value.indexOf("#");
    if (cut >= 0) {{ hash = value.slice(cut); value = value.slice(0, cut); }}
    return value + (value.indexOf("?") >= 0 ? "&" : "?") + "pt=" + encodeURIComponent(token) + hash;
  }}
  function abs(value) {{
    if (typeof value !== "string") return value;
    if (done(value)) return withToken(value);
    if (value.charAt(0) === "/" && value.charAt(1) !== "/") return withToken(origin + value);
    var here = location.origin;
    if (value.indexOf(here + "/") === 0) return withToken(origin + value.slice(here.length));
    return withToken(value);
  }}
  function absSet(value) {{
    if (typeof value !== "string") return value;
    return value.replace(/(^|,\s+)(\S+)/g, function (all, lead, part) {{
      var url = part;
      var size = "";
      var space = part.search(/\s/);
      if (space >= 0) {{ url = part.slice(0, space); size = part.slice(space); }}
      return lead + abs(url) + size;
    }});
  }}
  var set = Element.prototype.setAttribute;
  Element.prototype.setAttribute = function (name, value) {{
    var key = String(name).toLowerCase();
    if ((key === "src" || key === "href" || key === "poster") && typeof value === "string") value = abs(value);
    if (key === "srcset" && typeof value === "string") value = absSet(value);
    return set.call(this, name, value);
  }};
  function hook(proto, prop, list) {{
    var desc = Object.getOwnPropertyDescriptor(proto, prop);
    if (!desc || !desc.set) return;
    Object.defineProperty(proto, prop, {{
      configurable: true,
      enumerable: desc.enumerable,
      get: desc.get,
      set: function (value) {{ desc.set.call(this, list ? absSet(value) : abs(value)); }}
    }});
  }}
  hook(HTMLImageElement.prototype, "src", false);
  hook(HTMLImageElement.prototype, "srcset", true);
  hook(HTMLSourceElement.prototype, "srcset", true);
  hook(HTMLScriptElement.prototype, "src", false);
  hook(HTMLLinkElement.prototype, "href", false);
  function fix(node) {{
    if (!node || node.nodeType !== 1) return;
    ["src", "href", "poster"].forEach(function (key) {{
      var value = node.getAttribute(key);
      if (value && abs(value) !== value) node.setAttribute(key, value);
    }});
    var srcset = node.getAttribute("srcset");
    if (srcset && absSet(srcset) !== srcset) node.setAttribute("srcset", srcset);
  }}
  new MutationObserver(function (records) {{
    records.forEach(function (record) {{
      record.addedNodes.forEach(function (node) {{
        fix(node);
        if (node.querySelectorAll) node.querySelectorAll("[src],[href],[srcset],[poster]").forEach(fix);
      }});
      if (record.type === "attributes") fix(record.target);
    }});
  }}).observe(document.documentElement, {{ childList: true, subtree: true, attributes: true, attributeFilter: ["src", "href", "srcset", "poster"] }});
  var origFetch = window.fetch;
  if (origFetch) window.fetch = function (input, init) {{
    if (typeof input === "string") input = abs(input);
    return origFetch.call(this, input, init);
  }};
  try {{ history.replaceState(null, "", "{path}"); }} catch (error) {{ /* opaque-origin frames cannot change the URL */ }}
}})();
</script>"##
    );
    if let Some(at) = page.find("<head>") {
        page.insert_str(at + 6, &boot);
    }
    if let Some(at) = page.rfind("</body>") {
        page.insert_str(at, bridge);
    } else {
        page.push_str(bridge);
    }
    page
}

fn strip_csp(html: &str) -> String {
    let mut out = html.to_owned();
    loop {
        let Some(at) = out.to_ascii_lowercase().find("content-security-policy") else {
            return out;
        };
        let start = out[..at].rfind("<meta").unwrap_or(at);
        let end = out[at..]
            .find('>')
            .map(|index| at + index + 1)
            .unwrap_or(out.len());
        out.replace_range(start..end, "");
    }
}

fn preview_template(sku: &str) -> String {
    card_field(sku, "template").unwrap_or_else(|| "page".into())
}

fn bridge_script(sku: &str) -> String {
    let template = preview_template(sku);
    // Layout scope key of the category (crates/admin-bff/src/layout: [A-Za-z0-9_-] only).
    let category: String = card_field(sku, "category")
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .take(48)
        .collect();
    let token = crate::preview_token::PLACEHOLDER;
    format!(
        r##"<script>
(function () {{
  var sku = "{sku}";
  var labels = {{ button: "Button", heading: "Heading", description: "Description", photo: "Photo", section: "Section", header: "Header" }};
  var rules = [
    ["header", "#siteHeader"],
    ["section", "#view-product"],
    ["photo", "#pdpGallery"],
    ["heading", "#pdpTitle"],
    ["description", "#pdpShortDesc"],
    ["button", "#pdpAddToCartBtn"]
  ];
  document.body.dataset.edBridge = "1";
  var style = document.createElement("style");
  style.id = "ed-compiled";
  document.head.appendChild(style);
  var chrome = document.createElement("style");
  chrome.textContent = "[data-ed].ed-hot{{outline:1px dashed #141413;outline-offset:3px}}[data-ed].ed-on{{outline:1px solid #C89B3C;outline-offset:4px}}";
  document.head.appendChild(chrome);
  var template = "{template}";
  var category = "{category}";
  var previewToken = "{token}";
  function tokenize(css) {{
    return String(css || "").replace(/(\/api\/editor\/resources\/[A-Za-z0-9_-]+\/file)(\?)?/g, function (all, path, query) {{
      return path + "?pt=" + previewToken + (query ? "&" : "");
    }});
  }}
  function wake(root) {{
    var nodes = [];
    if (root && root.tagName === "IMG") nodes.push(root);
    if (root && root.querySelectorAll) root.querySelectorAll("img").forEach(function (img) {{ nodes.push(img); }});
    nodes.forEach(function (img) {{
      if (img.loading === "lazy") img.loading = "eager";
      img.decoding = "sync";
      if (img.decode) img.decode().catch(function () {{}});
    }});
  }}
  function mark() {{
    rules.forEach(function (rule) {{
      var node = document.querySelector(rule[1]);
      if (!node) return;
      node.setAttribute("data-ed", rule[0]);
      node.setAttribute("data-sku", sku);
      node.setAttribute("data-template", template);
      node.setAttribute("data-label", labels[rule[0]]);
    }});
    var page = document.getElementById("view-product");
    if (page) {{
      if (page.getAttribute("data-ua-item") !== sku) page.setAttribute("data-ua-item", sku);
      if (page.getAttribute("data-ua-template") !== template) page.setAttribute("data-ua-template", template);
      if (category && page.getAttribute("data-ua-category") !== category) page.setAttribute("data-ua-category", category);
    }}
    wake(document);
    hideStoreBanner();
  }}
  function hideStoreBanner() {{
    document.querySelectorAll("[data-ua-preview-hide]").forEach(function (banner) {{
      banner.hidden = true;
      banner.style.setProperty("display", "none", "important");
    }});
  }}
  mark();
  new MutationObserver(function (records) {{
    mark();
    records.forEach(function (record) {{
      record.addedNodes.forEach(wake);
      if (record.target) wake(record.target);
    }});
  }}).observe(document.documentElement, {{ childList: true, subtree: true, attributes: true, attributeFilter: ["loading", "src", "srcset"] }});
  function measure(node) {{
    var tag = document.getElementById("ed-measure");
    if (!tag) {{
      tag = document.createElement("div");
      tag.id = "ed-measure";
      tag.style.cssText = "position:fixed;z-index:2147483646;display:none;background:#141413;color:#fff;font:600 11px/16px sans-serif;padding:0 4px;pointer-events:none";
      document.documentElement.appendChild(tag);
    }}
    if (!node) {{ tag.style.display = "none"; return; }}
    var box = node.getBoundingClientRect();
    if (box.width < 1 || box.bottom < 0 || box.top > window.innerHeight) {{
      tag.style.display = "none";
      return;
    }}
    tag.textContent = Math.round(box.width) + " × " + Math.round(box.height);
    tag.style.display = "block";
    var top = box.bottom + 4;
    if (top + 16 > window.innerHeight) top = box.top - 18;
    tag.style.left = Math.max(0, box.left) + "px";
    tag.style.top = top + "px";
  }}
  var hot = null;
  var picked = null;
  var followFrame = 0;
  function follow() {{
    if (followFrame) return;
    followFrame = requestAnimationFrame(function () {{
      followFrame = 0;
      var node = picked || hot;
      if (node) measure(node);
      if (!picked) return;
      var moved = picked.getBoundingClientRect();
      parent.postMessage({{ type: "ed-move", ed: picked.getAttribute("data-ed"), x: moved.x, y: moved.y, width: moved.width, height: moved.height }}, "*");
    }});
  }}
  document.addEventListener("mouseover", function (event) {{
    var node = event.target.closest ? event.target.closest("[data-ed]") : null;
    document.querySelectorAll(".ed-hot").forEach(function (item) {{ item.classList.remove("ed-hot"); }});
    hot = node;
    if (node) node.classList.add("ed-hot");
    measure(picked || node);
  }}, true);
  document.addEventListener("click", function (event) {{
    var node = event.target.closest ? event.target.closest("[data-ed]") : null;
    if (!node) return;
    event.preventDefault();
    event.stopPropagation();
    document.querySelectorAll(".ed-on").forEach(function (item) {{ item.classList.remove("ed-on"); }});
    node.classList.add("ed-on");
    hot = node;
    picked = node;
    node.scrollIntoView({{ block: "center", inline: "nearest" }});
    requestAnimationFrame(function () {{
      requestAnimationFrame(function () {{
        measure(node);
        var box = node.getBoundingClientRect();
        parent.postMessage({{ type: "ed-select", ed: node.getAttribute("data-ed"), x: box.x, y: box.y, width: box.width, height: box.height }}, "*");
      }});
    }});
  }}, true);
  document.addEventListener("scroll", follow, true);
  var boxTimer = 0;
  window.addEventListener("scroll", function () {{
    if (boxTimer) return;
    boxTimer = setTimeout(function () {{ boxTimer = 0; boxes(); }}, 50);
  }}, true);
  window.addEventListener("scroll", follow, true);
  window.addEventListener("resize", follow);
  window.addEventListener("message", function (event) {{
    if (event.source !== parent || !event.data) return;
    if (event.data.type === "ed-css") {{
      style.textContent = tokenize(event.data.css);
      boxes();
      follow();
    }}
    if (event.data.type === "ed-guard") {{
      // Two frames after the CSS, or 160 ms when the browser does not paint this frame (an off-screen
      // preview, e.g. the 1440 frame scrolled away at 390, gets no animation frames). Layout reads
      // force a fresh layout either way, so the facts are the same.
      var asked = event.data.id, sent = false;
      var answer = function () {{
        if (sent) return;
        sent = true;
        parent.postMessage({{ type: "ed-facts", id: asked, facts: guardFacts() }}, "*");
      }};
      requestAnimationFrame(function () {{ requestAnimationFrame(answer); }});
      setTimeout(answer, 160);
      return;
    }}
    if (event.data.type === "ed-pick") {{
      // Keyboard slot moves (Alt+Arrow) pick like a click, so the shell gets the same ed-select.
      var target = document.querySelector('[data-ed="' + String(event.data.ed || "").replace(/[^a-z]/g, "") + '"]');
      if (target) target.click();
      return;
    }}
    if (event.data.type === "ed-state") {{
      var pickedNode = document.querySelector(".ed-on");
      if (!pickedNode) return;
      ["ed-force-hover", "ed-force-active", "ed-force-focus", "ed-force-disabled"].forEach(function (name) {{ pickedNode.classList.remove(name); }});
      if (event.data.state && event.data.state !== "rest") pickedNode.classList.add("ed-force-" + event.data.state);
    }}
  }});

  // Guard facts (ARCH §6): what the frame really rendered, measured at its own width. The shell
  // turns them into findings; nothing here decides.
  var ruler = document.createElement("canvas").getContext("2d");
  function solid(node) {{
    for (var at = node; at && at.nodeType === 1; at = at.parentElement) {{
      var bg = getComputedStyle(at).backgroundColor;
      var m = bg.match(/[\d.]+/g);
      if (m && (m.length < 4 || Number(m[3]) > 0.5)) return bg;
    }}
    return "rgb(255, 255, 255)";
  }}
  function ownText(el) {{
    var text = "";
    el.childNodes.forEach(function (child) {{ if (child.nodeType === 3) text += child.textContent; }});
    return text.replace(/\s+/g, " ").trim();
  }}
  function guardFacts() {{
    var nodes = [];
    document.querySelectorAll("[data-ua-node]").forEach(function (node) {{
      var cs = getComputedStyle(node);
      var box = node.getBoundingClientRect();
      var fact = {{
        node: node.getAttribute("data-ua-node"),
        x: Math.round(box.x), y: Math.round(box.y + window.scrollY), w: Math.round(box.width), h: Math.round(box.height),
        shown: cs.display !== "none" && cs.visibility !== "hidden" && box.width > 0 && box.height > 0,
        animated: cs.animationName !== "none" && cs.animationName !== "",
        texts: [], targets: [], media: []
      }};
      var els = [node].concat(Array.prototype.slice.call(node.querySelectorAll("*"))).slice(0, 80);
      els.forEach(function (el) {{
        if (el.closest("[data-ua-node]") !== node) return;
        var text = ownText(el);
        if (!text) return;
        var ecs = getComputedStyle(el);
        var r = el.getBoundingClientRect();
        if (r.width < 1) return;
        ruler.font = ecs.fontWeight + " " + ecs.fontSize + " " + ecs.fontFamily;
        var longest = 0, word = "";
        text.split(" ").forEach(function (part) {{
          var w = ruler.measureText(part).width;
          if (w > longest) {{ longest = w; word = part; }}
        }});
        var avg = ruler.measureText(text).width / Math.max(1, text.length);
        fact.texts.push({{
          tag: el.tagName.toLowerCase(), text: text.slice(0, 80), size: parseFloat(ecs.fontSize), weight: parseInt(ecs.fontWeight, 10) || 400,
          color: ecs.color, bg: solid(el), word: word.slice(0, 40), longest: Math.round(longest), width: Math.round(el.clientWidth || r.width),
          chars: text.length >= 120 ? Math.round(r.width / Math.max(1, avg)) : 0
        }});
      }});
      node.querySelectorAll("a,button,input,select,textarea,[role=button]").forEach(function (el) {{
        if (el.closest("[data-ua-node]") !== node) return;
        var r = el.getBoundingClientRect();
        if (r.width < 1 || r.height < 1) return;
        fact.targets.push({{ tag: el.tagName.toLowerCase(), w: Math.round(r.width), h: Math.round(r.height), text: (el.textContent || "").trim().slice(0, 40) }});
      }});
      node.querySelectorAll("img").forEach(function (img) {{
        if (img.closest("[data-ua-node]") !== node) return;
        var r = img.getBoundingClientRect();
        fact.media.push({{ w: Math.round(r.width), h: Math.round(r.height), nw: img.naturalWidth || 0, nh: img.naturalHeight || 0 }});
      }});
      nodes.push(fact);
    }});
    var root = document.documentElement;
    return {{ width: root.clientWidth, scroll: root.scrollWidth, fold: window.innerHeight, nodes: nodes }};
  }}
  function boxes() {{
    requestAnimationFrame(function () {{
      var sizes = {{}};
      document.querySelectorAll("[data-ua-node]").forEach(function (node) {{
        var box = node.getBoundingClientRect();
        var gap = parseFloat(getComputedStyle(node).columnGap) || 0;
        sizes[node.getAttribute("data-ua-node")] = {{ x: Math.round(box.x), y: Math.round(box.y + window.scrollY), top: Math.round(box.y), width: Math.round(box.width), height: Math.round(box.height), gap: Math.round(gap) }};
      }});
      parent.postMessage({{ type: "ed-boxes", boxes: sizes, width: document.documentElement.clientWidth }}, "*");
    }});
  }}
  parent.postMessage({{ type: "ed-ready", sku: sku }}, "*");
  boxes();
}})();
</script>"##
    )
}

pub async fn preview(
    State(state): State<AppState>,
    Path(sku): Path<String>,
    headers: HeaderMap,
) -> Response {
    let staff = match session(&state, &headers).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    if let Err(response) = ensure_edit(&state, &staff).await {
        return response;
    }
    let Some(slug) = product_slug(&sku) else {
        return bad("no such card");
    };
    if let Some(hit) = preview_cache()
        .lock()
        .ok()
        .and_then(|guard| guard.get(&sku).cloned())
    {
        return html_page(with_preview_token(&hit, &staff.session_id));
    }
    let Some(origin) = crate::site::site_origin() else {
        return problem(adapter_protocol::Problem::new(
            503,
            "site_not_configured",
            "Site not configured",
            "UA_SITE_ORIGIN is not set",
        ));
    };
    let url = format!("{origin}/product/{slug}");
    let fetched = tokio::task::spawn_blocking(move || fetch_page(&url))
        .await
        .ok()
        .flatten();
    let Some(raw) = fetched else {
        return problem(adapter_protocol::Problem::new(
            502,
            "preview_unavailable",
            "Preview unavailable",
            "the storefront page could not be read",
        ));
    };
    let page = rewrite_preview(&raw, &slug, &sku, &asset_base(&origin));
    if let Ok(mut guard) = preview_cache().lock() {
        guard.insert(sku, page.clone());
    }
    html_page(with_preview_token(&page, &staff.session_id))
}

/// The cached page is session-independent; each response gets a fresh token bound to this session.
fn with_preview_token(page: &str, session_id: &str) -> String {
    let token = crate::preview_token::issue(session_id);
    crate::preview_token::tokenize(page, &token).replace(crate::preview_token::PLACEHOLDER, &token)
}

/// Policy of the preview response. `sandbox allow-scripts` (no `allow-same-origin`) gives the page an
/// opaque origin even when it is opened directly, so storefront scripts cannot read the admin's
/// cookies or `/api/session`. The storefront's own meta CSP is stripped (the bridge script is inline),
/// so this header is what bounds the page.
pub const PREVIEW_CSP: &str =
    "sandbox allow-scripts; base-uri 'none'; form-action 'none'; frame-ancestors 'self'";

fn html_page(body: String) -> Response {
    (
        axum::http::StatusCode::OK,
        [
            (axum::http::header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (axum::http::header::CONTENT_SECURITY_POLICY, PREVIEW_CSP),
            (axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (axum::http::header::X_FRAME_OPTIONS, "SAMEORIGIN"),
            (axum::http::header::REFERRER_POLICY, "no-referrer"),
            (axum::http::header::CACHE_CONTROL, "private, no-store"),
        ],
        body,
    )
        .into_response()
}

fn preview_cache() -> &'static std::sync::Mutex<std::collections::HashMap<String, String>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, String>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn fetch_page(url: &str) -> Option<String> {
    let output = std::process::Command::new("curl")
        .args([
            "-fsS",
            "--proto",
            "=http,https",
            "--max-time",
            "25",
            "-A",
            "Mozilla/5.0",
            url,
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

pub async fn category_templates(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let staff = match session(&state, &headers).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    if !staff.role.allows("template.read") {
        return deny(
            &state,
            &staff,
            "template.read",
            "editor",
            None,
            403,
            "forbidden",
            "Forbidden",
            "the role cannot do that",
        )
        .await;
    }
    let templates = sqlx::query_as::<_, (String, String, i32, String, String)>(
        "SELECT id, name, places, kind, note FROM ed_category_templates ORDER BY CASE id WHEN 'goods' THEN 1 WHEN 'accessory' THEN 2 WHEN 'catalog' THEN 3 WHEN 'article' THEN 4 ELSE 5 END",
    )
    .fetch_all(&state.pool)
    .await;
    let members = sqlx::query_as::<_, (String, String, String, i32)>(
        "SELECT template_id, sku, name, price_amount FROM ed_template_members ORDER BY name",
    )
    .fetch_all(&state.pool)
    .await;
    let (Ok(templates), Ok(members)) = (templates, members) else {
        return store_problem();
    };
    let rows: Vec<_> = templates
        .into_iter()
        .map(|(id, name, places, kind, note)| {
            let cards: Vec<_> = members
                .iter()
                .filter(|item| item.0 == id)
                .map(|item| json!({"sku": item.1, "name": item.2, "price_amount": item.3}))
                .collect();
            json!({"id": id, "name": name, "places": places, "kind": kind, "note": note, "cards": cards})
        })
        .collect();
    Json(json!({"templates": rows})).into_response()
}

pub async fn metrika(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let staff = match session(&state, &headers).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    if !staff.role.allows("template.read") {
        return deny(
            &state,
            &staff,
            "template.read",
            "editor",
            None,
            403,
            "forbidden",
            "Forbidden",
            "the role cannot do that",
        )
        .await;
    }
    let token = std::env::var("UA_METRIKA_TOKEN").unwrap_or_default();
    let counter = std::env::var("UA_METRIKA_COUNTER").unwrap_or_default();
    let _configured = !token.is_empty() && !counter.is_empty();
    Json(json!({"connected": false})).into_response()
}

pub async fn lighthouse(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let staff = match session(&state, &headers).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    if let Err(response) = ensure_edit(&state, &staff).await {
        return response;
    }
    if let Err(response) = editor_mutation(&state, &headers, &staff) {
        return response;
    }
    let sku = body.get("sku").and_then(Value::as_str).unwrap_or("");
    let Some(url) = card_url(sku) else {
        return bad("no such card");
    };
    let measured = tokio::task::spawn_blocking(move || run_lighthouse(&url))
        .await
        .ok()
        .flatten();
    let Some(payload) = measured else {
        return Json(json!({"connected": false})).into_response();
    };
    let saved = sqlx::query(
        "INSERT INTO ed_measures (id, sku, kind, payload, measured_at) VALUES ($1,$2,'lighthouse',$3,$4)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(sku)
    .bind(payload.to_string())
    .bind(now_millis())
    .execute(&state.pool)
    .await;
    if saved.is_err() {
        return store_problem();
    }
    Json(payload).into_response()
}

fn card_url(sku: &str) -> Option<String> {
    let origin = crate::site::site_origin()?;
    Some(format!("{origin}/product/{}", product_slug(sku)?))
}

fn run_lighthouse(url: &str) -> Option<Value> {
    let script = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/ed-lighthouse.mjs");
    let output = std::process::Command::new("node")
        .arg(&script)
        .arg(url)
        .env("CHROME_PATH", "/usr/local/bin/google-chrome")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    serde_json::from_slice(&output.stdout).ok()
}

/// `GET /api/editor/journal/preview/{id}`: the storefront render of the article draft (signed
/// adapter read), with the journal bridge. Not cached: the draft changes on every save.
pub async fn journal_preview(state: AppState, id: String, headers: HeaderMap) -> Response {
    let staff = match session(&state, &headers).await {
        Ok(staff) => staff,
        Err(response) => return response,
    };
    if let Err(response) = ensure_edit(&state, &staff).await {
        return response;
    }
    if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return bad("no such article");
    }
    let Some(origin) = crate::site::site_origin() else {
        return problem(adapter_protocol::Problem::new(
            503,
            "site_not_configured",
            "Site not configured",
            "UA_SITE_ORIGIN is not set",
        ));
    };
    let response = match crate::call(
        &state,
        &staff,
        "GET",
        &format!("/v1/pages/{id}/preview"),
        Vec::new(),
        "page.read",
        None,
        Vec::new(),
    )
    .await
    {
        Ok(response) => response,
        Err(response) => return response,
    };
    if response.status != 200 {
        return problem(adapter_protocol::Problem::new(
            502,
            "preview_unavailable",
            "Preview unavailable",
            "the storefront could not render the article",
        ));
    }
    let raw = String::from_utf8_lossy(&response.body).into_owned();
    let page = rewrite_journal_preview(&raw, &id, &asset_base(&origin));
    html_page(with_preview_token(&page, &staff.session_id))
}

/// Bridge of the journal preview: draft CSS in (`ed-css`), block selection out (`jr-select`, by
/// `data-ua-node`), boxes for the overlay, and guard facts including the hero legibility numbers
/// (needed scrim from the picture's luma steps, applied scrim as rendered).
const JOURNAL_BRIDGE: &str = r##"<script>
(function () {
  var article = "__ARTICLE__";
  document.body.dataset.edBridge = "1";
  var style = document.createElement("style");
  style.id = "ed-compiled";
  document.head.appendChild(style);
  var chrome = document.createElement("style");
  chrome.textContent = "[data-ua-node].jr-hot{outline:1px dashed #141413;outline-offset:3px}[data-ua-node].jr-on{outline:2px solid #C89B3C;outline-offset:4px}";
  document.head.appendChild(chrome);
  document.querySelectorAll("img").forEach(function (img) { img.loading = "eager"; img.decoding = "sync"; });
  function pick(node, scroll) {
    document.querySelectorAll(".jr-on").forEach(function (item) { item.classList.remove("jr-on"); });
    if (!node) return;
    node.classList.add("jr-on");
    if (scroll) node.scrollIntoView({ block: "center", inline: "nearest" });
    requestAnimationFrame(function () {
      var box = node.getBoundingClientRect();
      parent.postMessage({ type: "jr-select", node: node.getAttribute("data-ua-node"), x: box.x, y: box.y, width: box.width, height: box.height }, "*");
    });
  }
  document.addEventListener("mouseover", function (event) {
    var node = event.target.closest ? event.target.closest("[data-ua-node]") : null;
    document.querySelectorAll(".jr-hot").forEach(function (item) { item.classList.remove("jr-hot"); });
    if (node) node.classList.add("jr-hot");
  }, true);
  document.addEventListener("click", function (event) {
    var node = event.target.closest ? event.target.closest("[data-ua-node]") : null;
    event.preventDefault();
    event.stopPropagation();
    pick(node, false);
  }, true);
  function boxes() {
    requestAnimationFrame(function () {
      var sizes = {};
      document.querySelectorAll("[data-ua-node]").forEach(function (node) {
        var box = node.getBoundingClientRect();
        sizes[node.getAttribute("data-ua-node")] = { x: Math.round(box.x), y: Math.round(box.y + window.scrollY), top: Math.round(box.y), width: Math.round(box.width), height: Math.round(box.height), gap: 0 };
      });
      parent.postMessage({ type: "ed-boxes", boxes: sizes, width: document.documentElement.clientWidth }, "*");
    });
  }
  window.addEventListener("message", function (event) {
    if (event.source !== parent || !event.data) return;
    if (event.data.type === "ed-css") { style.textContent = String(event.data.css || ""); boxes(); }
    if (event.data.type === "jr-pick") {
      var found = null;
      document.querySelectorAll("[data-ua-node]").forEach(function (node) { if (node.getAttribute("data-ua-node") === event.data.node) found = node; });
      pick(found, true);
    }
    if (event.data.type === "ed-guard") {
      var asked = event.data.id, sent = false;
      var answer = function () {
        if (sent) return;
        sent = true;
        parent.postMessage({ type: "ed-facts", id: asked, facts: facts() }, "*");
      };
      requestAnimationFrame(function () { requestAnimationFrame(answer); });
      setTimeout(answer, 160);
    }
  });
  var ruler = document.createElement("canvas").getContext("2d");
  function solid(node) {
    for (var at = node; at && at.nodeType === 1; at = at.parentElement) {
      var bg = getComputedStyle(at).backgroundColor;
      var m = bg.match(/[\d.]+/g);
      if (m && (m.length < 4 || Number(m[3]) > 0.5)) return bg;
    }
    return getComputedStyle(document.body).backgroundColor || "rgb(255, 255, 255)";
  }
  function ownText(el) {
    var text = "";
    el.childNodes.forEach(function (child) { if (child.nodeType === 3) text += child.textContent; });
    return text.replace(/\s+/g, " ").trim();
  }
  function legibility(node) {
    if (!node.hasAttribute("data-need")) return null;
    var cs = getComputedStyle(node);
    var phone = document.documentElement.clientWidth <= 767;
    var align = (cs.getPropertyValue("--ua-l-align") || "").trim() || "end";
    var key = "data-n" + (phone ? "p" : "d") + (align === "start" ? "s" : align === "center" ? "c" : "e");
    var known = node.getAttribute("data-need") === "known";
    var scrim = node.querySelector(".uj-scrim");
    var applied = scrim ? Number(getComputedStyle(scrim).opacity) : 0;
    var chosen = (cs.getPropertyValue("--ua-l-scrim") || "").trim();
    return { known: known, need: known ? Number(node.getAttribute(key) || "9") / 10 : null, applied: Math.round(applied * 100) / 100, chosen: chosen === "0.38" ? "soft" : chosen === "0.72" ? "strong" : "auto", align: align };
  }
  function facts() {
    var nodes = [];
    document.querySelectorAll("[data-ua-node]").forEach(function (node) {
      var cs = getComputedStyle(node);
      var box = node.getBoundingClientRect();
      var fact = {
        node: node.getAttribute("data-ua-node"),
        x: Math.round(box.x), y: Math.round(box.y + window.scrollY), w: Math.round(box.width), h: Math.round(box.height),
        shown: cs.display !== "none" && cs.visibility !== "hidden" && box.width > 0 && box.height > 0,
        animated: cs.animationName !== "none" && cs.animationName !== "",
        texts: [], targets: [], media: [], legibility: legibility(node)
      };
      var over = !!fact.legibility;
      var els = [node].concat(Array.prototype.slice.call(node.querySelectorAll("*"))).slice(0, 120);
      els.forEach(function (el) {
        if (el.closest("[data-ua-node]") !== node) return;
        var text = ownText(el);
        if (!text || over) return;
        var ecs = getComputedStyle(el);
        var r = el.getBoundingClientRect();
        if (r.width < 1) return;
        ruler.font = ecs.fontWeight + " " + ecs.fontSize + " " + ecs.fontFamily;
        var longest = 0, word = "";
        text.split(" ").forEach(function (part) { var w = ruler.measureText(part).width; if (w > longest) { longest = w; word = part; } });
        var avg = ruler.measureText(text).width / Math.max(1, text.length);
        var colW = r.width;
        var cols = Number(ecs.columnCount) || (el.parentElement ? Number(getComputedStyle(el.parentElement).columnCount) || 1 : 1);
        fact.texts.push({ tag: el.tagName.toLowerCase(), text: text.slice(0, 80), size: parseFloat(ecs.fontSize), weight: parseInt(ecs.fontWeight, 10) || 400,
          color: ecs.color, bg: solid(el), word: word.slice(0, 40), longest: Math.round(longest), width: Math.round(el.clientWidth || r.width),
          chars: text.length >= 120 ? Math.round(colW / Math.max(1, avg)) : 0, cols: cols });
      });
      if (over) {
        var title = node.querySelector("h1, h2");
        if (title) {
          var tcs = getComputedStyle(title);
          ruler.font = tcs.fontWeight + " " + tcs.fontSize + " " + tcs.fontFamily;
          var big = 0, bigWord = "";
          ownText(title).split(" ").forEach(function (part) { var w = ruler.measureText(part).width; if (w > big) { big = w; bigWord = part; } });
          fact.texts.push({ tag: "h1", text: ownText(title).slice(0, 80), size: parseFloat(tcs.fontSize), weight: parseInt(tcs.fontWeight, 10) || 800, color: tcs.color, bg: "over-image", word: bigWord.slice(0, 40), longest: Math.round(big), width: Math.round(title.clientWidth), chars: 0, cols: 1 });
        }
      }
      node.querySelectorAll("img").forEach(function (img) {
        if (img.closest("[data-ua-node]") !== node) return;
        var r = img.getBoundingClientRect();
        fact.media.push({ w: Math.round(r.width), h: Math.round(r.height), nw: img.naturalWidth || 0, nh: img.naturalHeight || 0 });
      });
      nodes.push(fact);
    });
    var root = document.documentElement;
    return { width: root.clientWidth, scroll: root.scrollWidth, fold: window.innerHeight, nodes: nodes };
  }
  parent.postMessage({ type: "ed-ready", article: article }, "*");
  boxes();
  window.addEventListener("scroll", function () { boxes(); }, true);
})();
</script>"##;

#[cfg(test)]
mod tests {

    /// R3-W3: an off-screen preview gets no animation frames, so the guard answer may not wait on
    /// Stage 2 leftover: the speed gauge counts the layout stylesheet too.
    #[test]
    fn gauge_counts_layout_css() {
        let compiled = compile(&[sample()]);
        let plain = zones_with_layout(&compiled, 0);
        let with = zones_with_layout(&compiled, 40 * 1024);
        let first = |zones: &Value| zones["zones"][0]["with_extra_first_kb"].as_u64().unwrap();
        assert_eq!(first(&with), first(&plain) + 40);
        assert_eq!(with["layout_css_bytes"], 40 * 1024);
    }

    /// requestAnimationFrame alone (the 1440 frame at 390 never answered after a Fix).
    #[test]
    fn guard_answer_does_not_depend_on_animation_frames() {
        for script in [bridge_script("09"), JOURNAL_BRIDGE.to_string()] {
            let at = script.find("\"ed-guard\"").expect("guard handler");
            let handler = &script[at..at + 900];
            assert!(handler.contains("setTimeout(answer, 160)"), "{handler}");
            assert!(handler.contains("if (sent) return;"), "answers once");
        }
    }
    #[test]
    fn preview_drops_the_live_layout_stylesheet() {
        let html = r#"<head><link rel="stylesheet" href="/a.css"><link rel="stylesheet" href="/layout/ab.css" data-ua-layout></head>"#;
        let out = super::strip_layout_link(html);
        assert!(out.contains("/a.css"));
        assert!(!out.contains("data-ua-layout"));
    }

    #[test]
    fn preview_response_is_sandboxed_without_same_origin() {
        let response = super::html_page("<html></html>".into());
        let csp = response
            .headers()
            .get("content-security-policy")
            .expect("preview needs a CSP header")
            .to_str()
            .unwrap();
        assert!(csp.contains("sandbox"), "{csp}");
        assert!(csp.contains("allow-scripts"), "{csp}");
        assert!(!csp.contains("allow-same-origin"), "{csp}");
        assert!(csp.contains("frame-ancestors 'self'"), "{csp}");
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    }

    #[test]
    fn bridge_trusts_the_parent_window_not_an_origin() {
        let bridge = super::bridge_script("03");
        assert!(
            bridge.contains("event.source !== parent"),
            "bridge must check the sender window"
        );
        assert!(
            !bridge.contains("location.origin"),
            "an opaque origin is the string \"null\""
        );
    }

    /// Layout rules select `[data-ua-item]` / `[data-ua-template]` (crates/admin-bff/src/layout);
    /// the preview names the page scope even when the storefront does not.
    #[test]
    fn bridge_names_the_layout_scope_of_the_page() {
        let bridge = super::bridge_script("03");
        assert!(
            bridge.contains("page.setAttribute(\"data-ua-item\", sku)"),
            "{bridge}"
        );
        assert!(bridge.contains("page.setAttribute(\"data-ua-template\", template)"));
        assert!(bridge.contains("var template = \"goods\""));
        assert!(bridge.contains("style.textContent = tokenize(event.data.css);\n      boxes();"));
        assert!(bridge.contains("type: \"ed-boxes\""));
    }

    use super::*;

    fn sample() -> StyleRule {
        parse_rule(&json!({
            "element": "button",
            "scope": "product",
            "scope_key": "03",
            "props": {
                "model": "solid",
                "motion": "curtain",
                "curtain_color": "#FFFFFF",
                "curtain_dir": "right",
                "duration_ms": 450,
                "hover_text": "#141413",
                "font": "Manrope",
                "font_size": 12,
                "text_color": "#FFFFFF",
                "width_390": 280,
                "height_390": 48,
                "width_1440": 360,
                "height_1440": 48
            }
        }))
        .unwrap()
    }

    #[test]
    fn curtain_matches_the_live_button_and_keeps_both_widths() {
        let compiled = compile(&[sample()]);
        assert!(compiled
            .css
            .contains(r#"[data-ed="button"][data-sku="03"]"#));
        assert!(compiled.css.contains("cubic-bezier(.785,.135,.15,.86)"));
        assert!(compiled.css.contains("450ms"));
        assert!(compiled.css.contains("linear-gradient(#FFFFFF, #FFFFFF)"));
        assert!(compiled.css.contains("min-height: 48px"));
        assert!(compiled.css.contains("border-radius: 0"));
        assert!(compiled.css.contains("--ed-w390: 280px"));
        assert!(compiled.css.contains("--ed-w1440: 360px"));
        assert!(compiled.css.contains("prefers-reduced-motion"));
        assert!(compiled.css_bytes > 0);
        assert_eq!(compiled.font_extra_bytes, 0);
    }

    #[test]
    fn a_section_rule_for_one_template_does_not_reach_other_templates() {
        // The editor saves "all sections of this template" under the template id (goods), not "products".
        let mut rule = sample();
        rule.element = Element::Section;
        rule.scope = Scope::Template;
        rule.scope_key = "goods".into();
        let css = compile(&[rule]).css;
        assert!(css.contains(r#"#view-product[data-ed="section"][data-template="goods"]"#));
        assert!(!css.contains(r#"#view-product[data-ed="section"] {"#));
    }

    #[test]
    fn scopes_stack_template_then_category_then_product() {
        let mut template = sample();
        template.scope = Scope::Template;
        template.scope_key = "products".into();
        let mut category = sample();
        category.scope = Scope::Category;
        category.scope_key = "Kitchen".into();
        category.props.font = "Unbounded".into();
        let product = sample();
        let compiled = compile(&[product, category, template]);
        let template_at = compiled.css.find(r#"[data-ed="button"] {"#).unwrap();
        let category_at = compiled.css.find(r#"[data-category="Kitchen"]"#).unwrap();
        let product_at = compiled.css.find(r#"[data-sku="03"]"#).unwrap();
        assert!(template_at < category_at && category_at < product_at);
        assert_eq!(compiled.font_extra_bytes, UNBOUNDED_EXTRA_BYTES);
    }

    #[test]
    fn grid_and_role_gates() {
        let mut rule = sample();
        rule.props.width_1440 = Some(12);
        let mut raw = json!({
            "element": "button",
            "scope": "product",
            "scope_key": "03",
            "props": {
                "model": "solid",
                "motion": "curtain",
                "curtain_color": "#FFFFFF",
                "curtain_dir": "right",
                "duration_ms": 450,
                "hover_text": "#141413",
                "font": "Manrope",
                "font_size": 12,
                "text_color": "#FFFFFF",
                "width_1440": 12
            }
        });
        assert!(parse_rule(&raw).is_err());
        raw["props"]["width_1440"] = json!(360);
        raw["scope_key"] = json!("03;color");
        assert!(parse_rule(&raw).is_err());
        assert!(may_edit(Role::Owner) && may_edit(Role::Admin));
        assert!(!may_edit(Role::Manager) && !may_edit(Role::Editor) && !may_edit(Role::Viewer));
        assert!(may_publish(Role::Owner));
        assert!(!may_publish(Role::Admin) && !may_publish(Role::Manager));
        let zones = zones_with_layout(&compile(&[sample()]), 0);
        let blender = zones["zones"]
            .as_array()
            .unwrap()
            .iter()
            .find(|card| card["id"] == "blender")
            .unwrap();
        assert_eq!(blender["zone_first"], "heavy");
        assert_eq!(blender["first_kb"], 649);
        assert_eq!(zones["good_kb"], 350);
        assert_eq!(zones["heavy_kb"], 700);
    }

    #[test]
    fn unbounded_extra_is_the_real_woff2_sum() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../packages/shell/public/fonts");
        let css = std::fs::read_to_string(root.join("fonts.css")).unwrap();
        let mut total = 0u64;
        for block in css.split("@font-face") {
            if !block.contains("'Unbounded'") {
                continue;
            }
            let Some(url) = block.split("url(").nth(1) else {
                continue;
            };
            let name = url
                .split(')')
                .next()
                .unwrap()
                .trim()
                .trim_matches(['\'', '"']);
            let file = name.rsplit('/').next().unwrap();
            total += std::fs::metadata(root.join(file)).unwrap().len();
        }
        assert_eq!(total, UNBOUNDED_EXTRA_BYTES);
        assert!(total > 0);
    }

    #[test]
    fn preview_points_at_the_configured_storefront_assets() {
        let html = "<head><link href=\"/styles.css\"></head><body><img src=\"/assets/cards/a.png\" srcset=\"/a.png 1x, /b.png 2x\"></body>";
        let page = rewrite_preview(
            html,
            "acme-hand-blender-600-w",
            "03",
            "https://shop.example.com",
        );
        assert!(page.contains("https://shop.example.com/styles.css"));
        assert!(page.contains("https://shop.example.com/assets/cards/a.png"));
        assert!(page.contains("https://shop.example.com/b.png"));
        assert!(page.contains("/product/acme-hand-blender-600-w"));
        let proxied = rewrite_preview(html, "acme-hand-blender-600-w", "03", "/api/site/assets");
        assert!(proxied.contains("\"/api/site/assets/styles.css\""));
        assert!(proxied.contains("/api/site/assets/b.png 2x"));
        assert!(
            proxied.contains(crate::preview_token::PLACEHOLDER),
            "the boot script must carry the preview-token placeholder so JS-assigned URLs get pt="
        );
        assert!(
            proxied.contains("withToken") && proxied.contains("needsToken"),
            "abs() must attach the token for storefront scripts that set img.src"
        );
        assert_eq!(asset_base("http://127.0.0.1:4100"), "/api/site/assets");
        assert_eq!(
            asset_base("https://shop.example.com/"),
            "https://shop.example.com"
        );
        assert!(page.contains("#pdpAddToCartBtn"));
        assert!(!page
            .to_ascii_lowercase()
            .contains("content-security-policy"));
        assert_eq!(
            product_slug("03").as_deref(),
            Some("acme-hand-blender-600-w")
        );
        assert_eq!(preview_template("35"), "accessory");
        assert_eq!(product_slug("99"), None);
    }

    #[test]
    fn three_cards_match_the_demo_catalog() {
        let doc = cards_document();
        let cards = doc["cards"].as_array().unwrap();
        assert_eq!(cards.len(), 3);
        let catalog: Value =
            serde_json::from_str(include_str!("../../../fixtures/catalog/acme-catalog.json"))
                .unwrap();
        for card in cards {
            let item = catalog["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["sku"] == card["sku"])
                .unwrap();
            assert_eq!(card["name"], item["name"]);
            assert_eq!(card["price_amount"], item["price"]);
            assert_eq!(card["slug"], item["item"]["slug"]);
        }
        assert_eq!(doc["places"]["button"], 36);
        assert!(cards[1].get("parts").is_none());
        assert!(cards[2].get("parts").is_none());
    }

    fn with_background(variants: &[&str]) -> StyleRule {
        let mut rule = sample();
        rule.element = Element::Section;
        rule.props.extra.bg_image = Some("bg-1".into());
        rule.props.extra.bg_variants = variants.iter().map(|role| (*role).to_owned()).collect();
        rule
    }

    #[test]
    fn new_background_has_no_avif_source_and_old_avif_keeps_a_url() {
        let fresh = compile(&[with_background(&[
            "webp-1440",
            "webp-390",
            "png-1440",
            "png-390",
        ])]);
        assert!(fresh.css.contains("role=webp-1440"));
        assert!(!fresh.css.contains("avif"));
        assert!(!fresh.css.contains("image/avif"));
        assert!(!fresh.background_html.contains("image/avif"));
        assert!(!fresh.background_html.contains("srcset=\"\""));
        assert!(!fresh.background_html.contains("src=\"\""));
        assert!(fresh.background_html.contains("type=\"image/webp\""));
        assert!(fresh
            .background_html
            .contains("/api/editor/resources/bg-1/file?role=png-1440"));
        let kept = compile(&[with_background(&[
            "webp-1440",
            "webp-390",
            "avif-1440",
            "avif-390",
        ])]);
        assert!(kept.css.contains("type('image/avif')"));
        assert!(kept
            .css
            .contains("/api/editor/resources/bg-1/file?role=avif-1440"));
        assert!(kept.background_html.contains(
            "<source type=\"image/avif\" srcset=\"/api/editor/resources/bg-1/file?role=avif-1440 1440w, /api/editor/resources/bg-1/file?role=avif-390 390w\">"
        ));
        assert!(!kept.background_html.contains("srcset=\"\""));
        let none = Vec::<String>::new();
        let absent = background_picture("bg-1", &none);
        assert!(absent.is_empty());
        assert!(!absent.contains("image/avif"));
    }
}
