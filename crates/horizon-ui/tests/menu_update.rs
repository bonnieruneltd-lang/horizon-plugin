//! Window update path: a validated click plan becomes a new snapshot plus the
//! smallest set of payloads that brings the client in line.

mod common;

use common::*;
use horizon_blockentity::ItemStack;
use horizon_ui::{
    mode, ChatLine, ClickOutcome, ClickWindow, ItemIds, MenuSlot, MenuSlotUpdate, MenuUpdateError,
    MenuWindow, RejectReason, SlotChange, WindowSession,
};

struct Ids;

impl ItemIds for Ids {
    fn id_of(&self, id: &str) -> Option<i32> {
        match id {
            "minecraft:stone" => Some(1),
            "minecraft:dirt" => Some(9),
            _ => None,
        }
    }
}

fn window(state_id: i32, slots: Vec<Option<ItemStack>>) -> MenuWindow {
    let slots = slots
        .into_iter()
        .enumerate()
        .map(|(index, stack)| match stack {
            Some(stack) => MenuSlot::from_stack(index as u16, &stack, 1),
            None => MenuSlot::empty(index as u16),
        })
        .collect();
    MenuWindow::new(1, state_id, ChatLine::text("Chest"), slots)
}

fn view(slots: Vec<Option<ItemStack>>) -> TestView {
    TestView::new(slots)
}

fn session() -> WindowSession {
    WindowSession {
        window_id: 1,
        state_id: 4,
    }
}

fn pick_up(slot: i16) -> ClickWindow {
    ClickWindow::new(1, 4, slot, 0, mode::NORMAL, None)
}

fn total(window: &MenuWindow, cursor: Option<&ItemStack>) -> u32 {
    window
        .slots
        .iter()
        .map(|slot| u32::from(slot.count))
        .sum::<u32>()
        + cursor.map_or(0, |stack| u32::from(stack.count))
}

#[test]
fn applied_click_sends_one_slot_update_and_the_new_cursor() {
    let source = window(4, vec![Some(stack(0, "minecraft:stone", 10)), None]);
    let mut backing = view(source.slots.iter().map(|_| None).collect());
    backing.slots[0] = Some(stack(0, "minecraft:stone", 10));
    let outcome = pick_up(0).resolve(&backing, &session());
    let ClickOutcome::Applied {
        carried_after: Some(carried),
        ..
    } = &outcome
    else {
        panic!("expected applied pick-up, got {outcome:?}");
    };
    assert_eq!(carried.count, 10);

    let update = source.apply(&outcome, &Ids, None).expect("update");
    assert_eq!(update.window.state_id, 5);
    assert!(update.window.slots[0].is_empty());
    assert!(update.content.is_none());
    assert!(!update.close);
    assert_eq!(update.slot_updates.len(), 1);
    assert_eq!(
        update.slot_updates[0],
        MenuSlotUpdate {
            slot: 0,
            payload: window(5, vec![None, None]).encode_slot(0).expect("slot"),
        }
    );

    let expected_cursor = window(5, vec![None, None])
        .encode_cursor_payload(Some(carried), &Ids)
        .expect("cursor");
    assert_eq!(update.cursor.as_deref(), Some(expected_cursor.as_slice()));
    assert_eq!(update.payloads().len(), 2);
    assert_eq!(update.payloads()[0], update.slot_updates[0].payload);
    assert_eq!(total(&update.window, Some(carried)), total(&source, None));
    // The snapshot the update was derived from is untouched.
    assert!(source.slots[0].count == 10);
    assert_eq!(source.state_id, 4);
}

#[test]
fn placing_items_updates_the_slot_and_empties_the_cursor() {
    let source = window(4, vec![None, None]);
    let mut backing = view(vec![None, None]);
    let hand = stack(0, "minecraft:stone", 5);
    let mut click = ClickWindow::new(1, 4, 0, 0, mode::NORMAL, None);
    click.carried = Some(horizon_ui::SlotStack {
        name: hand.id.clone(),
        item_id: 1,
        count: hand.count,
        nbt: None,
    });
    // Drive the resolver through the real view so the plan is not hand-written.
    backing.slots[0] = None;
    let outcome = click.resolve(&backing, &session());
    assert!(matches!(outcome, ClickOutcome::Applied { .. }));

    let update = source.apply(&outcome, &Ids, None).expect("update");
    assert_eq!(update.window.slots[0].count, 5);
    assert_eq!(update.window.slots[0].id, "minecraft:stone");
    let empty_cursor = window(5, vec![None])
        .encode_cursor_payload(None, &Ids)
        .expect("cursor");
    assert_eq!(update.cursor.as_deref(), Some(empty_cursor.as_slice()));
    assert_eq!(update.payloads().len(), 2);
    assert_eq!(total(&update.window, None), total(&source, Some(&hand)));
}

