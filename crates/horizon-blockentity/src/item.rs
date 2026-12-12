use crate::error::BeError;
use horizon_nbt::NbtTag;
use std::collections::BTreeMap;

/// A 1.20.1 item stack. `tag` is the item NBT compound (where
/// `minecraft:custom_data` lives in 1.20.1); `extra` preserves any unknown
/// top-level item fields (for example a 1.20.5-style `components` compound)
/// so a decode/encode round trip is byte-identical.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemStack {
    pub slot: u8,
    pub id: String,
    pub count: u8,
    pub tag: Option<NbtTag>,
    pub extra: BTreeMap<String, NbtTag>,
}

impl ItemStack {
    pub fn new(slot: u8, id: impl Into<String>, count: u8) -> Self {
        Self {
            slot,
            id: id.into(),
            count,
            tag: None,
            extra: BTreeMap::new(),
        }
    }

    pub fn with_count(mut self, count: u8) -> Self {
        self.count = count;
        self
    }

    pub fn with_tag(mut self, tag: NbtTag) -> Self {
        assert!(tag.as_compound().is_some(), "item tag must be a compound");
        self.tag = Some(tag);
        self
    }

    pub fn with_custom_name(mut self, json: &str) -> Self {
        let tag = self.tag.get_or_insert_with(NbtTag::empty_compound);
        if tag.get("display").is_none() {
            tag.insert("display", NbtTag::empty_compound());
        }
        let display = tag.get_mut("display").expect("display inserted above");
        display.insert("Name", NbtTag::String(json.to_string()));
        self
    }

    pub fn with_damage(mut self, damage: i32) -> Self {
        let tag = self.tag.get_or_insert_with(NbtTag::empty_compound);
        tag.insert("Damage", NbtTag::Int(damage));
        self
    }

    /// Inserts `custom_data` in the 1.20.1 location (`tag.custom_data`).
    pub fn with_custom_data(mut self, data: NbtTag) -> Self {
        let tag = self.tag.get_or_insert_with(NbtTag::empty_compound);
        tag.insert("custom_data", data);
        self
    }

    /// Inserts a 1.20.5-style `minecraft:custom_data` component, preserved
    /// verbatim as an unknown top-level field.
    pub fn with_component_custom_data(mut self, data: NbtTag) -> Self {
        let components = self
            .extra
            .entry("components".to_string())
            .or_insert_with(NbtTag::empty_compound);
        components
            .as_compound_mut()
            .expect("components is a compound")
            .insert("minecraft:custom_data".to_string(), data);
        self
    }

    pub fn custom_data(&self) -> Option<&NbtTag> {
        self.tag
            .as_ref()
            .and_then(|tag| tag.get("custom_data"))
            .or_else(|| {
                self.extra
                    .get("components")
                    .and_then(|c| c.get("minecraft:custom_data"))
            })
    }

    pub fn custom_name(&self) -> Option<&str> {
        self.tag
            .as_ref()
            .and_then(|t| t.get_compound("display"))
            .and_then(|d| d.get("Name"))
            .and_then(|n| match n {
                NbtTag::String(s) => Some(s.as_str()),
                _ => None,
            })
    }

    pub fn damage(&self) -> i32 {
        self.tag
            .as_ref()
            .and_then(|t| t.get_i32("Damage"))
            .unwrap_or(0)
    }
}

impl ItemStack {
    pub fn to_nbt(&self) -> NbtTag {
        let mut map = BTreeMap::new();
        map.insert("Slot".to_string(), NbtTag::Byte(self.slot as i8));
        map.insert("id".to_string(), NbtTag::String(self.id.clone()));
        map.insert("Count".to_string(), NbtTag::Byte(self.count as i8));
        if let Some(tag) = &self.tag {
            map.insert("tag".to_string(), tag.clone());
        }
        for (key, value) in &self.extra {
            map.entry(key.clone()).or_insert_with(|| value.clone());
        }
        NbtTag::Compound(map)
    }

    pub fn from_nbt(nbt: &NbtTag) -> Result<Self, BeError> {
        let map = nbt.as_compound().ok_or(BeError::WrongType("item"))?;
        let slot = match map.get("Slot") {
            Some(NbtTag::Byte(v)) => *v as u8,
            Some(_) => return Err(BeError::WrongType("Slot")),
            None => 0,
        };
        let id = match map.get("id") {
            Some(NbtTag::String(v)) => v.clone(),
            Some(_) => return Err(BeError::WrongType("id")),
            None => return Err(BeError::MissingField("id")),
        };
        let count = match map.get("Count") {
            Some(NbtTag::Byte(v)) => *v,
            Some(_) => return Err(BeError::WrongType("Count")),
            None => 1,
        };
        if count <= 0 {
            return Err(BeError::InvalidCount(count as i32));
        }
        let tag = match map.get("tag") {
            Some(NbtTag::Compound(c)) => Some(NbtTag::Compound(c.clone())),
            Some(_) => return Err(BeError::WrongType("tag")),
            None => None,
        };
        let mut extra = BTreeMap::new();
        for (key, value) in map {
            if !matches!(key.as_str(), "Slot" | "id" | "Count" | "tag") {
                extra.insert(key.clone(), value.clone());
            }
        }
        Ok(Self {
            slot,
            id,
            count: count as u8,
            tag,
            extra,
        })
    }

    /// Validates that this stack can live in a container of `capacity` slots.
    pub fn validate(&self, capacity: usize, kind: crate::BlockEntityKind) -> Result<(), BeError> {
        if self.slot as usize >= capacity {
            return Err(BeError::SlotOutOfRange {
                slot: self.slot,
                capacity,
                kind,
            });
        }
        if self.count == 0 || self.count > 127 {
            return Err(BeError::InvalidCount(self.count as i32));
        }
        if self.tag.as_ref().is_some_and(|t| t.as_compound().is_none()) {
            return Err(BeError::WrongType("tag"));
        }
        Ok(())
    }
}
