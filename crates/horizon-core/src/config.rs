//! Typed world rules. `data/horizon_world_rules.toml` is the shipped default;
//! parsing is strict so a typo can never silently disable a feature.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// The shipped defaults, compiled in so a missing file is a startup error
/// rather than a silent fallback.
pub const DEFAULT_RULES_TOML: &str = include_str!("../../../data/horizon_world_rules.toml");

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldRules {
    pub meta: Meta,
    pub server: ServerSettings,
    pub foundation: Foundation,
    pub phase1: Phase1,
    pub phase2: Phase2,
    pub phase3: Phase3,
    pub phase4: Phase4,
    pub phase5: Phase5,
    pub phase6: Phase6,
    pub redstone: Redstone,
    pub storage: Storage,
    pub datapacks: Datapacks,
    pub telemetry: Telemetry,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meta {
    pub config_version: u32,
    pub minecraft_version: String,
    pub protocol: u32,
    pub datapack_pack_format: u32,
}

/// Server-only settings (`[server]` in `data/horizon_world_rules.toml`).
///
/// ADR-0001 §7 keeps one config source in I0: this table lives in the same file
/// as the world rules, is parsed with `deny_unknown_fields` like every other
/// table, and is required — a config without it is a startup error naming the
/// file and the field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerSettings {
    /// Bind address, an IP literal such as `127.0.0.1` (never a hostname, so
    /// resolution never depends on the host's resolver).
    pub bind: String,
    /// TCP port. `0` asks the OS for an ephemeral port (tests, CI).
    pub port: u16,
    /// Tokio worker threads. `0` means `available_parallelism()` clamped to
    /// `>= 1`; the server binary resolves it, this type only validates it.
    pub worker_threads: usize,
    /// Upper bound on the graceful drain after the first SIGTERM/SIGINT.
    pub shutdown_drain_secs: u64,
    /// Concurrent accepted connections. Further accepts are refused until one
    /// closes, which bounds per-connection memory.
    pub max_connections: u32,
    /// Server-list description as plain text; the server escapes it into a chat
    /// component when it builds the status JSON.
    pub motd: String,
    /// Advertised player slots in the status response.
    pub max_players: u32,
    /// Region ids owned by this process, one actor task each. Strictly
    /// ascending and unique. Empty is the legal N = 0 scheduler set; I2 derives
    /// the real set from the world size.
    pub region_ids: Vec<u32>,
    /// `Set Compression` threshold in payload bytes (I1). `-1` disables
    /// compression, `0` compresses every frame, `1..=2097151` compresses frames
    /// at or above the threshold. Default 256, the vanilla value.
    #[serde(default = "default_compression_threshold")]
    pub compression_threshold: i32,
    /// Seconds between clientbound play keep-alives (I1). Default 15, the
    /// vanilla interval.
    #[serde(default = "default_keep_alive_secs")]
    pub keep_alive_secs: u64,
    /// Seconds an unanswered keep-alive may stay pending before the connection
    /// is disconnected (I1). Default 30: two missed 15-second intervals.
    #[serde(default = "default_keep_alive_timeout_secs")]
    pub keep_alive_timeout_secs: u64,
}

fn default_compression_threshold() -> i32 {
    256
}

fn default_keep_alive_secs() -> u64 {
    15
}

fn default_keep_alive_timeout_secs() -> u64 {
    30
}

