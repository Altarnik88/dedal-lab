//! Layout rules: the editor writes named steps for a slot, never pixels, selectors or raw CSS.
//! Every value that reaches the compiler is one of the constants below (`&'static str` picked
//! from a list) or a small integer checked against its range, so the CSS grammar is closed.

use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub const PHONE_MAX: u16 = 767;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Bp {
    Desktop,
    Phone,
}

impl Bp {
    pub const ALL: [Bp; 2] = [Bp::Desktop, Bp::Phone];
    pub fn as_str(self) -> &'static str {
        match self {
            Bp::Desktop => "desktop",
            Bp::Phone => "phone",
        }
    }
    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|bp| bp.as_str() == raw)
    }
}

/// Weakest first: a later level wins over an earlier one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    Template,
    Category,
    Item,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Template, Level::Category, Level::Item];
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Template => "template",
            Level::Category => "category",
            Level::Item => "item",
        }
    }
    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.as_str() == raw)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Row,
    Stack,
    Section,
    Text,
    Media,
    Action,
    Block,
    Run,
    Hero,
}

impl Kind {
    pub const ALL: [Kind; 9] = [
        Kind::Row,
        Kind::Stack,
        Kind::Section,
        Kind::Text,
        Kind::Media,
        Kind::Action,
        Kind::Block,
        Kind::Run,
        Kind::Hero,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Row => "row",
            Kind::Stack => "stack",
            Kind::Section => "section",
            Kind::Text => "text",
            Kind::Media => "media",
            Kind::Action => "action",
            Kind::Block => "block",
            Kind::Run => "run",
            Kind::Hero => "hero",
        }
    }
    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == raw)
    }
}

/// Cascade: phone inherits desktop of the same scope. BpLocal: tied to the grid of one breakpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inherit {
    Cascade,
    BpLocal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Prop {
    Split,
    Gap,
    PadBlock,
    Type,
    TypePx,
    Aspect,
    Order,
    Visible,
    Align,
    Place,
    Columns,
    DropCap,
    Wrap,
    Scrim,
    Sticky,
    Motion,
}

use Kind::*;

impl Prop {
    pub const ALL: [Prop; 16] = [
        Prop::Split,
        Prop::Gap,
        Prop::PadBlock,
        Prop::Type,
        Prop::TypePx,
        Prop::Aspect,
        Prop::Order,
        Prop::Visible,
        Prop::Align,
        Prop::Place,
        Prop::Columns,
        Prop::DropCap,
        Prop::Wrap,
        Prop::Scrim,
        Prop::Sticky,
        Prop::Motion,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Prop::Split => "split",
            Prop::Gap => "gap",
            Prop::PadBlock => "padBlock",
            Prop::Type => "type",
            Prop::TypePx => "typePx",
            Prop::Aspect => "aspect",
            Prop::Order => "order",
            Prop::Visible => "visible",
            Prop::Align => "align",
            Prop::Place => "place",
            Prop::Columns => "columns",
            Prop::DropCap => "dropCap",
            Prop::Wrap => "wrap",
            Prop::Scrim => "scrim",
            Prop::Sticky => "sticky",
            Prop::Motion => "motion",
        }
    }
    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|prop| prop.as_str() == raw)
    }
    pub fn kinds(self) -> &'static [Kind] {
        match self {
            Prop::Split => &[Row],
            Prop::Gap => &[Row, Stack, Section, Run],
            Prop::PadBlock => &[Section, Hero],
            Prop::Type => &[Text, Run, Hero, Action, Block],
            Prop::TypePx => &[Text, Hero],
            Prop::Aspect => &[Media, Hero],
            Prop::Order | Prop::Visible => &[Text, Media, Action, Block, Section, Stack],
            Prop::Align => &[Row, Stack, Text, Hero],
            Prop::Place => &[Block, Media, Run, Hero, Row],
            Prop::Columns | Prop::DropCap => &[Run],
            Prop::Wrap | Prop::Sticky => &[Media],
            Prop::Scrim => &[Hero],
            Prop::Motion => &[Text, Media, Action, Block, Section, Hero, Run],
        }
    }
    pub fn inherit(self) -> Inherit {
        match self {
            Prop::Split | Prop::Order | Prop::Place | Prop::Columns | Prop::Wrap | Prop::Sticky => {
                Inherit::BpLocal
            }
            _ => Inherit::Cascade,
        }
    }
}

