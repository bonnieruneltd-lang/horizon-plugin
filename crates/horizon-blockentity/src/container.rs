use crate::error::BeError;
use crate::{BlockEntityKind, ItemStack};
use horizon_core::BlockPos;
use horizon_nbt::{NamedTag, NbtTag};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FurnaceState {
    pub burn_time: i16,
    pub cook_time: i16,
    pub cook_time_total: i16,
    pub recipes_used: BTreeMap<String, i32>,
}

impl Default for FurnaceState {
    fn default() -> Self {
        Self {
            burn_time: 0,
            cook_time: 0,
            cook_time_total: 200,
            recipes_used: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BrewingState {
    pub brew_time: i16,
    pub fuel: i16,
}

/// A block entity with its full persisted state. Unknown NBT fields are kept
/// in `extra` and re-emitted, so a save/load cycle is byte-identical.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockEntity {
    pub kind: BlockEntityKind,
    pub pos: BlockPos,
    pub items: Vec<ItemStack>,
    pub items_present: bool,
    pub custom_name: Option<String>,
    pub lock: Option<String>,
    pub furnace: Option<FurnaceState>,
    pub hopper_cooldown: Option<i32>,
    pub dropper_disabled: Option<bool>,
    pub brewing: Option<BrewingState>,
    pub extra: BTreeMap<String, NbtTag>,
}

const KNOWN_KEYS: &[&str] = &[
    "id",
    "x",
    "y",
    "z",
    "Items",
    "CustomName",
    "Lock",
    "BurnTime",
    "CookTime",
    "CookTimeTotal",
    "RecipesUsed",
    "TransferCooldown",
    "Disabled",
    "BrewTime",
    "Fuel",
];

impl BlockEntity {
    pub fn new(kind: BlockEntityKind, pos: BlockPos) -> Self {
        Self {
            kind,
            pos,
            items: Vec::new(),
            items_present: kind.has_items(),
            custom_name: None,
            lock: None,
            furnace: kind.is_furnace().then(FurnaceState::default),
            hopper_cooldown: (kind == BlockEntityKind::Hopper).then_some(0),
            dropper_disabled: matches!(kind, BlockEntityKind::Dropper | BlockEntityKind::Dispenser)
                .then_some(false),
            brewing: (kind == BlockEntityKind::BrewingStand).then(BrewingState::default),
            extra: BTreeMap::new(),
        }
    }

    pub fn capacity(&self) -> usize {
        self.kind.slot_count()
    }

    pub fn with_item(mut self, stack: ItemStack) -> Self {
        self.set_item(stack).expect("valid item for this container");
        self
    }

    pub fn with_custom_name(mut self, name: impl Into<String>) -> Self {
        self.custom_name = Some(name.into());
        self
    }

    pub fn with_lock(mut self, lock: impl Into<String>) -> Self {
        self.lock = Some(lock.into());
        self
    }

    pub fn with_extra(mut self, key: impl Into<String>, value: NbtTag) -> Self {
        self.extra.insert(key.into(), value);
        self
    }

    pub fn set_item(&mut self, stack: ItemStack) -> Result<Option<ItemStack>, BeError> {
        stack.validate(self.capacity(), self.kind)?;
        self.items_present = true;
        if let Some(existing) = self.items.iter_mut().find(|s| s.slot == stack.slot) {
            return Ok(Some(std::mem::replace(existing, stack)));
        }
        self.items.push(stack);
        self.items.sort_by_key(|s| s.slot);
        Ok(None)
    }

    pub fn item(&self, slot: u8) -> Option<&ItemStack> {
        self.items.iter().find(|s| s.slot == slot)
    }

    pub fn remove_item(&mut self, slot: u8) -> Option<ItemStack> {
        let index = self.items.iter().position(|s| s.slot == slot)?;
        Some(self.items.remove(index))
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Stable content hash used by save/restart tests. Not cryptographic;
    /// covers every persisted field and item NBT byte.
    pub fn content_checksum(&self) -> u64 {
        fn mix(mut hash: u64, bytes: &[u8]) -> u64 {
            for byte in bytes {
                hash ^= *byte as u64;
                hash = hash.wrapping_mul(0x100_0000_01b3);
            }
            hash
        }
        let bytes = horizon_nbt::to_bytes(&self.to_nbt());
        mix(0xcbf2_9ce4_8422_2325, &bytes)
    }
}

impl BlockEntity {
    pub fn to_nbt(&self) -> NamedTag {
        let mut map = BTreeMap::new();
        map.insert(
            "id".to_string(),
            NbtTag::String(self.kind.nbt_id().to_string()),
        );
        map.insert("x".to_string(), NbtTag::Int(self.pos.x));
        map.insert("y".to_string(), NbtTag::Int(self.pos.y));
        map.insert("z".to_string(), NbtTag::Int(self.pos.z));
        if self.kind.has_items() && (self.items_present || !self.items.is_empty()) {
            let items: Vec<NbtTag> = self.items.iter().map(ItemStack::to_nbt).collect();
            map.insert("Items".to_string(), NbtTag::List(items));
        }
        if let Some(name) = &self.custom_name {
            map.insert("CustomName".to_string(), NbtTag::String(name.clone()));
        }
        if let Some(lock) = &self.lock {
            map.insert("Lock".to_string(), NbtTag::String(lock.clone()));
        }
        if let Some(furnace) = &self.furnace {
            map.insert("BurnTime".to_string(), NbtTag::Short(furnace.burn_time));
            map.insert("CookTime".to_string(), NbtTag::Short(furnace.cook_time));
            map.insert(
                "CookTimeTotal".to_string(),
                NbtTag::Short(furnace.cook_time_total),
            );
            let recipes = furnace
                .recipes_used
                .iter()
                .map(|(k, v)| (k.clone(), NbtTag::Int(*v)))
                .collect::<BTreeMap<_, _>>();
            map.insert("RecipesUsed".to_string(), NbtTag::Compound(recipes));
        }
        if let Some(cooldown) = self.hopper_cooldown {
            map.insert("TransferCooldown".to_string(), NbtTag::Int(cooldown));
        }
        if let Some(disabled) = self.dropper_disabled {
            map.insert("Disabled".to_string(), NbtTag::Byte(disabled as i8));
        }
        if let Some(brewing) = &self.brewing {
            map.insert("BrewTime".to_string(), NbtTag::Short(brewing.brew_time));
            map.insert("Fuel".to_string(), NbtTag::Short(brewing.fuel));
        }
        for (key, value) in &self.extra {
            map.entry(key.clone()).or_insert_with(|| value.clone());
        }
        NamedTag::root(NbtTag::Compound(map))
    }
}

impl BlockEntity {
    pub fn from_nbt(named: &NamedTag) -> Result<Self, BeError> {
        let map = named
            .tag
            .as_compound()
            .ok_or(BeError::WrongType("block entity"))?;
        let id = map
            .get("id")
            .and_then(|v| match v {
                NbtTag::String(s) => Some(s.as_str()),
                _ => None,
            })
            .ok_or(BeError::MissingField("id"))?;
        let kind = BlockEntityKind::from_nbt_id(id)?;
        let int = |key: &'static str| -> Result<i32, BeError> {
            match map.get(key) {
                Some(NbtTag::Int(v)) => Ok(*v),
                Some(_) => Err(BeError::WrongType(key)),
                None => Err(BeError::MissingField(key)),
            }
        };
        let pos = BlockPos::new(int("x")?, int("y")?, int("z")?);

        let mut items = Vec::new();
        if let Some(list) = map.get("Items") {
            let list = match list {
                NbtTag::List(list) => list,
                _ => return Err(BeError::WrongType("Items")),
            };
            let mut slots = BTreeSet::new();
            for entry in list {
                let stack = ItemStack::from_nbt(entry)?;
                stack.validate(kind.slot_count(), kind)?;
                if !slots.insert(stack.slot) {
                    return Err(BeError::DuplicateSlot(stack.slot));
                }
                items.push(stack);
            }
            items.sort_by_key(|s| s.slot);
        }

        let string_field = |key: &'static str| -> Result<Option<String>, BeError> {
            match map.get(key) {
                Some(NbtTag::String(v)) => Ok(Some(v.clone())),
                Some(_) => Err(BeError::WrongType(key)),
                None => Ok(None),
            }
        };

        let furnace = if kind.is_furnace()
            || map.contains_key("BurnTime")
            || map.contains_key("CookTime")
            || map.contains_key("CookTimeTotal")
        {
            let short = |key: &str, default: i16| match map.get(key) {
                Some(NbtTag::Short(v)) => *v,
                _ => default,
            };
            let mut recipes = BTreeMap::new();
            if let Some(NbtTag::Compound(used)) = map.get("RecipesUsed") {
                for (recipe, count) in used {
                    if let NbtTag::Int(value) = count {
                        recipes.insert(recipe.clone(), *value);
                    }
                }
            }
            Some(FurnaceState {
                burn_time: short("BurnTime", 0),
                cook_time: short("CookTime", 0),
                cook_time_total: short("CookTimeTotal", 200),
                recipes_used: recipes,
            })
        } else {
            None
        };

        let hopper_cooldown = match map.get("TransferCooldown") {
            Some(NbtTag::Int(v)) => Some(*v),
            Some(_) => return Err(BeError::WrongType("TransferCooldown")),
            None => None,
        };
        let dropper_disabled = match map.get("Disabled") {
            Some(NbtTag::Byte(v)) => Some(*v != 0),
            Some(_) => return Err(BeError::WrongType("Disabled")),
            None => None,
        };
        let brewing = if kind == BlockEntityKind::BrewingStand || map.contains_key("BrewTime") {
            let short = |key: &str| match map.get(key) {
                Some(NbtTag::Short(v)) => *v,
                _ => 0,
            };
            Some(BrewingState {
                brew_time: short("BrewTime"),
                fuel: short("Fuel"),
            })
        } else {
            None
        };

        let mut extra = BTreeMap::new();
        for (key, value) in map {
            if !KNOWN_KEYS.contains(&key.as_str()) {
                extra.insert(key.clone(), value.clone());
            }
        }

        Ok(Self {
            kind,
            pos,
            items_present: map.contains_key("Items"),
            items,
            custom_name: string_field("CustomName")?,
            lock: string_field("Lock")?,
            furnace,
            hopper_cooldown,
            dropper_disabled,
            brewing,
            extra,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        horizon_nbt::to_bytes(&self.to_nbt())
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, BeError> {
        let named = horizon_nbt::from_bytes(bytes)?;
        Self::from_nbt(&named)
    }
}
