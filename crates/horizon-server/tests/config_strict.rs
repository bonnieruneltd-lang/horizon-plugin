//! Strict config contract (ADR-0001 I0 items 1 and 8): one file, strict
//! tables, invalid input exits non-zero naming the file and the field, path
//! resolution independent of the cwd, and every feature flag off.

mod common;

use common::workspace_root;
use horizon_core::config::DEFAULT_RULES_TOML;
use horizon_core::RegionId;
use horizon_server::config::{self, Cli, CliCommand};
use std::path::{Path, PathBuf};

fn write(dir: &Path, text: &str) -> PathBuf {
    let path = dir.join("horizon_world_rules.toml");
    std::fs::write(&path, text).expect("write config");
    path
}

fn must_fail(dir: &Path, text: &str) -> String {
    let path = write(dir, text);
    let message = config::load_path(&path)
        .map(|_| String::new())
        .unwrap_or_else(|error| error.to_string());
    assert!(
        !message.is_empty(),
        "config should have been rejected: {}",
        path.display()
    );
    assert!(
        message.contains(&path.display().to_string()),
        "error must name the file: {message}"
    );
    message
}

fn remove_table(text: &str, header: &str) -> String {
    let mut out = String::new();
    let mut skipping = false;
    for line in text.lines() {
        if line.trim() == header {
            skipping = true;
            continue;
        }
        if skipping && line.starts_with('[') {
            skipping = false;
        }
        if !skipping {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

#[test]
fn shipped_config_loads_with_every_flag_off() {
    let path = workspace_root().join("data/horizon_world_rules.toml");
    let config = config::load_path(&path).expect("shipped config loads");
    assert!(
        config.feature_flags_enabled().is_empty(),
        "I0 must flip no feature flag, got {:?}",
        config.feature_flags_enabled()
    );
    assert_eq!(config.bind.to_string(), "127.0.0.1:25565");
    assert_eq!(config.region_ids, vec![RegionId::new(0)]);
    assert!(config.worker_threads >= 1, "auto worker count resolves");
    assert_eq!(config.shutdown_drain.as_secs(), 5);
    assert_eq!(config.save_interval.as_secs(), 30);
    let line = config.config_line();
    assert!(line.contains("protocol=763"), "{line}");
    assert!(line.contains("flags_enabled=0"), "{line}");
    assert!(line.contains("version=1.20.1"), "{line}");
}

#[test]
fn save_interval_uses_foundation_save_config() {
    let dir = tempfile::tempdir().expect("tempdir");
    let text = DEFAULT_RULES_TOML.replace("interval_secs = 30", "interval_secs = 2");
    assert_ne!(
        text, DEFAULT_RULES_TOML,
        "the configured interval is present"
    );
    let path = write(dir.path(), &text);
    let config = config::load_path(&path).expect("configured save interval loads");
    assert_eq!(config.save_interval.as_secs(), 2);
}

#[test]
fn unknown_field_names_the_file_and_the_field() {
    let dir = tempfile::tempdir().expect("tempdir");
    let text = DEFAULT_RULES_TOML.replace("[server]\n", "[server]\nbogus_server_key = true\n");
    let message = must_fail(dir.path(), &text);
    assert!(
        message.contains("bogus_server_key"),
        "error must name the field: {message}"
    );
}

#[test]
fn a_missing_required_section_is_an_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let text = remove_table(DEFAULT_RULES_TOML, "[server]");
    assert!(!text.contains("[server]"));
    let message = must_fail(dir.path(), &text);
    assert!(
        message.contains("server"),
        "error names the table: {message}"
    );
}

#[test]
fn a_bad_type_is_an_error_naming_the_field() {
    let dir = tempfile::tempdir().expect("tempdir");
    let text = DEFAULT_RULES_TOML.replace("port = 25565", "port = \"25565\"");
    let message = must_fail(dir.path(), &text);
    assert!(message.contains("port"), "error names the field: {message}");
}

#[test]
fn invalid_values_name_the_server_field() {
    let dir = tempfile::tempdir().expect("tempdir");
    for (from, to, field) in [
        (
            "worker_threads = 0",
            "worker_threads = 999",
            "server.worker_threads",
        ),
        (
            "shutdown_drain_secs = 5",
            "shutdown_drain_secs = 0",
            "server.shutdown_drain_secs",
        ),
        (
            "max_connections = 64",
            "max_connections = 0",
            "server.max_connections",
        ),
        ("motd = \"Horizon 1.20.1\"", "motd = \"\"", "server.motd"),
        ("max_players = 20", "max_players = 0", "server.max_players"),
        (
            "bind = \"127.0.0.1\"",
            "bind = \"localhost\"",
            "server.bind",
        ),
        (
            "region_ids = [0]",
            "region_ids = [1, 0]",
            "server.region_ids",
        ),
    ] {
        let text = DEFAULT_RULES_TOML.replace(from, to);
        assert_ne!(
            text, DEFAULT_RULES_TOML,
            "fixture replacement {from} -> {to}"
        );
        let message = must_fail(dir.path(), &text);
        assert!(
            message.contains(field),
            "expected {field:?} in error for {to:?}, got: {message}"
        );
    }
}

#[test]
fn unsupported_schema_or_protocol_is_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let version = DEFAULT_RULES_TOML.replace("config_version = 1", "config_version = 2");
    let message = must_fail(dir.path(), &version);
    assert!(message.contains("meta.config_version"), "{message}");

    let protocol = DEFAULT_RULES_TOML.replace("protocol = 763", "protocol = 764");
    let message = must_fail(dir.path(), &protocol);
    assert!(message.contains("meta.protocol"), "{message}");
}

#[test]
fn a_missing_file_names_the_path() {
    let path = Path::new("/nonexistent/horizon/rules.toml");
    let error = config::load_path(path).expect_err("must fail");
    assert!(matches!(error, config::ConfigError::NotFound { .. }));
    assert!(error
        .to_string()
        .contains("/nonexistent/horizon/rules.toml"));
}

#[test]
fn config_path_resolution_is_cwd_independent() {
    let root = workspace_root();
    let default = config::resolve_config_path_with(None, Path::new("/nonexistent"), &root);
    assert_eq!(default, root.join("data/horizon_world_rules.toml"));

    // A relative argument from an unrelated cwd resolves against the anchor, so
    // the same command finds the same file from any directory.
    let relative = Path::new("data/horizon_world_rules.toml");
    let anchored =
        config::resolve_config_path_with(Some(relative), Path::new("/nonexistent"), &root);
    assert_eq!(anchored, root.join(relative));

    // An existing cwd candidate wins: explicit operator intent.
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(dir.path().join("data")).expect("mkdir");
    let local = dir.path().join(relative);
    std::fs::write(&local, "# local").expect("write");
    let from_cwd = config::resolve_config_path_with(Some(relative), dir.path(), &root);
    assert_eq!(from_cwd, local);

    // An absolute path is used as given.
    let absolute = Path::new("/tmp/elsewhere/rules.toml");
    assert_eq!(
        config::resolve_config_path_with(Some(absolute), dir.path(), &root),
        absolute
    );

    // The process-level helper agrees with the pure one for the default.
    assert!(config::resolve_config_path(None).ends_with("data/horizon_world_rules.toml"));
}

#[test]
fn cli_accepts_only_config_and_reports_help_version() {
    let expect = |args: &[&str]| config::parse_cli(args.iter().map(|arg| arg.to_string()));
    assert_eq!(
        expect(&["--config", "x.toml"]).expect("parse"),
        CliCommand::Run(Cli {
            config: Some(PathBuf::from("x.toml"))
        })
    );
    assert_eq!(
        expect(&["--config=x.toml"]).expect("parse"),
        CliCommand::Run(Cli {
            config: Some(PathBuf::from("x.toml"))
        })
    );
    assert_eq!(expect(&["--help"]).expect("parse"), CliCommand::Help);
    assert_eq!(expect(&["-V"]).expect("parse"), CliCommand::Version);
    assert!(expect(&["--config"]).is_err());
    assert!(expect(&["--config="]).is_err());
    assert!(expect(&["--bogus"]).is_err());
    assert_eq!(expect(&[]).expect("parse"), CliCommand::Run(Cli::default()));
}

#[test]
fn i1_network_keys_are_additive_validated_and_default_safe() {
    use std::time::Duration;
    let dir = tempfile::tempdir().expect("tempdir");

    // Additive: a config without the three I1 keys still loads, with the
    // documented vanilla defaults.
    let without: String = DEFAULT_RULES_TOML
        .lines()
        .filter(|line| {
            !line.starts_with("compression_threshold")
                && !line.starts_with("keep_alive_secs")
                && !line.starts_with("keep_alive_timeout_secs")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let path = write(dir.path(), &without);
    let loaded = config::load_path(&path).expect("defaults apply");
    assert_eq!(loaded.compression_threshold, 256);
    assert_eq!(loaded.keep_alive_interval, Duration::from_secs(15));
    assert_eq!(loaded.keep_alive_timeout, Duration::from_secs(30));

    // `-1` disables compression; the value round-trips into the server config.
    let off =
        DEFAULT_RULES_TOML.replace("compression_threshold = 256", "compression_threshold = -1");
    let path = write(dir.path(), &off);
    assert_eq!(
        config::load_path(&path)
            .expect("-1 is legal")
            .compression_threshold,
        -1
    );

    // Out-of-range values are rejected with the field name in the message.
    for (from, to, field) in [
        (
            "compression_threshold = 256",
            "compression_threshold = -2",
            "server.compression_threshold",
        ),
        (
            "compression_threshold = 256",
            "compression_threshold = 2097152",
            "server.compression_threshold",
        ),
        (
            "keep_alive_secs = 15",
            "keep_alive_secs = 0",
            "server.keep_alive_secs",
        ),
        (
            "keep_alive_secs = 15",
            "keep_alive_secs = 601",
            "server.keep_alive_secs",
        ),
        (
            "keep_alive_timeout_secs = 30",
            "keep_alive_timeout_secs = 10",
            "server.keep_alive_timeout_secs",
        ),
        (
            "keep_alive_timeout_secs = 30",
            "keep_alive_timeout_secs = 3601",
            "server.keep_alive_timeout_secs",
        ),
    ] {
        let message = must_fail(dir.path(), &DEFAULT_RULES_TOML.replace(from, to));
        assert!(
            message.contains(field),
            "expected {field} in the rejection, got: {message}"
        );
    }

    // Still strict: an unknown key in `[server]` is refused, not ignored.
    let unknown = DEFAULT_RULES_TOML.replace(
        "compression_threshold = 256",
        "compression_threshold = 256\ncompression_bomb_allowance = 1",
    );
    let message = must_fail(dir.path(), &unknown);
    assert!(message.contains("compression_bomb_allowance"), "{message}");
}
