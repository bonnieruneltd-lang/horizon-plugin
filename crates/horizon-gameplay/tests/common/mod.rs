#![allow(dead_code)]

use horizon_core::config::{
    ItemStackingSettings, LeafDecaySettings, PlayerHeadSettings, RoadSpeedSettings,
    TreeFellingSettings, VeinMinerSettings,
};
use horizon_core::{RegionId, WorldRules};
use horizon_gameplay::{PlayerSession, SkinTexture, TestWorld};

fn phase1() -> horizon_core::config::Phase1 {
    WorldRules::shipped().expect("shipped config").phase1
}

pub fn leaf() -> LeafDecaySettings {
    let mut cfg = phase1().leaf_decay;
    cfg.enabled = true;
    cfg
}

pub fn vein() -> VeinMinerSettings {
    let mut cfg = phase1().vein_miner;
    cfg.enabled = true;
    cfg
}

pub fn fell() -> TreeFellingSettings {
    let mut cfg = phase1().tree_felling;
    cfg.enabled = true;
    cfg
}

pub fn heads() -> PlayerHeadSettings {
    let mut cfg = phase1().player_heads;
    cfg.enabled = true;
    cfg
}

pub fn roads() -> RoadSpeedSettings {
    let mut cfg = phase1().road_speed;
    cfg.enabled = true;
    cfg
}

pub fn stacking() -> ItemStackingSettings {
    let mut cfg = phase1().item_stacking;
    cfg.enabled = true;
    cfg
}

pub fn world(regions: &[u32]) -> TestWorld {
    let mut world = TestWorld::default();
    for region in regions {
        world.load_region(RegionId(*region));
    }
    world
}

pub fn player(id: &str, region: u32, permission: &str) -> PlayerSession {
    PlayerSession::new(id, RegionId(region))
        .with_permission(permission)
        .with_tool("minecraft:diamond_pickaxe", 1_000)
}

pub fn skin() -> SkinTexture {
    SkinTexture {
        value: "dGV4dHVyZQ==".to_string(),
        signature: Some("c2lnbmF0dXJl".to_string()),
    }
}
