use horizon_blockentity::{BlockEntity, BlockEntityKind, ItemStack};
use horizon_core::{BlockPos, RegionId};
use horizon_nbt::NbtTag;
use horizon_persistence::{
    atomic_write, decode_snapshot, encode_snapshot, leftover_temp_files, read_exact_file,
    RegionStore, Snapshot, StoreError,
};

fn entity(index: i32) -> BlockEntity {
    let mut chest = BlockEntity::new(BlockEntityKind::Chest, BlockPos::new(index, 64, 0))
        .with_custom_name(r#"{"text":"Saved"}"#)
        .with_extra("HorizonMarker", NbtTag::Long(index as i64));
    chest
        .set_item(
            ItemStack::new(0, "minecraft:diamond_sword", 1)
                .with_custom_name(r#"{"text":"Blade"}"#)
                .with_damage(12)
                .with_custom_data(NbtTag::compound([("id", NbtTag::Int(index))])),
        )
        .unwrap();
    chest
}

#[test]
fn atomic_write_never_leaves_a_partial_file_or_temp_junk() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested/data.bin");
    atomic_write(&path, b"first").unwrap();
    assert_eq!(read_exact_file(&path).unwrap(), b"first");
    atomic_write(&path, b"second").unwrap();
    assert_eq!(read_exact_file(&path).unwrap(), b"second");
    assert!(leftover_temp_files(path.parent().unwrap()).is_empty());
}

#[test]
fn snapshot_round_trip_is_byte_identical_and_checksummed() {
    let entities: Vec<BlockEntity> = (0..64).map(entity).collect();
    let snapshot = Snapshot::new(RegionId(7), entities.clone());
    let bytes = encode_snapshot(&snapshot);
    let decoded = decode_snapshot(&bytes).unwrap();
    assert_eq!(decoded, snapshot);
    assert_eq!(encode_snapshot(&decoded), bytes);
    assert_eq!(decoded.checksum(), snapshot.checksum());

    let mut corrupt = bytes.clone();
    let last = corrupt.len() - 1;
    corrupt[last] ^= 0xFF;
    assert!(matches!(
        decode_snapshot(&corrupt),
        Err(StoreError::Corruption(message)) if message.contains("checksum")
    ));
    assert!(decode_snapshot(&bytes[..bytes.len() - 4]).is_err());
    assert!(decode_snapshot(b"").is_err());
}

#[test]
fn region_store_saves_loads_and_reports_a_missing_region() {
    let dir = tempfile::tempdir().unwrap();
    let store = RegionStore::new(dir.path());
    assert!(store.load(RegionId(3)).unwrap().is_none());

    let entities: Vec<BlockEntity> = (0..20).map(entity).collect();
    let path = store.save_entities(RegionId(3), entities.clone()).unwrap();
    assert_eq!(path, dir.path().join("region-3.dat"));
    assert_eq!(store.load(RegionId(3)).unwrap().unwrap().entities, entities);
    assert!(store.checksum(RegionId(3)).unwrap().is_some());

    // A file for a different region is rejected rather than mis-attributed.
    let other = Snapshot::new(RegionId(4), entities);
    atomic_write(&store.path(RegionId(3)), &encode_snapshot(&other)).unwrap();
    assert!(matches!(
        store.load(RegionId(3)),
        Err(StoreError::Corruption(message)) if message.contains("region id")
    ));

    store.delete(RegionId(3)).unwrap();
    assert!(store.load(RegionId(3)).unwrap().is_none());
    store.delete(RegionId(3)).unwrap();
}

#[test]
fn every_container_stack_survives_a_store_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let store = RegionStore::new(dir.path());
    let mut entities = Vec::new();
    for (i, kind) in BlockEntityKind::ALL.into_iter().enumerate() {
        let mut be = BlockEntity::new(kind, BlockPos::new(i as i32, 64, 0))
            .with_custom_name(r#"{"text":"Saved"}"#)
            .with_extra("HorizonMarker", NbtTag::Long(i as i64));
        for slot in 0..kind.slot_count().min(5) {
            be.set_item(
                ItemStack::new(slot as u8, "minecraft:emerald", 7)
                    .with_custom_data(NbtTag::compound([("slot", NbtTag::Byte(slot as i8))])),
            )
            .unwrap();
        }
        entities.push(be);
    }
    store.save_entities(RegionId(0), entities.clone()).unwrap();
    let loaded = store.load(RegionId(0)).unwrap().unwrap();
    assert_eq!(loaded.entities, entities);
    for (before, after) in entities.iter().zip(&loaded.entities) {
        assert_eq!(before.to_bytes(), after.to_bytes());
        assert_eq!(before.content_checksum(), after.content_checksum());
    }
}
