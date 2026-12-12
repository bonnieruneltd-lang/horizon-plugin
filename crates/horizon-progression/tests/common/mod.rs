#![allow(dead_code)]

use horizon_core::config::{HomesSettings, JobsSettings, Phase2, TpaSettings, WarpsSettings};
use horizon_core::WorldRules;
use horizon_progression::{Location, TestTeleportWorld};
use std::collections::BTreeSet;

pub fn phase2() -> Phase2 {
    WorldRules::shipped().expect("shipped config").phase2
}

pub fn homes() -> HomesSettings {
    let mut cfg = phase2().homes;
    cfg.enabled = true;
    cfg.warmup_ticks = 10;
    cfg.cooldown_ticks = 20;
    cfg
}

pub fn warps() -> WarpsSettings {
    let mut cfg = phase2().warps;
    cfg.enabled = true;
    cfg.warmup_ticks = 5;
    cfg.cooldown_ticks = 10;
    cfg
}

pub fn tpa() -> TpaSettings {
    let mut cfg = phase2().tpa;
    cfg.enabled = true;
    cfg.warmup_ticks = 5;
    cfg.cooldown_ticks = 10;
    cfg.request_timeout_ticks = 50;
    cfg
}

pub fn jobs() -> JobsSettings {
    let mut cfg = phase2().jobs;
    cfg.enabled = true;
    cfg.max_level = 3;
    cfg.base_level_xp = 10;
    cfg.level_growth_percent = 100;
    cfg.max_prestige = 1;
    cfg.prestige_xp_required = 100;
    cfg.xp_multiplier_percent_per_prestige = 10;
    cfg.money_multiplier_percent_per_prestige = 10;
    cfg.event_history = 4;
    cfg.mining.xp_per_action = 10;
    cfg.mining.money_minor_per_action = 10;
    cfg.woodcutting.xp_per_action = 6;
    cfg.woodcutting.money_minor_per_action = 2;
    cfg.fishing.xp_per_action = 10;
    cfg.fishing.money_minor_per_action = 5;
    cfg.building.xp_per_action = 2;
    cfg.building.money_minor_per_action = 1;
    cfg
}

pub fn world() -> TestTeleportWorld {
    let mut world = TestTeleportWorld::default();
    world.load_region(horizon_core::RegionId(0));
    world.load_region(horizon_core::RegionId(1));
    world
}

pub fn loc(x: i32) -> Location {
    Location::new("minecraft:overworld", horizon_core::BlockPos::new(x, 64, 0))
}

pub fn grants(nodes: &[&str]) -> BTreeSet<String> {
    nodes.iter().map(|node| node.to_string()).collect()
}
