//! Click matrix: normal, shift, double, stale window, stale state, full
//! inventory, locked container and desync resync — with an item-conservation
//! assertion on every accepted click.

mod common;

use common::*;
use horizon_blockentity::ItemStack;
use horizon_ui::{
    mode, ClickOutcome, ClickWindow, ItemNames, PayloadWriter, ProtoError, RejectReason, SlotStack,
    WindowSession, OUTSIDE_SLOT,
};

fn session(window_id: i32, state_id: i32) -> WindowSession {
    WindowSession {
        window_id,
        state_id,
    }
}

struct TestNames;

impl ItemNames for TestNames {
    fn name_of(&self, item_id: i32) -> Option<&str> {
        (item_id == 1).then_some("minecraft:stone")
    }
}

#[test]
fn click_decoder_consumes_changed_slot_values_without_trusting_them() {
    let mut writer = PayloadWriter::new();
    writer.u8(1);
    writer.var_int(4);
    writer.i16(2);
    writer.i8(0);
    writer.var_int(mode::NORMAL);
    writer.var_int(1); // one client-predicted changed slot
    writer.i16(0);
    writer.slot(1, 17, None);
    writer.slot(0, 0, None); // empty cursor
    let decoded = ClickWindow::decode_payload(&writer.into_vec(), &TestNames).unwrap();
    assert_eq!(decoded.window_id, 1);
    assert_eq!(decoded.state_id, 4);
    assert_eq!(decoded.slot, 2);
    assert_eq!(decoded.mode, mode::NORMAL);
    assert_eq!(decoded.carried, None);

    // A malformed changed-slot Slot is typed, and cannot be silently skipped.
    let mut malformed = PayloadWriter::new();
    malformed.u8(1);
    malformed.var_int(4);
    malformed.i16(2);
    malformed.i8(0);
    malformed.var_int(mode::NORMAL);
    malformed.var_int(1);
    malformed.i16(0);
    malformed.bool(true);
    malformed.var_int(1);
    malformed.i8(17);
    // No NBT terminator and no cursor slot.
    assert!(matches!(
        ClickWindow::decode_payload(&malformed.into_vec(), &TestNames),
        Err(ProtoError::Truncated)
    ));
}

fn click(slot: i16, button: i8, mode_id: i32, carried: Option<ItemStack>) -> ClickWindow {
    ClickWindow::new(
        1,
        4,
        slot,
        button,
        mode_id,
        carried.map(|stack| SlotStack {
            name: stack.id,
            item_id: 1,
            count: stack.count,
            nbt: None,
        }),
    )
}

/// Resolves, applies and proves the total item count is unchanged.
fn apply_conserving(
    view: &mut TestView,
    click: &ClickWindow,
    session: &WindowSession,
    carried_before: Option<&ItemStack>,
) -> Option<ItemStack> {
    let before = view.total() + carried_before.map_or(0, |s| u32::from(s.count));
    let outcome = click.resolve(view, session);
    let carried_after = view.apply(&outcome);
    let after = view.total() + carried_after.as_ref().map_or(0, |s| u32::from(s.count));
    assert_eq!(before, after, "click must conserve items: {outcome:?}");
    carried_after
}

fn rejected(view: &TestView, click: &ClickWindow, session: &WindowSession) -> RejectReason {
    let snapshot = view.slots.clone();
    match click.resolve(view, session) {
        ClickOutcome::Rejected(reason) => {
            assert_eq!(view.slots, snapshot, "a rejected click must not mutate");
            reason
        }
        other => panic!("expected Rejected, got {other:?}"),
    }
}

#[test]
fn normal_left_click_picks_up_and_places() {
    let session = session(1, 4);
    let mut view = TestView::new(vec![Some(stack(0, "minecraft:stone", 10)), None]);

    let carried = apply_conserving(&mut view, &click(0, 0, mode::NORMAL, None), &session, None);
    assert_eq!(carried.as_ref().map(|s| s.count), Some(10));
    assert_eq!(view.total(), 0);

    let carried_stack = stack(0, "minecraft:stone", 10);
    let carried = apply_conserving(
        &mut view,
        &click(1, 0, mode::NORMAL, Some(carried_stack.clone())),
        &session,
        Some(&carried_stack),
    );
    assert!(carried.is_none());
    assert_eq!(view.slots[1].as_ref().map(|s| s.count), Some(10));
}

