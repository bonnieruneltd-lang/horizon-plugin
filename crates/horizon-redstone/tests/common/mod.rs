#![allow(dead_code)]

pub mod comparators;

use horizon_core::{BlockPos, Direction};
use horizon_redstone::{Block, FastEngine, RedstoneEngine, ReferenceEngine};
use std::collections::BTreeMap;

pub struct Scenario {
    pub initial: Vec<(BlockPos, Block)>,
    pub toggles: BTreeMap<u64, Vec<(BlockPos, Block)>>,
}

impl Scenario {
    pub fn new(initial: Vec<(BlockPos, Block)>) -> Self {
        Self {
            initial,
            toggles: BTreeMap::new(),
        }
    }

    pub fn toggle(&mut self, tick: u64, pos: BlockPos, block: Block) {
        self.toggles.entry(tick).or_default().push((pos, block));
    }
}

pub fn run_compare(scenario: &Scenario, ticks: u64) {
    let mut fast = FastEngine::new(131_072, 512);
    let mut reference = ReferenceEngine::new(512);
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
            panic!("parity mismatch at tick {tick}: {diff}");
        }
    }
}

pub fn line_scenario() -> Scenario {
    let mut blocks: Vec<(BlockPos, Block)> = (0..15)
        .map(|x| (BlockPos::new(x, 64, 0), Block::dust(0)))
        .collect();
    let lever = BlockPos::new(0, 64, -1);
    blocks.push((lever, Block::lever(false)));
    let mut scenario = Scenario::new(blocks);
    scenario.toggle(10, lever, Block::lever(true));
    scenario.toggle(100, lever, Block::lever(false));
    scenario.toggle(500, lever, Block::lever(true));
    scenario.toggle(5_000, lever, Block::lever(false));
    scenario.toggle(9_000, lever, Block::lever(true));
    scenario
}

pub fn fan_scenario() -> Scenario {
    let mut blocks = vec![(BlockPos::new(0, 64, 0), Block::dust(0))];
    for distance in 1..=5 {
        blocks.push((BlockPos::new(distance, 64, 0), Block::dust(0)));
        blocks.push((BlockPos::new(-distance, 64, 0), Block::dust(0)));
        blocks.push((BlockPos::new(0, 64, distance), Block::dust(0)));
        blocks.push((BlockPos::new(0, 64, -distance), Block::dust(0)));
    }
    let lever = BlockPos::new(0, 63, 0);
    blocks.push((lever, Block::lever(false)));
    let mut scenario = Scenario::new(blocks);
    scenario.toggle(20, lever, Block::lever(true));
    scenario.toggle(200, lever, Block::lever(false));
    scenario.toggle(1_000, lever, Block::lever(true));
    scenario.toggle(8_000, lever, Block::lever(false));
    scenario
}

pub fn column_scenario() -> Scenario {
    let mut blocks: Vec<(BlockPos, Block)> = (0..15)
        .map(|y| (BlockPos::new(0, 64 + y, 0), Block::dust(0)))
        .collect();
    let lever = BlockPos::new(0, 63, 0);
    blocks.push((lever, Block::lever(false)));
    let mut scenario = Scenario::new(blocks);
    scenario.toggle(30, lever, Block::lever(true));
    scenario.toggle(300, lever, Block::lever(false));
    scenario.toggle(3_000, lever, Block::lever(true));
    scenario
}

pub fn torch_scenario() -> Scenario {
    let lever = BlockPos::new(1, 64, -1);
    let mut scenario = Scenario::new(vec![
        (BlockPos::new(1, 64, 0), Block::dust(0)),
        (
            BlockPos::new(1, 64, 1),
            Block::torch(false, Direction::North),
        ),
        (lever, Block::lever(false)),
        (BlockPos::new(1, 64, 2), Block::dust(0)),
        (BlockPos::new(2, 64, 1), Block::dust(0)),
    ]);
    scenario.toggle(40, lever, Block::lever(true));
    scenario.toggle(400, lever, Block::lever(false));
    scenario.toggle(4_000, lever, Block::lever(true));
    scenario
}

pub fn repeater_scenario() -> Scenario {
    let lever = BlockPos::new(0, 64, -1);
    let blocks = vec![
        (BlockPos::new(0, 64, 0), Block::dust(0)),
        (
            BlockPos::new(1, 64, 0),
            Block::repeater(Direction::East, 1, false),
        ),
        (BlockPos::new(2, 64, 0), Block::dust(0)),
        (
            BlockPos::new(3, 64, 0),
            Block::repeater(Direction::East, 2, false),
        ),
        (BlockPos::new(4, 64, 0), Block::dust(0)),
        (
            BlockPos::new(5, 64, 0),
            Block::repeater(Direction::East, 3, false),
        ),
        (BlockPos::new(6, 64, 0), Block::dust(0)),
        (
            BlockPos::new(7, 64, 0),
            Block::repeater(Direction::East, 4, false),
        ),
        (BlockPos::new(8, 64, 0), Block::dust(0)),
        (lever, Block::lever(false)),
    ];
    let mut scenario = Scenario::new(blocks);
    scenario.toggle(50, lever, Block::lever(true));
    scenario.toggle(500, lever, Block::lever(false));
    scenario.toggle(5_000, lever, Block::lever(true));
    scenario
}

pub fn observer_scenario() -> Scenario {
    let lever = BlockPos::new(1, 64, -1);
    let mut scenario = Scenario::new(vec![
        (BlockPos::new(1, 64, 0), Block::dust(0)),
        (lever, Block::lever(false)),
        (BlockPos::new(1, 64, 1), Block::observer(Direction::North)),
        (BlockPos::new(1, 64, 2), Block::dust(0)),
    ]);
    scenario.toggle(60, lever, Block::lever(true));
    scenario.toggle(600, lever, Block::lever(false));
    scenario.toggle(6_000, lever, Block::lever(true));
    scenario
}
