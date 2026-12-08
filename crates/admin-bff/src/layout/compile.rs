//! Rules to CSS. Output is only custom properties from `emit`, inside cascade layers per scope and
//! container queries per breakpoint. The storefront's base CSS reads `--ua-l-*` with its own
//! defaults, so an empty rule set changes nothing. No `!important`, no raw values.

use super::model::{Bp, Inherit, Level, Rule, Setting, PHONE_MAX, SPACE};

pub const LAYERS: &str = "@layer ua-base, ua-template, ua-category, ua-item;\n";

/// Layout properties that a child must not inherit from its parent slot (a row gap is not the
/// gap of the stack inside it). `--ua-l-a`/`--ua-l-b` inherit on purpose: the row sets them,
/// its children read them.
pub const PROPERTIES: &str = concat!(
    "@property --ua-l-gap{syntax:\"*\";inherits:false}\n",
    "@property --ua-l-pad{syntax:\"*\";inherits:false}\n",
    "@property --ua-l-fs{syntax:\"*\";inherits:false}\n",
    "@property --ua-l-lh{syntax:\"*\";inherits:false}\n",
    "@property --ua-l-ratio{syntax:\"*\";inherits:false}\n",
    "@property --ua-l-order{syntax:\"*\";inherits:false}\n",
    "@property --ua-l-display{syntax:\"*\";inherits:false}\n",
    "@property --ua-l-align{syntax:\"*\";inherits:false}\n",
);

const SPACE_TOKEN: [(&str, &str); 9] = [
    ("0", "0px"),
    ("1", "4px"),
    ("3", "8px"),
    ("5", "12px"),
    ("7", "16px"),
    ("10", "24px"),
    ("12", "32px"),
    ("14", "48px"),
    ("16", "80px"),
];

/// Type scale: (token suffix, size, leading). Large steps are fluid on the page container width.
pub const TYPE_SCALE: [(&str, &str, &str); 8] = [
    ("m1", "13px", "1.5"),
    ("0", "16px", "1.5"),
    ("1", "18px", "1.45"),
    ("2", "20px", "1.4"),
    ("3", "24px", "1.3"),
    ("4", "clamp(24px,calc(20px + 1.2cqi),30px)", "1.25"),
    ("5", "clamp(28px,calc(22px + 1.8cqi),38px)", "1.18"),
    ("6", "clamp(32px,calc(24px + 2.6cqi),48px)", "1.1"),
];

fn space(step: &str) -> String {
    let index = SPACE.iter().position(|item| *item == step).unwrap_or(0);
    let (token, px) = SPACE_TOKEN[index];
    if token == "0" {
        return px.to_owned();
    }
    format!("var(--ua-space-{token},{px})")
}

fn place_cols(bp: Bp, place: &str) -> (&'static str, &'static str) {
    match (bp, place) {
        (_, "full") => ("full-start", "full-end"),
        (Bp::Desktop, "inset") => ("c4", "c10"),
        (Bp::Desktop, "wide") => ("c2", "c12"),
        (Bp::Desktop, _) => ("c3", "c11"),
        (Bp::Phone, _) => ("c1", "c5"),
    }
}