#[test]
fn left_click_merges_up_to_a_full_stack_and_keeps_the_remainder() {
    let session = session(1, 4);
    let mut view = TestView::new(vec![Some(stack(0, "minecraft:stone", 60))]);
    let hand = stack(0, "minecraft:stone", 10);
    let carried = apply_conserving(
        &mut view,
        &click(0, 0, mode::NORMAL, Some(hand.clone())),
        &session,
        Some(&hand),
    );
    assert_eq!(view.slots[0].as_ref().map(|s| s.count), Some(64));
    assert_eq!(carried.as_ref().map(|s| s.count), Some(6));
}

#[test]
fn same_id_different_nbt_is_not_the_same_item() {
    let session = session(1, 4);
    let mut view = TestView::new(vec![Some(
        stack(0, "minecraft:diamond_sword", 1).with_damage(3),
    )]);
    let hand = stack(0, "minecraft:diamond_sword", 1);
    // Different NBT means swap, not merge.
    let carried = apply_conserving(
        &mut view,
        &click(0, 0, mode::NORMAL, Some(hand.clone())),
        &session,
        Some(&hand),
    );
    assert_eq!(view.slots[0].as_ref().map(|s| s.damage()), Some(0));
    assert_eq!(carried.as_ref().map(|s| s.damage()), Some(3));
}

#[test]
fn right_click_takes_half_and_places_one() {
    let session = session(1, 4);
    let mut view = TestView::new(vec![Some(stack(0, "minecraft:stone", 7)), None]);
    let carried = apply_conserving(&mut view, &click(0, 1, mode::NORMAL, None), &session, None);
    assert_eq!(carried.as_ref().map(|s| s.count), Some(4));
    assert_eq!(view.slots[0].as_ref().map(|s| s.count), Some(3));

    let carried = apply_conserving(
        &mut view,
        &click(1, 1, mode::NORMAL, carried.clone()),
        &session,
        carried.as_ref(),
    );
    assert_eq!(view.slots[1].as_ref().map(|s| s.count), Some(1));
    assert_eq!(carried.as_ref().map(|s| s.count), Some(3));
}

#[test]
fn shift_click_moves_within_the_view_conserving_items() {
    let session = session(1, 4);
    let mut view = TestView::new(vec![Some(stack(0, "minecraft:stone", 16)), None]);
    let carried = apply_conserving(&mut view, &click(0, 0, mode::SHIFT, None), &session, None);
    assert!(carried.is_none());
    assert!(view.slots[0].is_none());
    assert_eq!(view.slots[1].as_ref().map(|s| s.count), Some(16));

    // A compatible stack is preferred over an empty slot.
    let mut view = TestView::new(vec![
        Some(stack(0, "minecraft:stone", 16)),
        Some(stack(1, "minecraft:stone", 60)),
        None,
    ]);
    apply_conserving(&mut view, &click(0, 0, mode::SHIFT, None), &session, None);
    assert_eq!(view.slots[0].as_ref().map(|s| s.count), Some(12));
    assert_eq!(view.slots[1].as_ref().map(|s| s.count), Some(64));
    assert!(view.slots[2].is_none());
}

#[test]
fn shift_click_into_full_inventory_is_rejected() {
    let session = session(1, 4);
    let view = TestView::new(vec![
        Some(stack(0, "minecraft:stone", 16)),
        Some(stack(1, "minecraft:dirt", 1)),
        Some(stack(2, "minecraft:dirt", 1)),
    ]);
    assert_eq!(
        rejected(&view, &click(0, 0, mode::SHIFT, None), &session),
        RejectReason::NoSpace
    );
}

