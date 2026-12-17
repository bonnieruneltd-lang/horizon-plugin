mod common;

use common::comparators::*;
use horizon_core::config::BoundaryPolicy;
use horizon_core::{BlockPos, Direction};
use horizon_redstone::comparator::{self, container_signal, ContainerSignal};
use horizon_redstone::{
    Block, ComparatorMode, EngineMetrics, FastEngine, RedstoneEngine, ReferenceEngine,
};
use std::collections::BTreeMap;

fn fast() -> FastEngine {
    FastEngine::new(131_072, 512).with_comparators(enabled())
}

fn reference() -> ReferenceEngine {
    ReferenceEngine::new(512).with_comparators(enabled())
}

fn add(engine: &mut impl RedstoneEngine, blocks: &[(BlockPos, Block)]) {
    for (pos, block) in blocks {
        engine.set_block(*pos, block.clone());
    }
}

fn metric_fingerprint(metrics: &EngineMetrics) -> String {
    format!(
        "ticks={} steps={} dispatches={} deduped={} spilled={} max_queue_depth={} \
         network_rebuilds={} boundary_deferred={} boundary_denied={} hotspot={:?}",
        metrics.ticks,
        metrics.steps,
        metrics.dispatches,
        metrics.deduped,
        metrics.spilled,
        metrics.max_queue_depth,
        metrics.network_rebuilds,
        metrics.boundary_deferred,
        metrics.boundary_denied,
        metrics.hotspot,
    )
}

#[test]
fn output_table_matches_vanilla_compare_and_subtract() {
    use ComparatorMode::{Compare, Subtract};
    // (mode, rear, strongest side, output) from the documented vanilla rule:
    // 0 when the rear is 0 or a side exceeds it; compare passes the rear,
    // subtract saturates rear - side.
    let table = [
        (Compare, 0, 0, 0),
        (Compare, 0, 7, 0),
        (Compare, 1, 0, 1),
        (Compare, 5, 0, 5),
        (Compare, 5, 5, 5),
        (Compare, 5, 6, 0),
        (Compare, 12, 5, 12),
        (Compare, 15, 14, 15),
        (Compare, 15, 15, 15),
        (Subtract, 0, 0, 0),
        (Subtract, 0, 3, 0),
        (Subtract, 5, 4, 1),
        (Subtract, 5, 5, 0),
        (Subtract, 5, 15, 0),
        (Subtract, 12, 5, 7),
        (Subtract, 12, 12, 0),
        (Subtract, 15, 0, 15),
    ];
    for (mode, rear, side, expected) in table {
        assert_eq!(
            comparator::output(mode, rear, side),
            expected,
            "mode {mode:?}, rear {rear}, strongest side {side}"
        );
    }

    // Sides are perpendicular to the output side (clockwise first).
    assert_eq!(
        comparator::sides(Direction::North),
        [Direction::East, Direction::West]
    );
    assert_eq!(
        comparator::sides(Direction::East),
        [Direction::South, Direction::North]
    );
    assert_eq!(
        comparator::sides(Direction::South),
        [Direction::West, Direction::East]
    );
    assert_eq!(
        comparator::sides(Direction::West),
        [Direction::North, Direction::South]
    );
}

#[test]
fn container_fullness_golden_table() {
    // Values follow the documented vanilla formula, not a hand-picked constant.
    let full = |n: usize| vec![(64, 64); n];
    let half = |n: usize| vec![(32, 64); n];
    assert_eq!(container_signal(Vec::<(u32, u32)>::new(), 27), Some(0)); // empty
    assert_eq!(container_signal(vec![(1, 64)], 27), Some(1)); // one item
    assert_eq!(container_signal(half(27), 27), Some(8)); // half full
    assert_eq!(container_signal(full(27), 27), Some(15)); // full
    assert_eq!(container_signal(half(54), 54), Some(8)); // double chest
    assert_eq!(container_signal(full(5), 5), Some(15)); // hopper-sized
    assert_eq!(container_signal(vec![(1, 64)], 1), Some(1)); // single slot
    assert_eq!(container_signal(vec![(1, 1), (1, 1)], 27), Some(2)); // unstackable
    assert_eq!(container_signal(vec![(64, 64)], 1), Some(15));

    // 26 full slots plus a half stack is "just under full".
    let nearly_full: Vec<(u32, u32)> = (0..27)
        .map(|index| if index == 26 { (32, 64) } else { (64, 64) })
        .collect();
    assert_eq!(container_signal(nearly_full, 27), Some(14));

    // The trait is implementable without horizon-blockentity: the adapter owns
    // reading container contents, this crate only owns the formula/contract.
    struct Chest {
        contents: Vec<(u32, u32)>,
        slots: usize,
    }
    impl ContainerSignal for Chest {
        fn full_signal(&self) -> Option<u8> {
            container_signal(self.contents.iter().copied(), self.slots)
        }
    }
    struct NotAContainer;
    impl ContainerSignal for NotAContainer {
        fn full_signal(&self) -> Option<u8> {
            None
        }
    }
    let chest = Chest {
        contents: vec![(32, 64); 27],
        slots: 27,
    };
    assert_eq!(chest.full_signal(), Some(8));
    assert_eq!(NotAContainer.full_signal(), None);
}

