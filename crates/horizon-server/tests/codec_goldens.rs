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

use common::{assert_bytes_eq, encode_hex, fixture_hex};
use horizon_core::wire::{
    read_string, read_string_with_limit, write_string, VarInt, VarLong, WireError, MAX_STRING_BYTES,
};
use horizon_server::net::frame::{self, FrameError, MAX_FRAME_LEN};
use horizon_server::net::handshake::{Handshake, HandshakeError, NextState};
use horizon_server::net::login::{self as login_codec, LoginStart};
use horizon_server::net::state::{
    self, handshaking, login as login_ids, status, ClientboundId, ServerboundId,
};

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
#[test]
fn i1_login_ids_are_state_scoped_and_pinned() {
    // Login is the server's own framing (lead developer's I1 contract); play
    // ids come from `horizon_ui::proto` and are asserted there.
    assert_eq!(login_ids::DISCONNECT, ClientboundId(0x00));
    assert_eq!(login_ids::ENCRYPTION_REQUEST, ClientboundId(0x01));
    assert_eq!(login_ids::SUCCESS, ClientboundId(0x02));
    assert_eq!(login_ids::SET_COMPRESSION, ClientboundId(0x03));
    assert_eq!(login_ids::PLUGIN_REQUEST, ClientboundId(0x04));
    assert_eq!(login_ids::LOGIN_START, ServerboundId(0x00));
    assert_eq!(login_ids::ENCRYPTION_RESPONSE, ServerboundId(0x01));
    assert_eq!(login_ids::PLUGIN_RESPONSE, ServerboundId(0x02));
    // `0x00` means three different packets; the state module keeps them apart.
    assert_eq!(login_ids::DISCONNECT.0, status::STATUS_RESPONSE.0);
    assert_eq!(login_ids::LOGIN_START.0, handshaking::HANDSHAKE.0);
    assert_eq!(login_ids::DISCONNECT.0, login_ids::LOGIN_START.0);
}

#[test]
fn i1_set_compression_golden_bytes() {
    // `VarInt(0x03) || VarInt(threshold)`, written out from the layout.
    let payload = login_codec::encode_set_compression(256);
    assert_eq!(encode_hex(&payload), "038002");
    assert_eq!(
        login_codec::encode_set_compression(0),
        vec![0x03, 0x00],
        "threshold 0 compresses every frame"
    );
    assert_eq!(
        login_codec::encode_set_compression(2_097_151),
        vec![0x03, 0xff, 0xff, 0x7f],
        "the largest legal threshold"
    );

    // Committed as a fixture: the frame a client actually receives.
    let framed = frame::encode_frame(&payload).expect("frame");
    assert_eq!(encode_hex(&framed), "03038002");
    assert_bytes_eq(
        &framed,
        &fixture_hex("set_compression_256"),
        "Set Compression frame drifted from the fixture",
    );
}

#[test]
fn i1_login_fixtures_decode_and_re_encode() {
    let handshake = fixture_hex("handshake_login");
    let (length, prefix) = frame::decode_length_prefix(&handshake).expect("prefix");
    assert_eq!((length, prefix), (16, 1));
    let decoded = Handshake::decode(&handshake[prefix..]).expect("handshake");
    assert_eq!(decoded.protocol, 763);
    assert_eq!(decoded.next_state, NextState::Login);
    assert_eq!(
        decoded.encode().expect("re-encode"),
        handshake[prefix..].to_vec()
    );

    let start = fixture_hex("login_start_steve");
    let (length, prefix) = frame::decode_length_prefix(&start).expect("prefix");
    assert_eq!((length, prefix), (8, 1));
    let decoded = LoginStart::decode(&start[prefix..]).expect("login start");
    assert_eq!(decoded.name, "Steve");
    assert_eq!(decoded.uuid, None);
    assert_eq!(
        decoded.resolved_uuid(),
        [
            0x56, 0x27, 0xdd, 0x98, 0xe6, 0xbe, 0x3c, 0x21, 0xb8, 0xa8, 0xe9, 0x23, 0x44, 0x18,
            0x36, 0x41
        ],
        "offline UUID for Steve"
    );
    assert_eq!(
        decoded.encode().expect("re-encode"),
        start[prefix..].to_vec()
    );
}

#[test]
fn i1_login_start_with_the_uuid_flag_is_pinned_and_ignored() {
    // Both documented forms are golden: flag 0 (`login_start_steve.hex`) and
    // flag 1 (this fixture). The client-supplied UUID is decoded, but offline
    // mode always assigns the name-derived one — a client cannot choose its id.
    let with_uuid = fixture_hex("login_start_steve_uuid");
    let (length, prefix) = frame::decode_length_prefix(&with_uuid).expect("prefix");
    assert_eq!((length, prefix), (24, 1));
    assert_eq!(with_uuid.len(), prefix + length);

    let decoded = LoginStart::decode(&with_uuid[prefix..]).expect("login start with uuid");
    assert_eq!(decoded.name, "Steve");
    assert_eq!(decoded.uuid, Some([0x11; 16]));
    assert_eq!(
        decoded.resolved_uuid(),
        horizon_server::net::uuid::offline_uuid("Steve"),
        "the claimed UUID never wins over the offline derivation"
    );
    assert_eq!(
        decoded.encode().expect("re-encode"),
        with_uuid[prefix..].to_vec()
    );

    // The payload layout, byte for byte: id, name string, flag 1, 16 uuid bytes.
    assert_eq!(with_uuid[1], 0x00);
    assert_eq!(with_uuid[2], 0x05);
    assert_eq!(&with_uuid[3..8], b"Steve");
    assert_eq!(with_uuid[8], 0x01);
    assert_eq!(&with_uuid[9..25], &[0x11; 16][..]);
}

