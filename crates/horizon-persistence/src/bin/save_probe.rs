//! Crash probe: saves a region snapshot in a tight loop until killed with
//! `kill -9`. Used by `tests/crash_safety.rs` to prove the store never exposes
//! a partial or mixed snapshot.
//!
//! With `PROBE_MODE=payload` it instead writes one large opaque `Chunks`
//! payload per iteration (size from `PROBE_BYTES`, default 48 MiB), so a crash
//! test can observe a partial temp file and kill the writer inside the write
//! rather than between iterations.

use horizon_blockentity::{BlockEntity, BlockEntityKind, ItemStack};
use horizon_core::{BlockPos, RegionId};
use horizon_nbt::NbtTag;
use horizon_persistence::{PayloadKind, RegionStore, Snapshot};
use std::io::Write;

fn main() {
    let dir = std::env::args().nth(1).expect("usage: save_probe <dir>");
    let store = RegionStore::new(&dir);
    if std::env::var("PROBE_MODE").as_deref() == Ok("payload") {
        let bytes: usize = std::env::var("PROBE_BYTES")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(48 * 1024 * 1024);
        let mut marker: u8 = 1;
        loop {
            let payload = vec![marker; bytes];
            store
                .save_payload(RegionId(0), PayloadKind::Chunks, payload)
                .expect("probe payload save");
            if marker == 1 {
                println!("ready");
                std::io::stdout().flush().expect("flush ready");
            }
            marker = marker.wrapping_add(1);
            if marker == 0 {
                marker = 1;
            }
        }
    }

    let mut marker: i64 = 0;
    loop {
        let entities: Vec<BlockEntity> = (0..500)
            .map(|i| {
                let mut chest =
                    BlockEntity::new(BlockEntityKind::Chest, BlockPos::new(i % 16, 64, i / 16))
                        .with_extra("Marker", NbtTag::Long(marker));
                chest
                    .set_item(
                        ItemStack::new(0, "minecraft:diamond", 1)
                            .with_custom_data(NbtTag::compound([("iter", NbtTag::Long(marker))])),
                    )
                    .expect("slot 0 is valid");
                chest
            })
            .collect();
        store
            .save(&Snapshot::new(RegionId(0), entities))
            .expect("probe save");
        if marker == 0 {
            println!("ready");
            std::io::stdout().flush().expect("flush ready");
        }
        marker += 1;
    }
}
