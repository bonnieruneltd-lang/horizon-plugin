use horizon_core::config::DEFAULT_RULES_TOML;
use horizon_core::WorldRules;

#[test]
fn shipped_datapack_settings_are_documented() {
    let datapacks = WorldRules::shipped().expect("shipped config").datapacks;
    assert!(datapacks.enabled);
    assert_eq!(datapacks.directories, vec!["world/datapacks"]);
    assert!(datapacks.minecarts);
    assert!(datapacks.timber);
    assert!(datapacks.tectonic);
    assert!(datapacks.anti_seed_crack);
}

#[test]
fn unknown_datapack_keys_are_rejected() {
    let text = DEFAULT_RULES_TOML.replace("[datapacks]", "[datapacks]\nbogus_datapack_key = true");
    assert!(WorldRules::from_toml(&text).is_err());
}