impl ServerSettings {
    /// Strict validation. Errors name the failing `server.*` field.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.bind.parse::<std::net::IpAddr>().is_err() {
            return Err(ConfigError::Invalid(format!(
                "server.bind {:?} is not an IP literal",
                self.bind
            )));
        }
        if self.worker_threads > 256 {
            return Err(ConfigError::Invalid(
                "server.worker_threads must be 0 (auto) or 1..=256".into(),
            ));
        }
        if !(1..=600).contains(&self.shutdown_drain_secs) {
            return Err(ConfigError::Invalid(
                "server.shutdown_drain_secs must be in 1..=600".into(),
            ));
        }
        if !(1..=4096).contains(&self.max_connections) {
            return Err(ConfigError::Invalid(
                "server.max_connections must be in 1..=4096".into(),
            ));
        }
        if self.motd.is_empty() || self.motd.len() > 256 {
            return Err(ConfigError::Invalid(
                "server.motd must be 1..=256 bytes".into(),
            ));
        }
        if !(1..=10_000).contains(&self.max_players) {
            return Err(ConfigError::Invalid(
                "server.max_players must be in 1..=10000".into(),
            ));
        }
        if self.region_ids.len() > 1024 {
            return Err(ConfigError::Invalid(
                "server.region_ids must hold at most 1024 ids".into(),
            ));
        }
        if let Some(id) = self.region_ids.iter().find(|id| **id > 1_000_000) {
            return Err(ConfigError::Invalid(format!(
                "server.region_ids id {id} is out of range (<= 1000000)"
            )));
        }
        if self.region_ids.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(ConfigError::Invalid(
                "server.region_ids must be strictly ascending and unique".into(),
            ));
        }
        // A frame payload can never exceed the protocol 763 21-bit length field,
        // so a larger threshold would silently never compress anything.
        if !(-1..=2_097_151).contains(&self.compression_threshold) {
            return Err(ConfigError::Invalid(
                "server.compression_threshold must be -1 (off) or 0..=2097151".into(),
            ));
        }
        if !(1..=600).contains(&self.keep_alive_secs) {
            return Err(ConfigError::Invalid(
                "server.keep_alive_secs must be in 1..=600".into(),
            ));
        }
        if !(self.keep_alive_secs..=3600).contains(&self.keep_alive_timeout_secs) {
            return Err(ConfigError::Invalid(
                "server.keep_alive_timeout_secs must be >= keep_alive_secs and <= 3600".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Foundation {
    pub economy_ledger: bool,
    pub minimessage: bool,
    pub async_save: bool,
    pub block_entities: bool,
    pub region_scheduler: bool,
    pub save: Save,
    pub region: RegionLimits,
    pub permissions: PermissionsConfig,
    pub economy: EconomyConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Save {
    pub interval_secs: u64,
    pub keep_backups: u32,
    pub per_region_files: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegionLimits {
    pub max_queued_tasks_per_region: usize,
    pub tick_rate_hz: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PermissionsConfig {
    pub enabled: bool,
    pub default_group: String,
    pub max_inheritance_depth: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EconomyConfig {
    pub currency: String,
    pub minor_units_per_major: i64,
    pub allow_negative_balances: bool,
    pub journal_fsync: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Phase1 {
    pub leaf_decay: LeafDecaySettings,
    pub vein_miner: VeinMinerSettings,
    pub tree_felling: TreeFellingSettings,
    pub player_heads: PlayerHeadSettings,
    pub road_speed: RoadSpeedSettings,
    pub item_stacking: ItemStackingSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeafDecaySettings {
    pub enabled: bool,
    /// Maximum distance a leaf may be from a log and still persist.
    pub max_distance: u8,
    pub decay_delay_ticks: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VeinMinerSettings {
    pub enabled: bool,
    pub max_blocks: usize,
    pub durability_per_block: u32,
    pub permission: String,
    pub groups: BTreeMap<String, VeinGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VeinGroup {
    pub blocks: Vec<String>,
    /// Optional per-group cap, falling back to `VeinMinerSettings::max_blocks`.
    pub max_blocks: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreeFellingSettings {
    pub enabled: bool,
    pub max_logs: usize,
    pub durability_per_log: u32,
    pub auto_replant: bool,
    pub protect_player_placed: bool,
    pub permission: String,
    /// Log block id -> sapling block id for auto-replant.
    pub saplings: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayerHeadSettings {
    pub enabled: bool,
    pub drop_chance_percent: u8,
    pub looting_bonus_percent: u8,
    pub require_killer: bool,
    pub include_texture: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoadSpeedSettings {
    pub enabled: bool,
    pub apply_to_foot: bool,
    pub max_speed_percent: u32,
    /// Road block id -> speed percent (100 = normal speed).
    pub blocks: BTreeMap<String, u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemStackingSettings {
    pub enabled: bool,
    pub merge_radius: f64,
    pub max_stack: u32,
    pub despawn_ticks: u64,
    pub merge_same_owner_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Phase2 {
    pub homes: HomesSettings,
    pub warps: WarpsSettings,
    pub tpa: TpaSettings,
    pub jobs: JobsSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomesSettings {
    pub enabled: bool,
    pub max_homes: usize,
    pub warmup_ticks: u64,
    pub cooldown_ticks: u64,
    pub default_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarpsSettings {
    pub enabled: bool,
    pub warmup_ticks: u64,
    pub cooldown_ticks: u64,
    pub permission: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TpaSettings {
    pub enabled: bool,
    pub warmup_ticks: u64,
    pub cooldown_ticks: u64,
    pub request_timeout_ticks: u64,
    pub permission: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobsSettings {
    pub enabled: bool,
    pub max_level: u32,
    pub base_level_xp: u64,
    pub level_growth_percent: u32,
    pub max_prestige: u32,
    pub prestige_xp_required: u64,
    pub xp_multiplier_percent_per_prestige: u32,
    pub money_multiplier_percent_per_prestige: u32,
    /// Number of payout event ids retained per player/job for idempotent retry.
    pub event_history: usize,
    pub mining: JobRates,
    pub woodcutting: JobRates,
    pub fishing: JobRates,
    pub building: JobRates,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobRates {
    pub xp_per_action: u64,
    pub money_minor_per_action: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Phase3 {
    pub resource_pack: ResourcePackSettings,
    pub custom_items: CustomItemsSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourcePackSettings {
    pub enabled: bool,
    pub pack_name: String,
    pub description: String,
    pub pack_format: u32,
    pub host: String,
    pub port: u16,
    pub base_url: String,
    pub auto_download: bool,
    pub include_armour: bool,
    pub include_emotes: bool,
    pub blocks: BTreeMap<String, CustomBlockSettings>,
    pub armour: BTreeMap<String, ArmourSettings>,
    pub emotes: BTreeMap<String, EmoteSettings>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomBlockSettings {
    pub note: u8,
    pub instrument: String,
    pub model: String,
    pub texture: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArmourSettings {
    pub model: String,
    pub texture: String,
    /// Vanilla armour layer file stem, e.g. `ruby_layer_1`.
    pub layer_1: String,
    pub layer_2: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmoteSettings {
    pub animation: String,
    pub model: String,
    pub texture: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomItemsSettings {
    pub enabled: bool,
    pub default_max_charges: u32,
    pub default_cooldown_ticks: u64,
    pub definitions: BTreeMap<String, CustomItemSettings>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemActivator {
    RightClick,
    LeftClick,
    Consume,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomItemSettings {
    pub base_item: String,
    pub custom_model_data: i32,
    pub display_name: String,
    pub max_charges: u32,
    pub cooldown_ticks: u64,
    pub activator: ItemActivator,
    pub ability: String,
    pub power: i64,
    pub radius: i64,
    #[serde(default)]
    pub variables: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Phase4 {
    pub gui_spawners: GuiSpawnerSettings,
    pub auto_mines: AutoMineSettings,
    pub storage_networks: StorageNetworkSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuiSpawnerSettings {
    pub enabled: bool,
    pub default_tier: String,
    pub buffer_capacity: u32,
    pub tiers: BTreeMap<String, SpawnerTierSettings>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RedstoneMode {
    Ignore,
    Powered,
    Unpowered,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpawnerTierSettings {
    pub interval_ticks: u32,
    pub items_per_cycle: u32,
    pub xp_per_cycle: u32,
    pub max_buffer: u32,
    pub item: String,
    pub redstone_mode: RedstoneMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutoMineSettings {
    pub enabled: bool,
    pub default_interval_ticks: u32,
    pub max_blocks_per_cycle: u32,
    pub permission: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StorageNetworkSettings {
    pub enabled: bool,
    pub chest_slots: usize,
    pub max_stack: u32,
    pub terminal_permission: String,
    pub sorting_enabled: bool,
    pub misc_fallback: bool,
    pub max_chests_per_network: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Phase5 {
    pub ore_obfuscation: OreObfuscationSettings,
    pub combat_tagging: CombatSettings,
    pub chat_formatting: ChatFormattingSettings,
    pub chunk_pregenerator: PregeneratorSettings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ObfuscationMode {
    Cave,
    Light,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OreObfuscationSettings {
    pub enabled: bool,
    pub mode: ObfuscationMode,
    pub hidden_blocks: Vec<String>,
    pub replacements: Vec<String>,
    pub cave_radius: u8,
    pub light_threshold: u8,
    pub seed: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogoutPenalty {
    None,
    DropItems,
    Kill,
    DropAndKill,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CombatSettings {
    pub enabled: bool,
    pub tag_duration_ticks: u64,
    pub logout_penalty: LogoutPenalty,
    pub prevent_teleport: bool,
    pub xp_loss_percent: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatFormattingSettings {
    pub enabled: bool,
    pub format: String,
    pub max_length: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PregeneratorSettings {
    pub enabled: bool,
    pub chunks_per_tick: u32,
    pub radius_chunks: u32,
    pub pause_when_players_online: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Phase6 {
    pub voice: VoiceSettings,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoiceSettings {
    pub enabled: bool,
    pub bind: String,
    pub port: u16,
    pub protocol_version: u16,
    pub sample_rate: u32,
    pub frame_ms: u16,
    pub max_speakers: usize,
    pub proximity_radius: f32,
    pub jitter_buffer_ms: u16,
    pub session_timeout_ms: u64,
    pub handshake_token: u64,
    pub bitrate: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BoundaryPolicy {
    Lock,
    Defer,
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CrossRegionMove {
    Allow,
    Defer,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Redstone {
    pub faster_redstone: bool,
    pub per_region_tick_budget: u64,
    pub update_depth: u32,
    pub wire_signal_cap: u8,
    pub boundary_policy: BoundaryPolicy,
    pub metrics_enabled: bool,
    pub hotspot_command: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Storage {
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Datapacks {
    pub enabled: bool,
    pub directories: Vec<String>,
    pub minecarts: bool,
    pub timber: bool,
    pub tectonic: bool,
    pub anti_seed_crack: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Telemetry {
    pub tps_metrics: bool,
    pub redstone_hotspots: bool,
}

impl WorldRules {
    /// Parses and validates the shipped defaults.
    pub fn shipped() -> Result<Self, ConfigError> {
        Self::from_toml(DEFAULT_RULES_TOML)
    }

    pub fn from_toml(text: &str) -> Result<Self, ConfigError> {
        let rules: WorldRules = toml::from_str(text).map_err(ConfigError::Parse)?;
        rules.validate()?;
        Ok(rules)
    }

    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path).map_err(ConfigError::Io)?;
        Self::from_toml(&text)
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).expect("WorldRules is always serialisable")
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        self.server.validate()?;
        if self.meta.protocol != 763 {
            return Err(ConfigError::Invalid(
                "meta.protocol must be 763 (1.20.1)".into(),
            ));
        }
        if self.meta.datapack_pack_format != 15 {
            return Err(ConfigError::Invalid(
                "meta.datapack_pack_format must be 15".into(),
            ));
        }
        if self.redstone.per_region_tick_budget == 0 {
            return Err(ConfigError::Invalid(
                "redstone.per_region_tick_budget must be > 0".into(),
            ));
        }
        if self.redstone.wire_signal_cap != 15 {
            return Err(ConfigError::Invalid(
                "redstone.wire_signal_cap must be 15 for parity".into(),
            ));
        }
        if self.redstone.update_depth != 512 {
            return Err(ConfigError::Invalid(
                "redstone.update_depth must be 512 for parity".into(),
            ));
        }
        if self.storage.max_piston_chain == 0 || self.storage.max_piston_chain > 12 {
            return Err(ConfigError::Invalid(
                "storage.max_piston_chain must be in 1..=12".into(),
            ));
        }
        if self.storage.allow_double_chest_half && self.storage.require_both_chest_halves {
            return Err(ConfigError::Invalid(
                "storage.allow_double_chest_half and storage.require_both_chest_halves are mutually exclusive"
                    .into(),
            ));
        }
        if self.foundation.economy.allow_negative_balances {
            return Err(ConfigError::Invalid(
                "foundation.economy.allow_negative_balances is not supported: no negative-balance race".into(),
            ));
        }
        if self.foundation.region.max_queued_tasks_per_region == 0 {
            return Err(ConfigError::Invalid(
                "foundation.region.max_queued_tasks_per_region must be > 0".into(),
            ));
        }
        if !self.foundation.save.per_region_files {
            return Err(ConfigError::Invalid(
                "foundation.save.per_region_files must stay enabled for per-region dirty tracking"
                    .into(),
            ));
        }
        let phase1 = &self.phase1;
        if phase1.leaf_decay.max_distance == 0 || phase1.leaf_decay.max_distance > 15 {
            return Err(ConfigError::Invalid(
                "phase1.leaf_decay.max_distance must be in 1..=15".into(),
            ));
        }
        if phase1.leaf_decay.decay_delay_ticks == 0 {
            return Err(ConfigError::Invalid(
                "phase1.leaf_decay.decay_delay_ticks must be > 0".into(),
            ));
        }
        if phase1.vein_miner.max_blocks == 0 || phase1.vein_miner.durability_per_block == 0 {
            return Err(ConfigError::Invalid(
                "phase1.vein_miner max_blocks and durability_per_block must be > 0".into(),
            ));
        }
        if phase1.vein_miner.groups.is_empty() {
            return Err(ConfigError::Invalid(
                "phase1.vein_miner.groups must not be empty".into(),
            ));
        }
        for (name, group) in &phase1.vein_miner.groups {
            if group.blocks.is_empty() || group.max_blocks == Some(0) {
                return Err(ConfigError::Invalid(format!(
                    "phase1.vein_miner.groups.{name} needs blocks and a positive cap"
                )));
            }
        }
        if phase1.tree_felling.max_logs == 0 || phase1.tree_felling.durability_per_log == 0 {
            return Err(ConfigError::Invalid(
                "phase1.tree_felling max_logs and durability_per_log must be > 0".into(),
            ));
        }
        if phase1.tree_felling.auto_replant && phase1.tree_felling.saplings.is_empty() {
            return Err(ConfigError::Invalid(
                "phase1.tree_felling.saplings must not be empty when auto_replant is on".into(),
            ));
        }
        if phase1.player_heads.drop_chance_percent > 100
            || phase1.player_heads.looting_bonus_percent > 100
        {
            return Err(ConfigError::Invalid(
                "phase1.player_heads percentages must be <= 100".into(),
            ));
        }
        if phase1.road_speed.max_speed_percent < 100 {
            return Err(ConfigError::Invalid(
                "phase1.road_speed.max_speed_percent must be >= 100".into(),
            ));
        }
        if phase1
            .road_speed
            .blocks
            .values()
            .any(|percent| *percent == 0 || *percent > 10_000)
        {
            return Err(ConfigError::Invalid(
                "phase1.road_speed.blocks percentages must be in 1..=10000".into(),
            ));
        }
        if !phase1.item_stacking.merge_radius.is_finite()
            || phase1.item_stacking.merge_radius <= 0.0
        {
            return Err(ConfigError::Invalid(
                "phase1.item_stacking.merge_radius must be positive and finite".into(),
            ));
        }
        if phase1.item_stacking.max_stack == 0 || phase1.item_stacking.max_stack > 127 {
            return Err(ConfigError::Invalid(
                "phase1.item_stacking.max_stack must be in 1..=127".into(),
            ));
        }
        if phase1.item_stacking.despawn_ticks == 0 {
            return Err(ConfigError::Invalid(
                "phase1.item_stacking.despawn_ticks must be > 0".into(),
            ));
        }
        let phase2 = &self.phase2;
        if phase2.homes.max_homes == 0 || phase2.homes.default_name.is_empty() {
            return Err(ConfigError::Invalid(
                "phase2.homes.max_homes and default_name must be non-empty".into(),
            ));
        }
        if phase2.tpa.request_timeout_ticks == 0 {
            return Err(ConfigError::Invalid(
                "phase2.tpa.request_timeout_ticks must be > 0".into(),
            ));
        }
        let jobs = &phase2.jobs;
        if jobs.max_level == 0
            || jobs.base_level_xp == 0
            || jobs.level_growth_percent < 100
            || jobs.prestige_xp_required == 0
            || jobs.event_history == 0
        {
            return Err(ConfigError::Invalid(
                "phase2.jobs level/xp/growth/prestige/history values are invalid".into(),
            ));
        }
        for (name, rates) in [
            ("mining", &jobs.mining),
            ("woodcutting", &jobs.woodcutting),
            ("fishing", &jobs.fishing),
            ("building", &jobs.building),
        ] {
            if rates.money_minor_per_action < 0 {
                return Err(ConfigError::Invalid(format!(
                    "phase2.jobs.{name}.money_minor_per_action must be >= 0"
                )));
            }
        }
        let pack = &self.phase3.resource_pack;
        if pack.pack_format != 15 {
            return Err(ConfigError::Invalid(
                "phase3.resource_pack.pack_format must be 15 (1.20.1)".into(),
            ));
        }
        if pack.pack_name.is_empty() || pack.host.is_empty() || pack.base_url.is_empty() {
            return Err(ConfigError::Invalid(
                "phase3.resource_pack name/host/base_url must be non-empty".into(),
            ));
        }
        for (name, block) in &pack.blocks {
            if block.note > 24 || block.instrument.is_empty() || block.model.is_empty() {
                return Err(ConfigError::Invalid(format!(
                    "phase3.resource_pack.blocks.{name} is invalid"
                )));
            }
        }
        for (name, armour) in &pack.armour {
            if armour.model.is_empty() || armour.texture.is_empty() || armour.layer_1.is_empty() {
                return Err(ConfigError::Invalid(format!(
                    "phase3.resource_pack.armour.{name} is invalid"
                )));
            }
        }
        for (name, emote) in &pack.emotes {
            if emote.animation.is_empty() || emote.model.is_empty() {
                return Err(ConfigError::Invalid(format!(
                    "phase3.resource_pack.emotes.{name} is invalid"
                )));
            }
        }
        let items = &self.phase3.custom_items;
        if items.default_max_charges == 0 {
            return Err(ConfigError::Invalid(
                "phase3.custom_items.default_max_charges must be > 0".into(),
            ));
        }
        for (name, definition) in &items.definitions {
            if name.is_empty()
                || definition.base_item.is_empty()
                || definition.display_name.is_empty()
                || definition.ability.is_empty()
                || definition.max_charges == 0
                || definition.custom_model_data <= 0
                || definition.radius < 0
            {
                return Err(ConfigError::Invalid(format!(
                    "phase3.custom_items.definitions.{name} is invalid"
                )));
            }
        }
        let spawners = &self.phase4.gui_spawners;
        if spawners.buffer_capacity == 0 || spawners.tiers.is_empty() {
            return Err(ConfigError::Invalid(
                "phase4.gui_spawners needs buffer_capacity and tiers".into(),
            ));
        }
        if !spawners.tiers.contains_key(&spawners.default_tier) {
            return Err(ConfigError::Invalid(
                "phase4.gui_spawners.default_tier must exist in tiers".into(),
            ));
        }
        for (name, tier) in &spawners.tiers {
            if tier.interval_ticks == 0
                || tier.items_per_cycle == 0
                || tier.max_buffer == 0
                || tier.item.is_empty()
            {
                return Err(ConfigError::Invalid(format!(
                    "phase4.gui_spawners.tiers.{name} is invalid"
                )));
            }
        }
        if self.phase4.auto_mines.default_interval_ticks == 0
            || self.phase4.auto_mines.max_blocks_per_cycle == 0
        {
            return Err(ConfigError::Invalid(
                "phase4.auto_mines interval and blocks_per_cycle must be > 0".into(),
            ));
        }
        let storage = &self.phase4.storage_networks;
        if storage.chest_slots == 0
            || storage.max_stack == 0
            || storage.max_stack > 127
            || storage.max_chests_per_network == 0
        {
            return Err(ConfigError::Invalid(
                "phase4.storage_networks slot/stack/chest limits are invalid".into(),
            ));
        }
        let obfuscation = &self.phase5.ore_obfuscation;
        if obfuscation.hidden_blocks.is_empty() || obfuscation.replacements.is_empty() {
            return Err(ConfigError::Invalid(
                "phase5.ore_obfuscation hidden_blocks/replacements must not be empty".into(),
            ));
        }
        if obfuscation.cave_radius > 4 || obfuscation.light_threshold > 15 {
            return Err(ConfigError::Invalid(
                "phase5.ore_obfuscation radius/threshold out of range".into(),
            ));
        }
        for replacement in &obfuscation.replacements {
            if obfuscation.hidden_blocks.contains(replacement) {
                return Err(ConfigError::Invalid(
                    "phase5.ore_obfuscation replacement cannot be a hidden block".into(),
                ));
            }
        }
        if self.phase5.combat_tagging.tag_duration_ticks == 0
            || self.phase5.combat_tagging.xp_loss_percent > 100
        {
            return Err(ConfigError::Invalid(
                "phase5.combat_tagging duration/xp loss is invalid".into(),
            ));
        }
        let chat = &self.phase5.chat_formatting;
        if chat.max_length == 0
            || !chat.format.contains("{name}")
            || !chat.format.contains("{message}")
        {
            return Err(ConfigError::Invalid(
                "phase5.chat_formatting needs max_length, {name} and {message}".into(),
            ));
        }
        let pregenerator = &self.phase5.chunk_pregenerator;
        if pregenerator.chunks_per_tick == 0 || pregenerator.radius_chunks == 0 {
            return Err(ConfigError::Invalid(
                "phase5.chunk_pregenerator chunks_per_tick/radius must be > 0".into(),
            ));
        }
        let voice = &self.phase6.voice;
        if voice.bind.is_empty()
            || voice.max_speakers == 0
            || voice.session_timeout_ms == 0
            || !(8_000..=48_000).contains(&voice.sample_rate)
            || !(10..=60).contains(&voice.frame_ms)
            || !voice.proximity_radius.is_finite()
            || voice.proximity_radius <= 0.0
        {
            return Err(ConfigError::Invalid(
                "phase6.voice bind/speaker/sample/frame/radius values are invalid".into(),
            ));
        }
        if voice.bitrate < 6_000 || voice.bitrate > 510_000 {
            return Err(ConfigError::Invalid(
                "phase6.voice.bitrate must be in 6000..=510000".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("config io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("config parse error: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("invalid config: {0}")]
    Invalid(String),
}

impl Default for WorldRules {
    fn default() -> Self {
        Self::shipped().expect("shipped world rules parse")
    }
}
