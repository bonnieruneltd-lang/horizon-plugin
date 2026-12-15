//! Authoritative golden byte table for the I0 codec (ADR-0001 I0 items 3 & 4).
//!
//! The expected bytes below are the documented protocol-763 encoding, written
//! out by hand. The implementation is checked **against this table**; it is
//! never regenerated from the implementation's own output.
//!
//! Covers: VarInt/VarLong edges (0, 127, 128, 2^31−1, negatives), truncation,
//! overlong/overflowing varints, string caps, frame length caps, and the
//! state-scoped packet-id values.

mod common;

use common::{encode_hex, fixture_hex};
use horizon_core::wire::{
    read_string, read_string_with_limit, write_string, VarInt, VarLong, WireError, MAX_STRING_BYTES,
};
use horizon_server::net::frame::{self, FrameError, MAX_FRAME_LEN};
use horizon_server::net::handshake::{Handshake, HandshakeError, NextState};
use horizon_server::net::state::{self, handshaking, status, ClientboundId, ServerboundId};

#[test]
fn varint_golden_bytes() {
    let table: &[(i32, &str)] = &[
        (0, "00"),
        (1, "01"),
        (127, "7f"),
        (128, "8001"),
        (255, "ff01"),
        (763, "fb05"),
        (16_383, "ff7f"),
        (16_384, "808001"),
        (2_097_151, "ffff7f"),
        (i32::MAX, "ffffffff07"),
        (-1, "ffffffff0f"),
        (i32::MIN, "8080808008"),
    ];
    for (value, expected) in table {
        let bytes = VarInt::new(*value).to_bytes();
        assert_eq!(encode_hex(&bytes), *expected, "VarInt({value}) encoding");
        assert_eq!(VarInt::new(*value).encoded_len(), bytes.len());
        let (decoded, used) = VarInt::read_from(&bytes).expect("golden bytes decode");
        assert_eq!(decoded.value(), *value, "VarInt({value}) round trip");
        assert_eq!(used, bytes.len());
    }
    assert_eq!(VarInt::MAX_BYTES, 5);
}

#[test]
fn varlong_golden_bytes() {
    let table: &[(i64, &str)] = &[
        (0, "00"),
        (127, "7f"),
        (128, "8001"),
        (2_147_483_647, "ffffffff07"),
        (-1, "ffffffffffffffffff01"),
        (i64::MAX, "ffffffffffffffff7f"),
        (i64::MIN, "80808080808080808001"),
    ];
    for (value, expected) in table {
        let bytes = VarLong::new(*value).to_bytes();
        assert_eq!(encode_hex(&bytes), *expected, "VarLong({value}) encoding");
        assert_eq!(VarLong::new(*value).encoded_len(), bytes.len());
        let (decoded, used) = VarLong::read_from(&bytes).expect("golden bytes decode");
        assert_eq!(decoded.value(), *value, "VarLong({value}) round trip");
        assert_eq!(used, bytes.len());
    }
    assert_eq!(VarLong::MAX_BYTES, 10);
}

#[test]
fn varint_truncation_and_overflow_are_errors_not_panics() {
    assert_eq!(
        VarInt::read_from(&[]),
        Err(WireError::Truncated {
            needed: 5,
            available: 0
        })
    );
    assert_eq!(
        VarInt::read_from(&[0x80]),
        Err(WireError::Truncated {
            needed: 5,
            available: 1
        })
    );
    assert_eq!(
        VarInt::read_from(&[0x80, 0x80, 0x80, 0x80]),
        Err(WireError::Truncated {
            needed: 5,
            available: 4
        })
    );
    // Five continuation bytes: more than five bytes on the wire.
    assert_eq!(VarInt::read_from(&[0x80; 5]), Err(WireError::VarIntTooLong));
    // Fifth byte carries bits above i32::MAX.
    assert_eq!(
        VarInt::read_from(&[0xFF, 0xFF, 0xFF, 0xFF, 0x10]),
        Err(WireError::VarIntTooLong)
    );
    assert_eq!(
        VarLong::read_from(&[0x80; 10]),
        Err(WireError::VarLongTooLong)
    );
    let mut ten = [0xFFu8; 10];
    ten[9] = 0x02;
    assert_eq!(VarLong::read_from(&ten), Err(WireError::VarLongTooLong));
    // A hostile 2^31-1 length prefix cannot drive an allocation here either.
    assert_eq!(
        read_string(&[0xFF, 0xFF, 0xFF, 0xFF, 0x07]),
        Err(WireError::StringTooLong {
            len: i32::MAX as usize,
            max: MAX_STRING_BYTES
        })
    );
}

