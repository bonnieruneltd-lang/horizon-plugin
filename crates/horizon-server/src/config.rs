//! Config loading and path resolution (ADR-0001 §7).
//!
//! One config source: `data/horizon_world_rules.toml`, parsed by
//! `horizon_core::WorldRules` with `deny_unknown_fields` on every table. There
//! is no second file and no environment overlay; `--config <path>` replaces the
//! anchored default.
//!
//! The default path is resolved against a **fixed anchor** — the installation
//! root derived from the running executable, with the build-time workspace root
//! as a fallback — never against the process cwd, so the same command resolves
//! the same file from any directory.

use horizon_core::config::{ConfigError as RulesError, ServerSettings};
use horizon_core::{RegionId, WorldRules};
use std::fmt;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;
use thiserror::Error;

/// Default config file, relative to the installation anchor.
pub const DEFAULT_CONFIG: &str = "data/horizon_world_rules.toml";
/// Config schema version this binary understands.
pub const SUPPORTED_CONFIG_VERSION: u32 = 1;

/// A config load or validation failure. Every message names the file, and parse
/// and validation messages name the field.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("config file {} not found", path.display())]
    NotFound { path: PathBuf },
    #[error("config file {}: {message}", path.display())]
    Read { path: PathBuf, message: String },
    #[error("config file {}: {message}", path.display())]
    Parse { path: PathBuf, message: String },
    #[error("config file {}: invalid config: {message}", path.display())]
    Invalid { path: PathBuf, message: String },
    #[error("config file {}: field {field}: {message}", path.display())]
    Field {
        path: PathBuf,
        field: &'static str,
        message: String,
    },
}

/// Command line. `--config` is the only knob: everything else is in the
/// `[server]` table, so there is exactly one precedence rule.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cli {
    pub config: Option<PathBuf>,
}

/// What the command line asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCommand {
    Run(Cli),
    Help,
    Version,
}

/// Command line parse failure (exit code 2, like other CLI misuse).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliError(pub String);

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CliError {}

/// Usage text printed for `--help` and on a usage error.
pub const USAGE: &str = "\
usage: horizon-server [--config <path>]

  --config <path>   world-rules TOML to load (default: the anchored
                    data/horizon_world_rules.toml, relative to the installation
                    root, never the current directory)
  -h, --help        print this help and exit 0
  -V, --version     print the version and exit 0

Exit codes: 0 clean shutdown, 1 config/start failure, 2 usage error or a
second SIGTERM/SIGINT during the drain.";

/// Parses the argument list (without argv[0]).
pub fn parse_cli(args: impl IntoIterator<Item = String>) -> Result<CliCommand, CliError> {
    let mut cli = Cli::default();
    let mut args = args.into_iter();
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--config" => {
                let value = args
                    .next()
                    .ok_or_else(|| CliError("--config needs a path".to_string()))?;
                cli.config = Some(PathBuf::from(value));
            }
            "-h" | "--help" => return Ok(CliCommand::Help),
            "-V" | "--version" => return Ok(CliCommand::Version),
            other if other.starts_with("--config=") => {
                let value = &other["--config=".len()..];
                if value.is_empty() {
                    return Err(CliError("--config needs a path".to_string()));
                }
                cli.config = Some(PathBuf::from(value));
            }
            other => return Err(CliError(format!("unknown argument {other}"))),
        }
    }
    Ok(CliCommand::Run(cli))
}

/// The installation root: `<root>/target/<profile>/horizon-server` resolves to
/// `<root>`, falling back to the workspace root baked in at build time. This is
/// the anchor the default config path is resolved against.
pub fn installation_root() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        let candidate = exe
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        if let Some(root) = candidate {
            if root.join(DEFAULT_CONFIG).is_file() {
                return root;
            }
        }
    }
    workspace_root()
}

/// The workspace root this crate was built in (`CARGO_MANIFEST_DIR/../..`).
pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Resolves the config path without consulting the cwd for the default.
///
/// An absolute `--config` is used as given. A relative one is tried against the
/// cwd first (explicit operator intent), then against the installation anchor,
/// so `--config data/horizon_world_rules.toml` works from any directory.
pub fn resolve_config_path(arg: Option<&Path>) -> PathBuf {
    resolve_config_path_with(arg, Path::new("."), &installation_root())
}