/// Custom properties for one validated setting.
pub fn emit(set: &Setting, bp: Bp) -> Vec<(&'static str, String)> {
    let total: u8 = if bp == Bp::Desktop { 12 } else { 4 };
    match set {
        Setting::Split(None) => vec![
            ("--ua-l-a", total.to_string()),
            ("--ua-l-b", total.to_string()),
        ],
        Setting::Split(Some(cols)) => vec![
            ("--ua-l-a", cols.to_string()),
            ("--ua-l-b", (total - cols).to_string()),
        ],
        Setting::Gap(step) => vec![("--ua-l-gap", space(step))],
        Setting::PadBlock(step) => vec![("--ua-l-pad", space(step))],
        Setting::Type(step) => {
            let (token, size, lead) = TYPE_SCALE[(*step + 1) as usize];
            vec![
                ("--ua-l-fs", format!("var(--ua-type-{token},{size})")),
                ("--ua-l-lh", format!("var(--ua-lead-{token},{lead})")),
            ]
        }
        Setting::TypePx(px) => vec![
            ("--ua-l-fs", format!("{px}px")),
            ("--ua-l-lh", "1.2".into()),
        ],
        Setting::Aspect(ratio) => vec![(
            "--ua-l-ratio",
            if *ratio == "auto" {
                "auto".into()
            } else {
                ratio.replace(':', " / ")
            },
        )],
        Setting::Order(order) => vec![("--ua-l-order", order.to_string())],
        Setting::Visible(shown) => vec![(
            "--ua-l-display",
            if *shown { "initial" } else { "none" }.into(),
        )],
        Setting::Align(align) => {
            // Journal hero: the text box moves with the align, and so does the scrim it needs
            // (`--uj-n{s,c,e}`: per-picture steps rendered by the storefront from the luma grid).
            let (y, need) = match *align {
                "start" => ("6%", "s"),
                "center" => ("30%", "c"),
                _ => ("54%", "e"),
            };
            vec![
                ("--ua-l-align", (*align).into()),
                ("--ua-l-y", y.into()),
                ("--ua-l-need", format!("var(--uj-n{need})")),
            ]
        }
        Setting::Place(place) => {
            let (start, end) = place_cols(bp, place);
            vec![("--ua-l-col-s", start.into()), ("--ua-l-col-e", end.into())]
        }
        Setting::Columns(cols) => vec![("--ua-l-cols", cols.to_string())],
        Setting::DropCap(lines) => {
            let value = |n: u8| {
                if n == 0 {
                    "normal".into()
                } else {
                    n.to_string()
                }
            };
            // Phone default: a drop cap is at most 2 lines (ARCH §8).
            vec![
                ("--ua-l-cap", value(*lines)),
                ("--ua-l-cap-p", value((*lines).min(2))),
                // No cap, no bold letter and no gap (the proto styles only data-cap 2/3).
                (
                    "--ua-l-cap-w",
                    if *lines == 0 { "inherit" } else { "800" }.into(),
                ),
                (
                    "--ua-l-cap-gap",
                    match *lines {
                        0 => "0px",
                        1 | 2 => "10px",
                        _ => "12px",
                    }
                    .into(),
                ),
            ]
        }
        Setting::Wrap(wrap) => vec![
            (
                "--ua-l-float",
                match *wrap {
                    "start" => "inline-start",
                    "end" => "inline-end",
                    _ => "none",
                }
                .into(),
            ),
            (
                "--ua-l-fw",
                if *wrap == "none" { "100%" } else { "42%" }.into(),
            ),
        ],
        Setting::Scrim(scrim) => vec![(
            "--ua-l-scrim",
            match *scrim {
                "strong" => "0.72",
                "soft" => "0.38",
                _ => "var(--ua-scrim-auto,0.55)",
            }
            .into(),
        )],
        Setting::Sticky(sticky) => vec![(
            "--ua-l-pos",
            if *sticky { "sticky" } else { "static" }.into(),
        )],
        Setting::Motion {
            preset,
            speed,
            delay,
            trigger,
        } => vec![
            (
                "--ua-m-name",
                if *preset == "none" {
                    "none".into()
                } else {
                    format!("ua-{preset}")
                },
            ),
            (
                "--ua-m-dur",
                match *speed {
                    "fast" => "240ms",
                    "slow" => "900ms",
                    _ => "480ms",
                }
                .into(),
            ),
            ("--ua-m-delay", format!("{}ms", u16::from(*delay) * 80)),
            (
                "--ua-m-timeline",
                if *trigger == "enter" {
                    "view()"
                } else {
                    "auto"
                }
                .into(),
            ),
        ],
    }
}

fn layer(level: Level) -> &'static str {
    match level {
        Level::Template => "ua-template",
        Level::Category => "ua-category",
        Level::Item => "ua-item",
    }
}

pub fn selector(rule: &Rule) -> String {
    // Both parts passed NodeId/ScopeKey parsing, so they cannot carry quotes, brackets or braces.
    format!(
        "[data-ua-{}=\"{}\"] [data-ua-node=\"{}\"]",
        rule.scope.level.as_str(),
        rule.scope.key.as_str(),
        rule.node.as_str()
    )
}

/// Deterministic: the same set of rules gives the same bytes in any input order.
pub fn compile(rules: &[Rule]) -> String {
    let mut sorted: Vec<&Rule> = rules.iter().collect();
    sorted.sort_by_key(|rule| rule.key());
    sorted.dedup_by_key(|rule| rule.key());
    let mut css = String::from(PROPERTIES);
    css.push_str(LAYERS);
    for level in Level::ALL {
        let mut always = Vec::new();
        let mut desktop_only = Vec::new();
        let mut phone = Vec::new();
        for rule in sorted.iter().filter(|rule| rule.scope.level == level) {
            let decl = emit(&rule.set, rule.bp)
                .into_iter()
                .map(|(name, value)| format!("{name}:{value}"))
                .collect::<Vec<_>>()
                .join(";");
            let line = format!("{}{{{decl}}}", selector(rule));
            match (rule.bp, rule.set.prop().inherit()) {
                (Bp::Phone, _) => phone.push(line),
                (Bp::Desktop, Inherit::BpLocal) => desktop_only.push(line),
                (Bp::Desktop, Inherit::Cascade) => always.push(line),
            }
        }
        if always.is_empty() && desktop_only.is_empty() && phone.is_empty() {
            continue;
        }
        css.push_str(&format!("@layer {}{{\n", layer(level)));
        if !always.is_empty() {
            css.push_str(&always.join("\n"));
            css.push('\n');
        }
        if !desktop_only.is_empty() {
            css.push_str(&format!(
                "@container ua-page (min-width:{}px){{\n{}\n}}\n",
                PHONE_MAX + 1,
                desktop_only.join("\n")
            ));
        }
        if !phone.is_empty() {
            css.push_str(&format!(
                "@container ua-page (max-width:{PHONE_MAX}px){{\n{}\n}}\n",
                phone.join("\n")
            ));
        }
        css.push_str("}\n");
    }
    css
}

