mod common;

use common::*;
use horizon_gameplay::{build_player_head, roll_player_head, PlayerProfile};

fn victim() -> PlayerProfile {
    PlayerProfile {
        uuid: "00112233-4455-6677-8899-aabbccddeeff".to_string(),
        name: "Victim".to_string(),
        skin: Some(skin()),
    }
}

fn killer() -> PlayerProfile {
    PlayerProfile {
        uuid: "ffeeddcc-bbaa-9988-7766-554433221100".to_string(),
        name: "Killer".to_string(),
        skin: None,
    }
}

#[test]
fn drop_chance_and_looting_bonus_are_honoured() {
    let mut cfg = heads();
    cfg.drop_chance_percent = 50;
    cfg.looting_bonus_percent = 10;

    assert!(roll_player_head(&cfg, &victim(), Some(&killer()), 0, 49).is_some());
    assert!(roll_player_head(&cfg, &victim(), Some(&killer()), 0, 50).is_none());
    // Looting III raises the chance to 80%.
    assert!(roll_player_head(&cfg, &victim(), Some(&killer()), 3, 79).is_some());
    assert!(roll_player_head(&cfg, &victim(), Some(&killer()), 3, 80).is_none());

    cfg.drop_chance_percent = 100;
    assert!(roll_player_head(&cfg, &victim(), Some(&killer()), 0, 99).is_some());
}

#[test]
fn killer_requirement_and_disabled_flag_short_circuit() {
    let mut cfg = heads();
    assert!(roll_player_head(&cfg, &victim(), None, 0, 0).is_none());
    cfg.require_killer = false;
    assert!(roll_player_head(&cfg, &victim(), None, 0, 0).is_some());

    cfg.enabled = false;
    assert!(roll_player_head(&cfg, &victim(), Some(&killer()), 0, 0).is_none());
}

#[test]
fn head_carries_owner_uuid_name_texture_and_killer() {
    let item = build_player_head(&victim(), true, Some(&killer()));
    assert_eq!(item.id, "minecraft:player_head");
    assert_eq!(item.count, 1);

    let tag = item.tag.as_ref().expect("head tag");
    let owner = tag.get("SkullOwner").cloned().expect("SkullOwner");
    assert_eq!(owner.get_str("Name"), Some("Victim"));
    let id = match owner.get("Id") {
        Some(horizon_nbt::NbtTag::IntArray(values)) => values.clone(),
        other => panic!("missing UUID int array: {other:?}"),
    };
    assert_eq!(id.len(), 4);
    assert_eq!(tag.get_str("HorizonKiller"), Some(killer().uuid.as_str()));

    let properties = owner.get("Properties").cloned().expect("Properties");
    let textures = properties.get_list("textures").expect("textures");
    assert_eq!(textures.len(), 1);
    let texture = textures[0].clone();
    assert_eq!(texture.get_str("Value"), Some("dGV4dHVyZQ=="));
    assert_eq!(texture.get_str("Signature"), Some("c2lnbmF0dXJl"));
}

#[test]
fn include_texture_false_omits_properties_but_keeps_identity() {
    let item = build_player_head(&victim(), false, None);
    let tag = item.tag.as_ref().unwrap();
    let owner = tag.get("SkullOwner").cloned().unwrap();
    assert_eq!(owner.get_str("Name"), Some("Victim"));
    assert!(owner.get("Properties").is_none());
    assert!(tag.get_str("HorizonKiller").is_none());
}

#[test]
fn invalid_uuid_omits_the_id_field_without_losing_the_head() {
    let victim = PlayerProfile {
        uuid: "not-a-uuid".to_string(),
        name: "Nameless".to_string(),
        skin: None,
    };
    let item = build_player_head(&victim, true, None);
    let owner = item
        .tag
        .as_ref()
        .unwrap()
        .get("SkullOwner")
        .cloned()
        .unwrap();
    assert_eq!(owner.get_str("Name"), Some("Nameless"));
    assert!(owner.get("Id").is_none());
    assert!(owner.get("Properties").is_none());
}
