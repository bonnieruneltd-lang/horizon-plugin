mod common;

use common::*;
use horizon_automation::{Spawner, SpawnerError};
use horizon_core::config::RedstoneMode;

#[test]
fn spawner_produces_items_and_xp_on_its_interval() {
    let settings = spawners();
    let mut spawner = Spawner::new("basic");
    let tick = spawner.tick(199, false, &settings).unwrap();
    assert_eq!(tick.items, 0);
    assert_eq!(spawner.progress, 199);

    let tick = spawner.tick(1, false, &settings).unwrap();
    assert_eq!(tick.items, 1);
    assert_eq!(tick.xp, 0);
    assert_eq!(tick.cycles, 1);
    assert_eq!(spawner.buffer_items, 1);
    assert_eq!(spawner.progress, 0);

    let gui = spawner.gui(&settings).unwrap();
    assert_eq!(gui.tier, "basic");
    assert_eq!(gui.output_item, "minecraft:iron_ingot");
    assert_eq!(gui.redstone_mode, RedstoneMode::Ignore);
    assert_eq!(spawner.collect_items(1), 1);
    assert_eq!(spawner.buffer_items, 0);
}

#[test]
fn buffers_cap_and_do_not_burst_after_collection() {
    let settings = spawners();
    let mut spawner = Spawner::new("basic");
    for _ in 0..1000 {
        spawner.tick(200, false, &settings).unwrap();
    }
    assert_eq!(spawner.buffer_items, 576);
    assert_eq!(spawner.progress, 200, "full buffer clamps progress");
    spawner.collect_items(100);
    let tick = spawner.tick(1, false, &settings).unwrap();
    assert_eq!(tick.items, 1, "one ready cycle, not a burst");
    assert_eq!(spawner.progress, 1);
}

#[test]
fn redstone_modes_control_activity() {
    let settings = spawners();
    let mut advanced = Spawner::new("advanced");
    let tick = advanced.tick(100, false, &settings).unwrap();
    assert!(!tick.active);
    assert_eq!(tick.items, 0);
    let tick = advanced.tick(100, true, &settings).unwrap();
    assert!(tick.active);
    assert_eq!(tick.items, 2);
    assert_eq!(tick.xp, 1);

    let mut unpowered_settings = settings.clone();
    unpowered_settings.tiers.insert(
        "unpowered".into(),
        unpowered_settings.tiers["basic"].clone(),
    );
    unpowered_settings
        .tiers
        .get_mut("unpowered")
        .unwrap()
        .redstone_mode = RedstoneMode::Unpowered;
    let mut spawner = Spawner::new("unpowered");
    assert!(!spawner.tick(200, true, &unpowered_settings).unwrap().active);
    assert!(
        spawner
            .tick(200, false, &unpowered_settings)
            .unwrap()
            .active
    );
}

#[test]
fn unknown_tier_and_disabled_config_are_errors() {
    let mut settings = spawners();
    let mut spawner = Spawner::new("missing");
    assert!(matches!(
        spawner.tick(1, false, &settings),
        Err(SpawnerError::UnknownTier(_))
    ));
    settings.enabled = false;
    let mut basic = Spawner::new("basic");
    assert!(matches!(
        basic.tick(1, false, &settings),
        Err(SpawnerError::Disabled)
    ));
}

#[test]
fn spawner_state_serializes_for_restart() {
    let mut spawner = Spawner::new("advanced");
    spawner.tick(50, true, &spawners()).unwrap();
    let json = serde_json::to_string(&spawner).unwrap();
    let restored: Spawner = serde_json::from_str(&json).unwrap();
    assert_eq!(restored, spawner);
}
