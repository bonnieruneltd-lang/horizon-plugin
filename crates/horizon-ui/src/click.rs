//! Serverbound click decoding and the container-click resolver.
//!
//! The resolver is a pure function of the backing view: it reads slots through
//! [`ContainerView`], never mutates them, and returns the changes it *would*
//! apply. Stale windows close and stale state ids resync before any item can
//! move. Item identity is `id + canonical NBT`; counts and display names never
//! decide whether two stacks match.

use crate::item::{ItemIdentity, ItemNames, SlotStack, MAX_STACK};
use crate::proto::{PayloadReader, PayloadWriter, ProtoError};
use horizon_blockentity::ItemStack;
use thiserror::Error;

/// Inventory operation modes from protocol 763.
pub mod mode {
    pub const NORMAL: i32 = 0;
    pub const SHIFT: i32 = 1;
    pub const NUMBER_KEY: i32 = 2;
    pub const MIDDLE: i32 = 3;
    pub const DROP: i32 = 4;
    pub const DRAG: i32 = 5;
    pub const DOUBLE: i32 = 6;
}

/// Slot value the client sends for "clicked outside the window" in 1.20.1.
pub const OUTSIDE_SLOT: i16 = -999;

/// Upper bound on slots the resolver will scan, so a hostile view cannot make
/// one click allocate without limit.
pub const MAX_VIEW_SLOTS: usize = 4096;

/// The container as the server sees it. Implementations are read-only here.
pub trait ContainerView {
    fn size(&self) -> usize;
    fn slot(&self, index: usize) -> Option<&ItemStack>;
    fn accepts(&self, index: usize, stack: &ItemStack) -> bool;
    fn locked(&self) -> bool;
}

/// Server-side truth about the open window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowSession {
    pub window_id: i32,
    pub state_id: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RejectReason {
    #[error("clicking outside the window is not supported")]
    OutsideWindow,
    #[error("slot is outside the container")]
    SlotOutOfBounds,
    #[error("container is locked")]
    ContainerLocked,
    #[error("click mode {0} is not supported")]
    UnsupportedMode(i32),
    #[error("click button {0} is not supported for this mode")]
    UnsupportedButton(i8),
    #[error("slot does not accept this item")]
    NotAccepted,
    #[error("slot stack is already full")]
    FullStack,
    #[error("carried stack cannot merge with the slot item")]
    StackMismatch,
    #[error("nothing would move")]
    NothingToDo,
    #[error("no destination slot accepts the stack")]
    NoSpace,
    #[error("invalid stack count")]
    InvalidCount,
    #[error("carried stack has no item id")]
    InvalidItem,
}

/// One slot the resolver would change.
#[derive(Debug, Clone, PartialEq)]
pub struct SlotChange {
    pub slot: u16,
    pub before: Option<ItemIdentity>,
    pub after: Option<ItemStack>,
}

/// Result of a validated click. `Applied` describes the intended change; the
/// integrator applies it to its own inventory under its region lock.
#[derive(Debug, Clone, PartialEq)]
pub enum ClickOutcome {
    Applied {
        window_id: i32,
        state_id: i32,
        changes: Vec<SlotChange>,
        carried_after: Option<ItemStack>,
    },
    Resync {
        new_state_id: i32,
    },
    Closed,
    Rejected(RejectReason),
}

/// Serverbound Click Container (`0x0B`) for protocol 763.
#[derive(Debug, Clone, PartialEq)]
pub struct ClickWindow {
    pub window_id: i32,
    pub state_id: i32,
    pub slot: i16,
    pub button: i8,
    pub mode: i32,
    pub carried: Option<SlotStack>,
}

impl ClickWindow {
    pub fn new(
        window_id: i32,
        state_id: i32,
        slot: i16,
        button: i8,
        mode: i32,
        carried: Option<SlotStack>,
    ) -> Self {
        Self {
            window_id,
            state_id,
            slot,
            button,
            mode,
            carried,
        }
    }

