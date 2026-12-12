use crate::atomic_write;
use crate::snapshot::{decode_snapshot, encode_snapshot, Snapshot};
use horizon_core::RegionId;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("store i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("corrupt region file: {0}")]
    Corruption(String),
    #[error("block-entity codec error: {0}")]
    BlockEntity(#[from] horizon_blockentity::BeError),
    #[error("nbt error: {0}")]
    Nbt(#[from] horizon_nbt::NbtError),
}

/// Per-region files under a directory. File names are stable:
/// `region-<id>.dat`.
#[derive(Debug, Clone)]
pub struct RegionStore {
    root: PathBuf,
}

impl RegionStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn path(&self, region: RegionId) -> PathBuf {
        self.root.join(format!("region-{}.dat", region.0))
    }

    /// Saves a snapshot atomically and returns the final path.
    pub fn save(&self, snapshot: &Snapshot) -> Result<PathBuf, StoreError> {
        std::fs::create_dir_all(&self.root)?;
        let path = self.path(snapshot.region);
        let bytes = encode_snapshot(snapshot);
        atomic_write(&path, &bytes)?;
        Ok(path)
    }

    pub fn save_entities(
        &self,
        region: RegionId,
        entities: Vec<horizon_blockentity::BlockEntity>,
    ) -> Result<PathBuf, StoreError> {
        self.save(&Snapshot::new(region, entities))
    }

    /// Loads a region, returning `None` if it was never saved.
    pub fn load(&self, region: RegionId) -> Result<Option<Snapshot>, StoreError> {
        let path = self.path(region);
        let bytes = match crate::read_if_exists(&path)? {
            Some(bytes) => bytes,
            None => return Ok(None),
        };
        let snapshot = decode_snapshot(&bytes)?;
        if snapshot.region != region {
            return Err(StoreError::Corruption(format!(
                "region id mismatch: file is {}, expected {region}",
                snapshot.region
            )));
        }
        Ok(Some(snapshot))
    }

    pub fn load_or_empty(&self, region: RegionId) -> Result<Snapshot, StoreError> {
        Ok(self
            .load(region)?
            .unwrap_or_else(|| Snapshot::new(region, Vec::new())))
    }

    pub fn checksum(&self, region: RegionId) -> Result<Option<u64>, StoreError> {
        Ok(self.load(region)?.map(|snapshot| snapshot.checksum()))
    }

    /// Removes a saved region (used by admin tooling, never by gameplay).
    pub fn delete(&self, region: RegionId) -> std::io::Result<()> {
        match std::fs::remove_file(self.path(region)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}
