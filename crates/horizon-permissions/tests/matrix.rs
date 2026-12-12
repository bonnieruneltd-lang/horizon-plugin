use horizon_permissions::*;

fn fixture() -> PermissionStore {
    let mut store = PermissionStore::new("default", 32);
    store.add_group(Group::new("default", 0).with_nodes([
        PermissionNode::allow("horizon.home"),
        PermissionNode::allow("prefix.1.[D]"),
        PermissionNode::allow("meta.level.1"),
    ]));
    store.add_group(Group::new("helper", 10).with_parent("default").with_nodes([
        PermissionNode::allow("horizon.veinminer"),
        PermissionNode::allow("prefix.5.[H]"),
        PermissionNode::allow("meta.level.5"),
    ]));
    store.add_group(Group::new("admin", 100).with_parent("helper").with_nodes([
        PermissionNode::allow("*"),
        PermissionNode::deny("horizon.eco.set"),
        PermissionNode::allow("prefix.5.[A]"),
    ]));
    store.add_user(
        User::new("alice")
            .in_group("admin")
            .with_nodes([PermissionNode::deny("horizon.admin")]),
    );
    store.add_user(User::new("bob").in_group("helper"));
    store.add_user(User::new("carol"));
    store
}

#[test]
fn direct_allow_and_default_deny() {
    let store = fixture();
    assert!(store.resolve("bob", "horizon.veinminer", 0));
    assert!(!store.resolve("bob", "horizon.not.granted", 0));
    assert!(!store.resolve("nobody", "horizon.veinminer", 0));
}

#[test]
fn wildcard_matches_and_negation_has_precedence() {
    let store = fixture();
    assert!(store.resolve("alice", "horizon.random.thing", 0));
    assert!(!store.resolve("alice", "horizon.eco.set", 0));
    assert!(!store.resolve("alice", "horizon.admin", 0));
}

#[test]
fn specific_node_beats_wildcard() {
    let mut store = PermissionStore::new("default", 32);
    store.add_group(Group::new("default", 0));
    store.add_group(Group::new("mod", 10).with_nodes([PermissionNode::allow("horizon.ban.*")]));
    store.add_user(
        User::new("dave")
            .in_group("mod")
            .with_nodes([PermissionNode::deny("horizon.ban.permanent")]),
    );
    assert!(store.resolve("dave", "horizon.ban.temporary", 0));
    assert!(!store.resolve("dave", "horizon.ban.permanent", 0));
}

#[test]
fn wildcard_segment_boundary_is_respected() {
    let mut store = PermissionStore::new("default", 32);
    store.add_group(Group::new("default", 0));
    store.add_user(User::new("eve").with_nodes([PermissionNode::allow("a.b.*")]));
    assert!(store.resolve("eve", "a.b", 0));
    assert!(store.resolve("eve", "a.b.c", 0));
    assert!(!store.resolve("eve", "a.bc", 0));
    assert!(!store.resolve("eve", "a.c", 0));
}

#[test]
fn multi_level_inheritance_and_default_group() {
    let store = fixture();
    assert!(store.resolve("alice", "horizon.veinminer", 0));
    assert!(store.resolve("alice", "horizon.home", 0));
    assert!(store.resolve("carol", "horizon.home", 0));
    assert!(!store.resolve("carol", "horizon.veinminer", 0));
    let chain: Vec<String> = store
        .inheritance_chain("alice", 0)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(chain, vec!["admin", "helper", "default"]);
}

#[test]
fn inheritance_cycles_do_not_hang_or_duplicate() {
    let mut store = PermissionStore::new("default", 32);
    store.add_group(
        Group::new("a", 0)
            .with_parent("b")
            .with_nodes([PermissionNode::allow("cycle.a")]),
    );
    store.add_group(
        Group::new("b", 0)
            .with_parent("a")
            .with_nodes([PermissionNode::allow("cycle.b")]),
    );
    store.add_user(User::new("frank").in_group("a"));
    assert!(store.resolve("frank", "cycle.a", 0));
    assert!(store.resolve("frank", "cycle.b", 0));
    let chain = store.inheritance_chain("frank", 0);
    assert_eq!(chain.iter().filter(|(name, _)| name == "a").count(), 1);
    assert_eq!(chain.iter().filter(|(name, _)| name == "b").count(), 1);
}

#[test]
fn temporary_nodes_and_memberships_expire() {
    let mut store = PermissionStore::new("default", 32);
    store.add_group(Group::new("default", 0));
    store.add_group(Group::new("vip", 10).with_nodes([PermissionNode::allow("horizon.vip")]));
    let mut user =
        User::new("grace").with_nodes([PermissionNode::temporary("horizon.boost", true, 1_000)]);
    user.groups.push(GroupRef::temporary("vip", 2_000));
    store.add_user(user);

    assert!(store.resolve("grace", "horizon.boost", 999));
    assert!(!store.resolve("grace", "horizon.boost", 1_000));
    assert!(store.resolve("grace", "horizon.vip", 1_999));
    assert!(!store.resolve("grace", "horizon.vip", 2_000));
}