    /// Click Container payload. The changed-slots array is sent empty: the
    /// state id is authoritative and the resolver rejects a mismatch.
    pub fn encode_payload(&self) -> Vec<u8> {
        let mut writer = PayloadWriter::with_capacity(32);
        writer.u8(self.window_id.clamp(0, 255) as u8);
        writer.var_int(self.state_id);
        writer.i16(self.slot);
        writer.i8(self.button);
        writer.var_int(self.mode);
        writer.var_int(0);
        match &self.carried {
            Some(stack) => writer.slot(stack.item_id, stack.count, stack.nbt.as_ref()),
            None => writer.slot(0, 0, None),
        }
        writer.into_vec()
    }

    /// Decodes a Click Container payload. `names` maps registry ids to
    /// namespaced ids; an unknown id is rejected rather than guessed.
    pub fn decode_payload(bytes: &[u8], names: &dyn ItemNames) -> Result<Self, ProtoError> {
        let mut reader = PayloadReader::new(bytes);
        let window_id = i32::from(reader.read_u8()?);
        let state_id = reader.read_var_int()?;
        let slot = reader.read_i16()?;
        let button = reader.read_i8()?;
        let mode = reader.read_var_int()?;
        let changed = reader.read_var_int()?;
        if !(0..=MAX_VIEW_SLOTS as i32).contains(&changed) {
            return Err(ProtoError::Truncated);
        }
        for _ in 0..changed {
            reader.read_i16()?;
            // Client-provided changed slots are decoded and bounded for wire
            // correctness, but never trusted as authoritative state.
            reader.read_slot(names)?;
        }
        let carried = reader.read_slot(names)?;
        reader.finish()?;
        Ok(Self {
            window_id,
            state_id,
            slot,
            button,
            mode,
            carried,
        })
    }
}

impl ClickWindow {
    /// Validates a click against the session and the backing view.
    pub fn resolve(&self, view: &dyn ContainerView, session: &WindowSession) -> ClickOutcome {
        if self.window_id != session.window_id {
            // A stale window id can be reused by the next player; never guess.
            return ClickOutcome::Closed;
        }
        if self.state_id != session.state_id {
            return ClickOutcome::Resync {
                new_state_id: session.state_id,
            };
        }
        if view.locked() {
            return ClickOutcome::Rejected(RejectReason::ContainerLocked);
        }
        // Slot validation comes before mode semantics: a click that names no
        // slot we own is refused the same way in every mode, whatever stack the
        // client claims to carry. "Outside the window" must never fall through
        // to a mode handler that could read it as a drop or as "nothing to do".
        if self.target_slot(view).is_none() {
            return ClickOutcome::Rejected(self.slot_rejection());
        }
        let carried = match carried_stack(self.carried.as_ref()) {
            Ok(carried) => carried,
            Err(reason) => return ClickOutcome::Rejected(reason),
        };
        match self.mode {
            mode::NORMAL => self.normal(view, carried),
            mode::SHIFT => self.shift(view, carried),
            mode::DOUBLE => self.double(view, carried),
            other => ClickOutcome::Rejected(RejectReason::UnsupportedMode(other)),
        }
    }

    fn normal(&self, view: &dyn ContainerView, carried: Option<ItemStack>) -> ClickOutcome {
        let Some(index) = self.target_slot(view) else {
            return ClickOutcome::Rejected(self.slot_rejection());
        };
        let current = view.slot(index).cloned();
        if let Some(stack) = &current {
            if stack.count == 0 || stack.count > 127 {
                return ClickOutcome::Rejected(RejectReason::InvalidCount);
            }
        }
        match self.button {
            0 => self.click_left(view, index, current, carried),
            1 => self.click_right(view, index, current, carried),
            other => ClickOutcome::Rejected(RejectReason::UnsupportedButton(other)),
        }
    }