#[test]
fn double_click_gathers_matching_stacks_into_the_cursor() {
    let session = session(1, 4);
    let mut view = TestView::new(vec![
        Some(stack(0, "minecraft:stone", 10)),
        Some(stack(1, "minecraft:stone", 20)),
        Some(stack(2, "minecraft:dirt", 5)),
    ]);
    let carried = apply_conserving(&mut view, &click(0, 0, mode::DOUBLE, None), &session, None);
    assert_eq!(carried.as_ref().map(|s| s.count), Some(30));
    assert!(view.slots[0].is_none());
    assert!(view.slots[1].is_none());
    assert_eq!(view.slots[2].as_ref().map(|s| s.count), Some(5));
}

#[test]
fn double_click_respects_the_stack_limit() {
    let session = session(1, 4);
    let mut view = TestView::new(vec![
        Some(stack(0, "minecraft:stone", 50)),
        Some(stack(1, "minecraft:stone", 50)),
    ]);
    let carried = apply_conserving(&mut view, &click(0, 0, mode::DOUBLE, None), &session, None);
    assert_eq!(carried.as_ref().map(|s| s.count), Some(64));
    assert_eq!(view.total(), 36);
}

#[test]
fn stale_window_id_closes_and_never_moves_an_item() {
    let current = session(2, 4);
    let view = TestView::new(vec![Some(stack(0, "minecraft:stone", 10))]);
    let snapshot = view.slots.clone();
    assert_eq!(
        click(0, 0, mode::NORMAL, None).resolve(&view, &current),
        ClickOutcome::Closed
    );
    assert_eq!(view.slots, snapshot);
}

#[test]
fn stale_state_id_resyncs_then_applies() {
    let current = session(1, 9);
    let mut view = TestView::new(vec![Some(stack(0, "minecraft:stone", 10))]);
    let stale = click(0, 0, mode::NORMAL, None);
    assert_eq!(
        stale.resolve(&view, &current),
        ClickOutcome::Resync { new_state_id: 9 }
    );
    assert_eq!(view.total(), 10);

    // The client retries with the server's state id and the click applies.
    let retry = ClickWindow::new(1, current.state_id, 0, 0, mode::NORMAL, None);
    let carried = apply_conserving(&mut view, &retry, &current, None);
    assert_eq!(carried.as_ref().map(|s| s.count), Some(10));
    assert_eq!(view.total(), 0);
}

#[test]
fn locked_container_rejects_every_mode() {
    let session = session(1, 4);
    let mut view = TestView::new(vec![Some(stack(0, "minecraft:stone", 10)), None]);
    view.locked = true;
    for mode_id in [mode::NORMAL, mode::SHIFT, mode::DOUBLE] {
        assert_eq!(
            rejected(&view, &click(0, 0, mode_id, None), &session),
            RejectReason::ContainerLocked
        );
    }
}

#[test]
fn out_of_bounds_and_outside_clicks_are_rejected() {
    let session = session(1, 4);
    let view = TestView::new(vec![Some(stack(0, "minecraft:stone", 10))]);
    assert_eq!(
        rejected(&view, &click(9, 0, mode::NORMAL, None), &session),
        RejectReason::SlotOutOfBounds
    );
    assert_eq!(
        rejected(&view, &click(OUTSIDE_SLOT, 0, mode::NORMAL, None), &session),
        RejectReason::OutsideWindow
    );
}

#[test]
fn unsupported_modes_and_buttons_are_rejected() {
    let session = session(1, 4);
    let view = TestView::new(vec![Some(stack(0, "minecraft:stone", 10))]);
    assert_eq!(
        rejected(&view, &click(0, 0, mode::NUMBER_KEY, None), &session),
        RejectReason::UnsupportedMode(mode::NUMBER_KEY)
    );
    assert_eq!(
        rejected(&view, &click(0, 7, mode::NORMAL, None), &session),
        RejectReason::UnsupportedButton(7)
    );
}

