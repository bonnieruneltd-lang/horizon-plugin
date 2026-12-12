mod common;

use common::*;
use horizon_ops::{ChatError, ChatFormatter, ChatIdentity};
use horizon_permissions::{Group, PermissionNode, PermissionStore, User};

fn store() -> PermissionStore {
    let mut store = PermissionStore::new("default", 32);
    store.add_group(Group::new("default", 0));
    store.add_group(Group::new("admin", 100).with_nodes([
        PermissionNode::allow("prefix.10.<gold>[Admin]</gold>"),
        PermissionNode::allow("suffix.5.<gray>»</gray>"),
    ]));
    store.add_group(
        Group::new("helper", 10)
            .with_nodes([PermissionNode::allow("prefix.5.<green>[Helper]</green>")]),
    );
    store.add_user(User::new("alice").in_group("admin"));
    store.add_user(User::new("bob").in_group("helper"));
    store
}

#[test]
fn permission_prefix_and_suffix_drive_chat_formatting() {
    let store = store();
    let identity = ChatIdentity::from_permissions(&store, "alice", 0, "Alice").unwrap();
    assert_eq!(identity.prefix.as_deref(), Some("<gold>[Admin]</gold>"));
    assert_eq!(identity.suffix.as_deref(), Some("<gray>»</gray>"));

    let formatted = ChatFormatter.format(&identity, "hello", &chat()).unwrap();
    assert_eq!(formatted.plain, "[Admin]Alice»: hello");
    assert!(
        formatted.json.contains("\"color\":\"gold\""),
        "{}",
        formatted.json
    );
    assert!(
        formatted.json.contains("\"color\":\"gray\""),
        "{}",
        formatted.json
    );

    let bob = ChatIdentity::from_permissions(&store, "bob", 0, "Bob").unwrap();
    let formatted = ChatFormatter.format(&bob, "hi", &chat()).unwrap();
    assert_eq!(formatted.plain, "[Helper]Bob: hi");
}

#[test]
fn user_messages_cannot_inject_minimessage_tags() {
    let store = store();
    let identity = ChatIdentity::from_permissions(&store, "alice", 0, "Alice").unwrap();
    let formatted = ChatFormatter
        .format(&identity, "<red>pwned</red> \\ <bold>", &chat())
        .unwrap();
    assert!(
        formatted.plain.contains("<red>pwned</red> \\ <bold>"),
        "{}",
        formatted.plain
    );
    assert!(
        !formatted.json.contains("\"color\":\"red\""),
        "{}",
        formatted.json
    );
}

#[test]
fn length_name_user_disabled_and_format_errors() {
    let store = store();
    let identity = ChatIdentity::from_permissions(&store, "alice", 0, "Alice").unwrap();
    let mut cfg = chat();
    cfg.max_length = 5;
    assert!(matches!(
        ChatFormatter.format(&identity, "123456", &cfg),
        Err(ChatError::TooLong { .. })
    ));

    let mut empty = identity.clone();
    empty.name.clear();
    assert!(matches!(
        ChatFormatter.format(&empty, "ok", &chat()),
        Err(ChatError::EmptyName)
    ));

    assert!(matches!(
        ChatIdentity::from_permissions(&store, "nobody", 0, "Nobody"),
        Err(ChatError::UnknownUser(_))
    ));

    let mut disabled = chat();
    disabled.enabled = false;
    assert!(matches!(
        ChatFormatter.format(&identity, "ok", &disabled),
        Err(ChatError::Disabled)
    ));

    let mut invalid = chat();
    invalid.format = "<not_a_tag>{name}{message}".into();
    assert!(matches!(
        ChatFormatter.format(&identity, "ok", &invalid),
        Err(ChatError::InvalidFormat(_))
    ));
}
