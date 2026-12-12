use horizon_core::config::DEFAULT_RULES_TOML;
use horizon_core::WorldRules;

#[test]
fn shipped_phase3_defaults_are_off_and_complete() {
    let phase3 = WorldRules::shipped().expect("shipped config").phase3;
    assert!(!phase3.resource_pack.enabled);
    assert!(!phase3.custom_items.enabled);
    assert_eq!(phase3.resource_pack.pack_format, 15);
    assert_eq!(phase3.resource_pack.blocks.len(), 1);
    assert_eq!(phase3.resource_pack.armour.len(), 1);
    assert_eq!(phase3.resource_pack.emotes.len(), 1);
    assert_eq!(phase3.custom_items.definitions.len(), 3);
    let wand = &phase3.custom_items.definitions["horizon:magic_wand"];
    assert_eq!(wand.base_item, "minecraft:carrot_on_a_stick");
    assert_eq!(wand.custom_model_data, 1001);
    assert_eq!(wand.max_charges, 3);
    assert_eq!(wand.variables["mana"], 10);
}

#[test]
fn unknown_and_invalid_phase3_keys_are_rejected() {
    let unknown = DEFAULT_RULES_TOML.replace(
        "[phase3.resource_pack]",
        "[phase3.resource_pack]\nbogus_pack_key = true",
    );
    assert!(WorldRules::from_toml(&unknown).is_err());

    for (from, to) in [
        ("pack_format = 15", "pack_format = 14"),
        ("custom_model_data = 1001", "custom_model_data = 0"),
        ("max_charges = 3", "max_charges = 0"),
        ("radius = 3", "radius = -1"),
        ("note = 0", "note = 25"),
    ] {
        let text = DEFAULT_RULES_TOML.replace(from, to);
        assert!(
            WorldRules::from_toml(&text).is_err(),
            "expected `{to}` to be rejected"
        );
    }
}