#[test]
fn string_cap_is_enforced_before_allocation() {
    let mut out = Vec::new();
    write_string(&mut out, "localhost").expect("short string");
    assert_eq!(encode_hex(&out), "096c6f63616c686f7374");
    let (text, used) = read_string(&out).expect("round trip");
    assert_eq!((text.as_str(), used), ("localhost", 10));

    // Length 32768 with no body: rejected by the cap, nothing copied.
    let hostile = VarInt::new(32_768).to_bytes();
    assert_eq!(
        read_string(&hostile),
        Err(WireError::StringTooLong {
            len: 32_768,
            max: MAX_STRING_BYTES
        })
    );
    // Declared 5 bytes, 2 present.
    assert_eq!(
        read_string(&[0x05, b'a', b'b']),
        Err(WireError::Truncated {
            needed: 5,
            available: 2
        })
    );
    // Handshake host cap.
    assert_eq!(
        read_string_with_limit(&[0x81, 0x02, b'a'], 255),
        Err(WireError::StringTooLong { len: 257, max: 255 })
    );
    assert_eq!(
        read_string(&[0x02, 0xFF, 0xFE]),
        Err(WireError::InvalidUtf8)
    );
    assert_eq!(
        read_string(&[0xFF, 0xFF, 0xFF, 0xFF, 0x0F]),
        Err(WireError::NegativeStringLength(-1))
    );
    let too_long = "a".repeat(MAX_STRING_BYTES + 1);
    assert!(matches!(
        write_string(&mut Vec::new(), &too_long),
        Err(WireError::StringTooLong { .. })
    ));
}

#[test]
fn frame_goldens_and_length_caps() {
    // 21-bit frame length field: the cap is 2^21 - 1.
    assert_eq!(MAX_FRAME_LEN, 2_097_151);

    assert_eq!(frame::encode_frame(&[]).expect("empty frame"), vec![0x00]);
    assert_eq!(
        frame::encode_frame(&[0x00]).expect("status request frame"),
        vec![0x01, 0x00]
    );
    assert_eq!(
        frame::decode_length_prefix(&[0x10]).expect("16-byte payload"),
        (16, 1)
    );
    assert_eq!(
        frame::decode_length_prefix(&[0x81, 0x01]).expect("129-byte payload"),
        (129, 2)
    );

    // Oversized payload refused before the output buffer exists.
    let oversized = vec![0u8; MAX_FRAME_LEN + 1];
    assert!(matches!(
        frame::encode_frame(&oversized),
        Err(FrameError::TooLarge {
            max: MAX_FRAME_LEN,
            ..
        })
    ));

    // A length beyond the 21-bit field needs four bytes, so it is rejected as a
    // prefix before any length arithmetic happens.
    let too_large_prefix = VarInt::new((MAX_FRAME_LEN + 1) as i32).to_bytes();
    assert_eq!(too_large_prefix.len(), 4);
    assert!(matches!(
        frame::decode_length_prefix(&too_large_prefix),
        Err(FrameError::LengthPrefixTooLong)
    ));
    // The largest expressible length is accepted by the prefix decoder; the
    // per-state cap is what refuses it in `read_frame`.
    let max_prefix = VarInt::new(MAX_FRAME_LEN as i32).to_bytes();
    assert_eq!(
        frame::decode_length_prefix(&max_prefix).expect("21-bit length"),
        (MAX_FRAME_LEN, 3)
    );

    // More than three prefix bytes: 763 never writes this form.
    assert!(matches!(
        frame::decode_length_prefix(&[0x80, 0x80, 0x80, 0x01]),
        Err(FrameError::LengthPrefixTooLong)
    ));
    // Truncated prefix inside the window.
    assert!(matches!(
        frame::decode_length_prefix(&[0x80, 0x80]),
        Err(FrameError::Wire(WireError::Truncated { .. }))
    ));
}

