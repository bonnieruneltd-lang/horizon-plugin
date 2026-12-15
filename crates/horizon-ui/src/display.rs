//! Tab list, scoreboard, title and boss-bar view models.
//!
//! Every model is a pure value: it borrows nothing, owns no locks and can be
//! rendered to a plain-text fallback that carries the same information as the
//! packet fields (including colour and division names).

use crate::chat::ChatLine;
use crate::proto::{PayloadWriter, MAX_NAME_BYTES, MAX_SCORE_HOLDER_BYTES};
use thiserror::Error;

/// 1.20.1 game mode as shown in the player list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameMode {
    Survival,
    Creative,
    Adventure,
    Spectator,
}

impl GameMode {
    pub fn id(self) -> u8 {
        match self {
            Self::Survival => 0,
            Self::Creative => 1,
            Self::Adventure => 2,
            Self::Spectator => 3,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Survival => "survival",
            Self::Creative => "creative",
            Self::Adventure => "adventure",
            Self::Spectator => "spectator",
        }
    }
}

/// One tab-list row.
///
/// `uuid` is required to encode the player-info payload: the client keys rows by
/// UUID, so an entry without one cannot be rendered and is reported as an error
/// instead of silently hiding a player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabEntry {
    pub name: String,
    pub latency_ms: i32,
    pub game_mode: GameMode,
    pub uuid: Option<[u8; 16]>,
    /// Optional display name shown instead of `name`.
    pub display_name: Option<ChatLine>,
    /// `false` keeps the player online but hidden from the list.
    pub listed: bool,
}

impl TabEntry {
    pub fn new(name: impl Into<String>, latency_ms: i32, game_mode: GameMode) -> Self {
        Self {
            name: name.into(),
            latency_ms,
            game_mode,
            uuid: None,
            display_name: None,
            listed: true,
        }
    }

    pub fn with_uuid(mut self, uuid: [u8; 16]) -> Self {
        self.uuid = Some(uuid);
        self
    }

    pub fn with_display_name(mut self, display_name: ChatLine) -> Self {
        self.display_name = Some(display_name);
        self
    }

