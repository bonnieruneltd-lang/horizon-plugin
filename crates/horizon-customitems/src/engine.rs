use horizon_blockentity::ItemStack;
use horizon_core::config::{CustomItemSettings, CustomItemsSettings, ItemActivator};
use horizon_nbt::NbtTag;
use horizon_text::MiniMessage;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

pub const CUSTOM_ID_KEY: &str = "horizon:id";
pub const STATE_KEY: &str = "horizon:state";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemState {
    pub charges: u32,
    pub cooldown_until: u64,
    pub uses: u32,
    pub variables: BTreeMap<String, i64>,
}

impl ItemState {
    pub fn new(charges: u32) -> Self {
        Self {
            charges,
            cooldown_until: 0,
            uses: 0,
            variables: BTreeMap::new(),
        }
    }

    fn to_nbt(&self) -> NbtTag {
        let variables = self
            .variables
            .iter()
            .map(|(key, value)| (key.clone(), NbtTag::Long(*value)))
            .collect::<BTreeMap<_, _>>();
        NbtTag::compound([
            (
                "charges",
                NbtTag::Int(self.charges.min(i32::MAX as u32) as i32),
            ),
            ("cooldown_until", NbtTag::Long(self.cooldown_until as i64)),
            ("uses", NbtTag::Int(self.uses.min(i32::MAX as u32) as i32)),
            ("variables", NbtTag::Compound(variables)),
        ])
    }

