use std::collections::BTreeSet;

pub fn has_permission(grants: &BTreeSet<String>, node: &str) -> bool {
    if node.is_empty() {
        return true;
    }
    grants.iter().any(|granted| {
        granted == "*"
            || granted == node
            || granted
                .strip_suffix(".*")
                .is_some_and(|prefix| node.starts_with(&format!("{prefix}.")))
    })
}
