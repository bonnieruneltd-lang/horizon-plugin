//! Phase 0 benchmark harness. Run with `cargo run --release -p horizon-bench`.
//!
//! These numbers are pasted into the PR description. They are intentionally
//! simple wall-clock measurements; the acceptance tests use deterministic
//! counters instead.

use horizon_blockentity::{BlockEntity, BlockEntityKind, ItemStack};
use horizon_core::{BlockPos, Direction, RegionId};
use horizon_economy::Ledger;
use horizon_nbt::NbtTag;
use horizon_permissions::{Group, PermissionNode, PermissionStore, User};
use horizon_persistence::{atomic_write, RegionStore, Snapshot};
use horizon_region::{Scheduler, TaskPriority};
use horizon_storage::{piston_move, MemoryWorld, PistonMoveRequest, PistonRules, PistonWorld};
use std::hint::black_box;
use std::sync::{Arc, Mutex};
use std::time::Instant;

fn sample_chest(index: i32) -> BlockEntity {
    let mut chest = BlockEntity::new(BlockEntityKind::Chest, BlockPos::new(index, 64, 0));
    for slot in 0..27u8 {
        chest
            .set_item(
                ItemStack::new(slot, "minecraft:diamond_sword", 1)
                    .with_custom_name(r#"{"text":"Excalibur"}"#)
                    .with_damage(10 + slot as i32)
                    .with_custom_data(NbtTag::compound([
                        ("points", NbtTag::Int(slot as i32)),
                        ("owner", NbtTag::String("steve".into())),
                    ])),
            )
            .unwrap();
    }
    chest
}

fn main() {
    if std::env::args().any(|argument| argument == "storage") {
        println!("Horizon milestone 1 benchmarks\n");
        bench_pushable_storage();
        return;
    }
    println!("Horizon phase 0 benchmarks\n");

    bench_nbt();
    bench_block_entities();
    bench_permissions();
    bench_economy();
    bench_scheduler();
    bench_persistence();
    bench_text();
    bench_pushable_storage();
}

fn bench_nbt() {
    let entity = sample_chest(0);
    let named = entity.to_nbt();
    let encoded = horizon_nbt::to_bytes(&named);

    let iterations = 20_000;
    let start = Instant::now();
    for _ in 0..iterations {
        let bytes = horizon_nbt::to_bytes(&named);
        black_box(bytes.len());
    }
    let encode = start.elapsed();

    let start = Instant::now();
    for _ in 0..iterations {
        let decoded = horizon_nbt::from_bytes(&encoded).unwrap();
        black_box(decoded);
    }
    let decode = start.elapsed();
    println!(
        "nbt            : encode {:>8.2} us/op  decode {:>8.2} us/op  ({} bytes/storage)",
        encode.as_secs_f64() * 1e6 / iterations as f64,
        decode.as_secs_f64() * 1e6 / iterations as f64,
        encoded.len()
    );
}

fn bench_block_entities() {
    const COUNT: usize = 10_000;
    let template = sample_chest(0);
    let blob = template.to_bytes();
    let mut durations = Vec::with_capacity(COUNT);
    let start = Instant::now();
    let mut items = 0usize;
    for _ in 0..COUNT {
        let t = Instant::now();
        let entity = BlockEntity::from_bytes(&blob).unwrap();
        durations.push(t.elapsed());
        items += entity.items.len();
    }
    let total = start.elapsed();
    durations.sort();
    println!(
        "block entities : 10k load {:>8.2} ms total, median {:>8.1} us, p99 {:>8.1} us, max {:>8.1} us ({} items)",
        total.as_secs_f64() * 1e3,
        durations[COUNT / 2].as_secs_f64() * 1e6,
        durations[COUNT * 99 / 100].as_secs_f64() * 1e6,
        durations[COUNT - 1].as_secs_f64() * 1e6,
        items
    );

    let entities: Vec<BlockEntity> = (0..COUNT as i32).map(sample_chest).collect();
    let snapshot = Snapshot::new(RegionId(0), entities);
    let start = Instant::now();
    let bytes = horizon_persistence::encode_snapshot(&snapshot);
    let encode = start.elapsed();
    let start = Instant::now();
    let decoded = horizon_persistence::decode_snapshot(&bytes).unwrap();
    let decode = start.elapsed();
    println!(
        "region snapshot: encode {:>8.2} ms  decode {:>8.2} ms  size {:>8.1} MiB",
        encode.as_secs_f64() * 1e3,
        decode.as_secs_f64() * 1e3,
        bytes.len() as f64 / (1024.0 * 1024.0)
    );
    black_box(decoded.entities.len());
}

fn bench_permissions() {
    let mut store = PermissionStore::new("default", 32);
    store.add_group(Group::new("default", 0).with_nodes([
        PermissionNode::allow("horizon.home"),
        PermissionNode::allow("prefix.1.[D]"),
    ]));
    store.add_group(
        Group::new("helper", 10)
            .with_parent("default")
            .with_nodes([PermissionNode::allow("horizon.veinminer")]),
    );
    store.add_group(
        Group::new("admin", 100)
            .with_parent("helper")
            .with_nodes([PermissionNode::allow("*")]),
    );
    store.add_user(User::new("alice").in_group("admin"));
    store.add_user(User::new("bob").in_group("helper"));

    let queries = [
        "horizon.home",
        "horizon.veinminer",
        "horizon.ban.permanent",
        "horizon.eco.set",
    ];
    let iterations = 200_000;
    let start = Instant::now();
    let mut allowed = 0usize;
    for i in 0..iterations {
        if store.resolve("alice", queries[i % queries.len()], 0) {
            allowed += 1;
        }
    }
    let elapsed = start.elapsed();
    println!(
        "permissions    : {:>8.2} M ops/s ({} allowed of {})",
        iterations as f64 / elapsed.as_secs_f64() / 1e6,
        allowed,
        iterations
    );
}

fn bench_economy() {
    let ledger = Ledger::in_memory();
    ledger.deposit("seed", "alice", 1_000_000_000).unwrap();
    let iterations = 100_000u64;
    let start = Instant::now();
    for i in 0..iterations {
        if i % 2 == 0 {
            ledger
                .transfer(format!("tx{i}"), "alice", "bob", 1)
                .unwrap();
        } else {
            ledger
                .transfer(format!("tx{i}"), "bob", "alice", 1)
                .unwrap();
        }
    }
    let elapsed = start.elapsed();
    println!(
        "economy (mem)  : {:>8.2} M tx/s  (final supply {})",
        iterations as f64 / elapsed.as_secs_f64() / 1e6,
        ledger.total_supply()
    );

    let dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::open(dir.path().join("economy.journal"), true).unwrap();
    ledger.deposit("seed", "alice", 10_000_000).unwrap();
    let start = Instant::now();
    let journaled = 2_000u64;
    for i in 0..journaled {
        ledger.transfer(format!("j{i}"), "alice", "bob", 1).unwrap();
    }
    let elapsed = start.elapsed();
    println!(
        "economy (wal)  : {:>8.2} k tx/s fsync each",
        journaled as f64 / elapsed.as_secs_f64() / 1e3
    );
}

fn bench_scheduler() {
    let ids: Vec<RegionId> = (0..8).map(RegionId).collect();
    let scheduler = Scheduler::new(ids.clone(), 1_000_000);
    let counter = Arc::new(Mutex::new(0u64));
    let tasks = 10_000usize;
    for region in &ids {
        for i in 0..tasks {
            let counter = Arc::clone(&counter);
            scheduler
                .post(*region, (i % 4) as u64, TaskPriority::Normal, move |_| {
                    *counter.lock().unwrap() += 1;
                })
                .unwrap();
        }
    }
    let start = Instant::now();
    for _ in 0..4 {
        for region in &ids {
            scheduler.run_tick(*region);
        }
    }
    let elapsed = start.elapsed();
    let executed = *counter.lock().unwrap();
    println!(
        "scheduler      : {:>8.2} M tasks/s  ({} tasks over 8 regions, {} executed)",
        executed as f64 / elapsed.as_secs_f64() / 1e6,
        tasks * 8,
        executed
    );
}

fn bench_persistence() {
    let dir = tempfile::tempdir().unwrap();
    let store = RegionStore::new(dir.path());
    let entities: Vec<BlockEntity> = (0..10_000).map(sample_chest).collect();
    let snapshot = Snapshot::new(RegionId(0), entities);
    let writes = 20;
    let start = Instant::now();
    for _ in 0..writes {
        store.save(&snapshot).unwrap();
    }
    let elapsed = start.elapsed();
    let bytes = horizon_persistence::encode_snapshot(&snapshot).len();
    println!(
        "save (10k BE)  : {:>8.2} ms/write, {:>8.1} MiB/s, {:>8.1} MiB/file",
        elapsed.as_secs_f64() * 1e3 / writes as f64,
        (bytes * writes as usize) as f64 / elapsed.as_secs_f64() / (1024.0 * 1024.0),
        bytes as f64 / (1024.0 * 1024.0)
    );

    let payload = vec![0xABu8; 1024 * 1024];
    let path = dir.path().join("atomic.bin");
    let writes = 100;
    let start = Instant::now();
    for _ in 0..writes {
        atomic_write(&path, &payload).unwrap();
    }
    let elapsed = start.elapsed();
    println!(
        "atomic write   : {:>8.2} ms/MiB, {:>8.1} MiB/s (temp+fsync+rename)",
        elapsed.as_secs_f64() * 1e3 / writes as f64,
        (payload.len() * writes) as f64 / elapsed.as_secs_f64() / (1024.0 * 1024.0)
    );
}

fn bench_text() {
    let message = "<gradient:#ff5555:#5555ff><bold>Hello</bold> <click:run_command:'/spawn'>world</click></gradient> <hover:show_text:'tip'>!</hover>";
    let iterations = 100_000;
    let start = Instant::now();
    let mut chars = 0usize;
    for _ in 0..iterations {
        let component = horizon_text::parse(message).unwrap();
        chars += component.to_plain().len();
    }
    let elapsed = start.elapsed();
    println!(
        "minimessage    : {:>8.2} k parse/s  ({} plain chars)",
        iterations as f64 / elapsed.as_secs_f64() / 1e3,
        chars / iterations
    );
}

fn storage_world() -> (MemoryWorld, Vec<BlockPos>) {
    let mut world = MemoryWorld::default();
    world.load_region(RegionId(0));
    let mut sources = Vec::with_capacity(100);
    for index in 0..100 {
        let pos = BlockPos::new(1 + index * 4, 64, 0);
        let mut chest = BlockEntity::new(BlockEntityKind::Chest, pos);
        for slot in 0..3u8 {
            chest
                .set_item(
                    ItemStack::new(slot, "minecraft:diamond", 5).with_custom_data(
                        NbtTag::compound([
                            ("chest", NbtTag::Int(index)),
                            ("slot", NbtTag::Byte(slot as i8)),
                        ]),
                    ),
                )
                .unwrap();
        }
        world.insert_container(pos, chest);
        sources.push(pos);
    }
    (world, sources)
}

/// "Before": plugin-style move that serialises the block entity through NBT
/// for every push before restoring it at the destination.
fn baseline_push(world: &mut MemoryWorld, source: BlockPos) {
    let destination = source.offset(Direction::East);
    let kind = world.block(source);
    let entity = world.block_entity(source).expect("chest").clone();
    let bytes = entity.to_bytes();
    let mut restored = BlockEntity::from_bytes(&bytes).expect("nbt round-trip");
    world.clear_block(source);
    world.place_block(destination, kind);
    restored.pos = destination;
    world.restore_block_entity(destination, restored);
    for direction in Direction::EXPANSION_ORDER {
        world.notify_neighbour(source, direction);
    }
    for direction in Direction::EXPANSION_ORDER {
        world.notify_neighbour(destination, direction);
    }
    world.mark_region_dirty(RegionId(0));
}

fn bench_pushable_storage() {
    let iterations = 200u32;
    let mut rules = PistonRules::from_shipped().expect("shipped storage rules");
    rules.pushable_storage = true;

    // Correctness: both paths produce the same destination entities.
    {
        let (mut baseline_world, sources) = storage_world();
        for source in &sources {
            baseline_push(&mut baseline_world, *source);
        }
        let (mut native_world, sources_native) = storage_world();
        for source in &sources_native {
            let outcome = piston_move(
                &mut native_world,
                &PistonMoveRequest::push(source.offset_by(-1, 0, 0), Direction::East),
                &rules,
            );
            assert!(outcome.receipt().is_some());
        }
        assert_eq!(baseline_world.entities(), native_world.entities());
        assert_eq!(native_world.entity_count(), 100);
    }

    let mut baseline = std::time::Duration::ZERO;
    for _ in 0..iterations {
        let (mut world, sources) = storage_world();
        let start = Instant::now();
        for source in &sources {
            baseline_push(&mut world, *source);
        }
        baseline += start.elapsed();
        black_box(world.entity_count());
    }

    let mut native = std::time::Duration::ZERO;
    for _ in 0..iterations {
        let (mut world, sources) = storage_world();
        let start = Instant::now();
        for source in &sources {
            let outcome = piston_move(
                &mut world,
                &PistonMoveRequest::push(source.offset_by(-1, 0, 0), Direction::East),
                &rules,
            );
            debug_assert!(outcome.receipt().is_some());
        }
        native += start.elapsed();
        black_box(world.entity_count());
    }

    let baseline_tick = baseline.as_secs_f64() * 1e3 / f64::from(iterations);
    let native_tick = native.as_secs_f64() * 1e3 / f64::from(iterations);
    let baseline_push = baseline.as_secs_f64() * 1e6 / (f64::from(iterations) * 100.0);
    let native_push = native.as_secs_f64() * 1e6 / (f64::from(iterations) * 100.0);
    println!(
        "storage before : {:>8.3} ms / 100-push tick, {:>8.2} us/push (NBT round-trip snapshot)",
        baseline_tick, baseline_push
    );
    println!(
        "storage after  : {:>8.3} ms / 100-push tick, {:>8.2} us/push (Arc snapshot pipeline)",
        native_tick, native_push
    );
    println!(
        "storage speedup: {:>8.2}x ({:.1}% less time)",
        baseline_tick / native_tick,
        (1.0 - native_tick / baseline_tick) * 100.0
    );
}
