//! Region-keyed chunk columns and their versioned, deterministic disk payload.

use super::chunk::{decode_chunk_data, encode_chunk_data, ChunkColumn, ColumnLayout};
use super::fixture;
use super::WorldError;
use crate::net::state::ClientboundId;
use horizon_core::RegionId;
use horizon_nbt::NbtTag;
use horizon_persistence::{
    DirtyTracker, PayloadKind, RegionPayloadSource, RegionStore, StoreError,
};
use horizon_ui::clientbound;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use thiserror::Error;

const COLUMN_MAGIC: &[u8; 4] = b"HZCS";
const COLUMN_VERSION: u32 = 1;
const MAX_COLUMNS_PER_REGION: usize = 65_536;
const MAX_COLUMN_BYTES: usize = 64 * 1024 * 1024;

type ColumnKey = (i32, i32);
pub type RegionColumns = BTreeMap<ColumnKey, ChunkColumn>;
type PayloadResult = Result<Option<(PayloadKind, Vec<u8>)>, String>;

/// Region-owned chunk data plus persistence handles. The region map is fixed at
/// construction; mutable access is serialized by that region's own mutex.
#[derive(Debug)]
pub struct ChunkStore {
    regions: BTreeMap<RegionId, RegionOwner>,
    persistence: Arc<RegionStore>,
    dirty: Arc<DirtyTracker>,
    recovered_temp_files: usize,
}

#[derive(Debug)]
struct RegionOwner {
    sender: mpsc::Sender<OwnerCommand>,
    thread: Option<JoinHandle<()>>,
}

enum OwnerCommand {
    Get {
        key: ColumnKey,
        reply: mpsc::Sender<Option<ChunkColumn>>,
    },
    SetBlock {
        key: ColumnKey,
        x: i32,
        y: i32,
        z: i32,
        block: u32,
        reply: mpsc::Sender<Result<(), ChunkStoreError>>,
    },
    SetBlockEntity {
        key: ColumnKey,
        expected: NbtTag,
        entity: super::chunk::BlockEntity,
        reply: mpsc::Sender<Result<(), ChunkStoreError>>,
    },
    Snapshot {
        reply: mpsc::Sender<PayloadResult>,
    },
    Stop,
}

