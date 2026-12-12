//! Phase 5 ops/security: packet-level ore obfuscation, combat tagging with a
//! logout penalty, permission-driven chat formatting and a region pregenerator.

mod chat;
mod combat;
mod obfuscation;
mod pregenerator;

pub use chat::{ChatError, ChatFormatter, ChatIdentity, FormattedChat};
pub use combat::{CombatError, CombatTagService, LogoutResult, TagResult};
pub use obfuscation::{encode_section, ChunkWorld, EncodedSection, TestChunkWorld};
pub use pregenerator::{
    ChunkGenerator, ChunkPos, Pregenerator, PregeneratorError, PregeneratorTick, Progress,
};
