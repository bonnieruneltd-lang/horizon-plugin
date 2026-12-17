//! Protocol 763 (Minecraft 1.20.1) payload primitives.
//!
//! Everything here produces or consumes **payload bytes only**: no VarInt
//! frame, no compression and no length prefix. The server integrator (I1) adds
//! the frame before writing to the socket.
//!
//! Packet ids are grouped by state and direction ([`clientbound`],
//! [`serverbound`]); each module's doc comment says which payloads this crate
//! encodes and which ids it only pins for the server to use.
//!
//! Packet ids are sourced from the wiki.vg protocol page as archived for
//! 1.20.1 (protocol 763), sections "Clientbound" / "Serverbound"; the menu type
//! ids come from the same site's `Inventory` page (`minecraft:menu` registry).
//! A fixture change in `tests/fixtures` is a reviewed protocol change.

use crate::item::{ItemNames, SlotStack};
use horizon_nbt::{NamedTag, NbtTag};
use thiserror::Error;

/// Protocol version shipped by 1.20.1.
pub const PROTOCOL_VERSION: i32 = 763;

/// Clientbound play packet ids (protocol 763).
///
/// **Encoded by this crate** (payload builders in [`crate::menu`],
/// [`crate::chat`], [`crate::display`] and [`crate::pack`]): boss bar, clear /
/// subtitle / title text and times, the container/menu packets, resource pack,
/// action bar, system chat, tab-list header/footer, player info and the
/// scoreboard packets.
///
/// **Id only — the payload is a world or connection structure owned by
/// `horizon-server`:** chunk data, update light, join game, block change,
/// section blocks update, acknowledge block change, player position, keep
/// alive, play disconnect and the play ping. The number is pinned here so the
/// server reads it instead of writing it down; `horizon-ui` deliberately does
/// not grow a world payload encoder.
pub mod clientbound {
    /// Acknowledge Block Change — clientbound play `0x06` (body: sequence id).
    pub const ACK_BLOCK_CHANGE: i32 = 0x06;
    /// Block Update (one block change) — clientbound play `0x0A`.
    pub const BLOCK_CHANGE: i32 = 0x0A;
    /// Boss Bar — 1.20.1 clientbound play `0x0B`.
    pub const BOSS_BAR: i32 = 0x0B;
    /// Clear Titles — `0x0E`.
    pub const CLEAR_TITLES: i32 = 0x0E;
    /// Close Container — `0x11`.
    pub const CLOSE_CONTAINER: i32 = 0x11;
    /// Set Container Content — `0x12`.
    pub const SET_CONTAINER_CONTENT: i32 = 0x12;
    /// Set Container Property — `0x13`.
    pub const SET_CONTAINER_PROPERTY: i32 = 0x13;
    /// Set Container Slot — `0x14`.
    pub const SET_CONTAINER_SLOT: i32 = 0x14;
    /// Disconnect (play) — clientbound play `0x1A`; the reason is a chat
    /// component JSON string, not a plain message.
    pub const DISCONNECT: i32 = 0x1A;
    /// Keep Alive — clientbound play `0x23`; a single `Long` the client echoes
    /// on [`serverbound::KEEP_ALIVE`]. The play directions do not share a
    /// number: `0x12` is the echo.
    pub const KEEP_ALIVE: i32 = 0x23;
    /// Chunk Data and Update Light — clientbound play `0x24` (the 763 name: the
    /// packet carries block states, heightmaps, block entities **and** the
    /// chunk's light). Light-only changes reuse [`UPDATE_LIGHT`], which 763 has
    /// as a separate packet.
    pub const CHUNK_DATA: i32 = 0x24;
    /// Update Light — clientbound play `0x27`; light-only changes for an
    /// already-loaded chunk (in 763 both this and [`CHUNK_DATA`] exist).
    pub const UPDATE_LIGHT: i32 = 0x27;
    /// Login (join game) — clientbound play `0x28`; the first play-state
    /// packet, carrying the registry/dimension NBT a world module owns.
    pub const JOIN_GAME: i32 = 0x28;
    /// Open Screen — `0x30` (`0x2F` is Open Book in 763).
    pub const OPEN_SCREEN: i32 = 0x30;
    /// Ping (play) — clientbound play `0x32`; an `Int` the client echoes on
    /// [`serverbound::PONG`]. Distinct from the status-state ping/pong, which
    /// `horizon-server::net::status` owns.
    pub const PING: i32 = 0x32;
    /// Resource Pack — `0x40`.
    pub const RESOURCE_PACK: i32 = 0x40;
    /// Update Section Blocks (section blocks update) — clientbound play
    /// `0x43`; a batch of block changes inside one 16³ section.
    pub const SECTION_BLOCKS_UPDATE: i32 = 0x43;
    /// Set Action Bar Text — `0x46`.
    pub const SET_ACTION_BAR_TEXT: i32 = 0x46;
    /// Set Center Chunk — clientbound play `0x4E`; tells the client which chunk
    /// its view is centred on (pairs with Set Render Distance at `0x4F`).
    pub const SET_CENTER_CHUNK: i32 = 0x4E;
    /// Display Objective — `0x51`.
    pub const DISPLAY_OBJECTIVE: i32 = 0x51;
    /// Update Objectives — `0x58`.
    pub const UPDATE_OBJECTIVES: i32 = 0x58;
    /// Update Score — `0x5B`.
    pub const UPDATE_SCORE: i32 = 0x5B;
    /// Set Subtitle Text — `0x5D`.
    pub const SET_SUBTITLE_TEXT: i32 = 0x5D;
    /// Set Title Text — `0x5F`.
    pub const SET_TITLE_TEXT: i32 = 0x5F;
    /// Set Title Animation Times — `0x60`.
    pub const SET_TITLE_ANIMATION_TIMES: i32 = 0x60;
    /// System Chat Message — `0x64`.
    pub const SYSTEM_CHAT_MESSAGE: i32 = 0x64;
    /// Set Tab List Header And Footer — `0x65`.
    pub const SET_TAB_LIST_HEADER_AND_FOOTER: i32 = 0x65;
    /// Player Info Remove — `0x39`.
    pub const PLAYER_INFO_REMOVE: i32 = 0x39;
    /// Player Info Update — `0x3A`.
    pub const PLAYER_INFO_UPDATE: i32 = 0x3A;
    /// Synchronize Player Position — clientbound play `0x3C`; the teleport is
    /// only complete when the client echoes its teleport id on
    /// [`serverbound::CONFIRM_TELEPORTATION`].
    pub const PLAYER_POSITION: i32 = 0x3C;
}

