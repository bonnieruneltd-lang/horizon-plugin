use horizon_blockentity::ItemStack;
use horizon_core::config::StorageNetworkSettings;
use horizon_core::{BlockPos, RegionId};
use horizon_nbt::NamedTag;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use thiserror::Error;

pub const NETWORK_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkItem {
    pub id: String,
    pub count: u32,
    /// Canonical NBT bytes (NamedTag root) as hex, or `None`.
    pub nbt: Option<String>,
}

impl NetworkItem {
    pub fn new(id: impl Into<String>, count: u32) -> Self {
        Self {
            id: id.into(),
            count,
            nbt: None,
        }
    }

    pub fn with_nbt_hex(mut self, nbt: impl Into<String>) -> Self {
        self.nbt = Some(nbt.into());
        self
    }

    pub fn from_item_stack(item: &ItemStack) -> Result<Self, NetworkError> {
        let nbt = item
            .tag
            .as_ref()
            .map(|tag| hex_encode(&horizon_nbt::to_bytes(&NamedTag::root(tag.clone()))));
        Ok(Self {
            id: item.id.clone(),
            count: u32::from(item.count),
            nbt,
        })
    }

    pub fn to_item_stack(&self, slot: u8) -> Result<ItemStack, NetworkError> {
        let mut stack = ItemStack::new(slot, self.id.clone(), self.count.min(127) as u8);
        if let Some(hex) = &self.nbt {
            let bytes = hex_decode(hex)?;
            let named = horizon_nbt::from_bytes(&bytes)
                .map_err(|error| NetworkError::Nbt(error.to_string()))?;
            if named.tag.as_compound().is_none() {
                return Err(NetworkError::Nbt("item tag is not a compound".into()));
            }
            stack.tag = Some(named.tag);
        }
        Ok(stack)
    }

