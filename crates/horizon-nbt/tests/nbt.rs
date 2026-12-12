use horizon_nbt::{from_bytes, to_bytes, NamedTag, NbtError, NbtTag, TAG_COMPOUND};

fn all_types() -> NamedTag {
    let tag = NbtTag::compound([
        ("byte", NbtTag::Byte(-7)),
        ("short", NbtTag::Short(30000)),
        ("int", NbtTag::Int(-2_000_000_000)),
        ("long", NbtTag::Long(i64::MIN + 1)),
        ("float", NbtTag::Float(1.5)),
        ("double", NbtTag::Double(-2.25)),
        ("bytes", NbtTag::ByteArray(vec![0, 1, 127, 255])),
        (
            "string",
            NbtTag::String("héllo 日本語 😀 \0 end".to_string()),
        ),
        (
            "list",
            NbtTag::List(vec![NbtTag::Int(1), NbtTag::Int(2), NbtTag::Int(3)]),
        ),
        (
            "compound",
            NbtTag::compound([
                ("nested", NbtTag::String("yes".into())),
                ("empty_list", NbtTag::List(vec![])),
                ("empty_compound", NbtTag::empty_compound()),
            ]),
        ),
        ("ints", NbtTag::IntArray(vec![1, -2, 3])),
        ("longs", NbtTag::LongArray(vec![1, -2, 3])),
    ]);
    NamedTag::new("root", tag)
}

#[test]
fn round_trip_all_tag_types_is_byte_identical() {
    let original = all_types();
    let bytes = to_bytes(&original);
    let decoded = from_bytes(&bytes).expect("decode");
    assert_eq!(decoded, original);
    let reencoded = to_bytes(&decoded);
    assert_eq!(bytes, reencoded, "encoding must be deterministic");
}

#[test]
fn golden_bytes_match_the_java_binary_layout() {
    let named = NamedTag::new(
        "hello",
        NbtTag::compound([("B", NbtTag::Byte(1)), ("I", NbtTag::Int(0x0102_0304))]),
    );
    let bytes = to_bytes(&named);
    let expected: Vec<u8> = vec![
        TAG_COMPOUND,
        0x00,
        0x05,
        b'h',
        b'e',
        b'l',
        b'l',
        b'o',
        0x01,
        0x00,
        0x01,
        b'B',
        0x01,
        0x03,
        0x00,
        0x01,
        b'I',
        0x01,
        0x02,
        0x03,
        0x04,
        0x00,
    ];
    assert_eq!(bytes, expected);
}

#[test]
fn modified_utf8_matches_java_encoding() {
    // U+0000 -> C0 80; U+00E9 -> C3 A9; U+65E5 -> E6 97 A5; U+1F600 -> surrogate pair.
    let named = NamedTag::new(
        "x",
        NbtTag::compound([("s", NbtTag::String("\0é日😀".into()))]),
    );
    let bytes = to_bytes(&named);
    assert!(bytes.windows(2).any(|w| w == [0xC0, 0x80]));
    assert!(bytes.windows(2).any(|w| w == [0xC3, 0xA9]));
    assert!(bytes.windows(3).any(|w| w == [0xE6, 0x97, 0xA5]));
    assert!(
        bytes.windows(3).any(|w| w == [0xED, 0xA0, 0xBD]),
        "high surrogate ED A0 BD"
    );
    assert!(
        bytes.windows(3).any(|w| w == [0xED, 0xB8, 0x80]),
        "low surrogate ED B8 80"
    );
    let decoded = from_bytes(&bytes).unwrap();
    assert_eq!(decoded, named);
}

#[test]
fn empty_list_encodes_with_end_element_type() {
    let named = NamedTag::new("", NbtTag::compound([("l", NbtTag::List(vec![]))]));
    let bytes = to_bytes(&named);
    // ... root name, then key "l", element type 0, length 0, compound end.
    assert_eq!(
        &bytes[bytes.len() - 10..],
        &[0x09, 0x00, 0x01, b'l', 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]
    );
    assert_eq!(from_bytes(&bytes).unwrap(), named);
}

#[test]
fn heterogeneous_lists_are_rejected_on_write() {
    let named = NamedTag::root(NbtTag::List(vec![
        NbtTag::Int(1),
        NbtTag::String("x".into()),
    ]));
    let mut out = Vec::new();
    let err = horizon_nbt::write_named(&mut out, &named).unwrap_err();
    assert!(matches!(err, NbtError::HeterogeneousList { .. }));
}

#[test]
fn trailing_bytes_and_negative_lengths_are_rejected() {
    let mut bytes = to_bytes(&NamedTag::root(NbtTag::empty_compound()));
    bytes.push(0);
    assert!(matches!(from_bytes(&bytes), Err(NbtError::TrailingBytes)));

    // Root list with length -1 (element type 0x03, then 0xFFFFFFFF).
    let bad = vec![0x09u8, 0x00, 0x00, 0x03, 0xFF, 0xFF, 0xFF, 0xFF];
    assert!(matches!(from_bytes(&bad), Err(NbtError::LengthLimit(_))));
}

#[test]
fn gzip_round_trip() {
    let dir = std::env::temp_dir().join(format!("horizon-nbt-gzip-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("level.dat");
    let named = all_types();
    horizon_nbt::write_gzip(&path, &named).unwrap();
    let decoded = horizon_nbt::read_gzip(&path).unwrap();
    assert_eq!(decoded, named);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn unknown_fields_survive_reencoding() {
    // Simulate a future/unknown field: our compound keeps it verbatim.
    let named = NamedTag::new(
        "",
        NbtTag::compound([
            ("future_flag", NbtTag::Long(42)),
            ("Items", NbtTag::List(vec![])),
        ]),
    );
    let bytes = to_bytes(&named);
    let decoded = from_bytes(&bytes).unwrap();
    assert_eq!(decoded.tag.get_i64("future_flag"), Some(42));
    assert_eq!(to_bytes(&decoded), bytes);
}