#[test]
fn packet_ids_are_state_scoped() {
    // `0x00` is legitimate in two states; the module path and the direction
    // type keep the call sites apart. These numbers are the I0 id table.
    assert_eq!(handshaking::HANDSHAKE, ServerboundId(0x00));
    assert_eq!(status::STATUS_REQUEST, ServerboundId(0x00));
    assert_eq!(status::STATUS_RESPONSE, ClientboundId(0x00));
    assert_eq!(status::PING_REQUEST, ServerboundId(0x01));
    assert_eq!(status::PONG_RESPONSE, ClientboundId(0x01));
    assert_eq!(handshaking::HANDSHAKE.0, status::STATUS_REQUEST.0);
    assert_eq!(state::NEXT_STATE_STATUS, 1);
    assert_eq!(state::NEXT_STATE_LOGIN, 2);
}

#[test]
fn captured_handshake_fixture_decodes_and_re_encodes() {
    let captured = fixture_hex("handshake_status");
    let (length, prefix) = frame::decode_length_prefix(&captured).expect("frame prefix");
    assert_eq!((length, prefix), (16, 1));
    assert_eq!(captured.len(), prefix + length);

    let handshake = Handshake::decode(&captured[prefix..]).expect("handshake decodes");
    assert_eq!(
        handshake,
        Handshake {
            protocol: 763,
            server_address: "localhost".to_string(),
            server_port: 25565,
            next_state: NextState::Status,
        }
    );
    assert_eq!(
        handshake.encode().expect("re-encode"),
        captured[prefix..].to_vec()
    );

    // The request/ping fixtures are the state-scoped ids plus the echo payload.
    assert_eq!(fixture_hex("status_request"), vec![0x01, 0x00]);
    let mut expected_ping = vec![0x09, 0x01];
    expected_ping.extend_from_slice(&common::PING_LONG.to_be_bytes());
    assert_eq!(fixture_hex("status_ping"), expected_ping);
}

#[test]
fn handshake_rejects_malformed_payloads() {
    let good = fixture_hex("handshake_status");
    let payload = &good[1..];

    // Wrong packet id.
    let mut wrong_id = payload.to_vec();
    wrong_id[0] = 0x01;
    assert_eq!(
        Handshake::decode(&wrong_id),
        Err(HandshakeError::UnexpectedPacketId(0x01))
    );

    // Unknown next state (3 is not used by protocol 763).
    let mut bad_state = payload.to_vec();
    *bad_state.last_mut().expect("non-empty") = 0x03;
    assert_eq!(
        Handshake::decode(&bad_state),
        Err(HandshakeError::UnknownNextState(3))
    );

    // Trailing byte.
    let mut trailing = payload.to_vec();
    trailing.push(0x00);
    assert_eq!(
        Handshake::decode(&trailing),
        Err(HandshakeError::TrailingBytes(1))
    );

    // Truncated port.
    let truncated = &payload[..payload.len() - 3];
    assert!(matches!(
        Handshake::decode(truncated),
        Err(HandshakeError::Wire(WireError::Truncated { .. }))
    ));

    // Host longer than the 255-byte cap is refused without copying it.
    let mut too_long = Vec::new();
    VarInt::new(0x00).write_to(&mut too_long);
    VarInt::new(763).write_to(&mut too_long);
    VarInt::new(256).write_to(&mut too_long);
    too_long.extend(std::iter::repeat(b'a').take(256));
    too_long.extend_from_slice(&25565u16.to_be_bytes());
    VarInt::new(1).write_to(&mut too_long);
    assert_eq!(
        Handshake::decode(&too_long),
        Err(HandshakeError::Wire(WireError::StringTooLong {
            len: 256,
            max: 255
        }))
    );
}
