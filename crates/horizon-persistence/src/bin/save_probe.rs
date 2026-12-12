//! Crash probe: saves a region snapshot in a tight loop until killed with
//! `kill -9`. Used by `tests/crash_safety.rs` to prove the store never exposes
//! a partial or mixed snapshot.

use horizon_blockentity::{BlockEntity, BlockEntityKind, ItemStack};
use horizon_core::{BlockPos, RegionId};
use horizon_nbt::NbtTag;
use horizon_persistence::{RegionStore, Snapshot};
use std::io::Write;

fn main() {
    let dir = std::env::args().nth(1).expect("usage: save_probe <dir>");
    let store = RegionStore::new(&dir);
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
