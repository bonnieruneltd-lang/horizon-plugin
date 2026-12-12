//! Item identity and the protocol-level slot representation.
//!
//! Identity is `namespaced id + canonical NBT bytes` and nothing else. Counts
//! and slot numbers never participate, and the *rendered* display name is never
//! compared directly: when a custom name is stored it lives inside the item NBT
//! (`tag.display.Name`), so it changes the canonical bytes and therefore the
//! identity, exactly as the client treats it.

use horizon_blockentity::ItemStack;
use horizon_nbt::{NamedTag, NbtTag};

/// Largest stack size the 1.20.1 client accepts in a container slot.
pub const MAX_STACK: u8 = 64;

/// Canonical NBT bytes for an optional compound tag. `None` (no tag) and an
/// empty compound are distinct, exactly as they are on disk.
pub fn canonical_nbt(tag: Option<&NbtTag>) -> Option<Vec<u8>> {
    tag.map(|tag| horizon_nbt::to_bytes(&NamedTag::root(tag.clone())))
}

/// Stable identity hash used by menu slots and terminal views. Equal hashes
/// mean interchangeable items; it is not a security primitive.
pub fn identity_hash(id: &str, tag: Option<&NbtTag>) -> String {
    hash_parts(id, canonical_nbt(tag).as_deref())
}

/// Identity hash for sources that already hold canonical NBT bytes as hex
/// (storage-network terminal entries).
pub fn identity_hash_hex(id: &str, nbt_hex: Option<&str>) -> String {
    hash_parts(id, nbt_hex.map(str::as_bytes))
}

fn hash_parts(id: &str, nbt: Option<&[u8]>) -> String {
    let mut bytes = Vec::with_capacity(id.len() + 1 + nbt.map_or(0, <[u8]>::len));
    bytes.extend_from_slice(id.as_bytes());
    bytes.push(0);
    if let Some(nbt) = nbt {
        bytes.extend_from_slice(nbt);
    }
    horizon_customitems::sha1_hex(&bytes)
}

/// Interchangeability key: item id plus canonical NBT bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemIdentity {
    pub id: String,
    pub nbt: Option<Vec<u8>>,
}

impl ItemIdentity {
    pub fn of_stack(stack: &ItemStack) -> Self {
        Self {
            id: stack.id.clone(),
            nbt: canonical_nbt(stack.tag.as_ref()),
        }
    }

    pub fn of_slot(slot: &SlotStack) -> Self {
        Self {
            id: slot.name.clone(),
            nbt: canonical_nbt(slot.nbt.as_ref()),
        }
    }
}

/// Resolves a 1.20.1 item registry id to a namespaced name. The registry lives
/// in the world layer (I2); the UI crate never owns it.
pub trait ItemNames {
    fn name_of(&self, item_id: i32) -> Option<&str>;
}

/// Resolves a namespaced item id to its 1.20.1 numeric registry id, for building
/// clientbound slot payloads. Same registry as [`ItemNames`].
pub trait ItemIds {
    fn id_of(&self, id: &str) -> Option<i32>;
}

/// An item as protocol 763 actually transmits it: numeric registry id, count
/// and optional NBT. `name` travels alongside for identity and plain text and
/// is never written to the wire.
#[derive(Debug, Clone, PartialEq)]
pub struct SlotStack {
    pub name: String,
    pub item_id: i32,
    pub count: u8,
    pub nbt: Option<NbtTag>,
}

impl SlotStack {
    pub fn from_stack(stack: &ItemStack, item_id: i32) -> Self {
        Self {
            name: stack.id.clone(),
            item_id,
            count: stack.count,
            nbt: stack.tag.clone(),
        }
    }

    pub fn to_stack(&self, slot: u8) -> ItemStack {
        let mut stack = ItemStack::new(slot, self.name.clone(), self.count.min(127));
        stack.tag = self.nbt.clone().filter(|tag| tag.as_compound().is_some());
        stack
    }

    pub fn identity(&self) -> ItemIdentity {
        ItemIdentity::of_slot(self)
    }

    pub fn damage(&self) -> i32 {
        self.nbt
            .as_ref()
            .and_then(|tag| tag.get_i32("Damage"))
            .unwrap_or(0)
    }

    pub fn custom_name(&self) -> Option<&str> {
        self.nbt
            .as_ref()
            .and_then(|tag| tag.get_compound("display"))
            .and_then(|display| display.get("Name"))
            .and_then(|name| match name {
                NbtTag::String(text) => Some(text.as_str()),
                _ => None,
            })
    }

    pub fn nbt_hash(&self) -> String {
        identity_hash(&self.name, self.nbt.as_ref())
    }
}
