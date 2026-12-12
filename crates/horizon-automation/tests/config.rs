use horizon_core::config::DEFAULT_RULES_TOML;
use horizon_core::WorldRules;

#[test]
fn shipped_phase4_defaults_are_off_and_complete() {
    let phase4 = WorldRules::shipped().expect("shipped config").phase4;
    assert!(!phase4.gui_spawners.enabled);
    assert!(!phase4.auto_mines.enabled);
    assert!(!phase4.storage_networks.enabled);

    assert_eq!(phase4.gui_spawners.default_tier, "basic");
    assert_eq!(phase4.gui_spawners.buffer_capacity, 576);
    assert_eq!(phase4.gui_spawners.tiers.len(), 2);
    assert_eq!(phase4.gui_spawners.tiers["basic"].interval_ticks, 200);
    assert_eq!(
        phase4.gui_spawners.tiers["advanced"].item,
        "minecraft:diamond"
    );
    assert_eq!(phase4.auto_mines.max_blocks_per_cycle, 8);
    assert_eq!(phase4.auto_mines.permission, "horizon.automine");
    assert_eq!(phase4.storage_networks.chest_slots, 27);
    assert_eq!(phase4.storage_networks.max_stack, 64);
    assert_eq!(
        phase4.storage_networks.terminal_permission,
        "horizon.storage.terminal"
    );
    assert_eq!(phase4.storage_networks.max_chests_per_network, 4096);
}

#[test]
fn unknown_and_invalid_phase4_keys_are_rejected() {
    let unknown = DEFAULT_RULES_TOML.replace(
        "[phase4.gui_spawners]",
        "[phase4.gui_spawners]\nbogus_automation_key = true",
    );
    assert!(WorldRules::from_toml(&unknown).is_err());

    for (from, to) in [
        ("default_tier = \"basic\"", "default_tier = \"missing\""),
        ("interval_ticks = 200", "interval_ticks = 0"),
        ("chest_slots = 27", "chest_slots = 0"),
        ("max_stack = 64", "max_stack = 128"),
        ("max_blocks_per_cycle = 8", "max_blocks_per_cycle = 0"),
    ] {
        let text = DEFAULT_RULES_TOML.replace(from, to);
        assert!(
            WorldRules::from_toml(&text).is_err(),
            "expected `{to}` to be rejected"
        );
    }
}
