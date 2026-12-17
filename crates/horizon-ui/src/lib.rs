//! Horizon UI: view models and protocol 763 payload encoders.
//!
//! Presentation only. Every view model is a pure value derived from a library
//! type, carries a plain-text fallback ([`ChatLine::to_plain`], `to_plain()` on
//! each panel) and can be encoded into clientbound payload bytes without
//! locking, I/O or panics. Framing, compression and the protocol state machine
//! belong to `horizon-server` (I1); this crate never depends on it.
//!
//! ```
//! use horizon_text::Component;
//! use horizon_ui::ChatLine;
//!
//! let line = ChatLine::from_component(&Component::plain("hello"));
//! assert_eq!(line.to_plain(), "hello");
//! assert!(!line.encode_payload().is_empty());
//! ```

mod chat;
mod click;
mod custom;
mod display;
mod item;
mod menu;
mod pack;
mod panel;
mod proto;

pub use chat::{escape_markup, format_player_chat, ActionBar, ChatLine, ChatUiError};
pub use click::{
    mode, ClickOutcome, ClickWindow, ContainerView, RejectReason, SlotChange, WindowSession,
    MAX_VIEW_SLOTS, OUTSIDE_SLOT,
};
pub use custom::{CustomItemView, CustomItemViewError};
pub use display::{
    BossBar, BossBarColor, BossBarDivision, GameMode, ScoreEntry, Scoreboard, ScoreboardPosition,
    TabEntry, TabList, TabListUiError, Title,
};
pub use item::{
    canonical_nbt, identity_hash, identity_hash_hex, ItemIdentity, ItemIds, ItemNames, SlotStack,
    MAX_STACK,
};
pub use menu::{
    ContainerPacket, ContainerUpdate, ContainerWindow, MenuSlot, MenuSlotUpdate, MenuType,
    MenuUpdate, MenuUpdateError, MenuWindow,
};
pub use pack::{
    PackPrompt, PackRepublish, PackResponse, PackResponseStatus, PackSession, PackStatus,
    PackUiError,
};
pub use panel::{SpawnerMenu, TerminalEntryView, TerminalMenu};
pub use proto::{
    clientbound, serverbound, PayloadReader, PayloadWriter, ProtoError, MAX_CHAT_BYTES,
    MAX_NAME_BYTES, MAX_SCORE_HOLDER_BYTES, MAX_STRING_BYTES, PROTOCOL_VERSION,
};
