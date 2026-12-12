#![allow(dead_code)]

use horizon_automation::{NetworkItem, StorageNetwork};
use horizon_core::config::{AutoMineSettings, GuiSpawnerSettings, StorageNetworkSettings};
use horizon_core::WorldRules;
use std::collections::BTreeSet;

pub fn phase4() -> horizon_core::config::Phase4 {
    WorldRules::shipped().expect("shipped config").phase4
}

pub fn storage() -> StorageNetworkSettings {
    let mut cfg = phase4().storage_networks;
    cfg.enabled = true;
    cfg
}

pub fn spawners() -> GuiSpawnerSettings {
    let mut cfg = phase4().gui_spawners;
    cfg.enabled = true;
    cfg
}

pub fn miners() -> AutoMineSettings {
    let mut cfg = phase4().auto_mines;
    cfg.enabled = true;
    cfg
}

pub fn network() -> StorageNetwork {
    StorageNetwork::new("test-network", storage())
}

pub fn item(id: &str, count: u32) -> NetworkItem {
    NetworkItem::new(id, count)
}

pub fn grants(nodes: &[&str]) -> BTreeSet<String> {
    nodes.iter().map(|node| node.to_string()).collect()
}