#[derive(Debug, Error)]
pub enum ChunkStoreError {
    #[error(transparent)]
    Persistence(#[from] StoreError),
    #[error(transparent)]
    World(#[from] WorldError),
    #[error("corrupt chunk-region payload: {0}")]
    Corruption(String),
    #[error("region {0} is not present in the chunk store")]
    MissingRegion(RegionId),
    #[error("chunk column {x}/{z} is not present in region {region}")]
    MissingColumn { region: RegionId, x: i32, z: i32 },
    #[error("block entity changed while the click was being resolved")]
    EntityConflict,
    #[error("region owner stopped unexpectedly")]
    OwnerStopped,
    #[error("failed to start region owner: {0}")]
    OwnerStart(#[from] std::io::Error),
}

impl ChunkStore {
    /// Loads every requested region and places the deterministic fixture in
    /// region 0 only when that region has never been committed.
    pub fn open(
        root: impl AsRef<Path>,
        region_ids: impl IntoIterator<Item = RegionId>,
    ) -> Result<Self, ChunkStoreError> {
        let persistence = Arc::new(RegionStore::new(root.as_ref()));
        let dirty = Arc::new(DirtyTracker::new());
        let mut ids: BTreeSet<RegionId> = region_ids.into_iter().collect();
        ids.insert(RegionId(0));

        let mut regions = BTreeMap::new();
        let mut recovered_temp_files = 0;
        for region in ids {
            let loaded = match persistence.load_payload(region) {
                Ok(loaded) => loaded,
                Err(StoreError::LeftoverTemp { .. }) => {
                    let count = persistence.discard_leftover_temps(region)?;
                    recovered_temp_files += count;
                    // The committed payload remains authoritative, but schedule
                    // a fresh atomic checkpoint after recovering an interrupted
                    // write so a subsequent crash has no stale temp to inspect.
                    if count > 0 {
                        dirty.mark(region);
                    }
                    persistence.load_payload(region)?
                }
                Err(error) => return Err(error.into()),
            };
            let (mut columns, was_missing) = match loaded {
                Some(payload) => {
                    if payload.kind != PayloadKind::Chunks {
                        return Err(ChunkStoreError::Corruption(format!(
                            "region {region} contains {:?}, expected Chunks",
                            payload.kind
                        )));
                    }
                    (decode_columns(&payload.bytes)?, false)
                }
                None => (RegionColumns::new(), true),
            };
            if region == RegionId(0) && was_missing {
                columns.insert(
                    (fixture::TEST_CHUNK_X, fixture::TEST_CHUNK_Z),
                    fixture::column(),
                );
                dirty.mark(region);
            }
            regions.insert(
                region,
                RegionOwner::spawn(region, columns, Arc::clone(&dirty))?,
            );
        }
        Ok(Self {
            regions,
            persistence,
            dirty,
            recovered_temp_files,
        })
    }

    /// Builds an in-memory fixture store for compatibility callers that do not
    /// yet supply a persistent world.
    pub fn fixture_in_memory() -> Self {
        let columns = BTreeMap::from([(
            (fixture::TEST_CHUNK_X, fixture::TEST_CHUNK_Z),
            fixture::column(),
        )]);
        let dirty = Arc::new(DirtyTracker::new());
        let owner = RegionOwner::spawn(RegionId(0), columns, Arc::clone(&dirty))
            .expect("start in-memory chunk owner");
        Self {
            regions: BTreeMap::from([(RegionId(0), owner)]),
            persistence: Arc::new(RegionStore::new(
                std::env::temp_dir().join(format!("horizon-memory-world-{}", std::process::id())),
            )),
            dirty,
            recovered_temp_files: 0,
        }
    }

    pub fn persistence(&self) -> Arc<RegionStore> {
        Arc::clone(&self.persistence)
    }

    pub fn dirty_tracker(&self) -> Arc<DirtyTracker> {
        Arc::clone(&self.dirty)
    }

    pub fn recovered_temp_files(&self) -> usize {
        self.recovered_temp_files
    }

    pub fn get(
        &self,
        region: RegionId,
        x: i32,
        z: i32,
    ) -> Result<Option<ChunkColumn>, ChunkStoreError> {
        let owner = self
            .regions
            .get(&region)
            .ok_or(ChunkStoreError::MissingRegion(region))?;
        owner.get((x, z))
    }

    /// Mutates one block and marks its owning region dirty before releasing the
    /// region lock.
    pub fn set_block(
        &self,
        region: RegionId,
        chunk: ColumnKey,
        position: (i32, i32, i32),
        block: u32,
    ) -> Result<(), ChunkStoreError> {
        let owner = self
            .regions
            .get(&region)
            .ok_or(ChunkStoreError::MissingRegion(region))?;
        owner.set_block(chunk, position, block)
    }

    /// Replaces one block entity in its owning column. The region owner performs
    /// the compare-and-replace while holding its write ownership.
    pub fn set_block_entity(
        &self,
        region: RegionId,
        chunk: ColumnKey,
        expected: NbtTag,
        entity: super::chunk::BlockEntity,
    ) -> Result<(), ChunkStoreError> {
        let owner = self
            .regions
            .get(&region)
            .ok_or(ChunkStoreError::MissingRegion(region))?;
        owner.set_block_entity(chunk, expected, entity)
    }
}

impl RegionPayloadSource for ChunkStore {
    fn payload(&self, region: RegionId) -> Result<Option<(PayloadKind, Vec<u8>)>, String> {
        let Some(owner) = self.regions.get(&region) else {
            return Ok(None);
        };
        owner.snapshot()
    }
}

impl RegionOwner {
    fn spawn(
        region: RegionId,
        columns: RegionColumns,
        dirty: Arc<DirtyTracker>,
    ) -> Result<Self, ChunkStoreError> {
        let (sender, receiver) = mpsc::channel();
        let thread = thread::Builder::new()
            .name(format!("horizon-region-{}", region.0))
            .spawn(move || region_owner_loop(region, columns, dirty, receiver))?;
        Ok(Self {
            sender,
            thread: Some(thread),
        })
    }

    fn get(&self, key: ColumnKey) -> Result<Option<ChunkColumn>, ChunkStoreError> {
        let (reply, receiver) = mpsc::channel();
        self.sender
            .send(OwnerCommand::Get { key, reply })
            .map_err(|_| ChunkStoreError::OwnerStopped)?;
        receiver.recv().map_err(|_| ChunkStoreError::OwnerStopped)
    }

    fn set_block(
        &self,
        key: ColumnKey,
        position: (i32, i32, i32),
        block: u32,
    ) -> Result<(), ChunkStoreError> {
        let (reply, receiver) = mpsc::channel();
        let (x, y, z) = position;
        self.sender
            .send(OwnerCommand::SetBlock {
                key,
                x,
                y,
                z,
                block,
                reply,
            })
            .map_err(|_| ChunkStoreError::OwnerStopped)?;
        receiver.recv().map_err(|_| ChunkStoreError::OwnerStopped)?
    }

    fn set_block_entity(
        &self,
        key: ColumnKey,
        expected: NbtTag,
        entity: super::chunk::BlockEntity,
    ) -> Result<(), ChunkStoreError> {
        let (reply, receiver) = mpsc::channel();
        self.sender
            .send(OwnerCommand::SetBlockEntity {
                key,
                expected,
                entity,
                reply,
            })
            .map_err(|_| ChunkStoreError::OwnerStopped)?;
        receiver.recv().map_err(|_| ChunkStoreError::OwnerStopped)?
    }

    fn snapshot(&self) -> Result<Option<(PayloadKind, Vec<u8>)>, String> {
        let (reply, receiver) = mpsc::channel();
        self.sender
            .send(OwnerCommand::Snapshot { reply })
            .map_err(|_| "region owner stopped before snapshot".to_string())?;
        receiver
            .recv()
            .map_err(|_| "region owner stopped before snapshot result".to_string())?
    }
}

impl Drop for RegionOwner {
    fn drop(&mut self) {
        let _ = self.sender.send(OwnerCommand::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn region_owner_loop(
    region: RegionId,
    mut columns: RegionColumns,
    dirty: Arc<DirtyTracker>,
    receiver: mpsc::Receiver<OwnerCommand>,
) {
    while let Ok(command) = receiver.recv() {
        match command {
            OwnerCommand::Get { key, reply } => {
                let _ = reply.send(columns.get(&key).cloned());
            }
            OwnerCommand::SetBlock {
                key,
                x,
                y,
                z,
                block,
                reply,
            } => {
                let result = match columns.get_mut(&key) {
                    Some(column) => column
                        .set_block(x, y, z, block)
                        .map_err(ChunkStoreError::World),
                    None => Err(ChunkStoreError::MissingColumn {
                        region,
                        x: key.0,
                        z: key.1,
                    }),
                };
                if result.is_ok() {
                    dirty.mark(region);
                }
                let _ = reply.send(result);
            }
            OwnerCommand::SetBlockEntity {
                key,
                expected,
                entity,
                reply,
            } => {
                let result = match columns.get_mut(&key) {
                    Some(column) => {
                        let entities = column.block_entities_mut();
                        match entities.iter_mut().find(|current| {
                            current.x() == entity.x()
                                && current.z() == entity.z()
                                && current.y == entity.y
                        }) {
                            Some(current) if current.data == expected => {
                                *current = entity;
                                Ok(())
                            }
                            Some(_) => Err(ChunkStoreError::EntityConflict),
                            None => Err(ChunkStoreError::Corruption(
                                "block entity disappeared before update".into(),
                            )),
                        }
                    }
                    None => Err(ChunkStoreError::MissingColumn {
                        region,
                        x: key.0,
                        z: key.1,
                    }),
                };
                if result.is_ok() {
                    dirty.mark(region);
                }
                let _ = reply.send(result);
            }
            OwnerCommand::Snapshot { reply } => {
                let result = if columns.is_empty() {
                    Ok(None)
                } else {
                    encode_columns(&columns)
                        .map(|payload| Some((PayloadKind::Chunks, payload)))
                        .map_err(|error| error.to_string())
                };
                let _ = reply.send(result);
            }
            OwnerCommand::Stop => break,
        }
    }
}

/// Encodes columns in sorted coordinate order. The chunk codec is the canonical
/// field encoding; this wrapper carries the server-owned format version/layout.
pub fn encode_columns(columns: &RegionColumns) -> Result<Vec<u8>, ChunkStoreError> {
    if columns.len() > MAX_COLUMNS_PER_REGION {
        return Err(ChunkStoreError::Corruption(format!(
            "{} columns exceed limit {MAX_COLUMNS_PER_REGION}",
            columns.len()
        )));
    }
    let mut out = Vec::new();
    out.extend_from_slice(COLUMN_MAGIC);
    out.extend_from_slice(&COLUMN_VERSION.to_le_bytes());
    out.extend_from_slice(&(columns.len() as u32).to_le_bytes());
    let id = ClientboundId(clientbound::CHUNK_DATA);
    for ((x, z), column) in columns {
        let payload = encode_chunk_data(id, column)?;
        if payload.len() > MAX_COLUMN_BYTES {
            return Err(ChunkStoreError::Corruption(format!(
                "column {x}/{z} payload exceeds {MAX_COLUMN_BYTES} bytes"
            )));
        }
        out.extend_from_slice(&x.to_be_bytes());
        out.extend_from_slice(&z.to_be_bytes());
        out.extend_from_slice(&column.layout.min_y.to_be_bytes());
        out.extend_from_slice(&column.layout.height.to_be_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(&payload);
    }
    Ok(out)
}

/// Decodes one server-owned region payload, rejecting unknown versions, bad
/// lengths, duplicate coordinates and any invalid chunk payload.
pub fn decode_columns(bytes: &[u8]) -> Result<RegionColumns, ChunkStoreError> {
    let mut reader = ColumnReader::new(bytes);
    if reader.take(4)? != COLUMN_MAGIC {
        return Err(ChunkStoreError::Corruption("bad chunk-region magic".into()));
    }
    let version = reader.u32_le()?;
    if version != COLUMN_VERSION {
        return Err(ChunkStoreError::Corruption(format!(
            "unsupported chunk-region version {version}"
        )));
    }
    let count = reader.u32_le()? as usize;
    if count > MAX_COLUMNS_PER_REGION {
        return Err(ChunkStoreError::Corruption(format!(
            "declared column count {count} exceeds {MAX_COLUMNS_PER_REGION}"
        )));
    }
    let mut columns = BTreeMap::new();
    let id = ClientboundId(clientbound::CHUNK_DATA);
    for _ in 0..count {
        let x = reader.i32_be()?;
        let z = reader.i32_be()?;
        let min_y = reader.i32_be()?;
        let height = reader.i32_be()?;
        let layout = ColumnLayout::new(min_y, height)?;
        let payload_len = reader.u32_be()? as usize;
        if payload_len > MAX_COLUMN_BYTES {
            return Err(ChunkStoreError::Corruption(format!(
                "column {x}/{z} payload length {payload_len} exceeds {MAX_COLUMN_BYTES}"
            )));
        }
        let payload = reader.take(payload_len)?;
        let column = decode_chunk_data(id, layout, payload)?;
        if (column.x, column.z) != (x, z) {
            return Err(ChunkStoreError::Corruption(format!(
                "column coordinates in record {x}/{z} differ from chunk payload {}/{}",
                column.x, column.z
            )));
        }
        if columns.insert((x, z), column).is_some() {
            return Err(ChunkStoreError::Corruption(format!(
                "duplicate column coordinates {x}/{z}"
            )));
        }
    }
    reader.finish()?;
    Ok(columns)
}

struct ColumnReader<'a> {
    bytes: &'a [u8],
    cursor: usize,
}

impl<'a> ColumnReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, cursor: 0 }
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], ChunkStoreError> {
        let end = self
            .cursor
            .checked_add(len)
            .ok_or_else(|| ChunkStoreError::Corruption("length overflow".into()))?;
        let slice = self.bytes.get(self.cursor..end).ok_or_else(|| {
            ChunkStoreError::Corruption(format!(
                "truncated chunk-region payload: need {len}, have {}",
                self.bytes.len().saturating_sub(self.cursor)
            ))
        })?;
        self.cursor = end;
        Ok(slice)
    }

    fn u32_be(&mut self) -> Result<u32, ChunkStoreError> {
        Ok(u32::from_be_bytes(
            self.take(4)?.try_into().expect("four bytes"),
        ))
    }

    fn u32_le(&mut self) -> Result<u32, ChunkStoreError> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().expect("four bytes"),
        ))
    }

    fn i32_be(&mut self) -> Result<i32, ChunkStoreError> {
        Ok(i32::from_be_bytes(
            self.take(4)?.try_into().expect("four bytes"),
        ))
    }

    fn finish(&self) -> Result<(), ChunkStoreError> {
        if self.cursor == self.bytes.len() {
            Ok(())
        } else {
            Err(ChunkStoreError::Corruption(format!(
                "{} trailing bytes after chunk-region payload",
                self.bytes.len() - self.cursor
            )))
        }
    }
}
