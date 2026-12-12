//! Phase 2 teleport and progression: homes, warps, TPA, jobs, levels and
//! prestige. All state is owned by the service (per-player where applicable);
//! teleport completion is synchronous and never holds a lock across `await`.

mod homes;
mod jobs;
mod location;
mod permissions;
mod persistence;
mod teleport;
mod tpa;
mod warps;

pub use homes::{HomeError, HomeService};
pub use jobs::{JobAward, JobError, JobKind, JobProfile, JobService};
pub use location::{Location, TeleportWorld, TestTeleportWorld};
pub use persistence::{ProgressionData, ProgressionStore, StoreError, DATA_VERSION};
pub use teleport::{TeleportError, TeleportReason, TeleportRequest, TeleportService};
pub use tpa::{TpaError, TpaRequest, TpaService};
pub use warps::{Warp, WarpError, WarpService};
