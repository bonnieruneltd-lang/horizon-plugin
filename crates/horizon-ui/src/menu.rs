//! Container window view model and its clientbound payloads.
//!
//! A [`MenuWindow`] is a snapshot: it copies the slot state it was built from
//! and never mutates the backing inventory. Slots carry the numeric 1.20.1 item
//! registry id because that, not the namespaced name, is what protocol 763
//! writes; the registry itself belongs to the world layer (I2) and is supplied
//! by the integrator when it builds the window.

use crate::chat::ChatLine;
use crate::click::ClickOutcome;
use crate::item::{identity_hash, ItemIdentity, ItemIds};
use crate::proto::{clientbound, PayloadWriter};
use horizon_blockentity::ItemStack;
use horizon_nbt::NbtTag;
use thiserror::Error;

/// `minecraft:menu` registry ids for 1.20.1 (`Inventory` page, wiki.vg).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuType {
    Generic9x1,
    Generic9x2,
    Generic9x3,
    Generic9x4,
    Generic9x5,
    Generic9x6,
    Generic3x3,
    Anvil,
    Beacon,
    BlastFurnace,
    BrewingStand,
    Crafting,
    Enchantment,
    Furnace,
    Grindstone,
    Hopper,
    Lectern,
    Loom,
    Merchant,
    ShulkerBox,
    Smithing,
    Smoker,
    Cartography,
    Stonecutter,
}

impl MenuType {
    pub fn id(self) -> i32 {
        match self {
            Self::Generic9x1 => 0,
            Self::Generic9x2 => 1,
            Self::Generic9x3 => 2,
            Self::Generic9x4 => 3,
            Self::Generic9x5 => 4,
            Self::Generic9x6 => 5,
            Self::Generic3x3 => 6,
            Self::Anvil => 7,
            Self::Beacon => 8,
            Self::BlastFurnace => 9,
            Self::BrewingStand => 10,
            Self::Crafting => 11,
            Self::Enchantment => 12,
            Self::Furnace => 13,
            Self::Grindstone => 14,
            Self::Hopper => 15,
            Self::Lectern => 16,
            Self::Loom => 17,
            Self::Merchant => 18,
            Self::ShulkerBox => 19,
            Self::Smithing => 20,
            Self::Smoker => 21,
            Self::Cartography => 22,
            Self::Stonecutter => 23,
        }
    }
}

/// One window slot. `count == 0` means empty.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuSlot {
    /// Index inside the window (0-based).
    pub slot: u16,
    /// Namespaced item id; empty for an empty slot.
    pub id: String,
    /// 1.20.1 item registry id (0 for air).
    pub item_id: i32,
    pub count: u8,
    pub damage: i32,
    pub custom_name: Option<String>,
    pub nbt: Option<NbtTag>,
    /// Identity hash over `id` + canonical NBT bytes.
    pub nbt_hash: String,
}

impl MenuSlot {
    pub fn empty(slot: u16) -> Self {
        Self {
            slot,
            id: String::new(),
            item_id: 0,
            count: 0,
            damage: 0,
            custom_name: None,
            nbt: None,
            nbt_hash: identity_hash("", None),
        }
    }

