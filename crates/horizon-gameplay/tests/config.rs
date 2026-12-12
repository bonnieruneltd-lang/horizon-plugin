use horizon_core::config::DEFAULT_RULES_TOML;
use horizon_core::WorldRules;

#[test]
fn shipped_phase1_defaults_are_documented_and_off() {
    let phase1 = WorldRules::shipped().expect("shipped config").phase1;
    assert!(!phase1.leaf_decay.enabled);
    assert!(!phase1.vein_miner.enabled);
    assert!(!phase1.tree_felling.enabled);
    assert!(!phase1.player_heads.enabled);
    assert!(!phase1.road_speed.enabled);
    assert!(!phase1.item_stacking.enabled);

    assert_eq!(phase1.leaf_decay.max_distance, 7);
    assert_eq!(phase1.vein_miner.max_blocks, 32);
    assert_eq!(phase1.vein_miner.groups.len(), 10);
    assert_eq!(
        phase1.vein_miner.groups["coal"].blocks,
        vec![
            "minecraft:coal_ore".to_string(),
            "minecraft:deepslate_coal_ore".to_string()
        ]
    );
    assert_eq!(phase1.tree_felling.max_logs, 64);
    assert_eq!(
        phase1.tree_felling.saplings["minecraft:oak_log"],
        "minecraft:oak_sapling"
    );
    assert_eq!(phase1.player_heads.drop_chance_percent, 100);
    assert_eq!(phase1.road_speed.blocks["minecraft:gold_block"], 135);
    assert_eq!(phase1.item_stacking.merge_radius, 0.5);
    assert_eq!(phase1.item_stacking.despawn_ticks, 6000);
}

#[test]
fn phase1_rejects_unknown_and_invalid_keys() {
    let unknown = DEFAULT_RULES_TOML.replace(
        "[phase1.leaf_decay]",
        "[phase1.leaf_decay]\nbogus_gameplay_key = true",
    );
    assert!(WorldRules::from_toml(&unknown).is_err());

    for (from, to) in [
        ("merge_radius = 0.5", "merge_radius = 0.0"),
        ("max_stack = 64", "max_stack = 128"),
        ("drop_chance_percent = 100", "drop_chance_percent = 101"),
        ("max_speed_percent = 200", "max_speed_percent = 50"),
        ("max_distance = 7", "max_distance = 0"),
    ] {
        let text = DEFAULT_RULES_TOML.replace(from, to);
        assert!(
            WorldRules::from_toml(&text).is_err(),
            "expected `{to}` to be rejected"
        );
    }
}
