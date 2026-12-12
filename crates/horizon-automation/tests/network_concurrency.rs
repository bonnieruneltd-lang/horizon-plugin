mod common;

use common::*;
use horizon_automation::{ChestRole, RoutingMode, StorageNetwork};
use horizon_core::{BlockPos, RegionId};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[test]
fn concurrent_insert_and_extract_conserve_every_item() {
    let mut settings = storage();
    settings.chest_slots = 27;
    settings.max_stack = 64;
    let mut network = StorageNetwork::new("concurrent", settings);
    for index in 0..20i32 {
        network
            .link_chest(
                BlockPos::new(index, 64, 0),
                RegionId(if index < 10 { 0 } else { 1 }),
                ChestRole::Input,
                [],
            )
            .unwrap();
    }
    network
        .insert(item("minecraft:iron_ingot", 10_000), RoutingMode::Auto)
        .unwrap();
    assert_eq!(network.total_items(), 10_000);

    let network = Arc::new(Mutex::new(network));
    let inserted = Arc::new(AtomicU64::new(0));
    let extracted = Arc::new(AtomicU64::new(0));
    let mut handles = Vec::new();

    for thread in 0..4 {
        let network = Arc::clone(&network);
        let inserted = Arc::clone(&inserted);
        let extracted = Arc::clone(&extracted);
        handles.push(std::thread::spawn(move || {
            for iteration in 0..500 {
                if thread < 2 {
                    let outcome = network
                        .lock()
                        .unwrap()
                        .insert(item("minecraft:iron_ingot", 10), RoutingMode::Auto)
                        .unwrap();
                    inserted.fetch_add(u64::from(outcome.inserted), Ordering::SeqCst);
                } else {
                    let result = network
                        .lock()
                        .unwrap()
                        .extract("minecraft:iron_ingot", None, 5)
                        .unwrap();
                    extracted.fetch_add(u64::from(result.extracted), Ordering::SeqCst);
                }
                let _ = iteration;
            }
        }));
    }
    for handle in handles {
        handle.join().unwrap();
    }

    let network = network.lock().unwrap();
    let inserted = inserted.load(Ordering::SeqCst);
    let extracted = extracted.load(Ordering::SeqCst);
    assert_eq!(inserted, 10_000, "all inserts had capacity");
    assert_eq!(extracted, 5_000, "all withdrawals had stock");
    assert_eq!(network.total_items(), 15_000);
    assert_eq!(
        network.total_items(),
        10_000 + inserted - extracted,
        "no duplication or loss"
    );
    let slot_sum: u64 = network
        .chests()
        .flat_map(|chest| chest.slots.iter().flatten())
        .map(|item| u64::from(item.count))
        .sum();
    assert_eq!(slot_sum, network.total_items());
    for chest in network.chests() {
        for slot in chest.slots.iter().flatten() {
            assert!(slot.count <= 64, "stack overflow");
        }
    }
}

#[test]
fn two_region_extract_and_reinsert_conserve_items() {
    let mut network = StorageNetwork::new("regions", storage());
    for index in 0..4i32 {
        network
            .link_chest(
                BlockPos::new(index * 512, 64, 0),
                RegionId(index as u32),
                ChestRole::Input,
                [],
            )
            .unwrap();
    }
    network
        .insert(item("minecraft:gold_ingot", 2_000), RoutingMode::Auto)
        .unwrap();
    let network = Arc::new(Mutex::new(network));

    let left = Arc::clone(&network);
    let right = Arc::clone(&network);
    let a = std::thread::spawn(move || {
        for _ in 0..200 {
            let mut guard = left.lock().unwrap();
            let result = guard.extract("minecraft:gold_ingot", None, 1).unwrap();
            if let Some(item) = result.item {
                guard.insert(item, RoutingMode::Auto).unwrap();
            }
        }
    });
    let b = std::thread::spawn(move || {
        for _ in 0..200 {
            let mut guard = right.lock().unwrap();
            let result = guard.extract("minecraft:gold_ingot", None, 1).unwrap();
            if let Some(item) = result.item {
                guard.insert(item, RoutingMode::Auto).unwrap();
            }
        }
    });
    a.join().unwrap();
    b.join().unwrap();
    assert_eq!(network.lock().unwrap().total_items(), 2_000);
}
