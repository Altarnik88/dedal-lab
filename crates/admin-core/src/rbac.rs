#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Owner,
    Admin,
    Manager,
    Editor,
    Viewer,
}

pub fn capabilities(role: Role) -> &'static [&'static str] {
    match role {
        Role::Owner => &[
            "page.read",
            "page.draft",
            "page.publish",
            "media.read",
            "media.upload",
            "media.archive",
            "media.derive",
            "page.document",
            "moderation.read",
            "moderation.decide",
            "moderation.submit",
            "staff.manage",
            "product.read",
            "product.write",
            "product.price",
            "catalog.read",
            "catalog.draft",
            "catalog.publish",
            "catalog.price",
            "catalog.unlock",
            "catalog.rollback",
            "design.read",
            "design.write",
            "design.publish",
            "template.read",
            "template.write",
            "template.publish",
            "content.fill",
            "orders.read",
            "orders.phase",
            "orders.assign",
            "orders.message",
            "orders.cancel",
        ],
        Role::Admin => &[
            "page.read",
            "page.draft",
            "page.publish",
            "media.read",
            "media.upload",
            "media.archive",
            "media.derive",
            "page.document",
            "moderation.read",
            "moderation.decide",
            "moderation.submit",
            "staff.manage",
            "product.read",
            "product.write",
            "product.price",
            "catalog.read",
            "catalog.draft",
            "catalog.publish",
            "catalog.rollback",
            "design.read",
            "design.write",
            "design.publish",
            "template.read",
            "template.write",
            "template.publish",
            "content.fill",
            "orders.read",
            "orders.phase",
            "orders.assign",
            "orders.message",
            "orders.cancel",
        ],
        Role::Manager => &[
            "product.read",
            "product.write",
            "moderation.read",
            "moderation.decide",
            "moderation.submit",
            "catalog.read",
            "catalog.draft",
            "design.read",
            "template.read",
            "content.fill",
            "orders.read",
            "orders.phase",
            "orders.assign",
            "orders.message",
            "orders.cancel",
        ],
        Role::Editor => &[
            "page.read",
            "page.draft",
            "page.document",
            "media.read",
            "moderation.read",
            "catalog.read",
            "template.read",
            "content.fill",
            "orders.read",
        ],
        Role::Viewer => &[
            "page.read",
            "catalog.read",
            "design.read",
            "template.read",
            "orders.read",
        ],
    }
}

impl Role {
    pub fn allows(self, capability: &str) -> bool {
        capabilities(self).contains(&capability)
    }

    pub fn is_administrator(self) -> bool {
        matches!(self, Self::Owner | Self::Admin)
    }

    /// Name stored in the site `staff_role_mirror`. Editor and viewer stay local.
    pub fn mirror_name(self) -> Option<&'static str> {
        match self {
            Self::Owner => Some("owner"),
            Self::Admin => Some("admin"),
            Self::Manager => Some("manager"),
            Self::Editor | Self::Viewer => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Admin => "admin",
            Self::Manager => "manager",
            Self::Editor => "editor",
            Self::Viewer => "viewer",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "owner" => Some(Self::Owner),
            "admin" => Some(Self::Admin),
            "manager" => Some(Self::Manager),
            "editor" => Some(Self::Editor),
            "viewer" => Some(Self::Viewer),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewer_cannot_draft_or_publish() {
        assert!(Role::Viewer.allows("page.read"));
        assert!(!Role::Viewer.allows("page.draft"));
        assert!(!Role::Editor.allows("page.publish"));
        assert!(Role::Owner.allows("page.publish"));
        assert!(Role::Admin.allows("page.publish"));
    }

    #[test]
    fn manager_edits_products_but_not_prices_or_roles() {
        assert!(Role::Manager.allows("product.read"));
        assert!(Role::Manager.allows("product.write"));
        assert!(!Role::Manager.allows("product.price"));
        assert!(!Role::Manager.allows("staff.manage"));
        assert!(Role::Admin.allows("staff.manage"));
        assert!(Role::Admin.allows("product.price"));
        assert_eq!(Role::Manager.mirror_name(), Some("manager"));
        assert_eq!(Role::Admin.mirror_name(), Some("admin"));
        assert_eq!(Role::Owner.mirror_name(), Some("owner"));
        assert!(Role::Owner.allows("catalog.price"));
        assert!(Role::Owner.allows("catalog.unlock"));
        assert!(!Role::Admin.allows("catalog.price"));
        assert!(!Role::Admin.allows("catalog.unlock"));
        assert!(Role::Admin.allows("catalog.publish"));
        assert!(Role::Admin.allows("catalog.rollback"));
        assert!(Role::Manager.allows("catalog.draft"));
        assert!(!Role::Manager.allows("catalog.price"));
        assert!(!Role::Manager.allows("catalog.publish"));
        assert!(Role::Editor.allows("catalog.read"));
        assert!(!Role::Editor.allows("catalog.draft"));
        assert!(Role::Viewer.allows("catalog.read"));
        assert!(!Role::Viewer.allows("catalog.draft"));
        assert_eq!(Role::Editor.mirror_name(), None);
    }

    #[test]
    fn tpl1_templates_are_built_by_owner_and_filled_by_manager() {
        for role in [Role::Owner, Role::Admin] {
            assert!(role.allows("design.read"), "{role:?}");
            assert!(role.allows("design.write"), "{role:?}");
            assert!(role.allows("design.publish"), "{role:?}");
            assert!(role.allows("template.read"), "{role:?}");
            assert!(role.allows("template.write"), "{role:?}");
            assert!(role.allows("template.publish"), "{role:?}");
            assert!(role.allows("content.fill"), "{role:?}");
        }
        assert!(Role::Manager.allows("design.read"));
        assert!(Role::Manager.allows("template.read"));
        assert!(Role::Manager.allows("content.fill"));
        assert!(!Role::Manager.allows("design.write"));
        assert!(!Role::Manager.allows("design.publish"));
        assert!(!Role::Manager.allows("template.write"));
        assert!(!Role::Manager.allows("template.publish"));
        assert!(Role::Editor.allows("template.read"));
        assert!(Role::Editor.allows("content.fill"));
        assert!(!Role::Editor.allows("design.read"));
        assert!(!Role::Editor.allows("design.write"));
        assert!(!Role::Editor.allows("template.write"));
        assert!(Role::Viewer.allows("design.read"));
        assert!(Role::Viewer.allows("template.read"));
        assert!(Role::Viewer.allows("orders.read"));
        assert!(!Role::Viewer.allows("orders.phase"));
        assert!(Role::Manager.allows("orders.phase"));
        assert!(Role::Manager.allows("orders.message"));
        assert!(!Role::Editor.allows("orders.phase"));
        assert!(!Role::Viewer.allows("content.fill"));
        assert!(!Role::Viewer.allows("design.write"));
        assert!(!Role::Viewer.allows("template.write"));
        assert!(!Role::Viewer.allows("template.publish"));
    }
}
