//! Container window view model and its clientbound payloads.
//!
//! A [`MenuWindow`] is a snapshot: it copies the slot state it was built from
//! and never mutates the backing inventory. Slots carry the numeric 1.20.1 item
//! registry id because that, not the namespaced name, is what protocol 763
//! writes; the registry itself belongs to the world layer (I2) and is supplied
//! by the integrator when it builds the window.

use crate::chat::ChatLine;
use crate::item::{identity_hash, ItemIdentity};
use crate::proto::PayloadWriter;
use horizon_blockentity::ItemStack;
use horizon_nbt::NbtTag;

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

fn window_byte(window_id: i32) -> u8 {
    window_id.clamp(0, 255) as u8
}
