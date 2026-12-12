//! Differential scenarios for vanilla comparators (Feature C).
//!
//! These builders live in their own file so the six Feature A parity scenarios
//! in `common/mod.rs` and their assertions stay untouched.
//!
//! The world model has no container block entity, so the "container signal
//! source" scenario takes its rear strength from [`container_signal`] and
//! carries it on a dust wire; the live container adapter is the integrator's.

use super::Scenario;
use horizon_core::{BlockPos, Direction};
use horizon_redstone::comparator::container_signal;
use horizon_redstone::{
    Block, ComparatorMode, ComparatorSettings, FastEngine, RedstoneEngine, ReferenceEngine,
};

/// Comparator flag used by the comparator scenarios (the shipped default is
/// disabled).
pub fn enabled() -> ComparatorSettings {
    ComparatorSettings { enabled: true }
}

/// Places a lever (off) at `origin` and `length` dust blocks along `dir`, and
/// returns the far end of the wire. Dust `d` blocks from the lever carries
/// `16 - d`, so `wire(.., dir, d)` ends at strength `16 - d`.
pub fn wire(
    blocks: &mut Vec<(BlockPos, Block)>,
    origin: BlockPos,
    dir: Direction,
    length: i32,
) -> BlockPos {
    let (dx, dy, dz) = dir.delta();
    blocks.push((origin, Block::lever(false)));
    let mut last = origin;
    for step in 1..=length {
        last = BlockPos::new(
            origin.x + dx * step,
            origin.y + dy * step,
            origin.z + dz * step,
        );
        blocks.push((last, Block::dust(0)));
    }
    last
}

/// The same loop as [`super::run_compare`], with the comparator flag enabled.
/// Kept separate because `run_compare` belongs to the six Feature A scenarios.
pub fn run_compare_comparators(scenario: &Scenario, ticks: u64) {
    let mut fast = FastEngine::new(131_072, 512).with_comparators(enabled());
    let mut reference = ReferenceEngine::new(512).with_comparators(enabled());
    for (pos, block) in &scenario.initial {
        fast.set_block(*pos, block.clone());
        reference.set_block(*pos, block.clone());
    }
    for tick in 1..=ticks {
        if let Some(toggles) = scenario.toggles.get(&tick) {
            for (pos, block) in toggles {
                fast.set_block(*pos, block.clone());
                reference.set_block(*pos, block.clone());
            }
        }
        fast.tick();
        reference.tick();
        if fast.blocks() != reference.blocks() {
            let mut diff = String::new();
            for pos in fast.blocks().keys().chain(reference.blocks().keys()) {
                if fast.blocks().get(pos) != reference.blocks().get(pos) {
                    diff = format!(
                        "{pos}: fast={:?} reference={:?}",
                        fast.blocks().get(pos),
                        reference.blocks().get(pos)
                    );
                    break;
                }
            }
            panic!("comparator parity mismatch at tick {tick}: {diff}");
        }
    }
}

/// Three compare-mode comparators in a row. The rear wire ends at strength 13,
/// so every comparator must pass 13 through (not 15): a bool-only output would
/// fail this.
pub fn ladder_scenario() -> Scenario {
    let mut blocks = Vec::new();
    let rear = wire(&mut blocks, BlockPos::new(0, 64, 0), Direction::East, 3);
    let mut front = rear;
    for _ in 0..3 {
        let comparator = front.offset(Direction::East);
        blocks.push((
            comparator,
            Block::comparator(Direction::East, ComparatorMode::Compare, false),
        ));
        front = comparator.offset(Direction::East);
        blocks.push((front, Block::dust(0)));
    }
    for x in 1..=3 {
        blocks.push((front.offset_by(x, 0, 0), Block::dust(0)));
    }
    let lever = BlockPos::new(0, 64, 0);
    let mut scenario = Scenario::new(blocks);
    scenario.toggle(10, lever, Block::lever(true));
    scenario.toggle(250, lever, Block::lever(false));
    scenario.toggle(1_000, lever, Block::lever(true));
    scenario.toggle(5_000, lever, Block::lever(false));
    scenario.toggle(9_000, lever, Block::lever(true));
    scenario
}

/// Two subtract-mode comparators: the first has a side input that is weaker
/// than its rear (12 - 6 = 6), the second compare-passes that 6.
pub fn subtract_pair_scenario() -> Scenario {
    let mut blocks = Vec::new();
    let rear = wire(&mut blocks, BlockPos::new(0, 64, 0), Direction::East, 4);
    let first = rear.offset(Direction::East);
    blocks.push((
        first,
        Block::comparator(Direction::East, ComparatorMode::Subtract, false),
    ));
    let bridge = first.offset(Direction::East);
    blocks.push((bridge, Block::dust(0)));
    let second = bridge.offset(Direction::East);
    blocks.push((
        second,
        Block::comparator(Direction::East, ComparatorMode::Compare, false),
    ));
    blocks.push((second.offset(Direction::East), Block::dust(0)));
    // Side input into the subtract comparator: 10 dusts South of it, strength 6.
    let side_lever = BlockPos::new(first.x, 64, -11);
    wire(&mut blocks, side_lever, Direction::South, 10);
    let rear_lever = BlockPos::new(0, 64, 0);
    let mut scenario = Scenario::new(blocks);
    scenario.toggle(20, rear_lever, Block::lever(true));
    scenario.toggle(20, side_lever, Block::lever(true));
    scenario.toggle(200, side_lever, Block::lever(false));
    scenario.toggle(600, side_lever, Block::lever(true));
    scenario.toggle(3_000, rear_lever, Block::lever(false));
    scenario.toggle(6_000, rear_lever, Block::lever(true));
    scenario
}

/// A comparator whose rear strength is the output of the documented container
/// fullness formula for a half-full 27-slot container (8), carried on dust.
pub fn container_source_scenario() -> Scenario {
    let signal = container_signal(vec![(32u32, 64u32); 27], 27).expect("a chest is a container");
    assert_eq!(signal, 8, "half-full chest");
    let mut blocks = Vec::new();
    let rear = wire(
        &mut blocks,
        BlockPos::new(0, 64, 0),
        Direction::East,
        i32::from(16 - signal),
    );
    let comparator = rear.offset(Direction::East);
    blocks.push((
        comparator,
        Block::comparator(Direction::East, ComparatorMode::Subtract, false),
    ));
    blocks.push((comparator.offset(Direction::East), Block::dust(0)));
    let side_lever = BlockPos::new(comparator.x, 64, -4);
    wire(&mut blocks, side_lever, Direction::South, 3);
    let rear_lever = BlockPos::new(0, 64, 0);
    let mut scenario = Scenario::new(blocks);
    scenario.toggle(30, rear_lever, Block::lever(true));
    scenario.toggle(30, side_lever, Block::lever(true));
    scenario.toggle(400, side_lever, Block::lever(false));
    scenario.toggle(2_000, side_lever, Block::lever(true));
    scenario.toggle(7_000, side_lever, Block::lever(false));
    scenario
}
