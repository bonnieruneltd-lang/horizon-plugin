use crate::homes::HomeService;
use crate::jobs::{JobKind, JobProfile, JobService};
use crate::location::Location;
use crate::warps::{Warp, WarpService};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const DATA_VERSION: u32 = 1;

/// Cross-server-ready progression data. Everything is keyed by stable player
/// UUID strings and block locations; there are no runtime pointers or server-
/// local ids in the file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProgressionData {
    pub version: u32,
    pub homes: BTreeMap<String, BTreeMap<String, Location>>,
    pub warps: BTreeMap<String, Warp>,
    pub jobs: BTreeMap<String, BTreeMap<JobKind, JobProfile>>,
}

impl Default for ProgressionData {
    fn default() -> Self {
        Self {
            version: DATA_VERSION,
            homes: BTreeMap::new(),
            warps: BTreeMap::new(),
            jobs: BTreeMap::new(),
        }
    }
}

impl ProgressionData {
    pub fn from_services(homes: &HomeService, warps: &WarpService, jobs: &JobService) -> Self {
        Self {
            version: DATA_VERSION,
            homes: homes.all_homes(),
            warps: warps.all_warps(),
            jobs: jobs.all_profiles(),
        }
    }
}

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("progression store i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("progression store json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unsupported progression data version {0}")]
    UnsupportedVersion(u32),
}

/// Atomic JSON store: temp file, fsync, rename, and directory fsync via the
/// phase 0 persistence layer.
#[derive(Debug, Clone)]
pub struct ProgressionStore {
    path: PathBuf,
    data: ProgressionData,
}

impl ProgressionStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let path = path.as_ref().to_path_buf();
        let data = match horizon_persistence::read_if_exists(&path)? {
            None => ProgressionData::default(),
            Some(bytes) => {
                let data: ProgressionData = serde_json::from_slice(&bytes)?;
                if data.version != DATA_VERSION {
                    return Err(StoreError::UnsupportedVersion(data.version));
                }
                data
            }
        };
        Ok(Self { path, data })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn data(&self) -> &ProgressionData {
        &self.data
    }

    pub fn data_mut(&mut self) -> &mut ProgressionData {
        &mut self.data
    }

    pub fn replace(&mut self, data: ProgressionData) {
        self.data = data;
    }

    pub fn save(&self) -> Result<(), StoreError> {
        let bytes = serde_json::to_vec_pretty(&self.data)?;
        horizon_persistence::atomic_write(&self.path, &bytes)?;
        Ok(())
    }
}