#[cfg(test)]
mod tests {
    use super::super::model::{parse_rule, Prop, SlotCatalog, PRODUCT_SLOTS};
    use super::*;
    use serde_json::{json, Value};

    fn catalog() -> SlotCatalog {
        SlotCatalog::from_pairs(&PRODUCT_SLOTS)
    }

    fn rule(node: &str, level: &str, key: &str, bp: &str, prop: &str, value: Value) -> Rule {
        parse_rule(
            &json!({"node": node, "scope": {"level": level, "key": key}, "bp": bp, "set": {"prop": prop, "value": value}}),
            &catalog(),
        )
        .unwrap()
    }

    #[test]
    fn split_emits_a_and_rest() {
        let css = compile(&[rule("pdp.hero", "item", "03", "desktop", "split", json!(8))]);
        assert!(
            css.contains(
                "[data-ua-item=\"03\"] [data-ua-node=\"pdp.hero\"]{--ua-l-a:8;--ua-l-b:4}"
            ),
            "{css}"
        );
        let phone = compile(&[rule("pdp.hero", "item", "03", "phone", "split", json!(1))]);
        assert!(phone.contains("{--ua-l-a:1;--ua-l-b:3}"), "{phone}");
        let stack = compile(&[rule(
            "pdp.hero",
            "template",
            "goods",
            "desktop",
            "split",
            json!("stack"),
        )]);
        assert!(stack.contains("{--ua-l-a:12;--ua-l-b:12}"), "{stack}");
    }

    #[test]
    fn bp_local_goes_to_min_width_container() {
        let css = compile(&[
            rule("pdp.hero", "item", "03", "desktop", "split", json!(8)),
            rule("pdp.title", "item", "03", "desktop", "type", json!(5)),
            rule("pdp.title", "item", "03", "phone", "type", json!(3)),
        ]);
        let item = &css[css.find("@layer ua-item{").unwrap()..];
        let desktop = item.find("@container ua-page (min-width:768px){\n[data-ua-item=\"03\"] [data-ua-node=\"pdp.hero\"]{--ua-l-a:8").unwrap();
        let cascade = item
            .find("[data-ua-node=\"pdp.title\"]{--ua-l-fs:var(--ua-type-5,")
            .unwrap();
        let phone = item.find("@container ua-page (max-width:767px){\n[data-ua-item=\"03\"] [data-ua-node=\"pdp.title\"]{--ua-l-fs:var(--ua-type-3,24px)").unwrap();
        assert!(cascade < desktop && desktop < phone, "{css}");
    }

    #[test]
    fn item_layer_after_template_layer() {
        let css = compile(&[
            rule("pdp.hero", "item", "03", "desktop", "split", json!(8)),
            rule(
                "pdp.hero",
                "template",
                "goods",
                "desktop",
                "split",
                json!(5),
            ),
        ]);
        assert!(css.starts_with("@property"));
        let order = css.find(LAYERS).unwrap();
        let template = css.find("@layer ua-template{").unwrap();
        let item = css.find("@layer ua-item{").unwrap();
        assert!(order < template && template < item, "{css}");
    }

    #[test]
    fn output_is_deterministic_across_input_order() {
        let mut rules = vec![
            rule("pdp.hero", "item", "03", "desktop", "split", json!(8)),
            rule(
                "pdp.hero",
                "template",
                "goods",
                "desktop",
                "gap",
                json!("2xl"),
            ),
            rule(
                "pdp.title",
                "category",
                "kitchen",
                "desktop",
                "type",
                json!(5),
            ),
            rule("pdp.info", "item", "03", "phone", "order", json!(-1)),
        ];
        let first = compile(&rules);
        rules.reverse();
        assert_eq!(first, compile(&rules));
        rules.rotate_left(1);
        assert_eq!(first, compile(&rules));
    }