    fn click_left(
        &self,
        view: &dyn ContainerView,
        index: usize,
        current: Option<ItemStack>,
        carried: Option<ItemStack>,
    ) -> ClickOutcome {
        match (current, carried) {
            (None, None) => ClickOutcome::Rejected(RejectReason::NothingToDo),
            (Some(stack), None) => {
                if stack.count == 0 {
                    return ClickOutcome::Rejected(RejectReason::NothingToDo);
                }
                self.applied(
                    vec![change(index, Some(ItemIdentity::of_stack(&stack)), None)],
                    Some(stack_at(&stack, 0)),
                )
            }
            (None, Some(hand)) => {
                let target = stack_at(&hand, index);
                if !view.accepts(index, &target) {
                    return ClickOutcome::Rejected(RejectReason::NotAccepted);
                }
                self.applied(vec![change(index, None, Some(target))], None)
            }
            (Some(slot_stack), Some(hand)) => {
                if ItemIdentity::of_stack(&slot_stack) == ItemIdentity::of_stack(&hand) {
                    let space = MAX_STACK.saturating_sub(slot_stack.count);
                    if space == 0 {
                        return ClickOutcome::Rejected(RejectReason::FullStack);
                    }
                    let moved = hand.count.min(space);
                    let mut merged = slot_stack.clone();
                    merged.count = slot_stack.count.saturating_add(moved);
                    merged.slot = slot_byte(index);
                    self.applied(
                        vec![change(
                            index,
                            Some(ItemIdentity::of_stack(&slot_stack)),
                            Some(merged),
                        )],
                        remainder(&hand, moved),
                    )
                } else {
                    let target = stack_at(&hand, index);
                    if !view.accepts(index, &target) {
                        return ClickOutcome::Rejected(RejectReason::NotAccepted);
                    }
                    self.applied(
                        vec![change(
                            index,
                            Some(ItemIdentity::of_stack(&slot_stack)),
                            Some(target),
                        )],
                        Some(stack_at(&slot_stack, 0)),
                    )
                }
            }
        }
    }

    fn click_right(
        &self,
        view: &dyn ContainerView,
        index: usize,
        current: Option<ItemStack>,
        carried: Option<ItemStack>,
    ) -> ClickOutcome {
        match (current, carried) {
            (None, None) => ClickOutcome::Rejected(RejectReason::NothingToDo),
            (Some(stack), None) => {
                if stack.count == 0 {
                    return ClickOutcome::Rejected(RejectReason::NothingToDo);
                }
                let picked = stack.count.div_ceil(2);
                let left = stack.count - picked;
                let after = if left == 0 {
                    None
                } else {
                    let mut kept = stack.clone();
                    kept.count = left;
                    kept.slot = slot_byte(index);
                    Some(kept)
                };
                let mut hand = stack_at(&stack, 0);
                hand.count = picked;
                self.applied(
                    vec![change(index, Some(ItemIdentity::of_stack(&stack)), after)],
                    Some(hand),
                )
            }
            (None, Some(hand)) => {
                let mut single = stack_at(&hand, index);
                single.count = 1;
                if !view.accepts(index, &single) {
                    return ClickOutcome::Rejected(RejectReason::NotAccepted);
                }
                self.applied(vec![change(index, None, Some(single))], remainder(&hand, 1))
            }
            (Some(slot_stack), Some(hand)) => {
                if ItemIdentity::of_stack(&slot_stack) != ItemIdentity::of_stack(&hand) {
                    return ClickOutcome::Rejected(RejectReason::StackMismatch);
                }
                if slot_stack.count >= MAX_STACK {
                    return ClickOutcome::Rejected(RejectReason::FullStack);
                }
                let mut merged = slot_stack.clone();
                merged.count = slot_stack.count.saturating_add(1);
                merged.slot = slot_byte(index);
                self.applied(
                    vec![change(
                        index,
                        Some(ItemIdentity::of_stack(&slot_stack)),
                        Some(merged),
                    )],
                    remainder(&hand, 1),
                )
            }
        }
    }
}

