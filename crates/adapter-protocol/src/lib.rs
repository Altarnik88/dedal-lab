mod compat;
mod contrast;
mod document;
mod document_v2;
mod document_v3;
mod generate;
mod generated;
mod problem;
mod schema;
mod sign;
mod speed;

pub use compat::{
    assess_manifest, check_minor_additive, mutations_allowed, AdapterCompat, CompatError,
};
pub use contrast::{check_text_on_white, contrast_ratio, parse_hex, ContrastError, Rgb};
pub use document::{validate_document, CheckedDocument, DocumentError, DOCUMENT_CSP};
pub use document_v2::{allows_document_v2, project_document, validate_for_write};
pub use document_v3::{
    hero_luma, hero_needs, kind_of, new_block_id, parse_luma, scrim_needed, scrim_step,
    upgrade_v2_to_v3, v3_nodes, valid_block_id, validate_v3, UpgradeRule, PRESETS, SCHEMA_V3,
};
pub use generate::render_page_writes;
pub use generated::{PageWriteV10, PageWriteV11};
pub use problem::Problem;
pub use schema::{
    parse_page_document, project_write, reject_secret_fields, secret_projection, validate_instance,
    PageDocument, SchemaError,
};
pub use sign::{
    authenticate, canonical, check_lifetime_bounds, check_time_window, content_sha256,
    normalize_authority, sign, verify, BoundRequest, SignError, SignInput, SignedHeaders,
    SigningKey, MAX_LIFETIME_SECS, SIG_VERSION,
};
pub use speed::{
    bytes_to_kb, estimate_seconds, estimate_tenths, lighten_hint, over_kb, speed_zone, SpeedBudget,
    SpeedParts, BITS_PER_MBIT, BYTES_PER_KB, SLOW_4G_MBIT,
};

pub const REQUIRED_CAPABILITIES: [&str; 3] = ["page.read", "page.draft", "page.publish"];
pub const OPTIONAL_V11_CAPABILITY: &str = "page.export";
pub const ADMIN_PROTOCOL: &str = "1.1.0";

pub fn page_write_schema(version: &str) -> serde_json::Value {
    let minor = version
        .strip_prefix("1.")
        .and_then(|rest| rest.split('.').next())
        .and_then(|minor| minor.parse::<u64>().ok());
    let raw = if version.starts_with("1.0") {
        include_str!("../../../protocol/schema/page-write-1.0.0.json")
    } else if minor.is_some_and(|minor| minor >= 4) {
        include_str!("../../../protocol/schema/page-write-1.4.0.json")
    } else {
        include_str!("../../../protocol/schema/page-write-1.1.0.json")
    };
    serde_json::from_str(raw).expect("page write schema")
}

pub fn page_document_schema() -> serde_json::Value {
    serde_json::from_str(include_str!(
        "../../../protocol/schema/page-document-1.1.0.json"
    ))
    .expect("page document schema")
}

pub fn manifest_schema() -> serde_json::Value {
    serde_json::from_str(include_str!("../../../protocol/schema/manifest-1.1.0.json"))
        .expect("manifest schema")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_rust_matches_schemas() {
        let fresh = render_page_writes();
        let committed = include_str!("generated.rs");
        assert_eq!(fresh, committed);
    }
}
