//! Which rule wins for one (node, prop, bp) on one page. Mirrors what `@layer` order plus
//! `@container` produce in the browser, so the inspector can say where a value comes from.
//!   cascade:  item.bp > item.desktop > category.bp > category.desktop > template.bp > template.desktop
//!   bp-local: item.bp > category.bp > template.bp

use super::model::{Bp, Inherit, Level, Prop, Rule};

#[derive(Clone, Debug, Default)]
pub struct Context {
    pub template: String,
    pub category: Option<String>,
    pub item: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved<'a> {
    pub rule: &'a Rule,
    pub level: Level,
    pub bp: Bp,
}

pub fn resolve<'a>(
    rules: &'a [Rule],
    ctx: &Context,
    node: &str,
    prop: Prop,
    bp: Bp,
) -> Option<Resolved<'a>> {
    let bps: &[Bp] = if bp == Bp::Phone && prop.inherit() == Inherit::Cascade {
        &[Bp::Phone, Bp::Desktop]
    } else if bp == Bp::Phone {
        &[Bp::Phone]
    } else {
        &[Bp::Desktop]
    };
    for level in Level::ALL.into_iter().rev() {
        let key = match level {
            Level::Template => Some(ctx.template.as_str()),
            Level::Category => ctx.category.as_deref(),
            Level::Item => ctx.item.as_deref(),
        };
        let Some(key) = key else { continue };
        for &at in bps {
            let hit = rules.iter().rev().find(|rule| {
                rule.node.as_str() == node
                    && rule.set.prop() == prop
                    && rule.bp == at
                    && rule.scope.level == level
                    && rule.scope.key.as_str() == key
            });
            if let Some(rule) = hit {
                return Some(Resolved {
                    rule,
                    level,
                    bp: at,
                });
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::super::compile::compile;
    use super::super::model::{parse_rule, SlotCatalog, PRODUCT_SLOTS};
    use super::*;
    use serde_json::{json, Value};

    fn rule(node: &str, level: &str, key: &str, bp: &str, prop: &str, value: Value) -> Rule {
        parse_rule(
            &json!({"node": node, "scope": {"level": level, "key": key}, "bp": bp, "set": {"prop": prop, "value": value}}),
            &SlotCatalog::from_pairs(&PRODUCT_SLOTS),
        )
        .unwrap()
    }

    fn ctx(item: &str) -> Context {
        Context {
            template: "goods".into(),
            category: Some("kitchen".into()),
            item: Some(item.into()),
        }
    }

    fn base() -> Vec<Rule> {
        vec![
            rule(
                "pdp.hero",
                "template",
                "goods",
                "desktop",
                "split",
                json!(5),
            ),
            rule(
                "pdp.hero",
                "template",
                "goods",
                "desktop",
                "gap",
                json!("xl"),
            ),
            rule(
                "pdp.title",
                "template",
                "goods",
                "desktop",
                "type",
                json!(4),
            ),
            rule("pdp.title", "template", "goods", "phone", "type", json!(2)),
        ]
    }

    /// The precedence table, one row per case.
    #[test]
    fn precedence_table() {
        let mut rules = base();
        rules.push(rule("pdp.hero", "item", "03", "desktop", "split", json!(8)));
        rules.push(rule(
            "pdp.title",
            "category",
            "kitchen",
            "desktop",
            "type",
            json!(5),
        ));
        rules.push(rule("pdp.title", "item", "09", "phone", "type", json!(3)));
        let at = |item: &str, node: &str, prop: Prop, bp: Bp| {
            resolve(&rules, &ctx(item), node, prop, bp)
                .map(|hit| (hit.rule.set.value_json(), hit.level, hit.bp))
        };
        let cases = [
            (
                "03",
                "pdp.hero",
                Prop::Split,
                Bp::Desktop,
                Some((json!(8), Level::Item, Bp::Desktop)),
            ),
            (
                "09",
                "pdp.hero",
                Prop::Split,
                Bp::Desktop,
                Some((json!(5), Level::Template, Bp::Desktop)),
            ),
            ("03", "pdp.hero", Prop::Split, Bp::Phone, None),
            (
                "03",
                "pdp.title",
                Prop::Type,
                Bp::Desktop,
                Some((json!(5), Level::Category, Bp::Desktop)),
            ),
            (
                "03",
                "pdp.title",
                Prop::Type,
                Bp::Phone,
                Some((json!(5), Level::Category, Bp::Desktop)),
            ),
            (
                "09",
                "pdp.title",
                Prop::Type,
                Bp::Phone,
                Some((json!(3), Level::Item, Bp::Phone)),
            ),
            (
                "03",
                "pdp.hero",
                Prop::Gap,
                Bp::Phone,
                Some((json!("xl"), Level::Template, Bp::Desktop)),
            ),
        ];
        for (item, node, prop, bp, want) in cases {
            assert_eq!(
                at(item, node, prop, bp),
                want,
                "{item} {node} {prop:?} {bp:?}"
            );
        }
    }

    /// Golden fixture shared with the shell (`packages/shell/src/modules/layout/model.test.ts`):
    /// same rules give the same CSS bytes and the same resolved map in Rust and TypeScript.
    /// `UA_UPDATE_LAYOUT_GOLDEN=1 cargo test -p admin-bff golden` rewrites it.
    #[test]
    fn golden_fixture_matches() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/layout/golden.json"
        );
        let mut rules = base();
        rules.extend([
            rule("pdp.hero", "item", "03", "desktop", "split", json!(8)),
            rule("pdp.hero", "item", "03", "phone", "split", json!("stack")),
            rule(
                "pdp.title",
                "category",
                "kitchen",
                "desktop",
                "type",
                json!(5),
            ),
            rule("pdp.info", "item", "03", "phone", "order", json!(-1)),
            rule(
                "pdp.gallery",
                "template",
                "goods",
                "desktop",
                "aspect",
                json!("4:5"),
            ),
            rule("pdp.buy", "item", "35", "desktop", "visible", json!(true)),
            rule(
                "pdp.desc",
                "item",
                "03",
                "desktop",
                "motion",
                json!({"preset": "rise", "speed": "slow", "delay": 2, "trigger": "enter"}),
            ),
        ]);
        let mut resolved = Vec::new();
        for item in ["03", "09", "35"] {
            for (node, _) in PRODUCT_SLOTS {
                for prop in Prop::ALL {
                    for bp in Bp::ALL {
                        if let Some(hit) = resolve(&rules, &ctx(item), node, prop, bp) {
                            resolved.push(json!({
                                "item": item, "node": node, "prop": prop.as_str(), "bp": bp.as_str(),
                                "value": hit.rule.set.value_json(), "level": hit.level.as_str(), "from": hit.bp.as_str(),
                            }));
                        }
                    }
                }
            }
        }
        let golden = json!({
            "context": {"template": "goods", "category": "kitchen", "items": ["03", "09", "35"]},
            "rules": rules.iter().map(Rule::to_json).collect::<Vec<_>>(),
            "css": compile(&rules),
            "resolved": resolved,
        });
        let text = serde_json::to_string_pretty(&golden).unwrap() + "\n";
        if std::env::var_os("UA_UPDATE_LAYOUT_GOLDEN").is_some() {
            std::fs::create_dir_all(std::path::Path::new(path).parent().unwrap()).unwrap();
            std::fs::write(path, &text).unwrap();
        }
        let stored = std::fs::read_to_string(path)
            .expect("golden fixture; run with UA_UPDATE_LAYOUT_GOLDEN=1");
        assert_eq!(stored, text, "layout golden fixture is stale");
    }
}