#[test]
fn a_slot_that_refuses_the_item_is_rejected() {
    let session = session(1, 4);
    let mut view = TestView::new(vec![None]);
    view.deny = vec![0];
    let hand = stack(0, "minecraft:stone", 1);
    assert_eq!(
        rejected(&view, &click(0, 0, mode::NORMAL, Some(hand)), &session),
        RejectReason::NotAccepted
    );
}

#[test]
fn an_impossible_cursor_stack_is_rejected() {
    let session = session(1, 4);
    let view = TestView::new(vec![None]);
    let mut click = click(0, 0, mode::NORMAL, None);
    click.carried = Some(SlotStack {
        name: "minecraft:stone".to_string(),
        item_id: 1,
        count: 65,
        nbt: None,
    });
    assert_eq!(
        rejected(&view, &click, &session),
        RejectReason::InvalidCount
    );

    click.carried = Some(SlotStack {
        name: String::new(),
        item_id: 0,
        count: 1,
        nbt: None,
    });
    assert_eq!(rejected(&view, &click, &session), RejectReason::InvalidItem);
}

#[test]
fn resolving_never_mutates_the_backing_view() {
    let session = session(1, 4);
    let view = TestView::new(vec![Some(stack(0, "minecraft:stone", 10)), None]);
    let snapshot = view.slots.clone();
    for mode_id in [mode::NORMAL, mode::SHIFT, mode::DOUBLE] {
        let _ = click(0, 0, mode_id, None).resolve(&view, &session);
        assert_eq!(view.slots, snapshot);
    }
}

#[test]
fn a_full_destination_refuses_every_merge() {
    let session = session(1, 4);
    let mut view = TestView::new(vec![Some(stack(0, "minecraft:stone", 64)), None]);
    let hand = stack(0, "minecraft:stone", 4);
    // Both cursor-carrying modes have nowhere to put the stack: the slot is at
    // the 1.20.1 limit, so the click is refused instead of writing 68.
    assert_eq!(
        rejected(
            &view,
            &click(0, 0, mode::NORMAL, Some(hand.clone())),
            &session
        ),
        RejectReason::FullStack
    );
    assert_eq!(
        rejected(
            &view,
            &click(0, 1, mode::NORMAL, Some(hand.clone())),
            &session
        ),
        RejectReason::FullStack
    );
    // Shift-click with no compatible space and no empty slot.
    view.slots = vec![
        Some(stack(0, "minecraft:stone", 16)),
        Some(stack(1, "minecraft:stone", 64)),
        Some(stack(2, "minecraft:dirt", 1)),
    ];
    assert_eq!(
        rejected(&view, &click(0, 0, mode::SHIFT, None), &session),
        RejectReason::NoSpace
    );
}

#[test]
fn a_double_click_plan_applied_twice_moves_nothing_more() {
    let session = session(1, 4);
    let mut view = TestView::new(vec![
        Some(stack(0, "minecraft:stone", 10)),
        Some(stack(1, "minecraft:stone", 20)),
        Some(stack(2, "minecraft:stone", 40)),
    ]);
    let double = click(0, 0, mode::DOUBLE, None);
    let first = double.resolve(&view, &session);
    let carried = view.apply(&first);
    assert_eq!(carried.as_ref().map(|s| s.count), Some(64));
    assert_eq!(view.total(), 6);

    // The same packet arrives twice (client prediction, retry, or a hostile
    // duplicate): the second resolve must be a no-op.
    assert_eq!(
        double.resolve(&view, &session),
        ClickOutcome::Rejected(RejectReason::NothingToDo)
    );
    assert_eq!(view.total(), 6);

    // A retry that carries the cursor the client was just given also gathers
    // nothing: there is no room left in a full stack.
    let retry = click(0, 0, mode::DOUBLE, carried.clone());
    assert_eq!(
        retry.resolve(&view, &session),
        ClickOutcome::Rejected(RejectReason::NothingToDo)
    );
    assert_eq!(view.total(), 6);
}