struct SideWorld {
    blocks: Vec<(BlockPos, Block)>,
    rear_lever: BlockPos,
    side_lever: BlockPos,
    comparator: BlockPos,
    front: BlockPos,
}

/// Rear wire ends at strength 12, side wire ends at strength 6.
fn side_world(mode: ComparatorMode) -> SideWorld {
    let mut blocks = Vec::new();
    let rear = wire(&mut blocks, BlockPos::new(0, 64, 0), Direction::East, 4);
    let comparator = rear.offset(Direction::East);
    blocks.push((comparator, Block::comparator(Direction::East, mode, false)));
    let front = comparator.offset(Direction::East);
    blocks.push((front, Block::dust(0)));
    let side_lever = BlockPos::new(comparator.x, 64, -11);
    let side = wire(&mut blocks, side_lever, Direction::South, 10);
    assert_eq!(side, comparator.offset(Direction::North));
    SideWorld {
        blocks,
        rear_lever: BlockPos::new(0, 64, 0),
        side_lever,
        comparator,
        front,
    }
}

#[test]
fn three_comparator_chain_passes_analogue_strength() {
    let mut blocks = Vec::new();
    let mut front = wire(&mut blocks, BlockPos::new(0, 64, 0), Direction::East, 3);
    let mut comparators = Vec::new();
    for _ in 0..3 {
        let comparator = front.offset(Direction::East);
        blocks.push((
            comparator,
            Block::comparator(Direction::East, ComparatorMode::Compare, false),
        ));
        comparators.push(comparator);
        front = comparator.offset(Direction::East);
        blocks.push((front, Block::dust(0)));
    }

    let mut fast_engine = fast();
    let mut reference_engine = reference();
    add(&mut fast_engine, &blocks);
    add(&mut reference_engine, &blocks);
    let lever = BlockPos::new(0, 64, 0);
    fast_engine.set_block(lever, Block::lever(true));
    reference_engine.set_block(lever, Block::lever(true));
    for _ in 0..12 {
        fast_engine.tick();
        reference_engine.tick();
    }

    // The rear wire carries 13, so the chain must emit 13 and not 15.
    assert_eq!(fast_engine.block(front), Block::dust(13));
    for comparator_pos in comparators {
        assert!(matches!(
            fast_engine.block(comparator_pos),
            Block::Comparator { powered: true, .. }
        ));
    }
    assert_eq!(fast_engine.blocks(), reference_engine.blocks());
}

#[test]
fn side_input_overrides_compare_and_subtract() {
    // rear 12, side 6: compare passes 12, subtract emits 12 - 6 = 6.
    for (mode, expected) in [
        (ComparatorMode::Compare, 12u8),
        (ComparatorMode::Subtract, 6u8),
    ] {
        let world = side_world(mode);
        let mut engine = fast();
        add(&mut engine, &world.blocks);
        engine.set_block(world.rear_lever, Block::lever(true));
        engine.set_block(world.side_lever, Block::lever(true));
        for _ in 0..10 {
            engine.tick();
        }
        assert_eq!(
            engine.block(world.front),
            Block::dust(expected),
            "mode {mode:?} with rear 12 and side 6"
        );
        assert!(matches!(
            engine.block(world.comparator),
            Block::Comparator { powered: true, .. }
        ));
    }

    // A side input stronger than the rear switches both modes off.
    for mode in [ComparatorMode::Compare, ComparatorMode::Subtract] {
        let mut blocks = Vec::new();
        let rear = wire(&mut blocks, BlockPos::new(0, 64, 0), Direction::East, 11);
        let comparator = rear.offset(Direction::East);
        blocks.push((comparator, Block::comparator(Direction::East, mode, false)));
        let front = comparator.offset(Direction::East);
        blocks.push((front, Block::dust(0)));
        let side_lever = comparator.offset_by(0, 0, -2);
        let side = wire(&mut blocks, side_lever, Direction::South, 1);
        assert_eq!(side, comparator.offset(Direction::North));
        let mut engine = fast();
        add(&mut engine, &blocks);
        engine.set_block(BlockPos::new(0, 64, 0), Block::lever(true));
        engine.set_block(side_lever, Block::lever(true));
        for _ in 0..20 {
            engine.tick();
        }
        assert_eq!(
            engine.block(front),
            Block::dust(0),
            "mode {mode:?}: rear 5 with side 15 outputs 0"
        );
    }

    // Removing the side input lets subtract mode pass the rear through again.
    let world = side_world(ComparatorMode::Subtract);
    let mut engine = fast();
    add(&mut engine, &world.blocks);
    engine.set_block(world.rear_lever, Block::lever(true));
    engine.set_block(world.side_lever, Block::lever(true));
    for _ in 0..10 {
        engine.tick();
    }
    assert_eq!(engine.block(world.front), Block::dust(6));
    engine.set_block(world.side_lever, Block::lever(false));
    for _ in 0..10 {
        engine.tick();
    }
    assert_eq!(engine.block(world.front), Block::dust(12));
}

