use horizon_core::{region_of_block, BlockPos, Direction, RegionId, WorldRules};

#[test]
fn shipped_config_parses_and_round_trips() {
    let rules = WorldRules::shipped().expect("shipped defaults are valid");
    let text = rules.to_toml();
    let again = WorldRules::from_toml(&text).expect("serialised defaults parse");
    assert_eq!(
        rules, again,
        "config must round-trip byte-for-byte semantically"
    );

    // The shipped file is the single source of truth for defaults.
    let from_text = WorldRules::from_toml(horizon_core::config::DEFAULT_RULES_TOML).unwrap();
    assert_eq!(rules, from_text);
}

#[test]
fn gameplay_flags_default_off_until_accepted() {
    let rules = WorldRules::shipped().unwrap();
    assert!(!rules.phase1.leaf_decay.enabled);
    assert!(!rules.phase1.vein_miner.enabled);
    assert!(!rules.phase1.tree_felling.enabled);
    assert!(!rules.phase1.player_heads.enabled);
    assert!(!rules.phase1.road_speed.enabled);
    assert!(!rules.phase1.item_stacking.enabled);
    assert!(!rules.phase2.homes.enabled);
    assert!(!rules.phase2.warps.enabled);
    assert!(!rules.phase2.tpa.enabled);
    assert!(!rules.phase2.jobs.enabled);
    assert!(!rules.phase3.resource_pack.enabled);
    assert!(!rules.phase3.custom_items.enabled);
    assert!(!rules.phase4.gui_spawners.enabled);
    assert!(!rules.phase4.auto_mines.enabled);
    assert!(!rules.phase4.storage_networks.enabled);
    assert!(!rules.phase5.ore_obfuscation.enabled);
    assert!(!rules.phase5.combat_tagging.enabled);
    assert!(!rules.phase5.chat_formatting.enabled);
    assert!(!rules.phase5.chunk_pregenerator.enabled);
    assert!(!rules.phase6.voice.enabled);
    assert!(!rules.redstone.faster_redstone);
    assert!(!rules.storage.pushable_storage);
}

#[test]
fn invalid_parity_values_are_rejected() {
    let mut text = horizon_core::config::DEFAULT_RULES_TOML
        .replace("wire_signal_cap = 15", "wire_signal_cap = 14");
    assert!(WorldRules::from_toml(&text).is_err());
    text = horizon_core::config::DEFAULT_RULES_TOML
        .replace("update_depth = 512", "update_depth = 256");
    assert!(WorldRules::from_toml(&text).is_err());
    text = horizon_core::config::DEFAULT_RULES_TOML
        .replace("max_piston_chain = 12", "max_piston_chain = 13");
    assert!(WorldRules::from_toml(&text).is_err());
}

#[test]
fn unknown_keys_are_rejected() {
    let text =
        horizon_core::config::DEFAULT_RULES_TOML.replace("[meta]", "[meta]\nunexpected_key = true");
    assert!(
        WorldRules::from_toml(&text).is_err(),
        "typos must not be silent"
    );
}

#[test]
fn region_ids_are_ordered_and_tile_the_plane() {
    assert!(RegionId::new(1) < RegionId::new(2));
    // Same region for neighbouring chunks inside a 512-block cell.
    assert_eq!(region_of_block(0, 0, 4), RegionId(0));
    assert_eq!(region_of_block(511, 511, 4), RegionId(0));
    assert_eq!(region_of_block(512, 0, 4), RegionId(1));
    assert_eq!(
        region_of_block(-1, -1, 4),
        RegionId(0xFFFF_FFFFu32.wrapping_mul(4).wrapping_add(0xFFFF_FFFF))
    );
}

#[test]
fn vanilla_expansion_order_is_north_east_south_west_down_up() {
    let dirs = Direction::EXPANSION_ORDER;
    assert_eq!(dirs.len(), 6);
    let positions: Vec<BlockPos> = dirs
        .iter()
        .map(|d| BlockPos::new(0, 0, 0).offset(*d))
        .collect();
    assert_eq!(
        positions,
        vec![
            BlockPos::new(0, 0, -1),
            BlockPos::new(1, 0, 0),
            BlockPos::new(0, 0, 1),
            BlockPos::new(-1, 0, 0),
            BlockPos::new(0, -1, 0),
            BlockPos::new(0, 1, 0),
        ]
    );
}