    pub fn from_stack(slot: u16, stack: &ItemStack, item_id: i32) -> Self {
        let empty = stack.count == 0;
        Self {
            slot,
            id: stack.id.clone(),
            item_id: if empty { 0 } else { item_id },
            count: stack.count,
            damage: stack.damage(),
            custom_name: stack.custom_name().map(str::to_string),
            nbt: stack.tag.clone(),
            nbt_hash: identity_hash(&stack.id, stack.tag.as_ref()),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn identity(&self) -> Option<ItemIdentity> {
        if self.is_empty() {
            return None;
        }
        Some(ItemIdentity {
            id: self.id.clone(),
            nbt: crate::item::canonical_nbt(self.nbt.as_ref()),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MenuWindow {
    pub window_id: i32,
    pub state_id: i32,
    pub title: ChatLine,
    pub slots: Vec<MenuSlot>,
}

/// Opaque server-facing wrapper that owns menu encoding and packet ids.
#[derive(Debug, Clone, PartialEq)]
pub struct ContainerWindow {
    window: MenuWindow,
    menu_type: MenuType,
}

/// One already-encoded play packet. The server only supplies the id and body
/// to its framing/queue layer; presentation packet ids stay owned here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerPacket {
    pub id: i32,
    pub body: Vec<u8>,
}

/// The next authoritative window snapshot and the UI packets to send.
#[derive(Debug, Clone, PartialEq)]
pub struct ContainerUpdate {
    pub window: ContainerWindow,
    pub packets: Vec<ContainerPacket>,
}

impl ContainerWindow {
    pub fn new(
        window_id: i32,
        state_id: i32,
        title: ChatLine,
        menu_type: MenuType,
        items: &[Option<ItemStack>],
        ids: &dyn ItemIds,
    ) -> Result<Self, MenuUpdateError> {
        for stack in items.iter().flatten() {
            if ids.id_of(&stack.id).is_none() {
                return Err(MenuUpdateError::UnknownItem(stack.id.clone()));
            }
        }
        Ok(Self {
            window: MenuWindow::from_items(window_id, state_id, title, items, |id| {
                ids.id_of(id).unwrap_or(0)
            }),
            menu_type,
        })
    }

    pub fn window_id(&self) -> i32 {
        self.window.window_id
    }

    pub fn state_id(&self) -> i32 {
        self.window.state_id
    }

    pub fn open_packet(&self) -> ContainerPacket {
        ContainerPacket {
            id: clientbound::OPEN_SCREEN,
            body: self.window.encode_open_screen(self.menu_type),
        }
    }

    pub fn contents_packet(&self) -> ContainerPacket {
        ContainerPacket {
            id: clientbound::SET_CONTAINER_CONTENT,
            body: self.window.encode_container_content(),
        }
    }

    pub fn apply_click(
        &self,
        outcome: &ClickOutcome,
        ids: &dyn ItemIds,
        cursor: Option<&ItemStack>,
    ) -> Result<ContainerUpdate, MenuUpdateError> {
        let update = self.window.apply(outcome, ids, cursor)?;
        let mut packets = Vec::with_capacity(
            usize::from(update.content.is_some())
                + update.slot_updates.len()
                + usize::from(update.cursor.is_some())
                + usize::from(update.close),
        );
        if let Some(body) = update.content {
            packets.push(ContainerPacket {
                id: clientbound::SET_CONTAINER_CONTENT,
                body,
            });
        }
        packets.extend(update.slot_updates.into_iter().map(|slot| ContainerPacket {
            id: clientbound::SET_CONTAINER_SLOT,
            body: slot.payload,
        }));
        if let Some(body) = update.cursor {
            packets.push(ContainerPacket {
                id: clientbound::SET_CONTAINER_SLOT,
                body,
            });
        }
        if update.close {
            packets.push(ContainerPacket {
                id: clientbound::CLOSE_CONTAINER,
                body: update.window.encode_close(),
            });
        }
        Ok(ContainerUpdate {
            window: Self {
                window: update.window,
                menu_type: self.menu_type,
            },
            packets,
        })
    }
}

impl MenuWindow {
    pub fn new(window_id: i32, state_id: i32, title: ChatLine, slots: Vec<MenuSlot>) -> Self {
        Self {
            window_id,
            state_id,
            title,
            slots,
        }
    }

    /// Builds a snapshot from a window's current items. `item_id` maps a
    /// namespaced id to its 1.20.1 numeric registry id.
    pub fn from_items(
        window_id: i32,
        state_id: i32,
        title: ChatLine,
        items: &[Option<ItemStack>],
        item_id: impl Fn(&str) -> i32,
    ) -> Self {
        let slots = items
            .iter()
            .enumerate()
            .map(|(index, stack)| match stack {
                Some(stack) => MenuSlot::from_stack(index as u16, stack, item_id(&stack.id)),
                None => MenuSlot::empty(index as u16),
            })
            .collect();
        Self::new(window_id, state_id, title, slots)
    }

    pub fn size(&self) -> usize {
        self.slots.len()
    }

    pub fn to_plain(&self) -> String {
        let mut out = format!(
            "window {} (state {}): \"{}\" — {} slots",
            self.window_id,
            self.state_id,
            self.title.plain,
            self.slots.len()
        );
        for slot in &self.slots {
            if slot.is_empty() {
                out.push_str(&format!("\n  slot {}: empty", slot.slot));
                continue;
            }
            out.push_str(&format!(
                "\n  slot {}: {} x{} damage={} name={} nbt={}",
                slot.slot,
                slot.id,
                slot.count,
                slot.damage,
                slot.custom_name.as_deref().unwrap_or("<none>"),
                slot.nbt_hash
            ));
        }
        out
    }

    /// Open Screen payload (`0x30`) for a generic 3-row container.
    pub fn encode_payload(&self) -> Vec<u8> {
        self.encode_open_screen(MenuType::Generic9x3)
    }

    /// Open Screen payload (`0x30`) for an explicit menu type.
    pub fn encode_open_screen(&self, menu_type: MenuType) -> Vec<u8> {
        let mut writer = PayloadWriter::with_capacity(self.title.json.len() + 12);
        writer.var_int(self.window_id);
        writer.var_int(menu_type.id());
        writer.chat(&self.title.json);
        writer.into_vec()
    }

    /// Set Container Content payload (`0x12`) with an empty carried item.
    ///
    /// Slots are written in vector order: build the window with one entry per
    /// container index (`from_items` does) so index and slot number agree.
    pub fn encode_container_content(&self) -> Vec<u8> {
        let mut writer = PayloadWriter::with_capacity(self.slots.len() * 12 + 16);
        writer.u8(window_byte(self.window_id));
        writer.var_int(self.state_id);
        writer.var_int(self.slots.len() as i32);
        for slot in &self.slots {
            writer.slot(slot.item_id, slot.count, slot.nbt.as_ref());
        }
        writer.slot(0, 0, None);
        writer.into_vec()
    }

    /// Set Container Slot payload (`0x14`) for one slot, or `None` when the
    /// index is out of range (never a panic).
    pub fn encode_slot(&self, index: usize) -> Option<Vec<u8>> {
        let slot = self.slots.get(index)?;
        let mut writer = PayloadWriter::with_capacity(16);
        writer.u8(window_byte(self.window_id));
        writer.var_int(self.state_id);
        writer.i16(slot.slot as i16);
        writer.slot(slot.item_id, slot.count, slot.nbt.as_ref());
        Some(writer.into_vec())
    }

    /// Set Container Property payload (`0x13`).
    pub fn encode_property(&self, property: i16, value: i16) -> Vec<u8> {
        let mut writer = PayloadWriter::with_capacity(5);
        writer.u8(window_byte(self.window_id));
        writer.i16(property);
        writer.i16(value);
        writer.into_vec()
    }

    /// Close Container payload (`0x11`).
    pub fn encode_close(&self) -> Vec<u8> {
        let mut writer = PayloadWriter::with_capacity(1);
        writer.u8(window_byte(self.window_id));
        writer.into_vec()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MenuUpdateError {
    #[error("no 1.20.1 registry id for item `{0}`")]
    UnknownItem(String),
    #[error("slot {slot} is outside the {size}-slot window")]
    SlotOutOfBounds { slot: u16, size: usize },
    #[error(
        "slot {slot} holds {current}, but the click plan was computed from {planned}; re-resolve it"
    )]
    SlotMismatch {
        slot: u16,
        current: String,
        planned: String,
    },
    #[error("stack count {0} cannot be sent in a slot")]
    InvalidCount(u8),
    #[error("click plan is for window {actual}, but window {expected} is open")]
    WindowMismatch { expected: i32, actual: i32 },
    #[error("click plan uses state {actual}, but the window is at state {expected}")]
    StateMismatch { expected: i32, actual: i32 },
}

/// One minimal slot update to send after a click.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuSlotUpdate {
    pub slot: u16,
    pub payload: Vec<u8>,
}

/// The next window snapshot plus what the client must be told.
///
/// `window` is authoritative: store it, send `payloads()` through the I1 frame
/// writer and nothing else. `Rejected` clicks produce an empty update.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuUpdate {
    pub window: MenuWindow,
    /// Full `Set Container Content` payload when the client must resync.
    pub content: Option<Vec<u8>>,
    pub slot_updates: Vec<MenuSlotUpdate>,
    /// `Set Container Slot` payload for the cursor (window -1, slot -1).
    pub cursor: Option<Vec<u8>>,
    pub close: bool,
}

impl MenuUpdate {
    /// Ordered payloads: full content first (resync), then minimal slot
    /// updates, then the cursor, then the close packet.
    pub fn payloads(&self) -> Vec<Vec<u8>> {
        let mut out = Vec::with_capacity(2 + self.slot_updates.len());
        if let Some(content) = &self.content {
            out.push(content.clone());
        }
        out.extend(
            self.slot_updates
                .iter()
                .map(|update| update.payload.clone()),
        );
        if let Some(cursor) = &self.cursor {
            out.push(cursor.clone());
        }
        if self.close {
            out.push(self.window.encode_close());
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.content.is_none()
            && self.slot_updates.is_empty()
            && self.cursor.is_none()
            && !self.close
    }
}

fn window_byte(window_id: i32) -> u8 {
    window_id.clamp(0, 255) as u8
}

impl MenuWindow {
    /// Applies a validated click plan and returns the next snapshot with the
    /// payloads that bring the client in line.
    ///
    /// A plan for another window or state is refused: applying a stale plan is
    /// how duplications happen, so the caller must re-resolve instead. The same
    /// goes for a plan whose `before` disagrees with the slot contents: it was
    /// computed against a different view, and applying it would silently drop
    /// the item the window (and the client) currently holds.
    /// `cursor` is the server's current carried stack and is used when the plan
    /// asks for a resync; an `Applied` plan supplies its own cursor.
    pub fn apply(
        &self,
        outcome: &ClickOutcome,
        ids: &dyn ItemIds,
        cursor: Option<&ItemStack>,
    ) -> Result<MenuUpdate, MenuUpdateError> {
        match outcome {
            ClickOutcome::Applied {
                window_id,
                state_id,
                changes,
                carried_after,
            } => {
                if *window_id != self.window_id {
                    return Err(MenuUpdateError::WindowMismatch {
                        expected: self.window_id,
                        actual: *window_id,
                    });
                }
                if *state_id != self.state_id {
                    return Err(MenuUpdateError::StateMismatch {
                        expected: self.state_id,
                        actual: *state_id,
                    });
                }
                let mut next = self.clone();
                next.state_id = state_id.saturating_add(1);
                for change in changes {
                    let index = change.slot as usize;
                    let Some(current) = next.slots.get(index) else {
                        return Err(MenuUpdateError::SlotOutOfBounds {
                            slot: change.slot,
                            size: next.slots.len(),
                        });
                    };
                    // The plan says which item it expects to move. If the slot
                    // holds something else the plan was computed against a
                    // different view, and applying it would overwrite (lose) the
                    // item the client currently sees. Refuse and re-resolve.
                    let current_identity = current.identity();
                    if current_identity != change.before {
                        return Err(MenuUpdateError::SlotMismatch {
                            slot: change.slot,
                            current: identity_label(current_identity.as_ref()),
                            planned: identity_label(change.before.as_ref()),
                        });
                    }
                    next.slots[index] = menu_slot(index, change.after.as_ref(), ids)?;
                }
                let mut slot_updates = Vec::with_capacity(changes.len());
                for change in changes {
                    let payload = next.encode_slot(change.slot as usize).ok_or(
                        MenuUpdateError::SlotOutOfBounds {
                            slot: change.slot,
                            size: next.slots.len(),
                        },
                    )?;
                    slot_updates.push(MenuSlotUpdate {
                        slot: change.slot,
                        payload,
                    });
                }
                let cursor = next.encode_cursor_payload(carried_after.as_ref(), ids)?;
                Ok(MenuUpdate {
                    window: next,
                    content: None,
                    slot_updates,
                    cursor: Some(cursor),
                    close: false,
                })
            }
            ClickOutcome::Resync { new_state_id } => {
                let mut next = self.clone();
                next.state_id = *new_state_id;
                Ok(MenuUpdate {
                    window: next.clone(),
                    content: Some(next.encode_container_content()),
                    slot_updates: Vec::new(),
                    cursor: Some(next.encode_cursor_payload(cursor, ids)?),
                    close: false,
                })
            }
            ClickOutcome::Closed => Ok(MenuUpdate {
                window: self.clone(),
                content: None,
                slot_updates: Vec::new(),
                cursor: None,
                close: true,
            }),
            ClickOutcome::Rejected(_) => Ok(MenuUpdate {
                window: self.clone(),
                content: None,
                slot_updates: Vec::new(),
                cursor: None,
                close: false,
            }),
        }
    }

    /// Set Container Slot payload for the cursor (`window -1`, `slot -1`).
    pub fn encode_cursor_payload(
        &self,
        cursor: Option<&ItemStack>,
        ids: &dyn ItemIds,
    ) -> Result<Vec<u8>, MenuUpdateError> {
        let mut writer = PayloadWriter::with_capacity(16);
        writer.i8(-1);
        writer.var_int(self.state_id);
        writer.i16(-1);
        match cursor {
            None => writer.slot(0, 0, None),
            Some(stack) => {
                let item_id = slot_item_id(stack, ids)?;
                writer.slot(item_id, stack.count, stack.tag.as_ref());
            }
        }
        Ok(writer.into_vec())
    }
}

fn menu_slot(
    index: usize,
    stack: Option<&ItemStack>,
    ids: &dyn ItemIds,
) -> Result<MenuSlot, MenuUpdateError> {
    match stack {
        None => Ok(MenuSlot::empty(index.min(u16::MAX as usize) as u16)),
        Some(stack) => {
            let item_id = slot_item_id(stack, ids)?;
            Ok(MenuSlot::from_stack(
                index.min(u16::MAX as usize) as u16,
                stack,
                item_id,
            ))
        }
    }
}

/// Human-readable slot content for a mismatch error: the item id plus whether
/// it carries NBT, or `<empty>`.
fn identity_label(identity: Option<&ItemIdentity>) -> String {
    match identity {
        None => "<empty>".to_string(),
        Some(identity) if identity.nbt.is_some() => format!("{} (with nbt)", identity.id),
        Some(identity) => identity.id.clone(),
    }
}

fn slot_item_id(stack: &ItemStack, ids: &dyn ItemIds) -> Result<i32, MenuUpdateError> {
    if stack.count == 0 || stack.count > 127 {
        return Err(MenuUpdateError::InvalidCount(stack.count));
    }
    ids.id_of(&stack.id)
        .ok_or_else(|| MenuUpdateError::UnknownItem(stack.id.clone()))
}