#[test]
fn unpowered_comparator_stays_inert() {
    let comparator_pos = BlockPos::new(0, 64, 0);
    let front = comparator_pos.offset(Direction::East);
    let initial = Block::comparator(Direction::East, ComparatorMode::Subtract, false);
    let mut engine = fast();
    engine.set_block(comparator_pos, initial.clone());
    engine.set_block(front, Block::dust(0));
    for _ in 0..20 {
        engine.tick();
    }
    assert_eq!(engine.block(comparator_pos), initial);
    assert_eq!(engine.block(front), Block::dust(0));
}

#[test]
fn one_engine_tick_latch_delays_the_output() {
    let lever = BlockPos::new(0, 64, 0);
    let rear = BlockPos::new(1, 64, 0);
    let comparator_pos = BlockPos::new(2, 64, 0);
    let front = BlockPos::new(3, 64, 0);
    let mut engine = fast();
    engine.set_block(lever, Block::lever(true));
    engine.set_block(rear, Block::dust(0));
    engine.set_block(
        comparator_pos,
        Block::comparator(Direction::East, ComparatorMode::Compare, false),
    );
    engine.set_block(front, Block::dust(0));

    engine.tick();
    assert_eq!(engine.block(rear), Block::dust(15), "rear wire settles");
    assert_eq!(engine.block(front), Block::dust(0), "no output on tick 1");

    engine.tick();
    assert_eq!(
        engine.block(comparator_pos),
        Block::Comparator {
            facing: Direction::East,
            mode: ComparatorMode::Compare,
            powered: false,
            pending: Some((3, true)),
        },
        "the on transition is scheduled one engine tick out"
    );
    assert_eq!(engine.block(front), Block::dust(0));

    engine.tick();
    assert!(matches!(
        engine.block(comparator_pos),
        Block::Comparator {
            powered: true,
            pending: None,
            ..
        }
    ));
    assert_eq!(engine.block(front), Block::dust(15));
}
#[test]
fn disabled_flag_is_a_no_op() {
    let lever = BlockPos::new(0, 64, 0);
    let mut blocks = Vec::new();
    let rear = wire(&mut blocks, lever, Direction::East, 3);
    let comparator_pos = rear.offset(Direction::East);
    blocks.push((
        comparator_pos,
        Block::comparator(Direction::East, ComparatorMode::Subtract, false),
    ));
    let front = comparator_pos.offset(Direction::East);
    blocks.push((front, Block::dust(0)));

    // Shipped default: comparators are inert.
    let mut fast_engine = FastEngine::new(131_072, 512);
    let mut reference_engine = ReferenceEngine::new(512);
    add(&mut fast_engine, &blocks);
    add(&mut reference_engine, &blocks);

    // Control: the same world with a solid block where the comparator sits.
    let solid: Vec<(BlockPos, Block)> = blocks
        .iter()
        .map(|(pos, block)| {
            if *pos == comparator_pos {
                (*pos, Block::SOLID)
            } else {
                (*pos, block.clone())
            }
        })
        .collect();
    let mut solid_fast = FastEngine::new(131_072, 512);
    let mut solid_reference = ReferenceEngine::new(512);
    add(&mut solid_fast, &solid);
    add(&mut solid_reference, &solid);

    for tick in 1..=30 {
        if tick == 2 {
            for engine in [&mut fast_engine, &mut solid_fast] {
                engine.set_block(lever, Block::lever(true));
            }
            for engine in [&mut reference_engine, &mut solid_reference] {
                engine.set_block(lever, Block::lever(true));
            }
        }
        fast_engine.tick();
        solid_fast.tick();
        reference_engine.tick();
        solid_reference.tick();
    }

    // A disabled comparator keeps its own state, but everything else must be
    // byte-identical to the solid-block control.
    let map_with_solid = |source: &BTreeMap<BlockPos, Block>| {
        source
            .iter()
            .map(|(pos, block)| {
                if *pos == comparator_pos {
                    (*pos, Block::SOLID)
                } else {
                    (*pos, block.clone())
                }
            })
            .collect::<BTreeMap<BlockPos, Block>>()
    };
    assert_eq!(
        &map_with_solid(fast_engine.blocks()),
        solid_fast.blocks(),
        "disabled comparator blocks are inert in FastEngine"
    );
    assert_eq!(
        &map_with_solid(reference_engine.blocks()),
        solid_reference.blocks(),
        "disabled comparator blocks are inert in ReferenceEngine"
    );
    assert_eq!(
        fast_engine.block(comparator_pos),
        Block::comparator(Direction::East, ComparatorMode::Subtract, false),
        "no latch, no pending, no output while disabled"
    );
    assert_eq!(fast_engine.block(front), Block::dust(0));
    assert_eq!(
        metric_fingerprint(fast_engine.metrics()),
        metric_fingerprint(solid_fast.metrics()),
        "disabled comparators do not add work in FastEngine"
    );
    assert_eq!(
        metric_fingerprint(reference_engine.metrics()),
        metric_fingerprint(solid_reference.metrics()),
        "disabled comparators do not add work in ReferenceEngine"
    );

    // The flag is not vacuous: enabling it changes behaviour.
    let mut enabled_engine = fast();
    add(&mut enabled_engine, &blocks);
    enabled_engine.set_block(lever, Block::lever(true));
    for _ in 0..10 {
        enabled_engine.tick();
    }
    assert_eq!(enabled_engine.block(front), Block::dust(13));
    assert_ne!(enabled_engine.blocks(), fast_engine.blocks());
}

