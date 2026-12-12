use horizon_core::config::DEFAULT_RULES_TOML;
use horizon_core::WorldRules;

#[test]
fn shipped_voice_defaults_are_off_and_complete() {
    let voice = WorldRules::shipped().expect("shipped config").phase6.voice;
    assert!(!voice.enabled);
    assert_eq!(voice.bind, "127.0.0.1");
    assert_eq!(voice.port, 24454);
    assert_eq!(voice.protocol_version, 1);
    assert_eq!(voice.sample_rate, 48_000);
    assert_eq!(voice.frame_ms, 20);
    assert_eq!(voice.max_speakers, 64);
    assert_eq!(voice.proximity_radius, 32.0);
    assert_eq!(voice.bitrate, 32_000);
    assert_eq!(voice.session_timeout_ms, 30_000);
}

#[test]
fn unknown_and_invalid_voice_keys_are_rejected() {
    let unknown =
        DEFAULT_RULES_TOML.replace("[phase6.voice]", "[phase6.voice]\nbogus_voice_key = true");
    assert!(WorldRules::from_toml(&unknown).is_err());

    for (from, to) in [
        ("max_speakers = 64", "max_speakers = 0"),
        ("frame_ms = 20", "frame_ms = 5"),
        ("bitrate = 32000", "bitrate = 1000"),
        ("proximity_radius = 32.0", "proximity_radius = 0.0"),
        ("sample_rate = 48000", "sample_rate = 48001"),
    ] {
        let text = DEFAULT_RULES_TOML.replace(from, to);
        assert!(
            WorldRules::from_toml(&text).is_err(),
            "expected `{to}` to be rejected"
        );
    }
}
