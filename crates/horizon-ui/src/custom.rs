//! Player-facing presentation of Horizon custom items.
//!
//! The view is built from the engine's own identification and state, never by
//! re-parsing NBT by hand. It exposes the display name as a chat component plus
//! plain text, charges/uses/cooldown for menus and action-bar feedback, and the
//! `base item + custom_model_data` pair that selects the item model, together
//! with the pack paths a client will request for that model and texture. Those
//! paths mirror [`horizon_customitems::ResourcePackBuilder`]; a test pins them to
//! the builder's actual entries so drift fails the suite instead of a client.

use crate::chat::{ActionBar, ChatLine};
use crate::item::identity_hash;
use crate::menu::MenuSlot;
use horizon_blockentity::ItemStack;
use horizon_core::config::CustomItemSettings;
use horizon_customitems::{CustomItemEngine, ItemState};
use horizon_text::MiniMessage;
use std::collections::BTreeMap;
use thiserror::Error;

/// Snapshot of one custom item as a player should see it.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomItemView {
    /// Horizon item id (`ruby_blade`).
    pub id: String,
    /// Vanilla item the custom item is built on.
    pub base_item: String,
    /// `CustomModelData` predicate that selects the custom model.
    pub custom_model_data: i32,
    /// Rendered configured display name, with plain-text fallback. Menus built
    /// through [`Self::menu_slot`] use the stack's stored NBT name instead, so an
    /// in-world rename still shows the name the player gave the item.
    pub name: ChatLine,
    pub charges: u32,
    pub max_charges: u32,
    pub uses: u32,
    /// Absolute tick the cooldown ends at (0 when never activated).
    pub cooldown_until: u64,
    pub cooldown_remaining_ticks: u64,
    pub cooldown_remaining_seconds: u64,
    /// Definition defaults overlaid with per-item state.
    pub variables: BTreeMap<String, i64>,
    /// Identity hash over the stack's item id and canonical NBT.
    pub nbt_hash: String,
    /// Pack entry that holds the custom model for this item.
    pub model_path: String,
    /// Pack entry that holds the custom texture for this item.
    pub texture_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CustomItemViewError {
    #[error("item is not a Horizon custom item")]
    NotCustom,
    #[error("custom item cannot be presented: {0}")]
    Engine(String),
    #[error("the stack does not match this presentation")]
    StackMismatch,
}

impl CustomItemView {
    /// Identifies `item`, reads its state and builds the view.
    pub fn from_engine(
        engine: &CustomItemEngine,
        item: &ItemStack,
        now: u64,
    ) -> Result<Self, CustomItemViewError> {
        let id = engine
            .custom_id(item)
            .ok_or(CustomItemViewError::NotCustom)?
            .to_string();
        let definition = engine
            .definition(&id)
            .ok_or_else(|| CustomItemViewError::Engine(format!("unknown custom item `{id}`")))?;
        let state = engine
            .read_state(item)
            .map_err(|error| CustomItemViewError::Engine(error.to_string()))?;
        Ok(Self::from_definition(&id, definition, &state, item, now))
    }

    /// Builds the view from a definition and an already-read state.
    pub fn from_definition(
        id: &str,
        definition: &CustomItemSettings,
        state: &ItemState,
        item: &ItemStack,
        now: u64,
    ) -> Self {
        let cooldown_remaining_ticks = state.cooldown_until.saturating_sub(now);
        let cooldown_remaining_seconds = cooldown_remaining_ticks.div_ceil(20);
        let mut variables = definition.variables.clone();
        for (key, value) in &state.variables {
            variables.insert(key.clone(), *value);
        }
        Self {
            id: id.to_string(),
            base_item: definition.base_item.clone(),
            custom_model_data: definition.custom_model_data,
            name: render_name(&definition.display_name),
            charges: state.charges.min(definition.max_charges),
            max_charges: definition.max_charges,
            uses: state.uses,
            cooldown_until: state.cooldown_until,
            cooldown_remaining_ticks,
            cooldown_remaining_seconds,
            variables,
            nbt_hash: identity_hash(&item.id, item.tag.as_ref()),
            model_path: model_path(id),
            texture_path: texture_path(id),
        }
    }

    /// `base item#custom_model_data=N`, the predicate pair the client uses to
    /// pick the custom model.
    pub fn model_selector(&self) -> String {
        format!(
            "{}#custom_model_data={}",
            self.base_item, self.custom_model_data
        )
    }

    pub fn charge_percent(&self) -> u8 {
        if self.max_charges == 0 {
            return 0;
        }
        let charges = self.charges.min(self.max_charges) as u64;
        ((charges * 100) / u64::from(self.max_charges)) as u8
    }

    pub fn is_ready(&self) -> bool {
        self.cooldown_remaining_ticks == 0
    }
}

impl CustomItemView {
    /// Action-bar feedback for a held item. Plain text only: name, charges and
    /// either "ready" or the remaining cooldown in seconds.
    pub fn status_line(&self) -> ActionBar {
        let state = if self.is_ready() {
            "ready".to_string()
        } else {
            format!(
                "cooldown {:.1}s",
                self.cooldown_remaining_ticks as f64 / 20.0
            )
        };
        ActionBar::text(format!(
            "{} {}/{} charges - {}",
            self.name.plain, self.charges, self.max_charges, state
        ))
    }

    /// Menu slot for this item. Refuses a stack that is not the one the view
    /// describes, so charges/cooldown can never be shown on another item.
    pub fn menu_slot(
        &self,
        slot: u16,
        item: &ItemStack,
        item_id: i32,
    ) -> Result<MenuSlot, CustomItemViewError> {
        if identity_hash(&item.id, item.tag.as_ref()) != self.nbt_hash {
            return Err(CustomItemViewError::StackMismatch);
        }
        Ok(MenuSlot::from_stack(slot, item, item_id))
    }

    pub fn to_plain(&self) -> String {
        let variables = if self.variables.is_empty() {
            "<none>".to_string()
        } else {
            self.variables
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        format!(
            "custom item {}: \"{}\" on {} (custom_model_data {}) - charges {}/{} ({}%), uses {}, cooldown {} ticks ({}s), variables {{{}}}, model {}, texture {}",
            self.id,
            self.name.plain,
            self.base_item,
            self.custom_model_data,
            self.charges,
            self.max_charges,
            self.charge_percent(),
            self.uses,
            self.cooldown_remaining_ticks,
            self.cooldown_remaining_seconds,
            variables,
            self.model_path,
            self.texture_path
        )
    }
}

/// Renders an admin-authored display name. Invalid markup falls back to the
/// literal text instead of failing the whole presentation.
fn render_name(display_name: &str) -> ChatLine {
    match MiniMessage::parse(display_name) {
        Ok(component) => ChatLine::from_component(&component),
        Err(_) => ChatLine::text(display_name),
    }
}

fn resource_name(id: &str) -> String {
    id.rsplit(':').next().unwrap_or(id).replace(['/', '.'], "_")
}

fn model_path(id: &str) -> String {
    format!("assets/horizon/models/item/{}.json", resource_name(id))
}

fn texture_path(id: &str) -> String {
    format!("assets/horizon/textures/item/{}.png", resource_name(id))
}
