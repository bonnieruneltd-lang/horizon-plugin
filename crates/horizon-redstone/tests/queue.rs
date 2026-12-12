use horizon_core::{BlockPos, Direction};
use horizon_redstone::{Block, PushResult, UpdateQueue};
use std::collections::BTreeMap;

#[test]
fn queue_dedupes_and_dispatches_by_depth_then_sequence() {
    let mut queue = UpdateQueue::new(100, 512);
    let a = BlockPos::new(0, 0, 0);
    let b = BlockPos::new(1, 0, 0);
    let c = BlockPos::new(2, 0, 0);
    assert_eq!(queue.push(a, 2), PushResult::Inserted);
    assert_eq!(queue.push(b, 1), PushResult::Inserted);
    assert_eq!(queue.push(c, 1), PushResult::Inserted);
    assert_eq!(queue.push(a, 0), PushResult::Duplicate);
    assert_eq!(queue.deduped(), 1);
    assert_eq!(queue.pop().unwrap(), (b, 1));
    assert_eq!(queue.pop().unwrap(), (c, 1));
    assert_eq!(queue.pop().unwrap(), (a, 2));
    assert!(queue.pop().is_none());
    assert_eq!(queue.dispatched(), 3);
}

#[test]
fn expansion_uses_north_east_south_west_down_up() {
    let mut blocks = BTreeMap::new();
    let origin = BlockPos::new(0, 0, 0);
    blocks.insert(origin, Block::dust(0));
    for direction in Direction::EXPANSION_ORDER {
        blocks.insert(origin.offset(direction), Block::dust(0));
    }
    let mut queue = UpdateQueue::new(100, 512);
    queue.push(origin, 0);
    let dispatched = queue.drain_dust(&blocks);
    let mut expected = vec![origin];
    expected.extend(Direction::EXPANSION_ORDER.map(|dir| origin.offset(dir)));
    assert_eq!(dispatched, expected);
}

#[test]
fn depth_cap_clamps_and_budget_spills_in_order() {
    let mut queue = UpdateQueue::new(2, 512);
    let a = BlockPos::new(0, 0, 0);
    let b = BlockPos::new(1, 0, 0);
    let c = BlockPos::new(2, 0, 0);
    queue.push(a, 0);
    queue.push(b, 0);
    assert_eq!(queue.push(c, 0), PushResult::Spilled);
    assert_eq!(queue.spilled_count(), 1);
    assert_eq!(queue.pop().unwrap(), (a, 0));
    assert_eq!(queue.pop().unwrap(), (b, 0));
    assert!(queue.pop().is_none());
    let spilled = queue.take_spilled();
    assert_eq!(spilled, vec![(0, c)]);

    let mut capped = UpdateQueue::new(10, 512);
    capped.push(a, 9_999);
    assert_eq!(capped.max_depth(), 512);
    assert_eq!(capped.depth_limit_hits(), 1);
}

#[test]
fn dust_chain_expansion_respects_depth_cap() {
    let mut blocks = BTreeMap::new();
    let mut positions = Vec::new();
    for x in 0..20 {
        let pos = BlockPos::new(x, 0, 0);
        blocks.insert(pos, Block::dust(0));
        positions.push(pos);
    }
    let mut queue = UpdateQueue::new(1_000, 4);
    queue.push(positions[0], 0);
    let dispatched = queue.drain_dust(&blocks);
    assert!(dispatched.len() <= 5, "depth cap stops expansion");
    assert!(queue.max_depth() <= 4);
}

#[test]
fn boundary_policies_lock_defer_or_deny_cross_region_updates() {
    use horizon_core::config::BoundaryPolicy;
    let mut blocks = BTreeMap::new();
    let left = BlockPos::new(511, 64, 0);
    let right = BlockPos::new(512, 64, 0);
    blocks.insert(left, Block::dust(0));
    blocks.insert(right, Block::dust(0));

    let mut defer = UpdateQueue::new(100, 512).with_boundary(8, BoundaryPolicy::Defer);
    defer.push(left, 0);
    assert_eq!(defer.drain_dust(&blocks), vec![left]);
    assert_eq!(defer.take_deferred(), vec![(1, right)]);

    let mut lock = UpdateQueue::new(100, 512).with_boundary(8, BoundaryPolicy::Lock);
    lock.push(left, 0);
    assert_eq!(lock.drain_dust(&blocks), vec![left, right]);

    let mut deny = UpdateQueue::new(100, 512).with_boundary(8, BoundaryPolicy::Deny);
    deny.push(left, 0);
    assert_eq!(deny.drain_dust(&blocks), vec![left]);
    assert_eq!(deny.denied(), 1);
}
