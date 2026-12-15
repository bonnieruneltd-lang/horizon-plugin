//! Spawner and storage-terminal panels.
//!
//! Both are read-only snapshots. Neither type exposes a withdraw, collect or
//! mutate method: the terminal can be *looked at* through this crate but items
//! only move through the automation library under a region lock.

use crate::item::identity_hash_hex;
use horizon_automation::{SpawnerGui, TerminalEntry};
use horizon_core::config::RedstoneMode;

/// GUI spawner panel: tier, progress, buffers and redstone behaviour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnerMenu {
    pub tier: String,
    pub progress_percent: u8,
    pub buffer_items: u32,
    pub buffer_xp: u32,
    pub active: bool,
    pub redstone_mode: RedstoneMode,
    pub output_item: String,
}

impl SpawnerMenu {
    pub fn from_gui(gui: &SpawnerGui) -> Self {
        Self {
            tier: gui.tier.clone(),
            progress_percent: gui.progress_percent,
            buffer_items: gui.buffer_items,
            buffer_xp: gui.buffer_xp,
            active: gui.active,
            redstone_mode: gui.redstone_mode,
            output_item: gui.output_item.clone(),
        }
    }

    pub fn redstone_mode_str(&self) -> &'static str {
        match self.redstone_mode {
            RedstoneMode::Ignore => "ignore",
            RedstoneMode::Powered => "powered",
            RedstoneMode::Unpowered => "unpowered",
        }
    }

    pub fn to_plain(&self) -> String {
        format!(
            "spawner {} ({}) — {}% {}/{} items/xp, output {}, redstone {}",
            self.tier,
            if self.active { "active" } else { "idle" },
            self.progress_percent,
            self.buffer_items,
            self.buffer_xp,
            self.output_item,
            self.redstone_mode_str()
        )
    }
}

impl From<&SpawnerGui> for SpawnerMenu {
    fn from(gui: &SpawnerGui) -> Self {
        Self::from_gui(gui)
    }
}

impl From<SpawnerGui> for SpawnerMenu {
    fn from(gui: SpawnerGui) -> Self {
        Self::from_gui(&gui)
    }
}

/// One terminal row: item identity, how much the network holds, whether it
/// carries NBT, and how many chests contribute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalEntryView {
    pub id: String,
    pub count: u32,
    pub nbt_present: bool,
    pub chests: usize,
    pub identity_hash: String,
}

impl TerminalEntryView {
    pub fn from_entry(entry: &TerminalEntry) -> Self {
        Self {
            id: entry.item.id.clone(),
            count: entry.item.count,
            nbt_present: entry.item.nbt.is_some(),
            chests: entry.chests,
            identity_hash: identity_hash_hex(&entry.item.id, entry.item.nbt.as_deref()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalMenu {
    pub entries: Vec<TerminalEntryView>,
    pub total_items: u64,
}

impl TerminalMenu {
    /// Builds the view from a terminal listing (`Vec<TerminalEntry>`).
    pub fn new(entries: Vec<TerminalEntry>) -> Self {
        Self::from_entries(&entries)
    }

    pub fn from_entries(entries: &[TerminalEntry]) -> Self {
        let views: Vec<TerminalEntryView> =
            entries.iter().map(TerminalEntryView::from_entry).collect();
        let total_items = views.iter().map(|view| u64::from(view.count)).sum();
        Self {
            entries: views,
            total_items,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn to_plain(&self) -> String {
        let mut out = format!(
            "storage terminal — {} entries, {} items",
            self.entries.len(),
            self.total_items
        );
        for entry in &self.entries {
            out.push_str(&format!(
                "\n  {} x{} (nbt {}, {} chests, {})",
                entry.id,
                entry.count,
                if entry.nbt_present { "yes" } else { "no" },
                entry.chests,
                entry.identity_hash
            ));
        }
        out
    }
}

impl From<Vec<TerminalEntry>> for TerminalMenu {
    fn from(entries: Vec<TerminalEntry>) -> Self {
        Self::new(entries)
    }
}