#[test]
fn comparator_ladder_parity_10k_ticks() {
    run_compare_comparators(&ladder_scenario(), 10_000);
}

#[test]
fn subtract_pair_parity_10k_ticks() {
    run_compare_comparators(&subtract_pair_scenario(), 10_000);
}

#[test]
fn container_source_parity_10k_ticks() {
    run_compare_comparators(&container_source_scenario(), 10_000);
}

/// A lever at x=500, a compare comparator at x=505 and dust x=506..=512, so the
/// wire crosses the region boundary between x=511 and x=512.
fn boundary_world() -> Vec<(BlockPos, Block)> {
    let mut blocks = Vec::new();
    let rear = wire(&mut blocks, BlockPos::new(500, 64, 0), Direction::East, 4);
    let comparator = rear.offset(Direction::East);
    blocks.push((
        comparator,
        Block::comparator(Direction::East, ComparatorMode::Compare, false),
    ));
    for x in 1..=7 {
        blocks.push((comparator.offset_by(x, 0, 0), Block::dust(0)));
    }
    blocks
}

#[test]
fn comparator_output_respects_the_region_boundary() {
    let same_region = BlockPos::new(511, 64, 0);
    let far = BlockPos::new(512, 64, 0);
    let lever = BlockPos::new(500, 64, 0);
    let run = |boundary: bool| -> (Block, Block, u64) {
        let mut engine = FastEngine::new(131_072, 512).with_comparators(enabled());
        if boundary {
            engine = engine.with_boundary(8, BoundaryPolicy::Defer);
        }
        add(&mut engine, &boundary_world());
        engine.set_block(lever, Block::lever(true));
        for _ in 0..40 {
            engine.tick();
        }
        (
            engine.block(same_region),
            engine.block(far),
            engine.metrics().boundary_deferred,
        )
    };

    let (plain_same, plain_far, _) = run(false);
    assert_eq!(plain_same, Block::dust(7));
    assert_eq!(
        plain_far,
        Block::dust(6),
        "unbounded wire carries the signal"
    );

    let (boundary_same, boundary_far, deferred) = run(true);
    assert_eq!(
        boundary_same,
        Block::dust(7),
        "the local region still settles"
    );
    assert_eq!(
        boundary_far,
        Block::dust(6),
        "the comparator chain carries the signal across the wire in scope"
    );
    assert!(
        deferred > 0,
        "the cross-region dust expansion is deferred and counted, not applied out of band"
    );
}

