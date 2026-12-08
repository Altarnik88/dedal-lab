//! Guardrails of a layout release (ARCH §6, ux-spec §7). Two sources feed one verdict:
//! static checks on the rules (here, trusted) and layout checks measured by the bridge script in
//! the preview frame at 390 and 1440 (reported by the shell, untrusted, schema-checked and stored
//! per draft revision and CSS hash). Publishing needs a fresh report for every touched scope at both
//! widths and no errors. Warnings and notes never block. A weight error can be confirmed by the
//! owner, as the old editor's `published_over_budget` can.

use super::model::{Kind, Level, Prop, Rule, ScopeKey, Setting, SlotCatalog};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Widths every touched scope is checked at (phone container 390, desktop 1440).
pub const WIDTHS: [i64; 2] = [390, 1440];
pub const MAX_FINDINGS: usize = 200;
pub const MAX_REPORT_BYTES: usize = 64 * 1024;

/// Codes the frame may report (ux-spec §7). Anything else is refused.
pub const CODES: [&str; 11] = [
    "contrast",
    "target",
    "overflow",
    "primary",
    "measure",
    "weight",
    "conflict",
    "legibility",
    "motion",
    "stagger",
    "media",
];

pub const LEVELS: [&str; 3] = ["error", "warning", "note"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub code: &'static str,
    pub level: &'static str,
    pub node: String,
    pub width: i64,
    pub detail: String,
}

impl Finding {
    pub fn to_json(&self) -> Value {
        json!({"code": self.code, "level": self.level, "node": self.node, "width": self.width, "detail": self.detail})
    }
    fn blocks(&self, confirm_weight: bool) -> bool {
        self.level == "error" && !(confirm_weight && self.code == "weight")
    }
}

fn error(code: &'static str, node: &str, detail: impl Into<String>) -> Finding {
    Finding {
        code,
        level: "error",
        node: node.to_owned(),
        width: 0,
        detail: detail.into(),
    }
}

/// Checks that need only the rules: the primary action stays visible and carries no motion,
/// exclusive properties are not combined (ARCH §4.3).
pub fn static_findings(rules: &[Rule], catalog: &SlotCatalog) -> Vec<Finding> {
    let mut out = Vec::new();
    for rule in rules {
        let kind = catalog.slots.get(rule.node.as_str()).copied();
        if kind == Some(Kind::Action) {
            if rule.set == Setting::Visible(false) {
                out.push(error(
                    "primary",
                    rule.node.as_str(),
                    format!(
                        "the main action is hidden at {} {} ({})",
                        rule.scope.level.as_str(),
                        rule.scope.key.as_str(),
                        rule.bp.as_str()
                    ),
                ));
            }
            if matches!(rule.set, Setting::Motion { preset, .. } if preset != "none") {
                out.push(error(
                    "motion",
                    rule.node.as_str(),
                    "motion is never applied to the main action",
                ));
            }
        }
        if rule.set == Setting::Sticky(true) {
            let parallax = rules.iter().any(|other| {
                other.node == rule.node
                    && other.scope == rule.scope
                    && matches!(
                        other.set,
                        Setting::Motion {
                            preset: "parallax-lite",
                            ..
                        }
                    )
            });
            if parallax {
                out.push(error(
                    "conflict",
                    rule.node.as_str(),
                    "sticky and parallax-lite on the same picture",
                ));
            }
        }
        if let Setting::Wrap(side) = rule.set {
            if side != "none" {
                // A wrapped figure lives inside a run: `<run>.<figure>` (docs/journal.md).
                let run = rule.node.as_str().rsplit_once('.').map(|(run, _)| run);
                let columns = rules.iter().any(|other| {
                    Some(other.node.as_str()) == run
                        && other.scope == rule.scope
                        && other.bp == rule.bp
                        && matches!(other.set, Setting::Columns(n) if n > 1)
                });
                if columns {
                    out.push(error(
                        "conflict",
                        rule.node.as_str(),
                        "text wrap inside a run with more than one column",
                    ));
                }
            }
        }
    }
    out
}

/// One page the frame measured: `template|category|sku` (category may be empty).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Sample {
    pub template: String,
    pub category: String,
    pub item: String,
}