    fn key(&self) -> (String, Option<String>) {
        (self.id.clone(), self.nbt.clone())
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hex_decode(text: &str) -> Result<Vec<u8>, NetworkError> {
    if text.len() % 2 != 0 {
        return Err(NetworkError::Nbt("odd hex length".into()));
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    for index in (0..text.len()).step_by(2) {
        out.push(
            u8::from_str_radix(&text[index..index + 2], 16)
                .map_err(|_| NetworkError::Nbt("invalid hex".into()))?,
        );
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChestRole {
    Input,
    Sorting,
    Misc,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedChest {
    pub id: u64,
    pub pos: BlockPos,
    pub region: RegionId,
    pub role: ChestRole,
    pub filters: BTreeSet<String>,
    pub slots: Vec<Option<NetworkItem>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoutingMode {
    Auto,
    Input,
    Sorting,
    Misc,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InsertOutcome {
    pub inserted: u32,
    pub remaining: u32,
    pub chests: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractResult {
    pub item: Option<NetworkItem>,
    pub extracted: u32,
    pub remaining: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalEntry {
    pub item: NetworkItem,
    pub chests: usize,
}

#[derive(Debug, Error)]
pub enum NetworkError {
    #[error("storage networks are disabled by config")]
    Disabled,
    #[error("empty item id or zero count")]
    InvalidItem,
    #[error("chest limit reached (max {max})")]
    MaxChests { max: usize },
    #[error("unknown chest {0}")]
    UnknownChest(u64),
    #[error("chest slot count mismatch: {found} vs configured {expected}")]
    SlotCount { found: usize, expected: usize },
    #[error("unsupported network data version {0}")]
    UnsupportedVersion(u32),
    #[error("network i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("network json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("network nbt error: {0}")]
    Nbt(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkSnapshot {
    pub version: u32,
    pub id: String,
    pub next_id: u64,
    pub chests: Vec<LinkedChest>,
}

/// Indexed linked-chest network. Routing is O(1) for the common input path:
/// an item-key index finds existing stacks, filter sets find sorting chests,
/// and a round-robin cursor finds the next input chest with a free slot.
#[derive(Debug)]
pub struct StorageNetwork {
    id: String,
    settings: StorageNetworkSettings,
    chests: BTreeMap<u64, LinkedChest>,
    order: Vec<u64>,
    next_id: u64,
    input_cursor: usize,
    by_item: BTreeMap<(String, Option<String>), BTreeSet<u64>>,
    by_id: BTreeMap<String, BTreeSet<u64>>,
    by_filter: BTreeMap<String, BTreeSet<u64>>,
    total_items: u64,
}

impl StorageNetwork {
    pub fn new(id: impl Into<String>, settings: StorageNetworkSettings) -> Self {
        Self {
            id: id.into(),
            settings,
            chests: BTreeMap::new(),
            order: Vec::new(),
            next_id: 0,
            input_cursor: 0,
            by_item: BTreeMap::new(),
            by_id: BTreeMap::new(),
            by_filter: BTreeMap::new(),
            total_items: 0,
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn settings(&self) -> &StorageNetworkSettings {
        &self.settings
    }

    pub fn len(&self) -> usize {
        self.chests.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chests.is_empty()
    }

    pub fn total_items(&self) -> u64 {
        self.total_items
    }

    pub fn chest(&self, id: u64) -> Option<&LinkedChest> {
        self.chests.get(&id)
    }

    pub fn chests(&self) -> impl Iterator<Item = &LinkedChest> {
        self.chests.values()
    }

    pub fn link_chest(
        &mut self,
        pos: BlockPos,
        region: RegionId,
        role: ChestRole,
        filters: impl IntoIterator<Item = String>,
    ) -> Result<u64, NetworkError> {
        self.ensure_enabled()?;
        if self.chests.len() >= self.settings.max_chests_per_network {
            return Err(NetworkError::MaxChests {
                max: self.settings.max_chests_per_network,
            });
        }
        let id = self.next_id;
        self.next_id += 1;
        let filters: BTreeSet<String> = filters.into_iter().collect();
        for filter in &filters {
            self.by_filter.entry(filter.clone()).or_default().insert(id);
        }
        let chest = LinkedChest {
            id,
            pos,
            region,
            role,
            filters,
            slots: vec![None; self.settings.chest_slots],
        };
        self.chests.insert(id, chest);
        self.order.push(id);
        Ok(id)
    }

    pub fn unlink_chest(&mut self, id: u64) -> Result<LinkedChest, NetworkError> {
        self.ensure_enabled()?;
        let chest = self
            .chests
            .remove(&id)
            .ok_or(NetworkError::UnknownChest(id))?;
        self.order.retain(|candidate| *candidate != id);
        self.rebuild_indexes();
        Ok(chest)
    }

    fn ensure_enabled(&self) -> Result<(), NetworkError> {
        if self.settings.enabled {
            Ok(())
        } else {
            Err(NetworkError::Disabled)
        }
    }

    pub fn insert(
        &mut self,
        item: NetworkItem,
        mode: RoutingMode,
    ) -> Result<InsertOutcome, NetworkError> {
        self.ensure_enabled()?;
        if item.count == 0 || item.id.is_empty() {
            return Err(NetworkError::InvalidItem);
        }
        let requested = item.count;
        let mut remaining = requested;
        let key = item.key();
        let mut used = BTreeSet::new();

        // 1. Top up existing matching stacks with space (never empty slots, so
        // routing rules are respected).
        if let Some(ids) = self.by_item.get(&key).cloned() {
            for id in ids {
                if self.fill_existing(id, &item, &mut remaining) > 0 {
                    used.insert(id);
                }
                if remaining == 0 {
                    break;
                }
            }
        }

        // 2. Route the rest by role/filter, one chest at a time.
        while remaining > 0 {
            let Some(id) = self.next_candidate(mode, &item) else {
                break;
            };
            let before = remaining;
            self.fill_chest(id, &item, &key, &mut remaining);
            if remaining < before {
                used.insert(id);
            } else {
                break;
            }
        }

        Ok(InsertOutcome {
            inserted: requested - remaining,
            remaining,
            chests: used.into_iter().collect(),
        })
    }

    pub fn extract(
        &mut self,
        item_id: &str,
        nbt: Option<&str>,
        count: u32,
    ) -> Result<ExtractResult, NetworkError> {
        self.ensure_enabled()?;
        if count == 0 || item_id.is_empty() {
            return Err(NetworkError::InvalidItem);
        }
        let key = (item_id.to_string(), nbt.map(str::to_string));
        let ids: Vec<u64> = self
            .by_item
            .get(&key)
            .map(|set| set.iter().copied().collect())
            .unwrap_or_default();
        let mut extracted = 0u32;

        for id in ids {
            if extracted == count {
                break;
            }
            let Some(chest) = self.chests.get_mut(&id) else {
                continue;
            };
            for slot in &mut chest.slots {
                if extracted == count {
                    break;
                }
                let Some(existing) = slot else {
                    continue;
                };
                if existing.id != item_id || existing.nbt.as_deref() != nbt {
                    continue;
                }
                let take = existing.count.min(count - extracted);
                existing.count -= take;
                extracted += take;
                if existing.count == 0 {
                    *slot = None;
                }
            }
            let still_has_key = chest
                .slots
                .iter()
                .flatten()
                .any(|item| item.id == item_id && item.nbt.as_deref() == nbt);
            let still_has_id = chest.slots.iter().flatten().any(|item| item.id == item_id);
            if !still_has_key {
                if let Some(set) = self.by_item.get_mut(&key) {
                    set.remove(&id);
                }
            }
            if !still_has_id {
                if let Some(set) = self.by_id.get_mut(item_id) {
                    set.remove(&id);
                }
            }
        }

        self.total_items = self.total_items.saturating_sub(u64::from(extracted));
        Ok(ExtractResult {
            item: (extracted > 0).then(|| NetworkItem {
                id: item_id.to_string(),
                count: extracted,
                nbt: nbt.map(str::to_string),
            }),
            extracted,
            remaining: count - extracted,
        })
    }

    pub fn terminal_list(&self) -> Vec<TerminalEntry> {
        let mut aggregate: BTreeMap<(String, Option<String>), (u32, BTreeSet<u64>)> =
            BTreeMap::new();
        for chest in self.chests.values() {
            for item in chest.slots.iter().flatten() {
                let entry = aggregate
                    .entry(item.key())
                    .or_insert_with(|| (0, BTreeSet::new()));
                entry.0 = entry.0.saturating_add(item.count);
                entry.1.insert(chest.id);
            }
        }
        aggregate
            .into_iter()
            .map(|((id, nbt), (count, chests))| TerminalEntry {
                item: NetworkItem { id, count, nbt },
                chests: chests.len(),
            })
            .collect()
    }

    pub fn terminal_withdraw(
        &mut self,
        item_id: &str,
        nbt: Option<&str>,
        count: u32,
    ) -> Result<ExtractResult, NetworkError> {
        self.extract(item_id, nbt, count)
    }

    fn has_space(&self, id: u64, item: &NetworkItem) -> bool {
        self.chests.get(&id).is_some_and(|chest| {
            chest.slots.iter().any(|slot| match slot {
                None => true,
                Some(existing) => {
                    existing.id == item.id
                        && existing.nbt == item.nbt
                        && existing.count < self.settings.max_stack
                }
            })
        })
    }

    fn next_candidate(&mut self, mode: RoutingMode, item: &NetworkItem) -> Option<u64> {
        match mode {
            RoutingMode::Auto => {
                if self.settings.sorting_enabled {
                    if let Some(id) = self.next_filtered(item) {
                        return Some(id);
                    }
                }
                if let Some(id) = self.next_role(ChestRole::Input, item) {
                    return Some(id);
                }
                if self.settings.misc_fallback {
                    self.next_role(ChestRole::Misc, item)
                } else {
                    None
                }
            }
            RoutingMode::Sorting => {
                if self.settings.sorting_enabled {
                    self.next_filtered(item)
                } else {
                    None
                }
            }
            RoutingMode::Input => self.next_role(ChestRole::Input, item),
            RoutingMode::Misc => self.next_role(ChestRole::Misc, item),
        }
    }

    fn next_filtered(&self, item: &NetworkItem) -> Option<u64> {
        self.by_filter.get(&item.id).and_then(|ids| {
            ids.iter().copied().find(|id| {
                self.chests
                    .get(id)
                    .is_some_and(|chest| chest.role == ChestRole::Sorting)
                    && self.has_space(*id, item)
            })
        })
    }

    fn next_role(&mut self, role: ChestRole, item: &NetworkItem) -> Option<u64> {
        if self.order.is_empty() {
            return None;
        }
        let start = self.input_cursor % self.order.len();
        for offset in 0..self.order.len() {
            let index = (start + offset) % self.order.len();
            let id = self.order[index];
            if self.chests.get(&id).is_some_and(|chest| chest.role == role)
                && self.has_space(id, item)
            {
                self.input_cursor = (index + 1) % self.order.len();
                return Some(id);
            }
        }
        None
    }

    fn fill_existing(&mut self, id: u64, item: &NetworkItem, remaining: &mut u32) -> u32 {
        let max_stack = self.settings.max_stack;
        let Some(chest) = self.chests.get_mut(&id) else {
            return 0;
        };
        let mut added = 0u32;
        for slot in &mut chest.slots {
            if *remaining == 0 {
                break;
            }
            let Some(existing) = slot else {
                continue;
            };
            if existing.id == item.id && existing.nbt == item.nbt && existing.count < max_stack {
                let move_count = (max_stack - existing.count).min(*remaining);
                existing.count += move_count;
                *remaining -= move_count;
                added += move_count;
            }
        }
        self.total_items += u64::from(added);
        added
    }

    fn fill_chest(
        &mut self,
        id: u64,
        item: &NetworkItem,
        key: &(String, Option<String>),
        remaining: &mut u32,
    ) {
        let max_stack = self.settings.max_stack;
        let Some(chest) = self.chests.get_mut(&id) else {
            return;
        };
        let mut added = 0u32;
        for slot in &mut chest.slots {
            if *remaining == 0 {
                break;
            }
            let Some(existing) = slot else {
                continue;
            };
            if existing.id == item.id && existing.nbt == item.nbt && existing.count < max_stack {
                let move_count = (max_stack - existing.count).min(*remaining);
                existing.count += move_count;
                *remaining -= move_count;
                added += move_count;
            }
        }
        if *remaining > 0 {
            for slot in &mut chest.slots {
                if *remaining == 0 {
                    break;
                }
                if slot.is_some() {
                    continue;
                }
                let count = max_stack.min(*remaining);
                *slot = Some(NetworkItem {
                    id: item.id.clone(),
                    count,
                    nbt: item.nbt.clone(),
                });
                *remaining -= count;
                added += count;
            }
        }
        self.total_items += u64::from(added);
        if added > 0 {
            self.by_item.entry(key.clone()).or_default().insert(id);
            self.by_id.entry(item.id.clone()).or_default().insert(id);
        }
    }

    fn rebuild_indexes(&mut self) {
        self.by_item.clear();
        self.by_id.clear();
        self.by_filter.clear();
        self.total_items = 0;
        self.input_cursor = 0;
        for chest in self.chests.values() {
            for slot in chest.slots.iter().flatten() {
                self.by_item.entry(slot.key()).or_default().insert(chest.id);
                self.by_id
                    .entry(slot.id.clone())
                    .or_default()
                    .insert(chest.id);
                self.total_items = self.total_items.saturating_add(u64::from(slot.count));
            }
            for filter in &chest.filters {
                self.by_filter
                    .entry(filter.clone())
                    .or_default()
                    .insert(chest.id);
            }
        }
    }

    pub fn snapshot(&self) -> NetworkSnapshot {
        NetworkSnapshot {
            version: NETWORK_VERSION,
            id: self.id.clone(),
            next_id: self.next_id,
            chests: self.chests.values().cloned().collect(),
        }
    }

    pub fn from_snapshot(
        snapshot: NetworkSnapshot,
        settings: StorageNetworkSettings,
    ) -> Result<Self, NetworkError> {
        if snapshot.version != NETWORK_VERSION {
            return Err(NetworkError::UnsupportedVersion(snapshot.version));
        }
        let mut chests = BTreeMap::new();
        for chest in snapshot.chests {
            if chest.slots.len() != settings.chest_slots {
                return Err(NetworkError::SlotCount {
                    found: chest.slots.len(),
                    expected: settings.chest_slots,
                });
            }
            chests.insert(chest.id, chest);
        }
        let order: Vec<u64> = chests.keys().copied().collect();
        let next_id = snapshot
            .next_id
            .max(chests.keys().next_back().map_or(0, |id| id + 1));
        let mut network = Self {
            id: snapshot.id,
            settings,
            chests,
            order,
            next_id,
            input_cursor: 0,
            by_item: BTreeMap::new(),
            by_id: BTreeMap::new(),
            by_filter: BTreeMap::new(),
            total_items: 0,
        };
        network.rebuild_indexes();
        Ok(network)
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), NetworkError> {
        let bytes = serde_json::to_vec_pretty(&self.snapshot())?;
        horizon_persistence::atomic_write(path.as_ref(), &bytes)?;
        Ok(())
    }

    pub fn load(
        path: impl AsRef<Path>,
        settings: StorageNetworkSettings,
    ) -> Result<Self, NetworkError> {
        let path = path.as_ref();
        match horizon_persistence::read_if_exists(path)? {
            None => Ok(Self::new("default", settings)),
            Some(bytes) => {
                let snapshot: NetworkSnapshot = serde_json::from_slice(&bytes)?;
                Self::from_snapshot(snapshot, settings)
            }
        }
    }
}
