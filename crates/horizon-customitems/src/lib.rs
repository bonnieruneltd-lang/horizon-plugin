//! Phase 3 custom content: a deterministic resource-pack builder/host and a
//! custom-item engine with activators, abilities, cooldowns, charges and
//! per-item variables persisted in 1.20.1 `custom_data`.

mod engine;
mod pack;

pub use engine::{AbilitySink, Activation, CustomItemEngine, ItemError, ItemState, RecordingSink};
pub use pack::{
    read_zip_entries, sha1_hex, PackError, PackHost, PackHttpServer, PackManifest,
    ResourcePackBuilder, ResourcePackOffer,
};
