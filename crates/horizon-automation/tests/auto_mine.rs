mod common;

use common::*;
use horizon_automation::{
    AutoMine, AutoMineDefinition, AutoMineError, ChestRole, StorageNetwork, TestMineWorld,
};
use horizon_core::{BlockPos, RegionId};

fn definition() -> AutoMineDefinition {
    AutoMineDefinition {
        id: "mine".into(),
        min: BlockPos::new(0, 64, 0),
        max: BlockPos::new(1, 65, 1),
        region: RegionId(0),
        interval_ticks: 10,
        blocks_per_cycle: 4,
    }
}

fn stone_world() -> TestMineWorld {
    let mut world = TestMineWorld::new(8);
    world.load_region(RegionId(0));
    for x in 0..2 {
        for y in 0..2 {
            for z in 0..2 {
                world.set_block(BlockPos::new(x, 64 + y, z), "minecraft:stone");
            }
        }
    }
    world.set_drops(
        "minecraft:stone",
        vec![horizon_automation::NetworkItem::new(
            "minecraft:cobblestone",
            1,
        )],
    );
    world
}

fn mine_network() -> StorageNetwork {
    let mut network = network();
    network
        .link_chest(BlockPos::new(0, 80, 0), RegionId(0), ChestRole::Input, [])
        .unwrap();
    network
}

#[test]
fn auto_mine_runs_on_its_timer_and_routes_drops() {
    let mut world = stone_world();
    let mut network = mine_network();
    let mut mine = AutoMine::new(definition()).unwrap();
    let grants = grants(&["horizon.automine"]);

    let tick = mine
        .tick(9, &mut world, &mut network, &grants, &miners())
        .unwrap();
    assert_eq!(tick.mined, 0);
    assert_eq!(world.block_count(), 8);

    let tick = mine
        .tick(1, &mut world, &mut network, &grants, &miners())
        .unwrap();
    assert_eq!(tick.mined, 4);
    assert_eq!(tick.routed, 4);
    assert_eq!(tick.pending, 0);
    assert_eq!(world.block_count(), 4);
    assert_eq!(network.total_items(), 4);

    let tick = mine
        .tick(10, &mut world, &mut network, &grants, &miners())
        .unwrap();
    assert_eq!(tick.mined, 4);
    assert_eq!(world.block_count(), 0);
    assert_eq!(network.total_items(), 8);
    assert_eq!(mine.mined_total, 8);
}

#[test]
fn permissions_and_disabled_config_are_enforced() {
    let mut world = stone_world();
    let mut network = mine_network();
    let mut mine = AutoMine::new(definition()).unwrap();
    assert!(matches!(
        mine.tick(10, &mut world, &mut network, &grants(&[]), &miners()),
        Err(AutoMineError::NoPermission)
    ));
    let mut disabled = miners();
    disabled.enabled = false;
    assert!(matches!(
        mine.tick(
            10,
            &mut world,
            &mut network,
            &grants(&["horizon.automine"]),
            &disabled
        ),
        Err(AutoMineError::Disabled)
    ));
    assert_eq!(world.block_count(), 8);
}

#[test]
fn auto_mine_never_crosses_the_region_boundary() {
    let mut world = TestMineWorld::new(8);
    world.load_region(RegionId(0));
    world.load_region(RegionId(1));
    world.set_block(BlockPos::new(511, 64, 0), "minecraft:stone");
    world.set_block(BlockPos::new(512, 64, 0), "minecraft:stone");
    world.set_drops(
        "minecraft:stone",
        vec![horizon_automation::NetworkItem::new(
            "minecraft:cobblestone",
            1,
        )],
    );
    let mut definition = definition();
    definition.min = BlockPos::new(511, 64, 0);
    definition.max = BlockPos::new(512, 64, 0);
    definition.blocks_per_cycle = 2;
    definition.interval_ticks = 1;
    let mut mine = AutoMine::new(definition).unwrap();
    let mut network = mine_network();
    let tick = mine
        .tick(1, &mut world, &mut network, &grants(&["*"]), &miners())
        .unwrap();
    assert_eq!(tick.mined, 1);
    assert_eq!(world.block_at_pos(BlockPos::new(511, 64, 0)), None);
    assert_eq!(
        world.block_at_pos(BlockPos::new(512, 64, 0)),
        Some("minecraft:stone")
    );
}

#[test]
fn full_output_buffers_without_duplication_or_loss() {
    let mut settings = storage();
    settings.chest_slots = 1;
    settings.max_stack = 1;
    let mut network = StorageNetwork::new("tiny", settings);
    network
        .link_chest(BlockPos::new(0, 80, 0), RegionId(0), ChestRole::Input, [])
        .unwrap();
    let mut world = TestMineWorld::new(8);
    world.load_region(RegionId(0));
    world.set_block(BlockPos::new(0, 64, 0), "minecraft:stone");
    world.set_drops(
        "minecraft:stone",
        vec![horizon_automation::NetworkItem::new(
            "minecraft:cobblestone",
            5,
        )],
    );
    let mut definition = definition();
    definition.min = BlockPos::new(0, 64, 0);
    definition.max = BlockPos::new(0, 64, 0);
    definition.blocks_per_cycle = 1;
    definition.interval_ticks = 1;
    let mut mine = AutoMine::new(definition).unwrap();
    let grants = grants(&["horizon.automine"]);

    let tick = mine
        .tick(1, &mut world, &mut network, &grants, &miners())
        .unwrap();
    assert_eq!(tick.mined, 1);
    assert_eq!(tick.routed, 1);
    assert_eq!(tick.pending, 4);
    assert_eq!(network.total_items(), 1);

    let tick = mine
        .tick(1, &mut world, &mut network, &grants, &miners())
        .unwrap();
    assert_eq!(tick.mined, 0);
    assert_eq!(tick.pending, 4);
    assert_eq!(network.total_items() + u64::from(tick.pending), 5);
}

#[test]
fn drops_free_blocks_are_mined_without_items_and_state_serializes() {
    let mut world = TestMineWorld::new(8);
    world.load_region(RegionId(0));
    world.set_block(BlockPos::new(0, 64, 0), "minecraft:bedrock");
    let mut network = mine_network();
    let mut definition = definition();
    definition.min = BlockPos::new(0, 64, 0);
    definition.max = BlockPos::new(0, 64, 0);
    definition.blocks_per_cycle = 1;
    definition.interval_ticks = 1;
    let mut mine = AutoMine::new(definition).unwrap();
    let tick = mine
        .tick(
            1,
            &mut world,
            &mut network,
            &grants(&["horizon.automine"]),
            &miners(),
        )
        .unwrap();
    assert_eq!(tick.mined, 1);
    assert_eq!(tick.routed, 0);
    assert_eq!(network.total_items(), 0);

    let json = serde_json::to_string(&mine).unwrap();
    let restored: AutoMine = serde_json::from_str(&json).unwrap();
    assert_eq!(restored, mine);
}
