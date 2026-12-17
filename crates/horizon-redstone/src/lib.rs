//! Feature A — faster redstone.
//!
//! A shared deterministic block model with two engines:
//! - `ReferenceEngine` recomputes every wire each tick (vanilla-order reference).
//! - `FastEngine` uses a deduped depth-ordered update queue and union-find wire
//!   networks with NetId propagation, recomputing only dirty networks.

mod block;
pub mod comparator;
mod engine;
mod networks;
mod queue;

pub use block::Block;
pub use comparator::{ComparatorMode, ComparatorSettings, ContainerSignal};
pub use engine::{EngineMetrics, FastEngine, RedstoneEngine, ReferenceEngine};
pub use networks::WireNets;
pub use queue::{PushResult, UpdateQueue};