pub fn parse_sample(raw: &str) -> Option<Sample> {
    let mut parts = raw.split('|');
    let template = ScopeKey::parse(parts.next()?)?;
    let category = parts.next()?;
    let item = ScopeKey::parse(parts.next()?)?;
    if parts.next().is_some() || (!category.is_empty() && ScopeKey::parse(category).is_none()) {
        return None;
    }
    Some(Sample {
        template: template.as_str().to_owned(),
        category: category.to_owned(),
        item: item.as_str().to_owned(),
    })
}

impl Sample {
    pub fn key(&self) -> String {
        format!("{}|{}|{}", self.template, self.category, self.item)
    }
    fn covers(&self, level: Level, key: &str) -> bool {
        match level {
            Level::Item => self.item == key,
            Level::Category => self.category == key,
            Level::Template => self.template == key,
        }
    }
}

fn clean(raw: Option<&str>, max: usize) -> String {
    raw.unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect()
}

/// Findings of one frame report. Closed codes and levels, bounded size, plain text only.
pub fn parse_findings(raw: &Value, width: i64) -> Result<Vec<Finding>, &'static str> {
    let list = raw.as_array().ok_or("findings is not a list")?;
    if list.len() > MAX_FINDINGS {
        return Err("too many findings");
    }
    let mut out = Vec::with_capacity(list.len());
    for item in list {
        let object = item.as_object().ok_or("finding is not an object")?;
        let code = object
            .get("code")
            .and_then(Value::as_str)
            .and_then(|code| CODES.iter().copied().find(|known| *known == code))
            .ok_or("unknown finding code")?;
        let level = object
            .get("level")
            .and_then(Value::as_str)
            .and_then(|level| LEVELS.iter().copied().find(|known| *known == level))
            .ok_or("unknown finding level")?;
        out.push(Finding {
            code,
            level,
            node: clean(object.get("node").and_then(Value::as_str), 48),
            width,
            detail: clean(object.get("detail").and_then(Value::as_str), 200),
        });
    }
    Ok(out)
}

/// Scopes whose rules differ between the draft and the live release.
pub fn touched(draft: &[Rule], live: &[Rule]) -> BTreeSet<(Level, String)> {
    let index = |rules: &[Rule]| -> BTreeMap<String, Value> {
        rules
            .iter()
            .map(|rule| (rule.key(), rule.to_json()))
            .collect()
    };
    let (now, before) = (index(draft), index(live));
    let mut out = BTreeSet::new();
    for rule in draft.iter().chain(live.iter()) {
        let key = rule.key();
        if now.get(&key) != before.get(&key) {
            out.insert((rule.scope.level, rule.scope.key.as_str().to_owned()));
        }
    }
    out
}

pub struct Report {
    pub sample: Sample,
    pub width: i64,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Default)]
pub struct Verdict {
    pub blocking: Vec<Finding>,
    pub findings: Vec<Finding>,
    pub missing: Vec<String>,
}

impl Verdict {
    pub fn ok(&self) -> bool {
        self.blocking.is_empty() && self.missing.is_empty()
    }
    pub fn to_json(&self) -> Value {
        json!({
            "blocking": self.blocking.iter().map(Finding::to_json).collect::<Vec<_>>(),
            "findings": self.findings.iter().map(Finding::to_json).collect::<Vec<_>>(),
            "missing": self.missing,
        })
    }
}

/// Publish decision: static errors, a fresh report per touched scope at both widths, frame errors.
pub fn decide(
    statics: Vec<Finding>,
    scopes: &BTreeSet<(Level, String)>,
    reports: &[Report],
    confirm_weight: bool,
) -> Verdict {
    let mut verdict = Verdict::default();
    for (level, key) in scopes {
        for width in WIDTHS {
            let seen = reports
                .iter()
                .any(|report| report.width == width && report.sample.covers(*level, key));
            if !seen {
                verdict
                    .missing
                    .push(format!("{} {key} at {width}", level.as_str()));
            }
        }
    }
    let mut all = statics;
    for report in reports {
        all.extend(report.findings.iter().cloned());
    }
    for finding in all {
        if finding.blocks(confirm_weight) {
            verdict.blocking.push(finding.clone());
        }
        verdict.findings.push(finding);
    }
    verdict
}

