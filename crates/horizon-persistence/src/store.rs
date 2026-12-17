use crate::atomic_write;
use crate::snapshot::{
    decode_region_payload, encode_region_payload, PayloadKind, RegionPayload, Snapshot,
};
use horizon_core::RegionId;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("store i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("corrupt region file: {0}")]
    Corruption(String),
    #[error(
        "region file {} is too large: {size} bytes exceeds the {maximum}-byte limit",
        path.display()
    )]
    OversizedRegionFile {
        path: PathBuf,
        size: u64,
        maximum: u64,
    },
    #[error("block-entity codec error: {0}")]
    BlockEntity(#[from] horizon_blockentity::BeError),
    #[error("nbt error: {0}")]
    Nbt(#[from] horizon_nbt::NbtError),
    #[error("leftover temp file for region {region}: {}", path.display())]
    LeftoverTemp { region: RegionId, path: PathBuf },
    #[error("leftover temp file for player {player}: {}", path.display())]
    LeftoverPlayerTemp { player: String, path: PathBuf },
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
        let bytes = horizon_nbt::to_bytes(&horizon_blockentity::encode_region_snapshot(
            &snapshot.entities,
        ));
        self.save_payload(snapshot.region, PayloadKind::BlockEntities, bytes)
    }

    /// Saves an opaque, checksummed region payload atomically.
    pub fn save_payload(
        &self,
        region: RegionId,
        kind: PayloadKind,
        payload: Vec<u8>,
    ) -> Result<PathBuf, StoreError> {
        std::fs::create_dir_all(&self.root)?;
        let path = self.path(region);
        let bytes = encode_region_payload(&RegionPayload::new(region, kind, payload));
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
        let loaded = match self.load_payload(region) {
            Err(StoreError::LeftoverTemp { .. }) => {
                self.discard_leftover_temps(region)?;
                self.load_payload(region)?
            }
            result => result?,
        };
        let payload = match loaded {
            Some(payload) => payload,
            None => return Ok(None),
        };
        if payload.kind != PayloadKind::BlockEntities {
            return Err(StoreError::Corruption(format!(
                "expected BlockEntities payload, found {:?}",
                payload.kind
            )));
        }
        let named = horizon_nbt::from_bytes(&payload.bytes)?;
        let entities = horizon_blockentity::decode_region_snapshot(&named)?;
        Ok(Some(Snapshot::new(region, entities)))
    }

    /// Loads and validates an opaque region payload. A leftover temp is
    /// reported instead of being silently ignored; callers may explicitly
    /// discard it and retry, preserving any committed region file.
    pub fn load_payload(&self, region: RegionId) -> Result<Option<RegionPayload>, StoreError> {
        if let Some(path) = self.leftover_temp_path(region)? {
            return Err(StoreError::LeftoverTemp { region, path });
        }
        let path = self.path(region);
        let bytes = match read_region_file_if_exists(&path)? {
            Some(bytes) => bytes,
            None => return Ok(None),
        };
        let payload = decode_region_payload(&bytes)?;
        if payload.region != region {
            return Err(StoreError::Corruption(format!(
                "region id mismatch: file is {}, expected {region}",
                payload.region
            )));
        }
        Ok(Some(payload))
    }

    /// Removes only temporary files for `region`, for explicit recovery after
    /// `load_payload` reports one. The committed region file is untouched.
    pub fn discard_leftover_temps(&self, region: RegionId) -> Result<usize, StoreError> {
        let entries = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error.into()),
        };
        let prefix = format!(".region-{}.dat.tmp-", region.0);
        let mut removed = 0;
        for entry in entries {
            let entry = entry?;
            if entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(&prefix))
            {
                std::fs::remove_file(entry.path())?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    fn leftover_temp_path(&self, region: RegionId) -> Result<Option<PathBuf>, StoreError> {
        let entries = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let prefix = format!(".region-{}.dat.tmp-", region.0);
        for entry in entries {
            let path = entry?.path();
            if path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(&prefix))
            {
                return Ok(Some(path));
            }
        }
        Ok(None)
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

fn read_region_file_if_exists(path: &Path) -> Result<Option<Vec<u8>>, StoreError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let size = file.metadata()?.len();
    if size > crate::MAX_REGION_FILE_BYTES {
        return Err(StoreError::OversizedRegionFile {
            path: path.to_path_buf(),
            size,
            maximum: crate::MAX_REGION_FILE_BYTES,
        });
    }

    // Allocate only after the metadata check. The bounded reader also covers a
    // file that grows after metadata was sampled, without allowing unbounded
    // growth through `read_to_end`.
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(crate::MAX_REGION_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > crate::MAX_REGION_FILE_BYTES {
        return Err(StoreError::OversizedRegionFile {
            path: path.to_path_buf(),
            size: bytes.len() as u64,
            maximum: crate::MAX_REGION_FILE_BYTES,
        });
    }
    Ok(Some(bytes))
}
