#![allow(dead_code)]

use horizon_blockentity::ItemStack;
use horizon_core::config::{ChatFormattingSettings, ResourcePackSettings};
use horizon_ops::ChatIdentity;
use horizon_ui::{ClickOutcome, ContainerView};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

pub fn fixture(name: &str) -> Vec<u8> {
    let path = fixture_dir().join(format!("{name}.hex"));
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    decode_hex(text.trim())
}

pub fn fixture_text(name: &str) -> String {
    let path = fixture_dir().join(name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
        .trim()
        .to_string()
}

pub fn decode_hex(hex: &str) -> Vec<u8> {
    assert!(hex.len() % 2 == 0, "odd hex length: {hex}");
    (0..hex.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).expect("valid hex"))
        .collect()
}

pub fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn pack_bytes() -> Vec<u8> {
    fixture("pack_bytes")
}

pub fn pack_hash() -> String {
    fixture_text("pack_hash.txt")
}

pub fn chat_settings() -> ChatFormattingSettings {
    ChatFormattingSettings {
        enabled: true,
        format: "{prefix}{name}{suffix}: {message}".to_string(),
        max_length: 256,
    }
}

pub fn identity(name: &str) -> ChatIdentity {
    ChatIdentity {
        name: name.to_string(),
        prefix: None,
        suffix: None,
    }
}

pub fn pack_settings(auto_download: bool) -> ResourcePackSettings {
    ResourcePackSettings {
        enabled: true,
        pack_name: "horizon".to_string(),
        description: "Horizon resource pack".to_string(),
        pack_format: 15,
        host: "127.0.0.1".to_string(),
        port: 8080,
        base_url: "http://127.0.0.1:8080".to_string(),
        auto_download,
        include_armour: true,
        include_emotes: true,
        blocks: BTreeMap::new(),
        armour: BTreeMap::new(),
        emotes: BTreeMap::new(),
    }
}

/// Mutable test container used to prove the resolver's plan conserves items.
pub struct TestView {
    pub slots: Vec<Option<ItemStack>>,
    pub locked: bool,
    pub deny: Vec<usize>,
}

impl TestView {
    pub fn new(slots: Vec<Option<ItemStack>>) -> Self {
        Self {
            slots,
            locked: false,
            deny: Vec::new(),
        }
    }

    pub fn total(&self) -> u32 {
        self.slots
            .iter()
            .flatten()
            .map(|stack| u32::from(stack.count))
            .sum()
    }

    /// Applies the resolver's plan and returns the resulting carried stack.
    pub fn apply(&mut self, outcome: &ClickOutcome) -> Option<ItemStack> {
        match outcome {
            ClickOutcome::Applied {
                changes,
                carried_after,
                ..
            } => {
                for change in changes {
                    let index = change.slot as usize;
                    self.slots[index] = change.after.clone();
                }
                carried_after.clone()
            }
            other => panic!("expected Applied, got {other:?}"),
        }
    }
}

impl ContainerView for TestView {
    fn size(&self) -> usize {
        self.slots.len()
    }

    fn slot(&self, index: usize) -> Option<&ItemStack> {
        self.slots.get(index).and_then(|slot| slot.as_ref())
    }

    fn accepts(&self, index: usize, _stack: &ItemStack) -> bool {
        !self.deny.contains(&index) && index < self.slots.len()
    }

    fn locked(&self) -> bool {
        self.locked
    }
}

pub fn stack(slot: u8, id: &str, count: u8) -> ItemStack {
    ItemStack::new(slot, id, count)
}