impl ClickWindow {
    fn target_slot(&self, view: &dyn ContainerView) -> Option<usize> {
        if self.slot < 0 {
            return None;
        }
        let index = self.slot as usize;
        let size = view.size().min(MAX_VIEW_SLOTS);
        (index < size).then_some(index)
    }

    fn slot_rejection(&self) -> RejectReason {
        if self.slot < 0 {
            RejectReason::OutsideWindow
        } else {
            RejectReason::SlotOutOfBounds
        }
    }

    fn applied(&self, changes: Vec<SlotChange>, carried_after: Option<ItemStack>) -> ClickOutcome {
        ClickOutcome::Applied {
            window_id: self.window_id,
            state_id: self.state_id,
            changes,
            carried_after,
        }
    }

    /// Shift click: move the stack within the view, preferring a compatible
    /// stack and then the first empty slot that accepts it.
    fn shift(&self, view: &dyn ContainerView, carried: Option<ItemStack>) -> ClickOutcome {
        if carried.is_some() {
            return ClickOutcome::Rejected(RejectReason::NothingToDo);
        }
        let Some(index) = self.target_slot(view) else {
            return ClickOutcome::Rejected(self.slot_rejection());
        };
        let Some(current) = view.slot(index).cloned() else {
            return ClickOutcome::Rejected(RejectReason::NothingToDo);
        };
        if current.count == 0 || current.count > 127 {
            return ClickOutcome::Rejected(RejectReason::InvalidCount);
        }
        let size = view.size().min(MAX_VIEW_SLOTS);
        let identity = ItemIdentity::of_stack(&current);

        for target in 0..size {
            if target == index {
                continue;
            }
            let Some(other) = view.slot(target) else {
                continue;
            };
            if other.count == 0 || other.count > 127 {
                continue;
            }
            if ItemIdentity::of_stack(other) != identity {
                continue;
            }
            let space = MAX_STACK.saturating_sub(other.count);
            if space == 0 {
                continue;
            }
            let moved = current.count.min(space);
            let mut destination = other.clone();
            destination.count = other.count.saturating_add(moved);
            destination.slot = slot_byte(target);
            // Merging is still a deposit into the destination slot: a slot that
            // refuses the item must not be used, or a shift-click would write
            // where the backing inventory never accepted it (item loss).
            if !view.accepts(target, &destination) {
                continue;
            }
            // `remainder` models the carried cursor and therefore stores its
            // stack at slot 0. Here this is the source slot's partial remainder;
            // preserve its actual slot so the integrator does not overwrite a
            // different item at slot 0 while applying the plan.
            let source_after = remainder_at(&current, moved, index);
            return self.applied(
                vec![
                    change(index, Some(ItemIdentity::of_stack(&current)), source_after),
                    change(
                        target,
                        Some(ItemIdentity::of_stack(other)),
                        Some(destination),
                    ),
                ],
                None,
            );
        }

        for target in 0..size {
            if target == index {
                continue;
            }
            if view.slot(target).is_some_and(|stack| stack.count > 0) {
                continue;
            }
            let destination = stack_at(&current, target);
            if !view.accepts(target, &destination) {
                continue;
            }
            return self.applied(
                vec![
                    change(index, Some(ItemIdentity::of_stack(&current)), None),
                    change(target, None, Some(destination)),
                ],
                None,
            );
        }

        ClickOutcome::Rejected(RejectReason::NoSpace)
    }
}