pub const SPACE: [&str; 9] = ["none", "2xs", "xs", "s", "m", "l", "xl", "2xl", "3xl"];
pub const ASPECTS: [&str; 7] = ["auto", "1:1", "4:5", "3:4", "3:2", "16:9", "21:9"];
pub const ALIGN: [&str; 4] = ["start", "center", "end", "stretch"];
pub const PLACES: [&str; 4] = ["text", "inset", "wide", "full"];
pub const WRAP: [&str; 3] = ["none", "start", "end"];
pub const SCRIM: [&str; 3] = ["auto", "soft", "strong"];
pub const MOTION: [&str; 5] = ["none", "fade", "rise", "reveal", "parallax-lite"];
pub const SPEED: [&str; 3] = ["fast", "normal", "slow"];
pub const TRIGGER: [&str; 2] = ["enter", "load"];

/// A validated value. Strings are always one of the constant lists above.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Setting {
    /// Columns of 12 (desktop) or 4 (phone) given to the first child; `None` stacks.
    Split(Option<u8>),
    Gap(&'static str),
    PadBlock(&'static str),
    Type(i8),
    TypePx(u8),
    Aspect(&'static str),
    Order(i8),
    Visible(bool),
    Align(&'static str),
    Place(&'static str),
    Columns(u8),
    DropCap(u8),
    Wrap(&'static str),
    Scrim(&'static str),
    Sticky(bool),
    Motion {
        preset: &'static str,
        speed: &'static str,
        delay: u8,
        trigger: &'static str,
    },
}

impl Setting {
    pub fn prop(&self) -> Prop {
        match self {
            Setting::Split(_) => Prop::Split,
            Setting::Gap(_) => Prop::Gap,
            Setting::PadBlock(_) => Prop::PadBlock,
            Setting::Type(_) => Prop::Type,
            Setting::TypePx(_) => Prop::TypePx,
            Setting::Aspect(_) => Prop::Aspect,
            Setting::Order(_) => Prop::Order,
            Setting::Visible(_) => Prop::Visible,
            Setting::Align(_) => Prop::Align,
            Setting::Place(_) => Prop::Place,
            Setting::Columns(_) => Prop::Columns,
            Setting::DropCap(_) => Prop::DropCap,
            Setting::Wrap(_) => Prop::Wrap,
            Setting::Scrim(_) => Prop::Scrim,
            Setting::Sticky(_) => Prop::Sticky,
            Setting::Motion { .. } => Prop::Motion,
        }
    }

    pub fn value_json(&self) -> Value {
        match self {
            Setting::Split(None) => json!("stack"),
            Setting::Split(Some(cols)) => json!(cols),
            Setting::Gap(v)
            | Setting::PadBlock(v)
            | Setting::Aspect(v)
            | Setting::Align(v)
            | Setting::Place(v)
            | Setting::Wrap(v)
            | Setting::Scrim(v) => json!(v),
            Setting::Type(v) | Setting::Order(v) => json!(v),
            Setting::TypePx(v) | Setting::Columns(v) | Setting::DropCap(v) => json!(v),
            Setting::Visible(v) | Setting::Sticky(v) => json!(v),
            Setting::Motion {
                preset,
                speed,
                delay,
                trigger,
            } => json!({"preset": preset, "speed": speed, "delay": delay, "trigger": trigger}),
        }
    }
}

/// Stable slot id inside a template, e.g. `pdp.gallery`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(String);

impl NodeId {
    pub fn parse(raw: &str) -> Option<Self> {
        let mut chars = raw.chars();
        let first = chars.next()?;
        let ok = raw.len() <= 48
            && first.is_ascii_lowercase()
            && chars.all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '-')
            });
        ok.then(|| Self(raw.to_owned()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Template id, category slug or item sku.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScopeKey(String);

impl ScopeKey {
    pub fn parse(raw: &str) -> Option<Self> {
        let ok = !raw.is_empty()
            && raw.len() <= 48
            && raw
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
        ok.then(|| Self(raw.to_owned()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub level: Level,
    pub key: ScopeKey,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub node: NodeId,
    pub scope: Scope,
    pub bp: Bp,
    pub set: Setting,
    pub advanced: bool,
}

impl Rule {
    /// Identity: one rule per (node, prop, scope, bp).
    pub fn key(&self) -> String {
        rule_key(
            self.node.as_str(),
            self.set.prop(),
            self.scope.level,
            self.scope.key.as_str(),
            self.bp,
        )
    }

    pub fn to_json(&self) -> Value {
        let mut out = json!({
            "node": self.node.as_str(),
            "scope": {"level": self.scope.level.as_str(), "key": self.scope.key.as_str()},
            "bp": self.bp.as_str(),
            "set": {"prop": self.set.prop().as_str(), "value": self.set.value_json()},
        });
        if self.advanced {
            out["advanced"] = json!(true);
        }
        out
    }
}

pub fn rule_key(node: &str, prop: Prop, level: Level, key: &str, bp: Bp) -> String {
    format!(
        "{node}|{}|{}:{key}|{}",
        prop.as_str(),
        level.as_str(),
        bp.as_str()
    )
}

/// Identity parts of a rule key, validated the same way as a rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleId {
    pub node: NodeId,
    pub prop: Prop,
    pub scope: Scope,
    pub bp: Bp,
}

impl RuleId {
    pub fn parse(raw: &str) -> Option<Self> {
        let mut parts = raw.split('|');
        let node = NodeId::parse(parts.next()?)?;
        let prop = Prop::parse(parts.next()?)?;
        let (level, key) = parts.next()?.split_once(':')?;
        let bp = Bp::parse(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            node,
            prop,
            scope: Scope {
                level: Level::parse(level)?,
                key: ScopeKey::parse(key)?,
            },
            bp,
        })
    }
    pub fn key(&self) -> String {
        rule_key(
            self.node.as_str(),
            self.prop,
            self.scope.level,
            self.scope.key.as_str(),
            self.bp,
        )
    }
}

/// What exists on a page and what kind it is. Owned by the template, not by the editor.
#[derive(Clone, Debug, Default)]
pub struct SlotCatalog {
    pub slots: BTreeMap<String, Kind>,
}

impl SlotCatalog {
    pub fn from_pairs(pairs: &[(&str, Kind)]) -> Self {
        Self {
            slots: pairs
                .iter()
                .map(|(node, kind)| ((*node).to_owned(), *kind))
                .collect(),
        }
    }
    pub fn to_json(&self) -> Value {
        Value::Object(
            self.slots
                .iter()
                .map(|(node, kind)| (node.clone(), json!(kind.as_str())))
                .collect::<Map<_, _>>(),
        )
    }
}

/// Slots of the product page of the reference storefront (`data-ua-node` attributes).
pub const PRODUCT_SLOTS: [(&str, Kind); 8] = [
    ("pdp.hero", Row),
    ("pdp.gallery", Media),
    ("pdp.info", Stack),
    ("pdp.title", Text),
    ("pdp.desc", Text),
    ("pdp.price", Text),
    ("pdp.buy", Action),
    ("pdp.specs", Block),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub code: &'static str,
    pub node: String,
    pub detail: String,
}

impl Problem {
    fn new(code: &'static str, node: &str, detail: impl Into<String>) -> Self {
        Self {
            code,
            node: node.to_owned(),
            detail: detail.into(),
        }
    }
    pub fn to_json(&self) -> Value {
        json!({"code": self.code, "node": self.node, "detail": self.detail})
    }
}

fn pick(list: &'static [&'static str], value: &Value) -> Option<&'static str> {
    let raw = value.as_str()?;
    list.iter().copied().find(|item| *item == raw)
}

fn int(value: &Value, lo: i64, hi: i64) -> Option<i64> {
    let number = value.as_i64()?;
    (value.is_i64() || value.is_u64())
        .then_some(number)
        .filter(|n| (lo..=hi).contains(n))
}

fn only_keys(object: &Map<String, Value>, allowed: &[&str]) -> bool {
    object.keys().all(|key| allowed.contains(&key.as_str()))
}

/// Parse and validate one rule from the wire. Anything outside the grammar is a `Problem`.
pub fn parse_rule(raw: &Value, catalog: &SlotCatalog) -> Result<Rule, Problem> {
    let Some(object) = raw.as_object() else {
        return Err(Problem::new("shape", "?", "rule is not an object"));
    };
    let at = object.get("node").and_then(Value::as_str).unwrap_or("?");
    if !only_keys(object, &["node", "scope", "bp", "set", "advanced"]) {
        return Err(Problem::new("shape", at, "rule has unknown fields"));
    }
    let Some(node) = NodeId::parse(at) else {
        return Err(Problem::new("node", at, "node id is not a slot id"));
    };
    let Some(&kind) = catalog.slots.get(node.as_str()) else {
        return Err(Problem::new("node", at, "node is not in the template"));
    };
    let scope = object
        .get("scope")
        .and_then(Value::as_object)
        .filter(|scope| only_keys(scope, &["level", "key"]))
        .and_then(|scope| {
            Some(Scope {
                level: Level::parse(scope.get("level")?.as_str()?)?,
                key: ScopeKey::parse(scope.get("key")?.as_str()?)?,
            })
        });
    let Some(scope) = scope else {
        return Err(Problem::new("scope", at, "scope is not allowed"));
    };
    let Some(bp) = object.get("bp").and_then(Value::as_str).and_then(Bp::parse) else {
        return Err(Problem::new("bp", at, "unknown breakpoint"));
    };
    let advanced = match object.get("advanced") {
        None => false,
        Some(Value::Bool(flag)) => *flag,
        Some(_) => return Err(Problem::new("shape", at, "advanced is not a flag")),
    };
    let Some(set) = object
        .get("set")
        .and_then(Value::as_object)
        .filter(|set| only_keys(set, &["prop", "value"]))
    else {
        return Err(Problem::new("shape", at, "set is not an object"));
    };
    let Some(prop) = set
        .get("prop")
        .and_then(Value::as_str)
        .and_then(Prop::parse)
    else {
        return Err(Problem::new("prop", at, "property is not in the allowlist"));
    };
    if !prop.kinds().contains(&kind) {
        return Err(Problem::new(
            "kind",
            at,
            format!("{} does not apply to {}", prop.as_str(), kind.as_str()),
        ));
    }
    let value = set.get("value").unwrap_or(&Value::Null);
    let Some(set) = setting(prop, value, bp, advanced) else {
        return Err(Problem::new(
            "value",
            at,
            format!("{} value is not a step", prop.as_str()),
        ));
    };
    Ok(Rule {
        node,
        scope,
        bp,
        set,
        advanced,
    })
}

fn setting(prop: Prop, value: &Value, bp: Bp, advanced: bool) -> Option<Setting> {
    let desktop = bp == Bp::Desktop;
    Some(match prop {
        Prop::Split => {
            if value.as_str() == Some("stack") {
                Setting::Split(None)
            } else {
                let (lo, hi) = if desktop { (3, 9) } else { (1, 3) };
                Setting::Split(Some(int(value, lo, hi)? as u8))
            }
        }
        Prop::Gap => Setting::Gap(pick(&SPACE, value)?),
        Prop::PadBlock => Setting::PadBlock(pick(&SPACE, value)?),
        Prop::Type => Setting::Type(int(value, -1, 6)? as i8),
        Prop::TypePx => {
            if !advanced {
                return None;
            }
            Setting::TypePx(int(value, 12, 96)? as u8)
        }
        Prop::Aspect => Setting::Aspect(pick(&ASPECTS, value)?),
        Prop::Order => Setting::Order(int(value, -1, 9)? as i8),
        Prop::Visible => Setting::Visible(value.as_bool()?),
        Prop::Align => Setting::Align(pick(&ALIGN, value)?),
        Prop::Place => Setting::Place(pick(&PLACES, value)?),
        Prop::Columns => Setting::Columns(int(value, 1, if desktop { 3 } else { 1 })? as u8),
        Prop::DropCap => {
            let lines = int(value, 0, 3)?;
            if lines == 1 {
                return None;
            }
            Setting::DropCap(lines as u8)
        }
        Prop::Wrap => {
            let wrap = pick(&WRAP, value)?;
            if !desktop && wrap != "none" {
                return None;
            }
            Setting::Wrap(wrap)
        }
        Prop::Scrim => Setting::Scrim(pick(&SCRIM, value)?),
        Prop::Sticky => {
            let sticky = value.as_bool()?;
            if !desktop && sticky {
                return None;
            }
            Setting::Sticky(sticky)
        }
        Prop::Motion => {
            let motion = value.as_object()?;
            if motion.len() != 4 || !only_keys(motion, &["preset", "speed", "delay", "trigger"]) {
                return None;
            }
            Setting::Motion {
                preset: pick(&MOTION, motion.get("preset")?)?,
                speed: pick(&SPEED, motion.get("speed")?)?,
                delay: int(motion.get("delay")?, 0, 4)? as u8,
                trigger: pick(&TRIGGER, motion.get("trigger")?)?,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn product() -> SlotCatalog {
        SlotCatalog::from_pairs(&PRODUCT_SLOTS)
    }

    fn rule(node: &str, level: &str, key: &str, bp: &str, prop: &str, value: Value) -> Value {
        json!({"node": node, "scope": {"level": level, "key": key}, "bp": bp, "set": {"prop": prop, "value": value}})
    }

    fn code(raw: Value) -> &'static str {
        parse_rule(&raw, &product()).unwrap_err().code
    }

    #[test]
    fn accepts_a_split_step_and_round_trips() {
        let raw = rule("pdp.hero", "item", "03", "desktop", "split", json!(8));
        let parsed = parse_rule(&raw, &product()).unwrap();
        assert_eq!(parsed.set, Setting::Split(Some(8)));
        assert_eq!(parsed.to_json(), raw);
        assert_eq!(parsed.key(), "pdp.hero|split|item:03|desktop");
        assert_eq!(RuleId::parse(&parsed.key()).unwrap().key(), parsed.key());
    }

    #[test]
    fn rejects_unknown_prop() {
        assert_eq!(
            code(rule(
                "pdp.hero",
                "item",
                "03",
                "desktop",
                "background",
                json!("url(https://evil)")
            )),
            "prop"
        );
        assert_eq!(
            code(rule("pdp.hero", "item", "03", "desktop", "Gap", json!("m"))),
            "prop"
        );
    }

    #[test]
    fn rejects_value_outside_steps() {
        assert_eq!(
            code(rule(
                "pdp.hero",
                "item",
                "03",
                "desktop",
                "split",
                json!(11)
            )),
            "value"
        );
        assert_eq!(
            code(rule("pdp.hero", "item", "03", "phone", "split", json!(5))),
            "value"
        );
        assert_eq!(
            code(rule(
                "pdp.hero",
                "item",
                "03",
                "desktop",
                "split",
                json!(6.5)
            )),
            "value"
        );
        assert_eq!(
            code(rule(
                "pdp.hero",
                "item",
                "03",
                "desktop",
                "gap",
                json!("13px")
            )),
            "value"
        );
        assert_eq!(
            code(rule("pdp.title", "item", "03", "desktop", "type", json!(7))),
            "value"
        );
        assert_eq!(
            code(rule(
                "pdp.title",
                "item",
                "03",
                "desktop",
                "type",
                json!("5")
            )),
            "value"
        );
        assert_eq!(
            code(rule(
                "pdp.info",
                "item",
                "03",
                "desktop",
                "order",
                json!(-2)
            )),
            "value"
        );
    }

    #[test]
    fn rejects_kind_mismatch() {
        assert_eq!(
            code(rule(
                "pdp.title",
                "item",
                "03",
                "desktop",
                "split",
                json!(7)
            )),
            "kind"
        );
        assert_eq!(
            code(rule(
                "pdp.gallery",
                "item",
                "03",
                "desktop",
                "type",
                json!(3)
            )),
            "kind"
        );
        assert_eq!(
            code(rule(
                "pdp.hero",
                "item",
                "03",
                "desktop",
                "aspect",
                json!("1:1")
            )),
            "kind"
        );
    }

    /// The 11 payloads of `poc/model.test.ts`, adapted to the product slots of the reference store.
    #[test]
    fn rejects_selector_injection_in_node_and_scope_key() {
        let evil = [
            rule(
                "pdp.hero",
                "item",
                "03",
                "desktop",
                "gap",
                json!("1px;}body{display:none"),
            ),
            rule(
                "pdp.hero",
                "item",
                "03\"] *{x:y} [a=\"",
                "desktop",
                "gap",
                json!("m"),
            ),
            rule("pdp\"]{}*{", "item", "03", "desktop", "gap", json!("m")),
            rule(
                "pdp.hero",
                "item",
                "03",
                "desktop",
                "background",
                json!("url(https://evil)"),
            ),
            rule("pdp.title", "item", "03", "desktop", "typePx", json!(40)),
            json!({"node": "pdp.title", "scope": {"level": "item", "key": "03"}, "bp": "desktop", "set": {"prop": "typePx", "value": 400}, "advanced": true}),
            rule("pdp.title", "item", "03", "desktop", "split", json!(7)),
            rule("pdp.hero", "item", "03", "desktop", "split", json!(11)),
            rule("pdp.gallery", "item", "03", "phone", "wrap", json!("end")),
            rule("pdp.hero", "item", "03", "tablet", "gap", json!("m")),
            rule(
                "pdp.buy",
                "item",
                "03",
                "desktop",
                "motion",
                json!({"preset": "rise", "speed": "fast", "delay": 1, "trigger": "enter", "css": "x"}),
            ),
            // and a few more shapes a hand-made request could carry
            rule("pdp.hero", "item", "", "desktop", "gap", json!("m")),
            rule("pdp.hero", "site", "x", "desktop", "gap", json!("m")),
            json!({"node": "pdp.hero", "scope": {"level": "item", "key": "03", "css": "x"}, "bp": "desktop", "set": {"prop": "gap", "value": "m"}}),
            json!({"node": "pdp.hero", "scope": {"level": "item", "key": "03"}, "bp": "desktop", "set": {"prop": "gap", "value": "m", "raw": "x"}}),
            json!({"node": "pdp.hero", "scope": {"level": "item", "key": "03"}, "bp": "desktop", "set": {"prop": "gap", "value": "m"}, "selector": "body"}),
            rule("PDP", "item", "03", "desktop", "gap", json!("m")),
            rule(
                "pdp.gallery",
                "item",
                "03",
                "desktop",
                "aspect",
                json!("1:1;color:red"),
            ),
        ];
        for raw in evil {
            assert!(parse_rule(&raw, &product()).is_err(), "accepted: {raw}");
        }
        assert!(RuleId::parse("pdp.hero|gap|item:03\"]{|desktop").is_none());
        assert!(RuleId::parse("pdp.hero|gap|item:03|desktop|x").is_none());
    }

    #[test]
    fn type_px_needs_advanced() {
        assert_eq!(
            code(rule(
                "pdp.title",
                "item",
                "03",
                "desktop",
                "typePx",
                json!(40)
            )),
            "value"
        );
        let mut raw = rule("pdp.title", "item", "03", "desktop", "typePx", json!(40));
        raw["advanced"] = json!(true);
        assert_eq!(
            parse_rule(&raw, &product()).unwrap().set,
            Setting::TypePx(40)
        );
        raw["set"]["value"] = json!(11);
        assert_eq!(code(raw), "value");
    }
}
