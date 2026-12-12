use horizon_core::config::CrossRegionMove;
use horizon_core::WorldRules;
use horizon_storage::{PistonRules, RulesError};

#[test]
fn shipped_config_has_the_documented_storage_defaults() {
    let rules = PistonRules::from_shipped().expect("shipped rules");
    assert!(!rules.pushable_storage, "feature ships disabled");
    assert_eq!(rules.max_piston_chain, 12);
    assert_eq!(rules.cross_region_move, CrossRegionMove::Defer);
    assert!(!rules.sticky_pull);
    assert!(!rules.allow_double_chest_half);
    assert!(rules.require_both_chest_halves);
    assert!(rules.require_both_chests());
    assert!(rules.preserve_furnace_timers);
    assert!(rules.preserve_hopper_cooldown);
    assert!(rules.preserve_dropper_disabled);
    assert!(rules.preserve_shulker_contents);

    let from_world = PistonRules::from_world_rules(&WorldRules::shipped().unwrap());
    assert_eq!(rules, from_world);
}

#[test]
fn unknown_keys_are_rejected() {
    let text = horizon_core::config::DEFAULT_RULES_TOML
        .replace("[storage]", "[storage]\nbogus_piston_key = true");
    assert!(matches!(
        PistonRules::from_toml(&text),
        Err(RulesError::Parse(_))
    ));
}

#[test]
fn missing_storage_table_is_an_error() {
    assert!(matches!(
        PistonRules::from_toml("[meta]\nconfig_version = 1"),
        Err(RulesError::MissingStorageTable)
    ));
}

#[test]
fn invalid_values_are_rejected() {
    let too_long = horizon_core::config::DEFAULT_RULES_TOML
        .replace("max_piston_chain = 12", "max_piston_chain = 13");
    assert!(matches!(
        PistonRules::from_toml(&too_long),
        Err(RulesError::Invalid(_))
    ));

    let conflicting = horizon_core::config::DEFAULT_RULES_TOML.replace(
        "allow_double_chest_half = false",
        "allow_double_chest_half = true",
    );
    assert!(matches!(
        PistonRules::from_toml(&conflicting),
        Err(RulesError::Invalid(_))
    ));
}

#[test]
fn explicit_split_config_disables_the_requirement() {
    let text = horizon_core::config::DEFAULT_RULES_TOML
        .replace(
            "allow_double_chest_half = false",
            "allow_double_chest_half = true",
        )
        .replace(
            "require_both_chest_halves = true",
            "require_both_chest_halves = false",
        );
    let rules = PistonRules::from_toml(&text).unwrap();
    assert!(!rules.require_both_chests());
}
