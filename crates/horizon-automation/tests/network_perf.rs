mod common;

use common::*;
use horizon_automation::{ChestRole, RoutingMode};
use horizon_core::{BlockPos, RegionId};
use std::time::Instant;

#[test]
fn one_thousand_linked_chests_route_under_one_millisecond() {
    let mut network = network();
    for index in 0..1_000i32 {
        network
            .link_chest(
                BlockPos::new(index, 64, 0),
                RegionId(if index < 512 { 0 } else { 1 }),
                ChestRole::Input,
                [],
            )
            .unwrap();
    }
    assert_eq!(network.len(), 1_000);

    let inserts = 1_000u32;
    let start = Instant::now();
    for _ in 0..inserts {
        let outcome = network
            .insert(item("minecraft:cobblestone", 64), RoutingMode::Auto)
            .unwrap();
        assert_eq!(outcome.inserted, 64);
    }
    let elapsed = start.elapsed();
    let per_insert = elapsed.as_secs_f64() * 1e3 / f64::from(inserts);
    eprintln!("1000-chest insert: {per_insert:.4} ms/insert");
    assert!(
        per_insert < 1.0,
        "routing took {per_insert:.4} ms per insertion"
    );
    assert_eq!(network.total_items(), 64_000);
}

#[test]
fn terminal_withdraw_scales_across_many_chests() {
    let mut network = network();
    for index in 0..1_000i32 {
        network
            .link_chest(
                BlockPos::new(index, 64, 0),
                RegionId(if index < 512 { 0 } else { 1 }),
                ChestRole::Input,
                [],
            )
            .unwrap();
    }
    for _ in 0..1_000 {
        network
            .insert(item("minecraft:cobblestone", 64), RoutingMode::Auto)
            .unwrap();
    }
    let start = Instant::now();
    let withdrawn = network
        .terminal_withdraw("minecraft:cobblestone", None, 10_000)
        .unwrap();
    let elapsed = start.elapsed();
    assert_eq!(withdrawn.extracted, 10_000);
    eprintln!("1000-chest 10k withdraw: {elapsed:?}");
    assert!(elapsed.as_millis() < 100, "withdraw too slow: {elapsed:?}");
}
