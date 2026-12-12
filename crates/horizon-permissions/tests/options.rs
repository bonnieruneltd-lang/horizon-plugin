use horizon_permissions::*;

fn fixture() -> PermissionStore {
    let mut store = PermissionStore::new("default", 32);
    store.add_group(Group::new("default", 0).with_nodes([
        PermissionNode::allow("prefix.1.[D]"),
        PermissionNode::allow("meta.level.1"),
    ]));
    store.add_group(Group::new("helper", 10).with_parent("default").with_nodes([
        PermissionNode::allow("prefix.5.[H]"),
        PermissionNode::allow("meta.level.5"),
    ]));
    store.add_group(
        Group::new("admin", 100)
            .with_parent("helper")
            .with_nodes([PermissionNode::allow("prefix.5.[A]")]),
    );
    store.add_user(User::new("alice").in_group("admin"));
    store.add_user(User::new("bob").in_group("helper"));
    store.add_user(User::new("carol"));
    store
}

#[test]
fn prefix_priority_and_tie_breaks() {
    let store = fixture();
    // admin and helper both use priority 5; admin is closer (distance 1 vs 2).
    let prefixes: Vec<String> = store
        .prefixes("alice", 0)
        .into_iter()
        .map(|p| p.value)
        .collect();
    assert_eq!(prefixes, vec!["[A]", "[H]", "[D]"]);
    assert_eq!(store.prefix("carol", 0).as_deref(), Some("[D]"));

    let mut store = fixture();
    store
        .user_mut("bob")
        .unwrap()
        .nodes
        .push(PermissionNode::allow("prefix.5.[BOB]"));
    assert_eq!(store.prefix("bob", 0).as_deref(), Some("[BOB]"));
}

#[test]
fn suffix_and_meta_resolution() {
    let mut store = fixture();
    store
        .group_mut("helper")
        .unwrap()
        .nodes
        .push(PermissionNode::allow("suffix.2.[H]"));
    store
        .user_mut("alice")
        .unwrap()
        .nodes
        .push(PermissionNode::allow("meta.level.20"));

    assert_eq!(store.suffixes("alice", 0)[0].value, "[H]");
    assert_eq!(store.meta("alice", "level", 0).as_deref(), Some("20"));
    assert_eq!(store.meta("carol", "level", 0).as_deref(), Some("1"));
    assert_eq!(store.meta("carol", "missing", 0), None);
}

#[test]
fn group_weight_orders_chat_groups() {
    let store = fixture();
    let groups: Vec<(String, i32)> = store.groups_of("alice", 0);
    assert_eq!(
        groups,
        vec![
            ("admin".to_string(), 100),
            ("helper".to_string(), 10),
            ("default".to_string(), 0),
        ]
    );
    assert_eq!(store.user_weight("alice"), 100);
    assert_eq!(store.user_weight("carol"), 0);
}

#[test]
fn negation_spelling_and_values_are_equivalent() {
    let mut store = PermissionStore::new("default", 32);
    store.add_group(Group::new("default", 0));
    store.add_user(User::new("henry").with_nodes([
        PermissionNode::allow("x.y"),
        PermissionNode {
            key: "-x.y".to_string(),
            value: true,
            expiry_ms: None,
        },
    ]));
    assert!(!store.resolve("henry", "x.y", 0));
    let matched = store.resolve_node("henry", "x.y", 0).unwrap();
    assert_eq!(matched.key, "x.y");
    assert!(!matched.value);
}

#[test]
fn missing_group_references_are_ignored() {
    let mut store = PermissionStore::new("default", 32);
    store.add_group(Group::new("default", 0));
    store.add_user(User::new("ivy").in_group("does_not_exist"));
    assert!(!store.resolve("ivy", "anything", 0));
    assert_eq!(
        store.inheritance_chain("ivy", 0),
        vec![("default".to_string(), 1)]
    );
}

#[test]
fn inheritance_depth_is_capped() {
    let mut store = PermissionStore::new("root", 3);
    store.add_group(Group::new("root", 0).with_nodes([PermissionNode::allow("depth.root")]));
    store.add_group(Group::new("one", 1).with_parent("root"));
    store.add_group(Group::new("two", 2).with_parent("one"));
    store.add_group(Group::new("three", 3).with_parent("two"));
    store.add_group(Group::new("four", 4).with_parent("three"));
    store.add_user(User::new("jo").in_group("four"));
    // four (1) -> three (2) -> two (3); one would be depth 4 and is skipped.
    assert!(!store.resolve("jo", "depth.root", 0));
    let names: Vec<String> = store
        .inheritance_chain("jo", 0)
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    assert_eq!(names, vec!["four", "three", "two"]);
}

#[test]
fn store_serialises_and_reloads_without_semantic_change() {
    let store = fixture();
    let text = toml::to_string(&store).unwrap();
    let restored: PermissionStore = toml::from_str(&text).unwrap();
    assert_eq!(store, restored);
    assert_eq!(restored.prefix("alice", 0), store.prefix("alice", 0));
}
