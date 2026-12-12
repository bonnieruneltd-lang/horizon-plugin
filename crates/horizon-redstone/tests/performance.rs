mod common;

use horizon_core::{BlockPos, Direction};
use horizon_redstone::{Block, FastEngine, RedstoneEngine, ReferenceEngine};
use std::time::Instant;

fn add_blocks(engine: &mut impl RedstoneEngine, blocks: &[(BlockPos, Block)]) {
    for (pos, block) in blocks {
        engine.set_block(*pos, block.clone());
    }
}

fn background(engine: &mut impl RedstoneEngine, count: i32) {
    for index in 0..count {
        let pos = BlockPos::new(1_000 + index % 128, 200 + index / 128, 0);
        engine.set_block(pos, Block::dust(0));
    }
}

fn measure(
    name: &str,
    blocks: &[(BlockPos, Block)],
    ticks: u32,
    mut toggle: impl FnMut(&mut FastEngine, &mut ReferenceEngine, u32),
) {
    let mut fast = FastEngine::new(131_072, 512);
    let mut reference = ReferenceEngine::new(512);
    add_blocks(&mut fast, blocks);
    add_blocks(&mut reference, blocks);
    background(&mut fast, 12_000);
    background(&mut reference, 12_000);

    let fast_start = Instant::now();
    for tick in 1..=ticks {
        toggle(&mut fast, &mut reference, tick);
        fast.tick();
    }
    let fast_time = fast_start.elapsed();
    let reference_start = Instant::now();
    for tick in 1..=ticks {
        toggle(&mut FastEngine::new(1, 512), &mut reference, tick);
        reference.tick();
    }
    let reference_time = reference_start.elapsed();

    let fast_steps = fast.metrics().steps;
    let reference_steps = reference.metrics().steps;
    eprintln!(
        "{name}: fast={fast_steps} steps/{fast_time:?}, reference={reference_steps} steps/{reference_time:?}, ratio={:.2}x",
        reference_steps as f64 / fast_steps as f64
    );
    assert!(
        reference_steps >= fast_steps.saturating_mul(3),
        "{name}: expected >=3x, got {:.2}x",
        reference_steps as f64 / fast_steps as f64
    );
    assert!(fast.metrics().dispatches > 0, "{name}: queue never used");
}

#[test]
fn clock_is_at_least_three_times_cheaper() {
    let blocks = vec![
        (BlockPos::new(0, 1, 0), Block::torch(false, Direction::Down)),
        (BlockPos::new(0, 0, 0), Block::dust(0)),
        (BlockPos::new(1, 0, 0), Block::dust(0)),
        (BlockPos::new(1, 1, 0), Block::dust(0)),
    ];
    measure("clock", &blocks, 200, |_, _, _| {});
}

#[test]
fn instant_wire_is_at_least_three_times_cheaper() {
    let mut blocks: Vec<(BlockPos, Block)> = (0..15)
        .map(|x| (BlockPos::new(x, 64, 0), Block::dust(0)))
        .collect();
    blocks.push((BlockPos::new(0, 64, -1), Block::lever(false)));
    measure("instant wire", &blocks, 500, |fast, reference, tick| {
        let on = tick % 2 == 0;
        let pos = BlockPos::new(0, 64, -1);
        fast.set_block(pos, Block::lever(on));
        reference.set_block(pos, Block::lever(on));
    });
}

#[test]
fn observer_array_is_at_least_three_times_cheaper() {
    let mut blocks = Vec::with_capacity(4_097);
    for index in 0..1_024 {
        let x = index;
        blocks.push((BlockPos::new(x, 60, 0), Block::dust(0)));
        blocks.push((BlockPos::new(x, 61, 0), Block::dust(0)));
        blocks.push((BlockPos::new(x, 62, 0), Block::observer(Direction::Down)));
        blocks.push((BlockPos::new(x, 63, 0), Block::dust(0)));
    }
    blocks.push((BlockPos::new(0, 60, -1), Block::lever(false)));
    measure("1024 observers", &blocks, 100, |fast, reference, tick| {
        let on = tick % 2 == 0;
        let pos = BlockPos::new(0, 60, -1);
        fast.set_block(pos, Block::lever(on));
        reference.set_block(pos, Block::lever(on));
    });
}
