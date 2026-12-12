mod common;

use common::*;
use horizon_customitems::{read_zip_entries, sha1_hex, ResourcePackBuilder};

#[test]
fn sha1_matches_known_vectors() {
    assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
    assert_eq!(
        sha1_hex(b"The quick brown fox jumps over the lazy dog"),
        "2fd4e1c67a2d28fced849ee1bb76e7391b93eb12"
    );
}

#[test]
fn pack_contains_meta_item_overrides_blocks_armour_and_emotes() {
    let mut builder = ResourcePackBuilder::new(pack(), items());
    let bytes = builder.build();
    let entries = read_zip_entries(&bytes).expect("valid zip");

    let meta: serde_json::Value =
        serde_json::from_slice(entries.get("pack.mcmeta").expect("meta")).unwrap();
    assert_eq!(meta["pack"]["pack_format"], 15);

    let override_model = entries
        .get("assets/minecraft/models/item/carrot_on_a_stick.json")
        .expect("base item override");
    let override_json: serde_json::Value = serde_json::from_slice(override_model).unwrap();
    assert_eq!(
        override_json["overrides"][0]["predicate"]["custom_model_data"],
        1001
    );
    assert_eq!(
        override_json["overrides"][0]["model"],
        "horizon:item/magic_wand"
    );

    let blockstates: serde_json::Value = serde_json::from_slice(
        entries
            .get("assets/minecraft/blockstates/note_block.json")
            .expect("note block states"),
    )
    .unwrap();
    assert_eq!(
        blockstates["variants"]["instrument=harp,note=0,powered=false"]["model"],
        "horizon:block/ruby_block"
    );
    assert_eq!(
        blockstates["variants"]["instrument=basedrum,note=7,powered=true"]["model"],
        "minecraft:block/note_block",
        "vanilla note-block states stay renderable"
    );

    assert!(entries.contains_key("assets/horizon/textures/block/ruby_block.png"));
    assert!(entries.contains_key("assets/minecraft/textures/models/armor/ruby_layer_1.png"));
    assert!(entries.contains_key("assets/horizon/emotes/wave.json"));
    assert!(entries.contains_key("assets/horizon/models/item/magic_wand.json"));

    for path in [
        "pack.png",
        "assets/horizon/textures/item/magic_wand.png",
        "assets/horizon/textures/block/ruby_block.png",
    ] {
        let png = entries.get(path).expect(path);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "{path} is a PNG");
    }
}

#[test]
fn builds_are_deterministic_for_identical_config() {
    let first = ResourcePackBuilder::new(pack(), items()).build();
    let second = ResourcePackBuilder::new(pack(), items()).build();
    assert_eq!(first, second);
    assert_eq!(sha1_hex(&first), sha1_hex(&second));
}

#[test]
fn zip_reader_rejects_truncated_or_corrupt_pack() {
    let bytes = ResourcePackBuilder::new(pack(), items()).build();
    assert!(read_zip_entries(&bytes[..bytes.len() - 10]).is_err());

    let mut corrupt = bytes.clone();
    corrupt[0] ^= 0xFF; // break the first local header signature
    assert!(read_zip_entries(&corrupt).is_err());
}