#[test]
fn clicks_outside_the_window_are_refused_in_every_mode() {
    let session = session(1, 4);
    let view = TestView::new(vec![Some(stack(0, "minecraft:stone", 10))]);
    let hand = stack(0, "minecraft:stone", 5);
    for mode_id in [mode::NORMAL, mode::SHIFT, mode::DOUBLE] {
        for slot in [OUTSIDE_SLOT, -1, i16::MIN] {
            for carried in [None, Some(hand.clone())] {
                assert_eq!(
                    rejected(&view, &click(slot, 0, mode_id, carried), &session),
                    RejectReason::OutsideWindow,
                    "mode {mode_id} on slot {slot}"
                );
            }
        }
    }
    // Nothing was created and nothing was dropped.
    assert_eq!(view.total(), 10);
}

#[test]
fn out_of_range_slots_are_refused_in_every_mode() {
    let session = session(1, 4);
    let view = TestView::new(vec![Some(stack(0, "minecraft:stone", 10))]);
    for mode_id in [mode::NORMAL, mode::SHIFT, mode::DOUBLE] {
        for slot in [1, 2, 4_000, i16::MAX] {
            assert_eq!(
                rejected(&view, &click(slot, 0, mode_id, None), &session),
                RejectReason::SlotOutOfBounds,
                "mode {mode_id} on slot {slot}"
            );
        }
    }
}

#[test]
fn a_click_plan_matrix_never_mutates_the_backing_view() {
    let session = session(1, 4);
    let mut view = TestView::new(vec![
        Some(stack(0, "minecraft:stone", 30)),
        None,
        Some(stack(2, "minecraft:dirt", 2)),
    ]);
    view.deny = vec![1];
    let hand = stack(0, "minecraft:stone", 20);
    let snapshot = view.slots.clone();
    for mode_id in [mode::NORMAL, mode::SHIFT, mode::DOUBLE] {
        for slot in [0, 1, 2, 3, OUTSIDE_SLOT] {
            for carried in [None, Some(hand.clone())] {
                for button in [0, 1] {
                    let planned = click(slot, button, mode_id, carried.clone());
                    let outcome = planned.resolve(&view, &session);
                    assert_eq!(
                        view.slots, snapshot,
                        "mode {mode_id} slot {slot} button {button} -> {outcome:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_shift_click_never_merges_into_a_slot_that_refuses_the_item() {
    // Reproducer for the shift-click destination bug: slot 1 refuses this item,
    // so the stack must go to the empty slot 2 that accepts it instead.
    let session = session(1, 4);
    let mut view = TestView::new(vec![
        Some(stack(0, "minecraft:stone", 16)),
        Some(stack(1, "minecraft:stone", 60)),
        None,
    ]);
    view.deny = vec![1];
    let carried = apply_conserving(&mut view, &click(0, 0, mode::SHIFT, None), &session, None);
    assert!(carried.is_none());
    assert_eq!(
        view.slots[1].as_ref().map(|stack| stack.count),
        Some(60),
        "a slot that refuses the item must be untouched"
    );
    assert!(view.slots[0].is_none());
    assert_eq!(
        view.slots[2].as_ref().map(|stack| stack.count),
        Some(16),
        "the stack moves to the empty slot that accepts it"
    );
}

#[test]
fn a_shift_click_skips_an_empty_slot_that_refuses_the_item() {
    let session = session(1, 4);
    let mut view = TestView::new(vec![Some(stack(0, "minecraft:stone", 4)), None, None]);
    view.deny = vec![1];
    apply_conserving(&mut view, &click(0, 0, mode::SHIFT, None), &session, None);
    assert!(view.slots[1].is_none(), "the refused slot stays empty");
    assert_eq!(view.slots[2].as_ref().map(|stack| stack.count), Some(4));
}

#[test]
fn a_locked_container_refuses_a_shift_click_out_of_it() {
    let session = session(1, 4);
    let mut view = TestView::new(vec![Some(stack(0, "minecraft:stone", 4)), None]);
    view.locked = true;
    assert_eq!(
        rejected(&view, &click(0, 0, mode::SHIFT, None), &session),
        RejectReason::ContainerLocked
    );
}