/// Serverbound play packet ids (protocol 763).
///
/// **Encoded by this crate:** Click Container and the resource-pack response
/// ([`crate::click`], [`crate::pack`]).
///
/// **Id only — the server owns the payload:** confirm teleportation, chat
/// message, client status, keep alive and pong. Protocol 763 has no
/// chunk-acknowledgement packet (chunk batching and its ack arrive with
/// 764 / 1.20.2), so the acknowledgement this table owns is
/// [`CONFIRM_TELEPORTATION`] for [`clientbound::PLAYER_POSITION`].
pub mod serverbound {
    /// Confirm Teleportation — serverbound play `0x00`; echoes the teleport id
    /// from [`clientbound::PLAYER_POSITION`].
    pub const CONFIRM_TELEPORTATION: i32 = 0x00;
    /// Chat Message — serverbound play `0x05`; plain player chat (signed
    /// fields included; commands use Chat Command at `0x04`).
    pub const CHAT_MESSAGE: i32 = 0x05;
    /// Client Status (Client Command) — serverbound play `0x07`; the `VarInt`
    /// action is 0 = perform respawn, 1 = request stats.
    pub const CLIENT_STATUS: i32 = 0x07;
    /// Click Container — `0x0B` (Click Container Button is `0x0A`).
    pub const CLICK_CONTAINER: i32 = 0x0B;
    /// Close Container.
    pub const CLOSE_CONTAINER: i32 = 0x0D;
    /// Use Item On (right/left-click a block).
    pub const USE_ITEM_ON: i32 = 0x37;
    /// Keep Alive — serverbound play `0x12`; the `Long` echo of
    /// [`clientbound::KEEP_ALIVE`].
    pub const KEEP_ALIVE: i32 = 0x12;
    /// Pong (play) — serverbound play `0x20`; echoes the `Int` from
    /// [`clientbound::PING`].
    pub const PONG: i32 = 0x20;
    /// Resource Pack response — `0x24` (single Result VarInt enum in 763).
    pub const RESOURCE_PACK_RESPONSE: i32 = 0x24;
}

