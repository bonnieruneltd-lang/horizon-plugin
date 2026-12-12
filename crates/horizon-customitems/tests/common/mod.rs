#![allow(dead_code)]

use horizon_core::config::{CustomItemsSettings, ResourcePackSettings};
use horizon_core::WorldRules;
use horizon_customitems::CustomItemEngine;

pub fn phase3() -> horizon_core::config::Phase3 {
    WorldRules::shipped().expect("shipped config").phase3
}

pub fn pack() -> ResourcePackSettings {
    let mut cfg = phase3().resource_pack;
    cfg.enabled = true;
    cfg.base_url = "http://127.0.0.1:8123".to_string();
    cfg
}

pub fn items() -> CustomItemsSettings {
    let mut cfg = phase3().custom_items;
    cfg.enabled = true;
    cfg
}

pub fn engine() -> CustomItemEngine {
    CustomItemEngine::new(items())
}
