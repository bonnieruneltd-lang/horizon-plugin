//! Persistent player item storage used by shop grants and the player session.
//!
//! The model keeps vanilla's NBT slot IDs so armor, offhand, and future slot
//! values survive a load/save round trip. Shop grants only target the 36
//! ordinary inventory slots (0-35); equipment is never silently overwritten.

use horizon_blockentity::ItemStack;
use horizon_nbt::{from_bytes, to_bytes, NamedTag, NbtTag};
use horizon_persistence::{PlayerPayload, PlayerPayloadKind, PlayerStore, MAX_PLAYER_FILE_BYTES};
use std::collections::BTreeMap;
use thiserror::Error;

const SCHEMA_VERSION: i32 = 1;
const PLAYER_SLOT_COUNT: usize = 36;
const STACK_LIMIT: u8 = 64;

/// A player's persisted item stacks, indexed by vanilla player NBT slot ID.
///
/// The map is private so invalid counts and duplicate slot assignments cannot
/// enter through the public API. Unknown slot IDs are preserved, but grants
/// only use slots `0..36`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlayerInventory {
    items: BTreeMap<u8, ItemStack>,
}

#[derive(Debug, Error)]
pub enum PlayerInventoryError {
    #[error("player inventory payload is larger than the 16 MiB limit")]
    PayloadTooLarge,
    #[error("player inventory NBT is invalid: {0}")]
    Nbt(#[from] horizon_nbt::NbtError),
    #[error("player inventory item is invalid: {0}")]
    Item(#[from] horizon_blockentity::BeError),
    #[error("player inventory root must be a compound")]
    WrongRoot,
    #[error("player inventory has no schema version")]
    MissingSchemaVersion,
    #[error("player inventory schema version {0} is unsupported")]
    UnsupportedSchema(i32),
    #[error("player inventory has no item list")]
    MissingItems,
    #[error("player inventory item list has {0} entries; at most 256 are valid")]
    TooManyItems(usize),
    #[error("player inventory contains duplicate slot {0}")]
    DuplicateSlot(u8),
    #[error("player inventory item identifier {0:?} is invalid")]
    InvalidItemId(String),
    #[error("player inventory contains stack count {0}; expected 1..=64")]
    InvalidStackCount(u8),
    #[error("player record is not an inventory payload")]
    WrongPayloadKind,
    #[error("player persistence failed: {0}")]
    Persistence(String),
    #[error("player inventory is full; no items were inserted")]
    Full,
}

impl PlayerInventory {
    /// Returns an empty inventory.
    pub fn new() -> Self {
        Self::default()
    }

    /// Loads an existing player inventory, or returns an empty one for a new
    /// player. PlayerStore errors (including interrupted-write markers) remain
    /// errors and must be handled before a shop grant is attempted.
    pub fn load(store: &PlayerStore, player_uuid: [u8; 16]) -> Result<Self, PlayerInventoryError> {
        let Some(payload) = store
            .load_payload(player_uuid)
            .map_err(|error| PlayerInventoryError::Persistence(error.to_string()))?
        else {
            return Ok(Self::new());
        };
        if payload.kind != PlayerPayloadKind::Inventory {
            return Err(PlayerInventoryError::WrongPayloadKind);
        }
        Self::from_bytes(&payload.bytes)
    }

    /// Persists the current inventory under its UUID-derived player record.
    pub fn save(
        &self,
        store: &PlayerStore,
        player_uuid: [u8; 16],
    ) -> Result<(), PlayerInventoryError> {
        let payload =
            PlayerPayload::new(player_uuid, PlayerPayloadKind::Inventory, self.to_bytes()?);
        store
            .save_payload(&payload)
            .map(|_| ())
            .map_err(|error| PlayerInventoryError::Persistence(error.to_string()))
    }

    /// Atomically applies and persists a grant before changing this in-memory
    /// inventory. Callers can acknowledge local success only after this returns.
    pub fn grant_and_save(
        &mut self,
        store: &PlayerStore,
        player_uuid: [u8; 16],
        stacks: &[ItemStack],
    ) -> Result<(), PlayerInventoryError> {
        let mut candidate = self.clone();
        candidate.insert_batch(stacks)?;
        candidate.save(store, player_uuid)?;
        *self = candidate;
        Ok(())
    }

    /// Returns the stack stored at a vanilla player NBT slot ID.
    pub fn get(&self, slot: u8) -> Option<&ItemStack> {
        self.items.get(&slot)
    }

    /// Returns all non-empty item stacks in deterministic slot order.
    pub fn items(&self) -> impl Iterator<Item = &ItemStack> {
        self.items.values()
    }

    /// Inserts all provided stacks or leaves the inventory unchanged.
    ///
    /// Existing stacks merge only when ID, item NBT, and unknown extra fields
    /// all match. New stacks are split at the vanilla stack limit. Only ordinary
    /// inventory slots (0-35) are candidates; armor and offhand are preserved.
    pub fn insert_batch(&mut self, stacks: &[ItemStack]) -> Result<(), PlayerInventoryError> {
        for stack in stacks {
            validate_item_id(&stack.id)?;
            if stack.count == 0 {
                return Err(PlayerInventoryError::InvalidStackCount(stack.count));
            }
        }

        let mut candidate = self.items.clone();
        for stack in stacks {
            insert_one(&mut candidate, stack)?;
        }
        self.items = candidate;
        Ok(())
    }

    /// Encodes a versioned, deterministic NBT inventory payload.
    pub fn to_bytes(&self) -> Result<Vec<u8>, PlayerInventoryError> {
        let items = self
            .items
            .values()
            .map(ItemStack::to_nbt)
            .collect::<Vec<_>>();
        let root = NamedTag::root(NbtTag::compound([
            ("SchemaVersion", NbtTag::Int(SCHEMA_VERSION)),
            ("Items", NbtTag::List(items)),
        ]));
        let bytes = to_bytes(&root);
        if exceeds_file_limit(bytes.len()) {
            return Err(PlayerInventoryError::PayloadTooLarge);
        }
        Ok(bytes)
    }

    /// Decodes a bounded inventory payload and validates every item and slot.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, PlayerInventoryError> {
        if exceeds_file_limit(bytes.len()) {
            return Err(PlayerInventoryError::PayloadTooLarge);
        }
        let named = from_bytes(bytes)?;
        let root = named
            .tag
            .as_compound()
            .ok_or(PlayerInventoryError::WrongRoot)?;
        let schema = root
            .get("SchemaVersion")
            .and_then(|tag| match tag {
                NbtTag::Int(value) => Some(*value),
                _ => None,
            })
            .ok_or(PlayerInventoryError::MissingSchemaVersion)?;
        if schema != SCHEMA_VERSION {
            return Err(PlayerInventoryError::UnsupportedSchema(schema));
        }
        let items = root
            .get("Items")
            .and_then(|tag| match tag {
                NbtTag::List(items) => Some(items.as_slice()),
                _ => None,
            })
            .ok_or(PlayerInventoryError::MissingItems)?;
        if items.len() > 256 {
            return Err(PlayerInventoryError::TooManyItems(items.len()));
        }

        let mut inventory = Self::new();
        for encoded in items {
            let stack = ItemStack::from_nbt(encoded)?;
            validate_item_id(&stack.id)?;
            if stack.count == 0 || stack.count > STACK_LIMIT {
                return Err(PlayerInventoryError::InvalidStackCount(stack.count));
            }
            if inventory.items.insert(stack.slot, stack.clone()).is_some() {
                return Err(PlayerInventoryError::DuplicateSlot(stack.slot));
            }
        }
        Ok(inventory)
    }
}

fn exceeds_file_limit(length: usize) -> bool {
    u64::try_from(length).map_or(true, |length| length > MAX_PLAYER_FILE_BYTES)
}

fn insert_one(
    items: &mut BTreeMap<u8, ItemStack>,
    incoming: &ItemStack,
) -> Result<(), PlayerInventoryError> {
    let mut remaining = u16::from(incoming.count);

    for slot in 0..PLAYER_SLOT_COUNT as u8 {
        let Some(existing) = items.get_mut(&slot) else {
            continue;
        };
        if !same_item(existing, incoming) || existing.count >= STACK_LIMIT {
            continue;
        }
        let available = u16::from(STACK_LIMIT - existing.count);
        let moved = remaining.min(available);
        existing.count += moved as u8;
        remaining -= moved;
        if remaining == 0 {
            return Ok(());
        }
    }

    for slot in 0..PLAYER_SLOT_COUNT as u8 {
        if items.contains_key(&slot) {
            continue;
        }
        let moved = remaining.min(u16::from(STACK_LIMIT)) as u8;
        let mut placed = incoming.clone();
        placed.slot = slot;
        placed.count = moved;
        items.insert(slot, placed);
        remaining -= u16::from(moved);
        if remaining == 0 {
            return Ok(());
        }
    }

    Err(PlayerInventoryError::Full)
}

fn same_item(left: &ItemStack, right: &ItemStack) -> bool {
    left.id == right.id && left.tag == right.tag && left.extra == right.extra
}

fn validate_item_id(id: &str) -> Result<(), PlayerInventoryError> {
    let valid = id.split_once(':').is_some_and(|(namespace, path)| {
        !namespace.is_empty()
            && !path.is_empty()
            && namespace.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_.-".contains(&byte)
            })
            && path.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_./-".contains(&byte)
            })
            && !path.contains(':')
    });
    if valid {
        Ok(())
    } else {
        Err(PlayerInventoryError::InvalidItemId(id.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_nbt::NbtTag;
    use tempfile::tempdir;

    fn stack(slot: u8, id: &str, count: u8) -> ItemStack {
        ItemStack::new(slot, id, count)
    }

    #[test]
    fn insertion_merges_matching_stacks_and_splits_at_the_stack_limit() {
        let mut inventory = PlayerInventory::new();
        inventory
            .insert_batch(&[stack(0, "minecraft:diamond", 60)])
            .expect("first grant");
        inventory
            .insert_batch(&[stack(0, "minecraft:diamond", 10)])
            .expect("second grant");

        assert_eq!(inventory.get(0).expect("first slot").count, 64);
        assert_eq!(inventory.get(1).expect("second slot").count, 6);
    }

    #[test]
    fn a_full_inventory_rejects_the_whole_batch_without_mutation() {
        let mut inventory = PlayerInventory::new();
        let full = (0..PLAYER_SLOT_COUNT)
            .map(|slot| stack(0, &format!("minecraft:item_{slot:02}"), STACK_LIMIT))
            .collect::<Vec<_>>();
        inventory.insert_batch(&full).expect("fill inventory");
        let before = inventory.clone();

        let error = inventory
            .insert_batch(&[stack(0, "minecraft:diamond", 1)])
            .expect_err("no room for the new item");

        assert!(matches!(error, PlayerInventoryError::Full));
        assert_eq!(inventory, before);
    }

    #[test]
    fn nbt_round_trip_preserves_equipment_unknown_fields_and_custom_data() {
        let mut armor = stack(100, "minecraft:diamond_helmet", 1).with_custom_data(
            NbtTag::compound([("shop_id", NbtTag::String("helmet".into()))]),
        );
        armor.extra.insert(
            "future_component".into(),
            NbtTag::compound([("durability", NbtTag::Int(7))]),
        );
        let offhand = stack(150, "minecraft:totem_of_undying", 1);
        let saved_player_data = NamedTag::root(NbtTag::compound([
            ("SchemaVersion", NbtTag::Int(SCHEMA_VERSION)),
            (
                "Items",
                NbtTag::List(vec![armor.to_nbt(), offhand.to_nbt()]),
            ),
        ]));
        let inventory =
            PlayerInventory::from_bytes(&to_bytes(&saved_player_data)).expect("load player data");

        let decoded =
            PlayerInventory::from_bytes(&inventory.to_bytes().expect("encode")).expect("decode");

        assert_eq!(decoded, inventory);
        assert_eq!(
            decoded
                .get(100)
                .and_then(ItemStack::custom_data)
                .and_then(|data| data.get_str("shop_id")),
            Some("helmet")
        );
        assert_eq!(
            decoded.get(150).map(|item| item.id.as_str()),
            Some("minecraft:totem_of_undying")
        );
    }

    #[test]
    fn persisted_inventory_loads_by_uuid_after_store_reopen() {
        let dir = tempdir().expect("temp directory");
        let uuid = [0x4a; 16];
        let mut inventory = PlayerInventory::new();
        inventory
            .grant_and_save(
                &PlayerStore::new(dir.path()),
                uuid,
                &[stack(0, "minecraft:emerald", 23)],
            )
            .expect("persist grant");

        let reopened = PlayerStore::new(dir.path());
        let loaded = PlayerInventory::load(&reopened, uuid).expect("load inventory");

        assert_eq!(loaded, inventory);
    }

    #[test]
    fn failed_persistence_does_not_change_the_live_inventory() {
        let dir = tempdir().expect("temp directory");
        let not_a_directory = dir.path().join("file");
        std::fs::write(&not_a_directory, b"not a directory").expect("create blocking file");
        let store = PlayerStore::new(not_a_directory);
        let mut inventory = PlayerInventory::new();
        let before = inventory.clone();

        let error = inventory
            .grant_and_save(&store, [0x55; 16], &[stack(0, "minecraft:diamond", 1)])
            .expect_err("save path is not a directory");

        assert!(matches!(error, PlayerInventoryError::Persistence(_)));
        assert_eq!(inventory, before);
    }

    #[test]
    fn malformed_duplicate_slots_and_oversized_stacks_are_rejected() {
        let duplicate = NamedTag::root(NbtTag::compound([
            ("SchemaVersion", NbtTag::Int(SCHEMA_VERSION)),
            (
                "Items",
                NbtTag::List(vec![
                    stack(2, "minecraft:stone", 1).to_nbt(),
                    stack(2, "minecraft:dirt", 1).to_nbt(),
                ]),
            ),
        ]));
        assert!(matches!(
            PlayerInventory::from_bytes(&to_bytes(&duplicate)),
            Err(PlayerInventoryError::DuplicateSlot(2))
        ));

        let oversized = NamedTag::root(NbtTag::compound([
            ("SchemaVersion", NbtTag::Int(SCHEMA_VERSION)),
            (
                "Items",
                NbtTag::List(vec![stack(2, "minecraft:stone", 65).to_nbt()]),
            ),
        ]));
        assert!(matches!(
            PlayerInventory::from_bytes(&to_bytes(&oversized)),
            Err(PlayerInventoryError::InvalidStackCount(65))
        ));
    }
}
