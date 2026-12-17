use horizon_blockentity::{BlockEntity, BlockEntityKind, ItemStack};
use horizon_core::{BlockPos, RegionId};
use horizon_nbt::NbtTag;
use horizon_persistence::{
    atomic_write, decode_snapshot, encode_snapshot, leftover_temp_files, read_exact_file,
    read_if_exists, PayloadKind, RegionStore, Snapshot, StoreError, MAX_REGION_FILE_BYTES,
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

#[test]
fn opaque_payloads_are_kind_discriminated_and_checksummed() {
    let dir = tempfile::tempdir().unwrap();
    let store = RegionStore::new(dir.path());
    let bytes = vec![0, 1, 2, 0xff, 0, 42];
    store
        .save_payload(RegionId(8), PayloadKind::Chunks, bytes.clone())
        .unwrap();
    let loaded = store
        .load_payload(RegionId(8))
        .unwrap()
        .expect("saved payload");
    assert_eq!(loaded.region, RegionId(8));
    assert_eq!(loaded.kind, PayloadKind::Chunks);
    assert_eq!(loaded.bytes, bytes);
    assert!(matches!(
        store.load(RegionId(8)),
        Err(StoreError::Corruption(message)) if message.contains("expected BlockEntities")
    ));

    let path = store.path(RegionId(8));
    let mut corrupt = read_exact_file(&path).unwrap();
    let last = corrupt.len() - 1;
    corrupt[last] ^= 0x80;
    atomic_write(&path, &corrupt).unwrap();
    assert!(matches!(
        store.load_payload(RegionId(8)),
        Err(StoreError::Corruption(message)) if message.contains("checksum")
    ));

    // A kind unsupported by this binary is rejected before use.
    store
        .save_payload(RegionId(8), PayloadKind::Chunks, vec![9])
        .unwrap();
    let mut unsupported_kind = read_exact_file(&path).unwrap();
    unsupported_kind[12] = 99;
    atomic_write(&path, &unsupported_kind).unwrap();
    assert!(matches!(
        store.load_payload(RegionId(8)),
        Err(StoreError::Corruption(message)) if message.contains("payload kind")
    ));
}

#[test]
fn unknown_region_file_versions_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let store = RegionStore::new(dir.path());
    store
        .save_payload(RegionId(14), PayloadKind::Chunks, vec![1, 2, 3])
        .unwrap();
    let path = store.path(RegionId(14));
    let mut bytes = read_exact_file(&path).unwrap();
    bytes[4..8].copy_from_slice(&99_u32.to_le_bytes());
    atomic_write(&path, &bytes).unwrap();

    assert!(matches!(
        store.load_payload(RegionId(14)),
        Err(StoreError::Corruption(message)) if message.contains("unsupported version 99")
    ));
}

#[test]
fn leftover_temp_is_reported_and_explicit_recovery_keeps_committed_file() {
    let dir = tempfile::tempdir().unwrap();
    let store = RegionStore::new(dir.path());
    let committed = b"committed column bytes".to_vec();
    store
        .save_payload(RegionId(9), PayloadKind::Chunks, committed.clone())
        .unwrap();
    std::fs::write(
        dir.path().join(".region-9.dat.tmp-killed-writer"),
        b"partial replacement",
    )
    .unwrap();

    assert!(matches!(
        store.load_payload(RegionId(9)),
        Err(StoreError::LeftoverTemp {
            region: RegionId(9),
            ..
        })
    ));
    assert_eq!(store.discard_leftover_temps(RegionId(9)).unwrap(), 1);
    assert_eq!(
        store.load_payload(RegionId(9)).unwrap().unwrap().bytes,
        committed
    );
    assert!(leftover_temp_files(dir.path()).is_empty());
}

#[test]
fn oversized_sparse_region_is_rejected_from_metadata_before_reading() {
    let dir = tempfile::tempdir().unwrap();
    let store = RegionStore::new(dir.path());
    let path = store.path(RegionId(10));
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(MAX_REGION_FILE_BYTES + 1).unwrap();
    drop(file);

    assert!(matches!(
        store.load_payload(RegionId(10)),
        Err(StoreError::OversizedRegionFile {
            path: rejected_path,
            size,
            maximum,
        }) if rejected_path == path && size == MAX_REGION_FILE_BYTES + 1
            && maximum == MAX_REGION_FILE_BYTES
    ));
    assert_eq!(
        std::fs::metadata(&path).unwrap().len(),
        MAX_REGION_FILE_BYTES + 1,
        "the sparse file remains untouched"
    );
}

/// The generic whole-file helper used by the JSON-backed stores is bounded the
/// same way the region store is: a file above the limit is refused from its
/// metadata instead of being read, so no caller can be made to allocate a
/// file-sized buffer by a corrupt or hostile path.
#[test]
fn read_if_exists_refuses_an_oversized_file_from_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let small = dir.path().join("small.json");
    std::fs::write(&small, b"{}").unwrap();
    assert_eq!(read_if_exists(&small).unwrap().as_deref(), Some(&b"{}"[..]));
    assert_eq!(
        read_if_exists(&dir.path().join("missing.json")).unwrap(),
        None
    );

    let oversized = dir.path().join("oversized.json");
    let file = std::fs::File::create(&oversized).unwrap();
    file.set_len(MAX_REGION_FILE_BYTES + 1).unwrap();
    drop(file);

    let error = read_if_exists(&oversized).expect_err("oversized file must be refused");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    let message = error.to_string();
    assert!(
        message.contains(&(MAX_REGION_FILE_BYTES + 1).to_string())
            && message.contains(&MAX_REGION_FILE_BYTES.to_string()),
        "the error names the size and the limit: {message}"
    );
    assert_eq!(
        std::fs::metadata(&oversized).unwrap().len(),
        MAX_REGION_FILE_BYTES + 1,
        "the sparse file remains untouched"
    );
}