impl ClickWindow {
    /// Double click: gather matching stacks (clicked slot first) into the
    /// carried stack, never above a full stack.
    fn double(&self, view: &dyn ContainerView, carried: Option<ItemStack>) -> ClickOutcome {
        let Some(index) = self.target_slot(view) else {
            return ClickOutcome::Rejected(self.slot_rejection());
        };
        let clicked = view
            .slot(index)
            .cloned()
            .filter(|stack| stack.count > 0 && stack.count <= 127);
        let target = match carried.as_ref() {
            Some(hand) => ItemIdentity::of_stack(hand),
            None => match clicked.as_ref() {
                Some(stack) => ItemIdentity::of_stack(stack),
                None => return ClickOutcome::Rejected(RejectReason::NothingToDo),
            },
        };
        let mut total = carried.as_ref().map_or(0, |hand| hand.count);
        let mut name = carried
            .as_ref()
            .map(|hand| hand.id.clone())
            .or_else(|| clicked.as_ref().map(|stack| stack.id.clone()))
            .unwrap_or_default();
        let mut changes: Vec<SlotChange> = Vec::with_capacity(4);
        let size = view.size().min(MAX_VIEW_SLOTS);
        let mut order: Vec<usize> = Vec::with_capacity(size.min(MAX_STACK as usize) + 1);
        order.push(index);
        order.extend((0..size).filter(|slot| *slot != index));

        for slot_index in order {
            if total >= MAX_STACK {
                break;
            }
            let Some(stack) = view.slot(slot_index).cloned() else {
                continue;
            };
            if stack.count == 0 || stack.count > 127 {
                continue;
            }
            if ItemIdentity::of_stack(&stack) != target {
                continue;
            }
            let take = stack.count.min(MAX_STACK - total);
            if take == 0 {
                continue;
            }
            if name.is_empty() {
                name = stack.id.clone();
            }
            total = total.saturating_add(take);
            let after = remainder(&stack, take);
            changes.push(change(
                slot_index,
                Some(ItemIdentity::of_stack(&stack)),
                after,
            ));
        }

        if changes.is_empty() || total == 0 {
            return ClickOutcome::Rejected(RejectReason::NothingToDo);
        }
        let mut hand = match carried {
            Some(carried) => carried,
            None => ItemStack::new(0, name.clone(), 0),
        };
        if hand.id.is_empty() {
            hand.id = name;
        }
        hand.count = total;
        hand.slot = 0;
        self.applied(changes, Some(hand))
    }
}

fn carried_stack(slot: Option<&SlotStack>) -> Result<Option<ItemStack>, RejectReason> {
    let Some(slot) = slot else {
        return Ok(None);
    };
    // The cursor can never hold more than one full stack in a 1.20.1 window.
    if slot.count == 0 || slot.count > MAX_STACK {
        return Err(RejectReason::InvalidCount);
    }
    if slot.name.is_empty() || slot.item_id == 0 {
        return Err(RejectReason::InvalidItem);
    }
    Ok(Some(slot.to_stack(0)))
}

fn change(slot: usize, before: Option<ItemIdentity>, after: Option<ItemStack>) -> SlotChange {
    SlotChange {
        slot: slot.min(u16::MAX as usize) as u16,
        before,
        after,
    }
}

fn stack_at(stack: &ItemStack, slot: usize) -> ItemStack {
    let mut out = stack.clone();
    out.slot = slot_byte(slot);
    out
}

fn slot_byte(slot: usize) -> u8 {
    slot.min(u8::MAX as usize) as u8
}

/// What is left on the cursor after moving `moved` out of `hand`.
fn remainder(hand: &ItemStack, moved: u8) -> Option<ItemStack> {
    let left = hand.count.saturating_sub(moved);
    if left == 0 {
        return None;
    }
    let mut out = stack_at(hand, 0);
    out.count = left;
    Some(out)
}

fn remainder_at(stack: &ItemStack, moved: u8, slot: usize) -> Option<ItemStack> {
    let left = stack.count.saturating_sub(moved);
    if left == 0 {
        return None;
    }
    let mut out = stack_at(stack, slot);
    out.count = left;
    Some(out)
}