/// Rules with an unset primary-action visibility: used by the one-click fix "show it".
pub fn primary_hidden(rules: &[Rule], catalog: &SlotCatalog) -> Vec<String> {
    rules
        .iter()
        .filter(|rule| {
            rule.set.prop() == Prop::Visible
                && rule.set == Setting::Visible(false)
                && catalog.slots.get(rule.node.as_str()) == Some(&Kind::Action)
        })
        .map(Rule::key)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::model::{parse_rule, PRODUCT_SLOTS};

    fn product() -> SlotCatalog {
        SlotCatalog::from_pairs(&PRODUCT_SLOTS)
    }

    fn rule(node: &str, level: &str, key: &str, bp: &str, prop: &str, value: Value) -> Rule {
        parse_rule(
            &json!({"node": node, "scope": {"level": level, "key": key}, "bp": bp, "set": {"prop": prop, "value": value}}),
            &product(),
        )
        .unwrap()
    }

    fn report(sample: &str, width: i64, findings: Value) -> Report {
        Report {
            sample: parse_sample(sample).unwrap(),
            width,
            findings: parse_findings(&findings, width).unwrap(),
        }
    }

    #[test]
    fn hidden_primary_action_is_a_static_error() {
        let rules = [rule(
            "pdp.buy",
            "item",
            "03",
            "phone",
            "visible",
            json!(false),
        )];
        let found = static_findings(&rules, &product());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].code, "primary");
        assert_eq!(primary_hidden(&rules, &product()).len(), 1);
        let shown = [rule(
            "pdp.title",
            "item",
            "03",
            "phone",
            "visible",
            json!(false),
        )];
        assert!(static_findings(&shown, &product()).is_empty());
    }

    #[test]
    fn publish_needs_both_widths_for_every_touched_scope() {
        let draft = [
            rule("pdp.hero", "item", "03", "desktop", "split", json!(8)),
            rule(
                "pdp.title",
                "template",
                "goods",
                "desktop",
                "type",
                json!(5),
            ),
        ];
        let scopes = touched(&draft, &[]);
        assert_eq!(scopes.len(), 2);
        let only_desktop = [report("goods|Kitchen|03", 1440, json!([]))];
        let verdict = decide(Vec::new(), &scopes, &only_desktop, false);
        assert!(!verdict.ok());
        assert_eq!(
            verdict.missing,
            vec!["template goods at 390", "item 03 at 390"]
        );
        let both = [
            report("goods|Kitchen|03", 1440, json!([])),
            report("goods|Kitchen|03", 390, json!([])),
        ];
        assert!(decide(Vec::new(), &scopes, &both, false).ok());
    }

    #[test]
    fn errors_block_warnings_do_not_weight_can_be_confirmed() {
        let scopes = touched(
            &[rule("pdp.hero", "item", "03", "desktop", "split", json!(8))],
            &[],
        );
        let reports = [
            report(
                "goods|Kitchen|03",
                1440,
                json!([{"code": "weight", "level": "error", "node": "pdp.gallery", "detail": "737 KB"}]),
            ),
            report(
                "goods|Kitchen|03",
                390,
                json!([{"code": "measure", "level": "warning", "node": "pdp.desc"}]),
            ),
        ];
        let verdict = decide(Vec::new(), &scopes, &reports, false);
        assert_eq!(verdict.blocking.len(), 1);
        assert_eq!(verdict.findings.len(), 2);
        assert!(decide(Vec::new(), &scopes, &reports, true).ok());
    }

    #[test]
    fn unchanged_rules_touch_nothing() {
        let rules = [rule("pdp.hero", "item", "03", "desktop", "split", json!(8))];
        assert!(touched(&rules, &rules).is_empty());
        let other = [rule("pdp.hero", "item", "03", "desktop", "split", json!(7))];
        assert_eq!(touched(&rules, &other).len(), 1);
    }

    #[test]
    fn reports_are_closed_and_bounded() {
        assert!(parse_findings(&json!([{"code": "script", "level": "error"}]), 390).is_err());
        assert!(parse_findings(&json!([{"code": "target", "level": "fatal"}]), 390).is_err());
        let long = "x".repeat(500);
        let parsed = parse_findings(
            &json!([{"code": "target", "level": "error", "detail": long, "node": "<b>\u{0007}"}]),
            390,
        )
        .unwrap();
        assert_eq!(parsed[0].detail.len(), 200);
        assert_eq!(parsed[0].node, "<b>");
        assert!(parse_sample("goods|Kitchen|03").is_some());
        assert!(parse_sample("goods||03").is_some());
        assert!(parse_sample("goods|Kit chen|03").is_none());
        assert!(parse_sample("goods|Kitchen").is_none());
    }
}