/// Documented maximum for a protocol string field.
pub const MAX_STRING_BYTES: usize = 32_767;
/// Documented maximum for a chat component JSON field.
pub const MAX_CHAT_BYTES: usize = 262_144;
/// Documented maximum for an objective/team name (`String (16)`).
pub const MAX_NAME_BYTES: usize = 16;
/// Documented maximum for a score holder name (`String (40)`).
pub const MAX_SCORE_HOLDER_BYTES: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProtoError {
    #[error("payload ended early")]
    Truncated,
    #[error("VarInt is longer than five bytes")]
    VarIntTooLong,
    #[error("string is not valid UTF-8")]
    InvalidUtf8,
    #[error("item registry id {0} is not known to the supplied name table")]
    UnknownItem(i32),
    #[error("resource pack response status {0} does not exist in protocol 763")]
    UnknownPackStatus(i32),
    #[error("slot item count {0} is not a valid 1.20.1 stack size")]
    InvalidCount(i8),
    #[error("trailing bytes after packet payload")]
    TrailingBytes,
}

/// Bounded, panic-free payload writer.
#[derive(Debug, Default)]
pub struct PayloadWriter {
    buf: Vec<u8>,
}

impl PayloadWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            buf: Vec::with_capacity(capacity),
        }
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn into_vec(self) -> Vec<u8> {
        self.buf
    }

    pub fn var_int(&mut self, value: i32) {
        let mut remaining = value as u32;
        loop {
            let byte = (remaining & 0x7F) as u8;
            remaining >>= 7;
            if remaining == 0 {
                self.buf.push(byte);
                return;
            }
            self.buf.push(byte | 0x80);
        }
    }

    /// Writes `value` as a protocol string, truncating on a UTF-8 boundary when
    /// it would exceed `max_bytes`.
    pub fn string_limited(&mut self, value: &str, max_bytes: usize) {
        let bytes = truncate_utf8(value, max_bytes);
        self.var_int(bytes.len() as i32);
        self.buf.extend_from_slice(bytes.as_bytes());
    }

    pub fn string(&mut self, value: &str) {
        self.string_limited(value, MAX_STRING_BYTES);
    }

    /// Writes a chat component. Oversized components are replaced by an empty
    /// component rather than truncated into invalid JSON.
    pub fn chat(&mut self, json: &str) {
        if json.len() > MAX_CHAT_BYTES {
            self.string_limited("{\"text\":\"\"}", MAX_CHAT_BYTES);
        } else {
            self.string_limited(json, MAX_CHAT_BYTES);
        }
    }

    pub fn bool(&mut self, value: bool) {
        self.buf.push(u8::from(value));
    }

    pub fn u8(&mut self, value: u8) {
        self.buf.push(value);
    }

    pub fn i8(&mut self, value: i8) {
        self.buf.push(value as u8);
    }

    pub fn i16(&mut self, value: i16) {
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    pub fn i32(&mut self, value: i32) {
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    /// Non-finite bar health is written as `0.0`, never as a NaN bit pattern.
    pub fn f32(&mut self, value: f32) {
        let value = if value.is_finite() { value } else { 0.0 };
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    pub fn uuid(&mut self, value: [u8; 16]) {
        self.buf.extend_from_slice(&value);
    }

    /// Writes the network NBT tail: a named root tag, or the `TAG_End` sentinel
    /// byte when there is no NBT.
    pub fn nbt(&mut self, tag: Option<&NbtTag>) {
        match tag {
            Some(tag) => {
                let bytes = horizon_nbt::to_bytes(&NamedTag::root(tag.clone()));
                self.buf.extend_from_slice(&bytes);
            }
            None => self.buf.push(0),
        }
    }

    /// Protocol 763 `Slot`: present boolean, item id, count, NBT tail.
    /// Counts outside `1..=127` are written as an empty slot.
    pub fn slot(&mut self, item_id: i32, count: u8, tag: Option<&NbtTag>) {
        if count == 0 || count > 127 || item_id == 0 {
            self.bool(false);
            return;
        }
        self.bool(true);
        self.var_int(item_id);
        self.i8(count as i8);
        self.nbt(tag);
    }
}

fn truncate_utf8(value: &str, max_bytes: usize) -> &str {
    if value.len() <= max_bytes {
        return value;
    }
    let mut end = max_bytes;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

/// Bounded payload reader used for the serverbound click packet.
#[derive(Debug)]
pub struct PayloadReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> PayloadReader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], ProtoError> {
        let end = self.pos.checked_add(count).ok_or(ProtoError::Truncated)?;
        if end > self.bytes.len() {
            return Err(ProtoError::Truncated);
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    pub fn read_u8(&mut self) -> Result<u8, ProtoError> {
        Ok(self.take(1)?[0])
    }

    pub fn read_i8(&mut self) -> Result<i8, ProtoError> {
        Ok(self.read_u8()? as i8)
    }

    pub fn read_bool(&mut self) -> Result<bool, ProtoError> {
        Ok(self.read_u8()? != 0)
    }

    pub fn read_i16(&mut self) -> Result<i16, ProtoError> {
        let bytes = self.take(2)?;
        Ok(i16::from_be_bytes([bytes[0], bytes[1]]))
    }

    pub fn read_var_int(&mut self) -> Result<i32, ProtoError> {
        let mut value: u32 = 0;
        for index in 0..5 {
            let byte = self.read_u8()?;
            value |= u32::from(byte & 0x7F) << (7 * index);
            if byte & 0x80 == 0 {
                return Ok(value as i32);
            }
        }
        Err(ProtoError::VarIntTooLong)
    }

    pub fn read_string(&mut self, max_bytes: usize) -> Result<&'a str, ProtoError> {
        let length = self.read_var_int()?;
        if length < 0 {
            return Err(ProtoError::Truncated);
        }
        let length = length as usize;
        if length > max_bytes {
            return Err(ProtoError::Truncated);
        }
        let bytes = self.take(length)?;
        std::str::from_utf8(bytes).map_err(|_| ProtoError::InvalidUtf8)
    }

    /// Reads the remaining bytes as a network NBT tag (or the `TAG_End`
    /// sentinel). Only valid for the final field of a payload, which is the
    /// layout of the carried item in Click Container.
    pub fn read_nbt_tail(&mut self) -> Result<Option<NbtTag>, ProtoError> {
        if self.pos >= self.bytes.len() {
            return Err(ProtoError::Truncated);
        }
        if self.bytes[self.pos] == 0 {
            self.pos += 1;
            return Ok(None);
        }
        let named =
            horizon_nbt::from_bytes(&self.bytes[self.pos..]).map_err(|_| ProtoError::Truncated)?;
        self.pos = self.bytes.len();
        Ok(Some(named.tag))
    }

    pub fn read_slot(&mut self, names: &dyn ItemNames) -> Result<Option<SlotStack>, ProtoError> {
        if !self.read_bool()? {
            return Ok(None);
        }
        let item_id = self.read_var_int()?;
        let count = self.read_i8()?;
        if count <= 0 {
            return Err(ProtoError::InvalidCount(count));
        }
        let name = names
            .name_of(item_id)
            .ok_or(ProtoError::UnknownItem(item_id))?
            .to_string();
        let nbt = self.read_nbt_tail()?;
        Ok(Some(SlotStack {
            name,
            item_id,
            count: count as u8,
            nbt,
        }))
    }

    pub fn finish(&self) -> Result<(), ProtoError> {
        if self.remaining() == 0 {
            Ok(())
        } else {
            Err(ProtoError::TrailingBytes)
        }
    }
}
