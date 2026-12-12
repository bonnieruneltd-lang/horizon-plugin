mod common;

use common::*;
use horizon_voice::{Packet, ProtocolError, VoiceErrorCode};

#[test]
fn all_packets_round_trip() {
    let version = 1u16;
    let packets = vec![
        hello(7, 1.5, 3),
        Packet::Welcome {
            session: 9,
            sample_rate: 48_000,
            frame_ms: 20,
            bitrate: 32_000,
        },
        Packet::Position {
            session: 9,
            x: -1.0,
            y: 2.0,
            z: 3.0,
            group: 4,
        },
        Packet::Voice {
            session: 9,
            sequence: 7,
            timestamp_ms: 123,
            group: 4,
            payload: vec![1, 2, 3, 4],
        },
        Packet::Ping { nonce: 42 },
        Packet::Pong { nonce: 42 },
        Packet::Bye { session: 9 },
        Packet::Error {
            code: VoiceErrorCode::Unauthorized,
        },
    ];
    for packet in packets {
        let bytes = packet.encode(version);
        assert_eq!(Packet::decode(&bytes, version).unwrap(), packet);
    }
}

#[test]
fn malformed_packets_are_rejected() {
    let version = 1u16;
    assert!(matches!(
        Packet::decode(&[], version),
        Err(ProtocolError::TooShort)
    ));
    let mut bytes = hello(1, 0.0, 0).encode(version);
    bytes[0] ^= 0xFF;
    assert!(matches!(
        Packet::decode(&bytes, version),
        Err(ProtocolError::BadMagic)
    ));

    let mut wrong = hello(1, 0.0, 0).encode(version + 1);
    assert!(matches!(
        Packet::decode(&wrong, version),
        Err(ProtocolError::UnsupportedVersion { .. })
    ));

    wrong = hello(1, 0.0, 0).encode(version);
    wrong.push(0);
    assert!(matches!(
        Packet::decode(&wrong, version),
        Err(ProtocolError::Malformed(_))
    ));

    let oversized = Packet::Voice {
        session: 1,
        sequence: 0,
        timestamp_ms: 0,
        group: 0,
        payload: vec![0u8; 1_201],
    };
    assert!(matches!(
        Packet::decode(&oversized.encode(version), version),
        Err(ProtocolError::TooLarge)
    ));
}

#[test]
fn unknown_packet_kind_is_rejected() {
    let mut bytes = hello(1, 0.0, 0).encode(1);
    bytes[6] = 99; // header = magic(4) + version(2) + kind
    assert!(matches!(
        Packet::decode(&bytes, 1),
        Err(ProtocolError::UnknownKind(99))
    ));
}
