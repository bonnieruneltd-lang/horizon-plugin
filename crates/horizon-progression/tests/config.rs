use horizon_core::config::DEFAULT_RULES_TOML;
use horizon_core::WorldRules;

#[test]
fn shipped_phase2_defaults_are_documented_and_off() {
    let phase2 = WorldRules::shipped().expect("shipped config").phase2;
    assert!(!phase2.homes.enabled);
    assert!(!phase2.warps.enabled);
    assert!(!phase2.tpa.enabled);
    assert!(!phase2.jobs.enabled);

    assert_eq!(phase2.homes.max_homes, 5);
    assert_eq!(phase2.homes.warmup_ticks, 60);
    assert_eq!(phase2.homes.default_name, "home");
    assert_eq!(phase2.warps.permission, "horizon.warps");
    assert_eq!(phase2.tpa.request_timeout_ticks, 1200);
    assert_eq!(phase2.tpa.permission, "horizon.tpa");
    assert_eq!(phase2.jobs.max_level, 100);
    assert_eq!(phase2.jobs.mining.xp_per_action, 5);
    assert_eq!(phase2.jobs.mining.money_minor_per_action, 2);
    assert_eq!(phase2.jobs.fishing.money_minor_per_action, 5);
    assert_eq!(phase2.jobs.base_level_xp, 100);
    assert_eq!(phase2.jobs.event_history, 4096);
}

#[test]
fn phase2_unknown_and_invalid_keys_are_rejected() {
    let unknown =
        DEFAULT_RULES_TOML.replace("[phase2.homes]", "[phase2.homes]\nbogus_phase2_key = true");
    assert!(WorldRules::from_toml(&unknown).is_err());

    for (from, to) in [
        ("max_homes = 5", "max_homes = 0"),
        ("request_timeout_ticks = 1200", "request_timeout_ticks = 0"),
        ("level_growth_percent = 110", "level_growth_percent = 99"),
        (
            "money_minor_per_action = 2\n\n[phase2.jobs.woodcutting]",
            "money_minor_per_action = -1\n\n[phase2.jobs.woodcutting]",
        ),
        ("event_history = 4096", "event_history = 0"),
    ] {
        let text = DEFAULT_RULES_TOML.replace(from, to);
        assert!(
            WorldRules::from_toml(&text).is_err(),
            "expected `{to}` to be rejected"
        );
    }
}