#[test]
fn i1_play_ids_match_the_documented_763_table() {
    // `horizon_ui::proto` is the source of the play id table (ADR-0001 §2); this
    // is the server-side cross-check against the documented protocol-763 values,
    // so a drift in either direction fails here. Documented 1.20.1 (763) table,
    // confirmed by the archived wiki.vg page for 763 and the 1.20 machine
    // readable protocol data: play Disconnect 0x1A, Keep Alive 0x23, Chunk Data
    // and Update Light 0x24, Update Light 0x27, Login 0x28, serverbound Keep
    // Alive 0x12. Protocol 764 (1.20.2) inserts Chunk Batch Finished/Start at
    // 0x0C/0x0D and shifts this range by one (0x1B/0x24/0x25/0x29, echo 0x14);
    // pinning the echo as well as the clientbound ids makes a spliced table fail
    // here instead of on a live client.
    assert_eq!(horizon_ui::clientbound::DISCONNECT, 0x1A);
    assert_eq!(horizon_ui::clientbound::KEEP_ALIVE, 0x23);
    assert_eq!(horizon_ui::clientbound::CHUNK_DATA, 0x24);
    assert_eq!(horizon_ui::clientbound::UPDATE_LIGHT, 0x27);
    assert_eq!(horizon_ui::clientbound::JOIN_GAME, 0x28);
    assert_eq!(horizon_ui::serverbound::KEEP_ALIVE, 0x12);

    // Anchors merged in I0 sit on either side of that range, so the block
    // cannot be shifted as a whole.
    assert_eq!(horizon_ui::clientbound::BOSS_BAR, 0x0B);
    assert_eq!(horizon_ui::clientbound::OPEN_SCREEN, 0x30);
    assert_eq!(horizon_ui::clientbound::SYSTEM_CHAT_MESSAGE, 0x64);

    // The login ids the server owns are state-scoped separately.
    assert_ne!(login_ids::DISCONNECT.0, horizon_ui::clientbound::DISCONNECT);
}

#[test]
fn i1_login_success_is_uuid_name_and_zero_properties() {
    let uuid = horizon_server::net::uuid::offline_uuid("Steve");
    let payload = horizon_server::net::login::encode_login_success(&uuid, "Steve").expect("encode");
    let mut expected = vec![0x02];
    expected.extend_from_slice(&uuid);
    expected.push(0x05);
    expected.extend_from_slice(b"Steve");
    expected.push(0x00);
    assert_bytes_eq(&payload, &expected, "Login Success layout");
    assert_eq!(payload.len(), 24);
}

#[test]
fn i1_compressed_frame_shape_is_pinned_where_it_is_stable() {
    use horizon_server::net::compression::{decode_payload, encode_payload, CompressionError};

    // Deflate output is implementation-defined (flate2 may use zlib-rs or
    // miniz), so the *compressed bytes* are not pinned. What is pinned: the
    // declared-length prefix, that the body is a zlib stream, and that the round
    // trip is exact.
    let payload = vec![0x5au8; 1024];
    let encoded = encode_payload(&payload, Some(256)).expect("encode");
    let (declared, used) = VarInt::read_from(&encoded).expect("prefix");
    assert_eq!(declared.value(), 1024);
    assert_eq!(encoded[used], 0x78, "zlib CMF byte");
    assert_eq!(
        decode_payload(&encoded, 4096, Some(256)).expect("decode"),
        payload
    );

    // Below the threshold: the `0` sentinel and the raw packet.
    let small = vec![0x24u8; 8];
    let encoded = encode_payload(&small, Some(256)).expect("encode");
    assert_eq!(encoded[0], 0x00);
    assert_eq!(&encoded[1..], &small[..]);

    // A frame declaring more than the cap is refused before allocation.
    let mut bomb = VarInt::new(i32::MAX).to_bytes();
    bomb.extend_from_slice(&[0x78, 0x9c, 0x03, 0x00]);
    assert_eq!(
        decode_payload(&bomb, 1024, Some(256)),
        Err(CompressionError::TooLarge {
            declared: i32::MAX as usize,
            max: 1024
        })
    );
}

#[test]
fn a_negative_frame_length_cannot_be_expressed_in_the_21_bit_prefix() {
    // `VarInt(-1)` is five bytes, and the prefix decoder only ever looks at
    // three, so a negative length is unreachable from the wire. The
    // `FrameError::NegativeLength` arm stays as defence in depth; this pins the
    // reason it is not reachable.
    assert_eq!(VarInt::new(-1).to_bytes().len(), 5);
    assert!(matches!(
        frame::decode_length_prefix(&VarInt::new(-1).to_bytes()),
        Err(FrameError::LengthPrefixTooLong)
    ));
    // Within three bytes the largest value is 2^21 - 1, which is the cap.
    assert_eq!(
        frame::decode_length_prefix(&[0xff, 0xff, 0x7f]).expect("max"),
        (MAX_FRAME_LEN, 3)
    );
}