    #[test]
    fn no_important_in_output() {
        let css = compile(&random_rules(500, 7));
        assert!(!css.contains("!important"));
        assert!(!css.to_ascii_lowercase().contains("url("));
    }

    /// Deterministic generator of valid rules over the whole vocabulary.
    fn random_rules(count: usize, seed: u64) -> Vec<Rule> {
        let mut state = seed;
        let mut next = move |n: usize| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((state >> 33) as usize) % n
        };
        let catalog = catalog();
        let nodes: Vec<&String> = catalog.slots.keys().collect();
        let keys = ["03", "09", "35", "goods", "accessory", "kitchen", "a_b-C9"];
        let levels = ["template", "category", "item"];
        let mut out = Vec::new();
        while out.len() < count {
            let prop = Prop::ALL[next(Prop::ALL.len())];
            let bp = if next(2) == 0 { "desktop" } else { "phone" };
            let value = match prop {
                Prop::Split => json!(if next(4) == 0 {
                    json!("stack")
                } else {
                    json!(next(9) + 1)
                }),
                Prop::Gap | Prop::PadBlock => json!(SPACE[next(SPACE.len())]),
                Prop::Type => json!(next(8) as i64 - 1),
                Prop::TypePx => json!(next(100)),
                Prop::Aspect => json!(super::super::model::ASPECTS[next(7)]),
                Prop::Order => json!(next(11) as i64 - 1),
                Prop::Visible | Prop::Sticky => json!(next(2) == 0),
                Prop::Align => json!(super::super::model::ALIGN[next(4)]),
                Prop::Place => json!(super::super::model::PLACES[next(4)]),
                Prop::Columns | Prop::DropCap => json!(next(4)),
                Prop::Wrap => json!(super::super::model::WRAP[next(3)]),
                Prop::Scrim => json!(super::super::model::SCRIM[next(3)]),
                Prop::Motion => {
                    json!({"preset": super::super::model::MOTION[next(5)], "speed": super::super::model::SPEED[next(3)], "delay": next(5), "trigger": super::super::model::TRIGGER[next(2)]})
                }
            };
            let raw = json!({
                "node": nodes[next(nodes.len())],
                "scope": {"level": levels[next(3)], "key": keys[next(keys.len())]},
                "bp": bp,
                "set": {"prop": prop.as_str(), "value": value},
                "advanced": next(2) == 0,
            });
            if let Ok(rule) = parse_rule(&raw, &catalog) {
                out.push(rule);
            }
        }
        out
    }

    /// Every line of compiled CSS for 500 random valid rules belongs to a tiny closed grammar.
    #[test]
    fn grammar_only() {
        let css = compile(&random_rules(500, 42));
        let value = |v: &str| {
            let simple = |v: &str| {
                !v.is_empty()
                    && v.chars().all(|c| {
                        c.is_ascii_alphanumeric()
                            || matches!(c, '-' | '.' | ' ' | '/' | '(' | ')' | ',' | '+' | '%')
                    })
            };
            simple(v)
        };
        let mut rules_seen = 0;
        for line in css.lines() {
            if line.starts_with("@property --ua-l-")
                && line.ends_with("{syntax:\"*\";inherits:false}")
            {
                continue;
            }
            if line == LAYERS.trim_end()
                || line == "}"
                || line.starts_with("@layer ua-") && line.ends_with('{') && line.len() < 20
                || line == "@container ua-page (min-width:768px){"
                || line == "@container ua-page (max-width:767px){"
            {
                continue;
            }
            let (sel, rest) = line.split_once('{').expect(line);
            let decls = rest.strip_suffix('}').expect(line);
            let parts: Vec<&str> = sel.split('"').collect();
            assert_eq!(parts.len(), 5, "{line}");
            assert!(
                parts[0].starts_with("[data-ua-") && parts[0].ends_with('='),
                "{line}"
            );
            assert!(
                parts[1]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
                "{line}"
            );
            assert_eq!(parts[2], "] [data-ua-node=", "{line}");
            assert!(
                parts[3]
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.'),
                "{line}"
            );
            assert_eq!(parts[4], "]", "{line}");
            for decl in decls.split(';') {
                let (name, v) = decl.split_once(':').expect(decl);
                assert!(
                    name.starts_with("--ua-l-") || name.starts_with("--ua-m-"),
                    "{decl}"
                );
                assert!(value(v), "{decl}");
            }
            rules_seen += 1;
        }
        assert!(rules_seen > 100, "{rules_seen}");
        assert!(!css.contains(";;") && !css.contains("!important") && !css.contains('<'));
    }
}
