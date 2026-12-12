//! Pushable storage containers (Milestone 1, spec section 2).
//!
//! `piston_move` collects a push chain, snapshots every block entity into
//! `Arc` values, validates the destination, clears farthest-first, places,
//! restores the exact block-entity state and notifies neighbours in vanilla
//! order. Any refusal happens before a single world mutation, so items cannot
//! be lost or duplicated.

mod error;
mod pipeline;
mod rules;
mod snapshot;
mod world;

pub use error::MoveRefusal;
pub use pipeline::{
    apply_deferred, piston_move, MoveOutcome, MoveReceipt, PendingMove, PistonAction,
    PistonMovePlan, PistonMoveRequest, PlannedBlock,
};
pub use rules::{PistonRules, RulesError};
pub use snapshot::{BlockEntitySnapshot, SUPPORTED_KINDS};
pub use world::{BlockKind, MemoryWorld, PistonWorld};