#[test]
fn resync_sends_full_content_with_the_new_state_id() {
    let source = window(4, vec![Some(stack(0, "minecraft:stone", 64)), None]);
    let update = source
        .apply(&ClickOutcome::Resync { new_state_id: 9 }, &Ids, None)
        .expect("update");
    assert_eq!(update.window.state_id, 9);
    assert_eq!(
        update.content.as_deref(),
        Some(fixture("container_content_resync").as_slice())
    );
    assert!(update.slot_updates.is_empty());
    assert_eq!(update.payloads().len(), 2);
    assert_eq!(update.payloads()[0], update.content.clone().unwrap());
}

#[test]
fn closed_click_sends_close_and_rejected_sends_nothing() {
    let source = window(4, vec![None]);
    let closed = source
        .apply(&ClickOutcome::Closed, &Ids, None)
        .expect("close");
    assert!(closed.close);
    assert!(!closed.is_empty());
    assert_eq!(closed.payloads(), vec![source.encode_close()]);

    let rejected = source
        .apply(
            &ClickOutcome::Rejected(RejectReason::ContainerLocked),
            &Ids,
            None,
        )
        .expect("rejected");
    assert!(rejected.is_empty());
    assert!(rejected.payloads().is_empty());
    assert_eq!(rejected.window, source);
}

#[test]
fn a_stale_plan_cannot_be_applied() {
    let source = window(5, vec![None]);
    let stale_state = ClickOutcome::Applied {
        window_id: 1,
        state_id: 4,
        changes: Vec::new(),
        carried_after: None,
    };
    assert_eq!(
        source.apply(&stale_state, &Ids, None).unwrap_err(),
        MenuUpdateError::StateMismatch {
            expected: 5,
            actual: 4
        }
    );

    let stale_window = ClickOutcome::Applied {
        window_id: 2,
        state_id: 5,
        changes: Vec::new(),
        carried_after: None,
    };
    assert_eq!(
        source.apply(&stale_window, &Ids, None).unwrap_err(),
        MenuUpdateError::WindowMismatch {
            expected: 1,
            actual: 2
        }
    );
}

#[test]
fn slot_changes_are_validated_against_the_window() {
    let source = window(4, vec![None, None]);
    let out_of_bounds = ClickOutcome::Applied {
        window_id: 1,
        state_id: 4,
        changes: vec![SlotChange {
            slot: 5,
            before: None,
            after: None,
        }],
        carried_after: None,
    };
    assert_eq!(
        source.apply(&out_of_bounds, &Ids, None).unwrap_err(),
        MenuUpdateError::SlotOutOfBounds { slot: 5, size: 2 }
    );

    let unknown_item = ClickOutcome::Applied {
        window_id: 1,
        state_id: 4,
        changes: vec![SlotChange {
            slot: 0,
            before: None,
            after: Some(stack(0, "minecraft:unknown", 1)),
        }],
        carried_after: None,
    };
    assert_eq!(
        source.apply(&unknown_item, &Ids, None).unwrap_err(),
        MenuUpdateError::UnknownItem("minecraft:unknown".to_string())
    );

    let impossible = ClickOutcome::Applied {
        window_id: 1,
        state_id: 4,
        changes: vec![SlotChange {
            slot: 0,
            before: None,
            after: Some(stack(0, "minecraft:stone", 0)),
        }],
        carried_after: None,
    };
    assert_eq!(
        source.apply(&impossible, &Ids, None).unwrap_err(),
        MenuUpdateError::InvalidCount(0)
    );
}

#[test]
fn cursor_payload_matches_fixture_and_sets_the_dash_one_header() {
    let source = window(4, vec![None]);
    let cursor = stack(0, "minecraft:stone", 5);
    let payload = source
        .encode_cursor_payload(Some(&cursor), &Ids)
        .expect("cursor");
    assert_eq!(
        encode_hex(&payload),
        encode_hex(&fixture("container_cursor"))
    );
    assert_eq!(payload[0], 0xFF);
    assert_eq!(&payload[2..4], &[0xFF, 0xFF]);

    let empty = source
        .encode_cursor_payload(None, &Ids)
        .expect("empty cursor");
    assert_eq!(empty, vec![0xFF, 0x04, 0xFF, 0xFF, 0x00]);

    let unknown = source
        .encode_cursor_payload(Some(&stack(0, "minecraft:unknown", 1)), &Ids)
        .unwrap_err();
    assert_eq!(
        unknown,
        MenuUpdateError::UnknownItem("minecraft:unknown".to_string())
    );
}