/// Pure form of [`resolve_config_path`] for tests.
pub fn resolve_config_path_with(arg: Option<&Path>, cwd: &Path, anchor: &Path) -> PathBuf {
    match arg {
        None => anchor.join(DEFAULT_CONFIG),
        Some(path) if path.is_absolute() => path.to_path_buf(),
        Some(path) => {
            let from_cwd = cwd.join(path);
            if from_cwd.is_file() {
                return from_cwd;
            }
            let from_anchor = anchor.join(path);
            if from_anchor.is_file() {
                return from_anchor;
            }
            // Neither exists: report the anchored path, which is the
            // cwd-independent answer for this installation.
            from_anchor
        }
    }
}

/// A fully resolved, validated server configuration.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Resolved config file path (named in every error and in the startup log).
    pub path: PathBuf,
    pub rules: WorldRules,
    /// `[server].bind` + `[server].port`, resolved once at startup.
    pub bind: SocketAddr,
    /// Resolved tokio worker count (`[server].worker_threads = 0` means auto).
    pub worker_threads: usize,
    pub shutdown_drain: Duration,
    /// `[foundation.save].interval_secs`; shipped default is 30 seconds.
    pub save_interval: Duration,
    pub max_connections: usize,
    pub motd: String,
    pub max_players: u32,
    pub region_ids: Vec<RegionId>,
    /// `[server].compression_threshold`: `-1` disables compression, otherwise
    /// `Set Compression` is sent with this threshold. Resolved to `Option<i32>`
    /// by [`crate::net::compression::mode`] at the use site.
    pub compression_threshold: i32,
    /// `[server].keep_alive_secs`: clientbound play keep-alive interval.
    pub keep_alive_interval: Duration,
    /// `[server].keep_alive_timeout_secs`: deadline for an unanswered
    /// keep-alive before the connection is disconnected.
    pub keep_alive_timeout: Duration,
}

impl ServerConfig {
    /// Cross-field checks the pure TOML validation cannot do (protocol/version
    /// pairing, address resolution) plus the derived values.
    pub fn from_rules(path: PathBuf, rules: WorldRules) -> Result<Self, ConfigError> {
        if rules.meta.config_version != SUPPORTED_CONFIG_VERSION {
            return Err(ConfigError::Field {
                path,
                field: "meta.config_version",
                message: format!(
                    "version {} is not supported (this binary reads {SUPPORTED_CONFIG_VERSION})",
                    rules.meta.config_version
                ),
            });
        }
        if i64::from(rules.meta.protocol) != i64::from(horizon_ui::PROTOCOL_VERSION) {
            return Err(ConfigError::Field {
                path,
                field: "meta.protocol",
                message: format!(
                    "must be {} to match the horizon-ui protocol",
                    horizon_ui::PROTOCOL_VERSION
                ),
            });
        }
        if !(1..=3600).contains(&rules.foundation.save.interval_secs) {
            return Err(ConfigError::Field {
                path,
                field: "foundation.save.interval_secs",
                message: "must be in 1..=3600".to_string(),
            });
        }
        let settings: &ServerSettings = &rules.server;
        let bind = format!("{}:{}", settings.bind, settings.port)
            .parse::<SocketAddr>()
            .map_err(|error| ConfigError::Field {
                path: path.clone(),
                field: "server.bind/server.port",
                message: format!(
                    "{:?}:{} is not a socket address ({error})",
                    settings.bind, settings.port
                ),
            })?;
        Ok(Self {
            path,
            bind,
            worker_threads: resolve_worker_threads(settings.worker_threads),
            shutdown_drain: Duration::from_secs(settings.shutdown_drain_secs),
            save_interval: Duration::from_secs(rules.foundation.save.interval_secs),
            max_connections: settings.max_connections as usize,
            motd: settings.motd.clone(),
            max_players: settings.max_players,
            compression_threshold: settings.compression_threshold,
            keep_alive_interval: Duration::from_secs(settings.keep_alive_secs),
            keep_alive_timeout: Duration::from_secs(settings.keep_alive_timeout_secs),
            region_ids: settings
                .region_ids
                .iter()
                .map(|id| RegionId::new(*id))
                .collect(),
            rules,
        })
    }

