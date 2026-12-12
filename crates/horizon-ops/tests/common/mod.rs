#![allow(dead_code)]

use horizon_core::config::{
    ChatFormattingSettings, CombatSettings, OreObfuscationSettings, PregeneratorSettings,
};
use horizon_core::WorldRules;

pub fn phase5() -> horizon_core::config::Phase5 {
    WorldRules::shipped().expect("shipped config").phase5
}

pub fn obfuscation() -> OreObfuscationSettings {
    let mut cfg = phase5().ore_obfuscation;
    cfg.enabled = true;
    cfg
}

pub fn combat() -> CombatSettings {
    let mut cfg = phase5().combat_tagging;
    cfg.enabled = true;
    cfg
}

pub fn chat() -> ChatFormattingSettings {
    let mut cfg = phase5().chat_formatting;
    cfg.enabled = true;
    cfg
}

pub fn pregenerator() -> PregeneratorSettings {
    let mut cfg = phase5().chunk_pregenerator;
    cfg.enabled = true;
    cfg
}
