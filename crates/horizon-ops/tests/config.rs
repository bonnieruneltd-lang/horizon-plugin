use horizon_core::config::DEFAULT_RULES_TOML;
use horizon_core::WorldRules;

#[test]
fn shipped_phase5_defaults_are_off_and_complete() {
    let phase5 = WorldRules::shipped().expect("shipped config").phase5;
    assert!(!phase5.ore_obfuscation.enabled);
    assert!(!phase5.combat_tagging.enabled);
    assert!(!phase5.chat_formatting.enabled);
    assert!(!phase5.chunk_pregenerator.enabled);

    assert_eq!(
        phase5.ore_obfuscation.mode,
        horizon_core::config::ObfuscationMode::Cave
    );
    assert_eq!(phase5.ore_obfuscation.hidden_blocks.len(), 18);
    assert_eq!(phase5.ore_obfuscation.replacements.len(), 6);
    assert_eq!(phase5.ore_obfuscation.light_threshold, 8);
    assert_eq!(phase5.combat_tagging.tag_duration_ticks, 300);
    assert_eq!(
        phase5.combat_tagging.logout_penalty,
        horizon_core::config::LogoutPenalty::DropAndKill
    );
    assert_eq!(
        phase5.chat_formatting.format,
        "{prefix}{name}{suffix}: {message}"
    );
    assert_eq!(phase5.chunk_pregenerator.chunks_per_tick, 4);
    assert_eq!(phase5.chunk_pregenerator.radius_chunks, 8);
}

#[test]
fn unknown_and_invalid_phase5_keys_are_rejected() {
    let unknown = DEFAULT_RULES_TOML.replace(
        "[phase5.ore_obfuscation]",
        "[phase5.ore_obfuscation]\nbogus_ops_key = true",
    );
    assert!(WorldRules::from_toml(&unknown).is_err());

    for (from, to) in [
        ("cave_radius = 1", "cave_radius = 5"),
        ("light_threshold = 8", "light_threshold = 16"),
        ("xp_loss_percent = 50", "xp_loss_percent = 101"),
        ("chunks_per_tick = 4", "chunks_per_tick = 0"),
        (
            "format = \"{prefix}{name}{suffix}: {message}\"",
            "format = \"{prefix}{name}{suffix}\"",
        ),
        (
            "replacements = [\n    \"minecraft:stone\",",
            "replacements = [\n    \"minecraft:coal_ore\",",
        ),
    ] {
        let text = DEFAULT_RULES_TOML.replace(from, to);
        assert!(
            WorldRules::from_toml(&text).is_err(),
            "expected `{to}` to be rejected"
        );
    }
}
