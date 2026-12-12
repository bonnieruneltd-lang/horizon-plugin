mod common;

use common::*;
use horizon_voice::{Packet, VoiceErrorCode, VoiceServer};
use std::net::SocketAddr;

fn voice(session: u64, sequence: u32) -> Packet {
    Packet::Voice {
        session,
        sequence,
        timestamp_ms: 1,
        group: 0,
        payload: vec![0xAB; 160],
    }
}

fn send(server: &mut VoiceServer, from: SocketAddr, packet: Packet, now: u64) -> Vec<SocketAddr> {
    let bytes = packet.encode(server.settings().protocol_version);
    server
        .handle(&bytes, from, now)
        .into_iter()
        .map(|out| out.to)
        .collect()
}

#[test]
fn handshake_assigns_sessions_and_enforces_limits_and_tokens() {
    let mut server = VoiceServer::new(settings());
    let session = join(&mut server, addr(1), 10, 0.0, 0);
    assert_eq!(session, 1);
    assert_eq!(server.client_count(), 1);

    let mut token_settings = settings();
    token_settings.handshake_token = 42;
    let mut token_server = VoiceServer::new(token_settings);
    let outputs = token_server.handle(
        &hello(1, 0.0, 0).encode(token_server.settings().protocol_version),
        addr(2),
        0,
    );
    assert_eq!(
        Packet::decode(&outputs[0].bytes, 1).unwrap(),
        Packet::Error {
            code: VoiceErrorCode::Unauthorized
        }
    );

    let mut full_settings = settings();
    full_settings.max_speakers = 1;
    let mut full = VoiceServer::new(full_settings);
    join(&mut full, addr(3), 1, 0.0, 0);
    let outputs = full.handle(
        &hello(2, 0.0, 0).encode(full.settings().protocol_version),
        addr(4),
        0,
    );
    assert_eq!(
        Packet::decode(&outputs[0].bytes, 1).unwrap(),
        Packet::Error {
            code: VoiceErrorCode::ServerFull
        }
    );

    let mut disabled_settings = settings();
    disabled_settings.enabled = false;
    let mut disabled = VoiceServer::new(disabled_settings);
    let outputs = disabled.handle(
        &hello(1, 0.0, 0).encode(disabled.settings().protocol_version),
        addr(5),
        0,
    );
    assert_eq!(
        Packet::decode(&outputs[0].bytes, 1).unwrap(),
        Packet::Error {
            code: VoiceErrorCode::Disabled
        }
    );
}

#[test]
fn version_mismatch_returns_an_error_packet() {
    let mut server = VoiceServer::new(settings());
    let bytes = hello(1, 0.0, 0).encode(server.settings().protocol_version + 1);
    let outputs = server.handle(&bytes, addr(1), 0);
    assert!(matches!(
        Packet::decode(&outputs[0].bytes, server.settings().protocol_version).unwrap(),
        Packet::Error {
            code: VoiceErrorCode::UnsupportedVersion
        }
    ));
}

#[test]
fn proximity_and_group_routing_work_together() {
    let mut server = VoiceServer::new(settings());
    let a = addr(1);
    let b = addr(2);
    let c = addr(3);
    let d = addr(4);
    let e = addr(5);
    let sa = join(&mut server, a, 1, 0.0, 0);
    join(&mut server, b, 2, 10.0, 0);
    join(&mut server, c, 3, 100.0, 0);
    join(&mut server, d, 4, 100.0, 1);
    join(&mut server, e, 5, 0.0, 1);

    let recipients = send(&mut server, a, voice(sa, 1), 1);
    assert_eq!(recipients, vec![b, e], "near players receive");

    // Move A into group 1; D is far but shares the group.
    let position = Packet::Position {
        session: sa,
        x: 0.0,
        y: 64.0,
        z: 0.0,
        group: 1,
    };
    send(&mut server, a, position, 2);
    let recipients = send(&mut server, a, voice(sa, 2), 3);
    assert_eq!(recipients, vec![b, d, e]);
    assert!(!recipients.contains(&c), "far, different group");
}

#[test]
fn unauthenticated_voice_and_ping_are_rejected_or_ignored() {
    let mut server = VoiceServer::new(settings());
    let a = addr(1);
    let sa = join(&mut server, a, 1, 0.0, 0);
    let outputs = server.handle(
        &voice(sa + 1, 1).encode(server.settings().protocol_version),
        a,
        1,
    );
    assert!(matches!(
        Packet::decode(&outputs[0].bytes, 1).unwrap(),
        Packet::Error {
            code: VoiceErrorCode::NotAuthenticated
        }
    ));

    let stranger = addr(9);
    assert!(server
        .handle(
            &Packet::Ping { nonce: 1 }.encode(server.settings().protocol_version),
            stranger,
            1
        )
        .is_empty());

    let pong = server.handle(
        &Packet::Ping { nonce: 7 }.encode(server.settings().protocol_version),
        a,
        2,
    );
    assert_eq!(
        Packet::decode(&pong[0].bytes, 1).unwrap(),
        Packet::Pong { nonce: 7 }
    );

    server.handle(
        &Packet::Bye { session: sa }.encode(server.settings().protocol_version),
        a,
        3,
    );
    assert_eq!(server.client_count(), 0);
}

#[test]
fn sessions_expire_after_the_configured_timeout() {
    let mut settings = settings();
    settings.session_timeout_ms = 100;
    let mut server = VoiceServer::new(settings);
    join(&mut server, addr(1), 1, 0.0, 0);
    assert_eq!(server.expire(100), 0);
    assert_eq!(server.expire(101), 1);
    assert_eq!(server.client_count(), 0);
    assert_eq!(server.metrics().expired_sessions, 1);
}
