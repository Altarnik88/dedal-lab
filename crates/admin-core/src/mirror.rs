use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct MirrorEntry {
    pub page_id: String,
    pub revision: i64,
    pub document: Value,
}

/// The mirror is replaced only by an adapter document. There is no merge with a client write.
pub fn refresh_mirror(_previous: Option<MirrorEntry>, adapter: MirrorEntry) -> MirrorEntry {
    adapter
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ua_c03_mirror_takes_adapter_revision_verbatim() {
        let stale = MirrorEntry {
            page_id: "p".into(),
            revision: 1,
            document: json!({"title": "old"}),
        };
        let adapter = MirrorEntry {
            page_id: "p".into(),
            revision: 2,
            document: json!({"title": "from-site"}),
        };
        let next = refresh_mirror(Some(stale), adapter.clone());
        assert_eq!(next, adapter);
    }
}