    fn from_nbt(tag: Option<&NbtTag>, max_charges: u32) -> Self {
        let Some(map) = tag.and_then(NbtTag::as_compound) else {
            return Self::new(max_charges);
        };
        let charges = map
            .get("charges")
            .and_then(|value| match value {
                NbtTag::Int(value) => Some((*value).max(0) as u32),
                _ => None,
            })
            .unwrap_or(max_charges)
            .min(max_charges);
        let cooldown_until = map
            .get("cooldown_until")
            .and_then(|value| match value {
                NbtTag::Long(value) => Some((*value).max(0) as u64),
                _ => None,
            })
            .unwrap_or(0);
        let uses = map
            .get("uses")
            .and_then(|value| match value {
                NbtTag::Int(value) => Some((*value).max(0) as u32),
                _ => None,
            })
            .unwrap_or(0);
        let mut variables = BTreeMap::new();
        if let Some(NbtTag::Compound(values)) = map.get("variables") {
            for (key, value) in values {
                let parsed = match value {
                    NbtTag::Long(value) => Some(*value),
                    NbtTag::Int(value) => Some(i64::from(*value)),
                    _ => None,
                };
                if let Some(value) = parsed {
                    variables.insert(key.clone(), value);
                }
            }
        }
        Self {
            charges,
            cooldown_until,
            uses,
            variables,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ItemError {
    #[error("custom items are disabled by config")]
    Disabled,
    #[error("unknown custom item `{0}`")]
    UnknownItem(String),
    #[error("item is not a Horizon custom item")]
    NotCustom,
    #[error("wrong activator: expected {expected:?}, got {actual:?}")]
    WrongActivator {
        expected: ItemActivator,
        actual: ItemActivator,
    },
    #[error("item is on cooldown until tick {until}")]
    Cooldown { until: u64 },
    #[error("item has no charges left")]
    NoCharges,
    #[error("ability failed: {0}")]
    Ability(String),
    #[error("invalid MiniMessage display name: {0}")]
    InvalidDisplay(String),
    #[error("corrupt custom item state: {0}")]
    Corrupt(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Activation {
    pub ability: String,
    pub power: i64,
    pub radius: i64,
    pub charges_left: u32,
    pub cooldown_until: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbilityInvocation {
    pub ability: String,
    pub power: i64,
    pub radius: i64,
    pub player: String,
    pub variables: BTreeMap<String, i64>,
}

pub trait AbilitySink {
    fn apply(
        &mut self,
        ability: &str,
        power: i64,
        radius: i64,
        player: &str,
        variables: &BTreeMap<String, i64>,
    ) -> Result<(), String>;
}

#[derive(Debug, Default, Clone)]
pub struct RecordingSink {
    pub invocations: Vec<AbilityInvocation>,
    pub fail_with: Option<String>,
}

impl AbilitySink for RecordingSink {
    fn apply(
        &mut self,
        ability: &str,
        power: i64,
        radius: i64,
        player: &str,
        variables: &BTreeMap<String, i64>,
    ) -> Result<(), String> {
        if let Some(message) = &self.fail_with {
            return Err(message.clone());
        }
        self.invocations.push(AbilityInvocation {
            ability: ability.to_string(),
            power,
            radius,
            player: player.to_string(),
            variables: variables.clone(),
        });
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct CustomItemEngine {
    settings: CustomItemsSettings,
}

impl CustomItemEngine {
    pub fn new(settings: CustomItemsSettings) -> Self {
        Self { settings }
    }

    pub fn settings(&self) -> &CustomItemsSettings {
        &self.settings
    }

    pub fn definitions(&self) -> &BTreeMap<String, CustomItemSettings> {
        &self.settings.definitions
    }

    pub fn definition(&self, id: &str) -> Option<&CustomItemSettings> {
        self.settings.definitions.get(id)
    }

    pub fn custom_id<'a>(&self, item: &'a ItemStack) -> Option<&'a str> {
        item.tag
            .as_ref()?
            .get_compound("custom_data")?
            .get(CUSTOM_ID_KEY)
            .and_then(|value| match value {
                NbtTag::String(id) => Some(id.as_str()),
                _ => None,
            })
    }

    pub fn identify<'a, 'b>(
        &'a self,
        item: &'b ItemStack,
    ) -> Option<(&'b str, &'a CustomItemSettings)> {
        let id = self.custom_id(item)?;
        let definition = self.settings.definitions.get(id)?;
        if item.id != definition.base_item {
            return None;
        }
        Some((id, definition))
    }

    pub fn create(&self, id: &str) -> Result<ItemStack, ItemError> {
        self.create_with_charges(id, None)
    }

    pub fn create_with_charges(
        &self,
        id: &str,
        charges: Option<u32>,
    ) -> Result<ItemStack, ItemError> {
        if !self.settings.enabled {
            return Err(ItemError::Disabled);
        }
        let definition = self
            .settings
            .definitions
            .get(id)
            .ok_or_else(|| ItemError::UnknownItem(id.to_string()))?;
        let display = MiniMessage::to_json(&definition.display_name)
            .map_err(|error| ItemError::InvalidDisplay(error.to_string()))?;
        let state = ItemState::new(
            charges
                .unwrap_or(definition.max_charges)
                .min(definition.max_charges),
        );
        let custom_data = NbtTag::compound([
            (CUSTOM_ID_KEY, NbtTag::String(id.to_string())),
            (STATE_KEY, state.to_nbt()),
        ]);
        let tag = NbtTag::compound([
            ("CustomModelData", NbtTag::Int(definition.custom_model_data)),
            (
                "display",
                NbtTag::compound([("Name", NbtTag::String(display))]),
            ),
            ("custom_data", custom_data),
        ]);
        Ok(ItemStack::new(0, definition.base_item.clone(), 1).with_tag(tag))
    }

    pub fn read_state(&self, item: &ItemStack) -> Result<ItemState, ItemError> {
        let definition = self.definition_for(item)?;
        Ok(self.state_with_definition(item, definition))
    }

    pub fn recharge(&self, item: &mut ItemStack, amount: u32) -> Result<ItemState, ItemError> {
        let definition = self.definition_for(item)?.clone();
        let mut state = self.state_with_definition(item, &definition);
        state.charges = state
            .charges
            .saturating_add(amount)
            .min(definition.max_charges);
        self.write_state(item, &state)?;
        Ok(state)
    }

    pub fn variable(&self, item: &ItemStack, key: &str) -> Result<Option<i64>, ItemError> {
        let definition = self.definition_for(item)?;
        let state = self.state_with_definition(item, definition);
        Ok(state
            .variables
            .get(key)
            .copied()
            .or_else(|| definition.variables.get(key).copied()))
    }

    pub fn set_variable(
        &self,
        item: &mut ItemStack,
        key: &str,
        value: i64,
    ) -> Result<(), ItemError> {
        let definition = self.definition_for(item)?.clone();
        let mut state = self.state_with_definition(item, &definition);
        state.variables.insert(key.to_string(), value);
        self.write_state(item, &state)
    }
}

impl CustomItemEngine {
    pub fn activate(
        &self,
        item: &mut ItemStack,
        action: ItemActivator,
        now: u64,
        player: &str,
        sink: &mut impl AbilitySink,
    ) -> Result<Activation, ItemError> {
        if !self.settings.enabled {
            return Err(ItemError::Disabled);
        }
        let definition = self.definition_for(item)?.clone();
        if definition.activator != action {
            return Err(ItemError::WrongActivator {
                expected: definition.activator,
                actual: action,
            });
        }
        let mut state = self.state_with_definition(item, &definition);
        if now < state.cooldown_until {
            return Err(ItemError::Cooldown {
                until: state.cooldown_until,
            });
        }
        if state.charges == 0 {
            return Err(ItemError::NoCharges);
        }
        let mut variables = definition.variables.clone();
        for (key, value) in &state.variables {
            variables.insert(key.clone(), *value);
        }
        sink.apply(
            &definition.ability,
            definition.power,
            definition.radius,
            player,
            &variables,
        )
        .map_err(ItemError::Ability)?;

        state.charges -= 1;
        state.uses = state.uses.saturating_add(1);
        state.cooldown_until = now.saturating_add(definition.cooldown_ticks);
        self.write_state(item, &state)?;
        Ok(Activation {
            ability: definition.ability,
            power: definition.power,
            radius: definition.radius,
            charges_left: state.charges,
            cooldown_until: state.cooldown_until,
        })
    }

    fn definition_for<'a>(&'a self, item: &ItemStack) -> Result<&'a CustomItemSettings, ItemError> {
        let id = self.custom_id(item).ok_or(ItemError::NotCustom)?;
        let definition = self
            .settings
            .definitions
            .get(id)
            .ok_or_else(|| ItemError::UnknownItem(id.to_string()))?;
        if item.id != definition.base_item {
            return Err(ItemError::Corrupt(format!(
                "base item {} does not match {}",
                item.id, definition.base_item
            )));
        }
        Ok(definition)
    }

    fn state_with_definition(
        &self,
        item: &ItemStack,
        definition: &CustomItemSettings,
    ) -> ItemState {
        let state_tag = item
            .tag
            .as_ref()
            .and_then(|tag| tag.get_compound("custom_data"))
            .and_then(|custom| custom.get(STATE_KEY));
        ItemState::from_nbt(state_tag, definition.max_charges)
    }

    fn write_state(&self, item: &mut ItemStack, state: &ItemState) -> Result<(), ItemError> {
        let tag = item.tag.get_or_insert_with(NbtTag::empty_compound);
        if tag.as_compound().is_none() {
            return Err(ItemError::Corrupt("item tag is not a compound".into()));
        }
        if tag.get("custom_data").is_none() {
            tag.insert("custom_data", NbtTag::empty_compound());
        }
        let custom = tag
            .get_mut("custom_data")
            .and_then(NbtTag::as_compound_mut)
            .ok_or_else(|| ItemError::Corrupt("custom_data is not a compound".into()))?;
        custom.insert(STATE_KEY.to_string(), state.to_nbt());
        Ok(())
    }
}