fn region_world(origin: BlockPos) -> (Vec<(BlockPos, Block)>, BlockPos, BlockPos) {
    let mut blocks = Vec::new();
    let rear = wire(&mut blocks, origin, Direction::East, 3);
    let comparator = rear.offset(Direction::East);
    blocks.push((
        comparator,
        Block::comparator(Direction::East, ComparatorMode::Compare, false),
    ));
    let front = comparator.offset(Direction::East);
    blocks.push((front, Block::dust(0)));
    (blocks, origin, front)
}

#[test]
fn two_regions_tick_comparator_chains_independently() {
    let left_origin = BlockPos::new(0, 64, 0);
    let right_origin = BlockPos::new(512, 64, 0);

    let (left_blocks, left_lever, left_front) = region_world(left_origin);
    let (right_blocks, _, right_front) = region_world(right_origin);
    let mut left = FastEngine::new(131_072, 512)
        .with_comparators(enabled())
        .with_boundary(8, BoundaryPolicy::Defer);
    let mut right = FastEngine::new(131_072, 512)
        .with_comparators(enabled())
        .with_boundary(8, BoundaryPolicy::Defer);
    add(&mut left, &left_blocks);
    add(&mut right, &right_blocks);
    left.set_block(left_lever, Block::lever(true));
    for _ in 0..20 {
        left.tick();
        right.tick();
    }
    assert_eq!(left.block(left_front), Block::dust(13));
    assert_eq!(
        right.block(right_front),
        Block::dust(0),
        "the other region's chain was not driven"
    );
    assert_eq!(left.metrics().ticks, right.metrics().ticks);

    // No global mutable state: both regions run in parallel threads.
    fn region_run(origin: BlockPos) -> (Block, Block) {
        let (blocks, lever, front) = region_world(origin);
        let mut engine = FastEngine::new(131_072, 512)
            .with_comparators(enabled())
            .with_boundary(8, BoundaryPolicy::Defer);
        add(&mut engine, &blocks);
        engine.set_block(lever, Block::lever(true));
        for _ in 0..50 {
            engine.tick();
        }
        (engine.block(front), engine.block(lever))
    }
    let left_thread = std::thread::spawn(move || region_run(BlockPos::new(0, 64, 0)));
    let right_thread = std::thread::spawn(move || region_run(BlockPos::new(512, 64, 0)));
    assert_eq!(
        left_thread.join().unwrap(),
        (Block::dust(13), Block::lever(true))
    );
    assert_eq!(
        right_thread.join().unwrap(),
        (Block::dust(13), Block::lever(true))
    );
}

#[test]
fn comparator_ladder_cost_is_below_the_reference() {
    use std::time::Instant;
    const TICKS: u32 = 200;
    const BACKGROUND: i32 = 12_000;

    let scenario = ladder_scenario();
    let lever = BlockPos::new(0, 64, 0);
    let mut fast_engine = fast();
    let mut reference_engine = reference();
    add(&mut fast_engine, &scenario.initial);
    add(&mut reference_engine, &scenario.initial);
    for index in 0..BACKGROUND {
        let pos = BlockPos::new(1_000 + index % 128, 200 + index / 128, 0);
        fast_engine.set_block(pos, Block::dust(0));
        reference_engine.set_block(pos, Block::dust(0));
    }

    let fast_start = Instant::now();
    for tick in 1..=TICKS {
        if tick == 5 {
            fast_engine.set_block(lever, Block::lever(true));
        }
        fast_engine.tick();
    }
    let fast_time = fast_start.elapsed();

    let reference_start = Instant::now();
    for tick in 1..=TICKS {
        if tick == 5 {
            reference_engine.set_block(lever, Block::lever(true));
        }
        reference_engine.tick();
    }
    let reference_time = reference_start.elapsed();

    let fast_steps = fast_engine.metrics().steps;
    let reference_steps = reference_engine.metrics().steps;
    eprintln!(
        "comparator ladder: fast {fast_steps} steps/{fast_time:?}, \
         reference {reference_steps} steps/{reference_time:?}, ratio {:.1}x",
        reference_steps as f64 / fast_steps as f64
    );
    assert_eq!(fast_engine.blocks(), reference_engine.blocks());
    assert!(
        reference_steps >= fast_steps.saturating_mul(3),
        "expected >=3x, got {:.2}x",
        reference_steps as f64 / fast_steps as f64
    );
}