    /// Gameplay feature flags that are on. I0 ships zero; the startup log and
    /// the tests assert it, so a flag cannot be flipped by accident.
    pub fn feature_flags_enabled(&self) -> Vec<&'static str> {
        let rules = &self.rules;
        let flags = [
            ("phase1.leaf_decay", rules.phase1.leaf_decay.enabled),
            ("phase1.vein_miner", rules.phase1.vein_miner.enabled),
            ("phase1.tree_felling", rules.phase1.tree_felling.enabled),
            ("phase1.player_heads", rules.phase1.player_heads.enabled),
            ("phase1.road_speed", rules.phase1.road_speed.enabled),
            ("phase1.item_stacking", rules.phase1.item_stacking.enabled),
            ("phase2.homes", rules.phase2.homes.enabled),
            ("phase2.warps", rules.phase2.warps.enabled),
            ("phase2.tpa", rules.phase2.tpa.enabled),
            ("phase2.jobs", rules.phase2.jobs.enabled),
            ("phase3.resource_pack", rules.phase3.resource_pack.enabled),
            ("phase3.custom_items", rules.phase3.custom_items.enabled),
            ("phase4.gui_spawners", rules.phase4.gui_spawners.enabled),
            ("phase4.auto_mines", rules.phase4.auto_mines.enabled),
            (
                "phase4.storage_networks",
                rules.phase4.storage_networks.enabled,
            ),
            (
                "phase5.ore_obfuscation",
                rules.phase5.ore_obfuscation.enabled,
            ),
            ("phase5.combat_tagging", rules.phase5.combat_tagging.enabled),
            (
                "phase5.chat_formatting",
                rules.phase5.chat_formatting.enabled,
            ),
            (
                "phase5.chunk_pregenerator",
                rules.phase5.chunk_pregenerator.enabled,
            ),
            ("phase6.voice", rules.phase6.voice.enabled),
            ("redstone.faster_redstone", rules.redstone.faster_redstone),
            ("storage.pushable_storage", rules.storage.pushable_storage),
        ];
        flags
            .iter()
            .filter(|(_, enabled)| *enabled)
            .map(|(name, _)| *name)
            .collect()
    }

    /// One startup log line showing exactly what was loaded.
    pub fn config_line(&self) -> String {
        format!(
            "config path={} protocol={} version={} bind={} workers={} regions={} \
             max_connections={} max_players={} drain={}s save_interval={}s compression_threshold={} \
             keep_alive={}s/{}s motd={:?} flags_enabled={}",
            self.path.display(),
            self.rules.meta.protocol,
            self.rules.meta.minecraft_version,
            self.bind,
            self.worker_threads,
            self.region_ids.len(),
            self.max_connections,
            self.max_players,
            self.shutdown_drain.as_secs(),
            self.save_interval.as_secs(),
            self.compression_threshold,
            self.keep_alive_interval.as_secs(),
            self.keep_alive_timeout.as_secs(),
            self.motd,
            self.feature_flags_enabled().len()
        )
    }
}

/// Resolves `[server].worker_threads`: `0` means
/// `available_parallelism()` clamped to `>= 1`.
pub fn resolve_worker_threads(requested: usize) -> usize {
    if requested > 0 {
        return requested;
    }
    std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1)
        .max(1)
}

/// Loads and validates the config named by the command line, or the anchored
/// default.
pub fn load(cli: &Cli) -> Result<ServerConfig, ConfigError> {
    load_path(&resolve_config_path(cli.config.as_deref()))
}

/// Loads and validates a specific path (absolute in tests).
pub fn load_path(path: &Path) -> Result<ServerConfig, ConfigError> {
    if !path.is_file() {
        return Err(ConfigError::NotFound {
            path: path.to_path_buf(),
        });
    }
    let text = std::fs::read_to_string(path).map_err(|error| ConfigError::Read {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;
    let rules = WorldRules::from_toml(&text).map_err(|error| map_rules_error(path, error))?;
    ServerConfig::from_rules(path.to_path_buf(), rules)
}

fn map_rules_error(path: &Path, error: RulesError) -> ConfigError {
    match error {
        RulesError::Io(io) if io.kind() == std::io::ErrorKind::NotFound => ConfigError::NotFound {
            path: path.to_path_buf(),
        },
        RulesError::Io(io) => ConfigError::Read {
            path: path.to_path_buf(),
            message: io.to_string(),
        },
        RulesError::Parse(parse) => ConfigError::Parse {
            path: path.to_path_buf(),
            message: parse.to_string(),
        },
        RulesError::Invalid(message) => ConfigError::Invalid {
            path: path.to_path_buf(),
            message,
        },
    }
}
