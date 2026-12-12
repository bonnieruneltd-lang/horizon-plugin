use horizon_core::config::{CrossRegionMove, Storage, DEFAULT_RULES_TOML};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The `[storage]` table of `data/horizon_world_rules.toml`, parsed strictly.
/// Unknown keys are an error so a typo cannot silently disable a refusal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PistonRules {
    pub pushable_storage: bool,
    pub max_piston_chain: usize,
    pub cross_region_move: CrossRegionMove,
    pub sticky_pull: bool,
    pub allow_double_chest_half: bool,
    pub require_both_chest_halves: bool,
    pub preserve_furnace_timers: bool,
    pub preserve_hopper_cooldown: bool,
    pub preserve_dropper_disabled: bool,
    pub preserve_shulker_contents: bool,
}

impl PistonRules {
    /// Parses the `[storage]` table from the shipped config text.
    pub fn from_toml(text: &str) -> Result<Self, RulesError> {
        let value: toml::Value = toml::from_str(text)?;
        let table = value
            .get("storage")
            .ok_or(RulesError::MissingStorageTable)?;
        let rules: PistonRules = table.clone().try_into()?;
        rules.validate()?;
        Ok(rules)
    }

    pub fn from_shipped() -> Result<Self, RulesError> {
        Self::from_toml(DEFAULT_RULES_TOML)
    }

    pub fn from_world_rules(rules: &horizon_core::WorldRules) -> Self {
        Self::from(&rules.storage)
    }

    pub fn validate(&self) -> Result<(), RulesError> {
        if self.max_piston_chain == 0 || self.max_piston_chain > 12 {
            return Err(RulesError::Invalid(
                "max_piston_chain must be in 1..=12".into(),
            ));
        }
        if self.allow_double_chest_half && self.require_both_chest_halves {
            return Err(RulesError::Invalid(
                "allow_double_chest_half and require_both_chest_halves are mutually exclusive"
                    .into(),
            ));
        }
        Ok(())
    }

    /// A move must keep both halves of a double chest unless the config
    /// explicitly allows splitting it.
    pub fn require_both_chests(&self) -> bool {
        self.require_both_chest_halves && !self.allow_double_chest_half
    }
}

impl From<&Storage> for PistonRules {
    fn from(storage: &Storage) -> Self {
        Self {
            pushable_storage: storage.pushable_storage,
            max_piston_chain: storage.max_piston_chain,
            cross_region_move: storage.cross_region_move,
            sticky_pull: storage.sticky_pull,
            allow_double_chest_half: storage.allow_double_chest_half,
            require_both_chest_halves: storage.require_both_chest_halves,
            preserve_furnace_timers: storage.preserve_furnace_timers,
            preserve_hopper_cooldown: storage.preserve_hopper_cooldown,
            preserve_dropper_disabled: storage.preserve_dropper_disabled,
            preserve_shulker_contents: storage.preserve_shulker_contents,
        }
    }
}

#[derive(Debug, Error)]
pub enum RulesError {
    #[error("config parse error: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("missing [storage] table")]
    MissingStorageTable,
    #[error("invalid piston rules: {0}")]
    Invalid(String),
}
