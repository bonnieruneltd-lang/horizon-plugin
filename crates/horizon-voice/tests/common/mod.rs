#![allow(dead_code)]

use horizon_core::config::VoiceSettings;
use horizon_core::WorldRules;
use horizon_voice::{Packet, VoiceServer};
use std::net::SocketAddr;

pub fn phase6() -> horizon_core::config::Phase6 {
    WorldRules::shipped().expect("shipped config").phase6
}

pub fn settings() -> VoiceSettings {
    let mut cfg = phase6().voice;
    cfg.enabled = true;
    cfg
}

pub fn addr(port: u16) -> SocketAddr {
    format!("127.0.0.1:{port}").parse().unwrap()
}

pub fn hello(player: u64, x: f32, group: u32) -> Packet {
    Packet::Hello {
        player_id: player,
        token: 0,
        x,
        y: 64.0,
        z: 0.0,
        group,
        capabilities: 1,
    }
}

pub fn join(server: &mut VoiceServer, address: SocketAddr, player: u64, x: f32, group: u32) -> u64 {
    let outputs = server.handle(
        &hello(player, x, group).encode(server.settings().protocol_version),
        address,
        0,
    );
    assert_eq!(outputs.len(), 1, "welcome expected");
    match Packet::decode(&outputs[0].bytes, server.settings().protocol_version).unwrap() {
        Packet::Welcome { session, .. } => session,
        other => panic!("expected welcome, got {other:?}"),
    }
}