    pub fn with_listed(mut self, listed: bool) -> Self {
        self.listed = listed;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TabListUiError {
    #[error("tab entry `{0}` has no UUID and cannot be sent in Player Info Update")]
    MissingUuid(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabList {
    pub header: ChatLine,
    pub footer: ChatLine,
    pub entries: Vec<TabEntry>,
}

impl TabList {
    pub fn new(header: ChatLine, footer: ChatLine) -> Self {
        Self {
            header,
            footer,
            entries: Vec::new(),
        }
    }

    pub fn with_entries(mut self, entries: Vec<TabEntry>) -> Self {
        self.entries = entries;
        self
    }

    pub fn to_plain(&self) -> String {
        let mut out = format!(
            "header: {}\nfooter: {}",
            self.header.plain, self.footer.plain
        );
        for entry in &self.entries {
            let shown = entry
                .display_name
                .as_ref()
                .map(|line| line.plain.as_str())
                .unwrap_or(entry.name.as_str());
            out.push_str(&format!(
                "\n{} ({} ms, {}",
                shown,
                entry.latency_ms,
                entry.game_mode.as_str()
            ));
            if shown != entry.name {
                out.push_str(&format!(", profile {}", entry.name));
            }
            if !entry.listed {
                out.push_str(", unlisted");
            }
            out.push(')');
        }
        out
    }

    /// Player Info Update payload (`0x3A`) for every entry.
    ///
    /// Actions sent: add player (`0x01`), game mode, listed, latency and — only
    /// when at least one row has one — display name. Profile properties (skin
    /// blobs) are join-path data and are sent as an empty array. An entry
    /// without a UUID is an error, never a silently omitted player.
    pub fn encode_entries_payload(&self) -> Result<Vec<u8>, TabListUiError> {
        const ADD_PLAYER: u8 = 0x01;
        const GAME_MODE: u8 = 0x04;
        const LISTED: u8 = 0x08;
        const LATENCY: u8 = 0x10;
        const DISPLAY_NAME: u8 = 0x20;

        let has_display_name = self
            .entries
            .iter()
            .any(|entry| entry.display_name.is_some());
        let mut actions = ADD_PLAYER | GAME_MODE | LISTED | LATENCY;
        if has_display_name {
            actions |= DISPLAY_NAME;
        }
        let mut writer = PayloadWriter::with_capacity(self.entries.len() * 64 + 8);
        writer.u8(actions);
        writer.var_int(self.entries.len() as i32);
        for entry in &self.entries {
            let uuid = entry
                .uuid
                .ok_or_else(|| TabListUiError::MissingUuid(entry.name.clone()))?;
            writer.uuid(uuid);
            writer.string_limited(&entry.name, MAX_NAME_BYTES);
            writer.var_int(0);
            writer.var_int(i32::from(entry.game_mode.id()));
            writer.bool(entry.listed);
            writer.var_int(entry.latency_ms.max(0));
            if has_display_name {
                match &entry.display_name {
                    Some(line) => {
                        writer.bool(true);
                        writer.chat(&line.json);
                    }
                    None => writer.bool(false),
                }
            }
        }
        Ok(writer.into_vec())
    }

    /// Player Info Remove payload (`0x39`).
    pub fn encode_remove_payload(uuids: &[[u8; 16]]) -> Vec<u8> {
        let mut writer = PayloadWriter::with_capacity(uuids.len() * 16 + 4);
        writer.var_int(uuids.len() as i32);
        for uuid in uuids {
            writer.uuid(*uuid);
        }
        writer.into_vec()
    }

    /// Set Tab List Header And Footer payload (`0x65`).
    pub fn encode_payload(&self) -> Vec<u8> {
        let mut writer =
            PayloadWriter::with_capacity(self.header.json.len() + self.footer.json.len() + 8);
        writer.chat(&self.header.json);
        writer.chat(&self.footer.json);
        writer.into_vec()
    }
}

/// Scoreboard position ids from protocol 763.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScoreboardPosition {
    List,
    Sidebar,
    BelowName,
}

impl ScoreboardPosition {
    pub fn id(self) -> i8 {
        match self {
            Self::List => 0,
            Self::Sidebar => 1,
            Self::BelowName => 2,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Sidebar => "sidebar",
            Self::BelowName => "below_name",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoreEntry {
    pub name: String,
    pub value: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scoreboard {
    pub objective: String,
    /// Sidebar/slot title shown to the player.
    pub title: ChatLine,
    pub position: ScoreboardPosition,
    pub entries: Vec<ScoreEntry>,
}

impl Scoreboard {
    pub fn new(
        objective: impl Into<String>,
        title: ChatLine,
        position: ScoreboardPosition,
    ) -> Self {
        Self {
            objective: objective.into(),
            title,
            position,
            entries: Vec::new(),
        }
    }

    pub fn with_entries(mut self, entries: Vec<ScoreEntry>) -> Self {
        self.entries = entries;
        self
    }

    pub fn to_plain(&self) -> String {
        let mut out = format!(
            "objective: {} ({}) — {}\n",
            self.objective,
            self.position.as_str(),
            self.title.plain
        );
        for entry in &self.entries {
            out.push_str(&format!("{}: {}\n", entry.name, entry.value));
        }
        out
    }

    /// Display Objective payload (`0x51`): position and objective name.
    pub fn encode_payload(&self) -> Vec<u8> {
        let mut writer = PayloadWriter::with_capacity(32);
        writer.i8(self.position.id());
        writer.string_limited(&self.objective, MAX_NAME_BYTES);
        writer.into_vec()
    }

    /// Update Objectives payload (`0x58`, mode 0 = create).
    pub fn encode_objective(&self) -> Vec<u8> {
        let mut writer = PayloadWriter::with_capacity(self.title.json.len() + 24);
        writer.string_limited(&self.objective, MAX_NAME_BYTES);
        writer.i8(0);
        writer.chat(&self.title.json);
        writer.var_int(0);
        writer.into_vec()
    }

    /// Update Score payload (`0x5B`) for one entry, or `None` when the index is
    /// out of range (never a panic).
    pub fn encode_score(&self, index: usize) -> Option<Vec<u8>> {
        let entry = self.entries.get(index)?;
        let mut writer = PayloadWriter::with_capacity(entry.name.len() + self.objective.len() + 16);
        writer.string_limited(&entry.name, MAX_SCORE_HOLDER_BYTES);
        writer.var_int(0);
        writer.string_limited(&self.objective, MAX_NAME_BYTES);
        writer.var_int(entry.value);
        Some(writer.into_vec())
    }
}

/// Title/subtitle plus animation timing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Title {
    pub title: ChatLine,
    pub subtitle: Option<ChatLine>,
    pub fade_in: i32,
    pub stay: i32,
    pub fade_out: i32,
}

impl Title {
    /// Vanilla default timing: 10 ticks in, 70 ticks stay, 20 ticks out.
    pub fn new(title: ChatLine) -> Self {
        Self {
            title,
            subtitle: None,
            fade_in: 10,
            stay: 70,
            fade_out: 20,
        }
    }

    pub fn with_subtitle(mut self, subtitle: ChatLine) -> Self {
        self.subtitle = Some(subtitle);
        self
    }

    pub fn with_times(mut self, fade_in: i32, stay: i32, fade_out: i32) -> Self {
        self.fade_in = fade_in;
        self.stay = stay;
        self.fade_out = fade_out;
        self
    }

    pub fn to_plain(&self) -> String {
        format!(
            "title: {} | subtitle: {} | fade in/out: {}/{}/{} ticks",
            self.title.plain,
            self.subtitle
                .as_ref()
                .map(|line| line.plain.as_str())
                .unwrap_or(""),
            self.fade_in,
            self.stay,
            self.fade_out
        )
    }

    /// Set Title Text payload (`0x5F`).
    pub fn encode_payload(&self) -> Vec<u8> {
        let mut writer = PayloadWriter::with_capacity(self.title.json.len() + 4);
        writer.chat(&self.title.json);
        writer.into_vec()
    }

    /// Set Subtitle Text payload (`0x5D`), if a subtitle is set.
    pub fn encode_subtitle(&self) -> Option<Vec<u8>> {
        let subtitle = self.subtitle.as_ref()?;
        let mut writer = PayloadWriter::with_capacity(subtitle.json.len() + 4);
        writer.chat(&subtitle.json);
        Some(writer.into_vec())
    }

    /// Set Title Animation Times payload (`0x60`).
    pub fn encode_times(&self) -> Vec<u8> {
        let mut writer = PayloadWriter::with_capacity(12);
        writer.i32(self.fade_in.max(0));
        writer.i32(self.stay.max(0));
        writer.i32(self.fade_out.max(0));
        writer.into_vec()
    }

    /// Clear Titles payload (`0x0E`); `reset` also clears the timing.
    pub fn encode_clear(&self, reset: bool) -> Vec<u8> {
        let mut writer = PayloadWriter::with_capacity(1);
        writer.bool(reset);
        writer.into_vec()
    }
}

/// Boss-bar colour ids from protocol 763.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BossBarColor {
    Pink,
    Blue,
    Red,
    Green,
    Yellow,
    Purple,
    White,
}

impl BossBarColor {
    pub fn id(self) -> i32 {
        match self {
            Self::Pink => 0,
            Self::Blue => 1,
            Self::Red => 2,
            Self::Green => 3,
            Self::Yellow => 4,
            Self::Purple => 5,
            Self::White => 6,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pink => "pink",
            Self::Blue => "blue",
            Self::Red => "red",
            Self::Green => "green",
            Self::Yellow => "yellow",
            Self::Purple => "purple",
            Self::White => "white",
        }
    }
}

/// Boss-bar division ids from protocol 763.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BossBarDivision {
    None,
    Six,
    Ten,
    Twelve,
    Twenty,
}

impl BossBarDivision {
    pub fn id(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Six => 1,
            Self::Ten => 2,
            Self::Twelve => 3,
            Self::Twenty => 4,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Six => "6",
            Self::Ten => "10",
            Self::Twelve => "12",
            Self::Twenty => "20",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BossBar {
    /// Stable bar id; the same id updates or removes the bar.
    pub id: [u8; 16],
    pub title: ChatLine,
    /// Clamped to `0.0..=1.0` when encoded.
    pub health: f32,
    pub color: BossBarColor,
    pub division: BossBarDivision,
    pub darken_sky: bool,
    pub dragon_bar: bool,
    pub create_fog: bool,
}

impl BossBar {
    pub fn new(id: [u8; 16], title: ChatLine, health: f32) -> Self {
        Self {
            id,
            title,
            health,
            color: BossBarColor::Pink,
            division: BossBarDivision::None,
            darken_sky: false,
            dragon_bar: false,
            create_fog: false,
        }
    }

    pub fn flags(&self) -> u8 {
        u8::from(self.darken_sky)
            | (u8::from(self.dragon_bar) << 1)
            | (u8::from(self.create_fog) << 2)
    }

    pub fn to_plain(&self) -> String {
        format!(
            "boss bar {}: {} ({:.0}%, colour {}, division {}, darken={} dragon={} fog={})",
            hex_id(&self.id),
            self.title.plain,
            self.health.clamp(0.0, 1.0) * 100.0,
            self.color.as_str(),
            self.division.as_str(),
            self.darken_sky,
            self.dragon_bar,
            self.create_fog
        )
    }

    /// Boss Bar payload (`0x0B`, action 0 = add).
    pub fn encode_payload(&self) -> Vec<u8> {
        let mut writer = PayloadWriter::with_capacity(self.title.json.len() + 40);
        writer.uuid(self.id);
        writer.var_int(0);
        writer.chat(&self.title.json);
        writer.f32(self.health.clamp(0.0, 1.0));
        writer.var_int(self.color.id());
        writer.var_int(self.division.id());
        writer.u8(self.flags());
        writer.into_vec()
    }

    /// Boss Bar payload (`0x0B`, action 1 = remove).
    pub fn encode_remove(&self) -> Vec<u8> {
        let mut writer = PayloadWriter::with_capacity(17);
        writer.uuid(self.id);
        writer.var_int(1);
        writer.into_vec()
    }
}

fn hex_id(id: &[u8; 16]) -> String {
    let mut out = String::with_capacity(36);
    for (index, byte) in id.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        out.push_str(&format!("{byte:02x}"));
    }
    out
}
