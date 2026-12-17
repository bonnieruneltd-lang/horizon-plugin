//! Crash-safe, UUID-keyed player payload storage.
//!
//! Player inventories do not belong to a world-region snapshot: a player can
//! move between regions while their inventory remains attached to their UUID.
//! This store therefore gives each player a separate checksummed file, while
//! reusing the persistence crate's atomic-write and bounded-read primitives.

use crate::snapshot::checksum;
use crate::{atomic_write, read_if_exists_limited, StoreError, MAX_PLAYER_FILE_BYTES};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 4] = b"HZPL";
const VERSION: u32 = 1;
const HEADER_LEN: usize = 4 + 4 + 16 + 1 + 8 + 8;
const MAX_PLAYER_PAYLOAD_BYTES: usize = (MAX_PLAYER_FILE_BYTES as usize) - HEADER_LEN;

/// Kind of player-owned payload stored in a UUID-keyed file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PlayerPayloadKind {
    /// The server's serialized player inventory.
    Inventory = 1,
}

impl TryFrom<u8> for PlayerPayloadKind {
    type Error = StoreError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::Inventory),
            other => Err(StoreError::Corruption(format!(
                "unsupported player payload kind {other}"
            ))),
        }
    }
}

/// Opaque, checksummed data associated with one resolved player UUID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerPayload {
    pub player_uuid: [u8; 16],
    pub kind: PlayerPayloadKind,
    pub bytes: Vec<u8>,
}

impl PlayerPayload {
    pub fn new(player_uuid: [u8; 16], kind: PlayerPayloadKind, bytes: Vec<u8>) -> Self {
        Self {
            player_uuid,
            kind,
            bytes,
        }
    }
}

/// Encodes a player payload with a version, UUID, size and checksum.
pub fn encode_player_payload(payload: &PlayerPayload) -> Result<Vec<u8>, StoreError> {
    if payload.bytes.len() > MAX_PLAYER_PAYLOAD_BYTES {
        return Err(StoreError::Corruption(format!(
            "player payload is {} bytes, above the {MAX_PLAYER_PAYLOAD_BYTES}-byte limit",
            payload.bytes.len()
        )));
    }

    let checksum = player_checksum(payload.player_uuid, payload.kind, &payload.bytes);
    let mut out = Vec::with_capacity(HEADER_LEN + payload.bytes.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&payload.player_uuid);
    out.push(payload.kind as u8);
    out.extend_from_slice(&(payload.bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(&checksum.to_le_bytes());
    out.extend_from_slice(&payload.bytes);
    Ok(out)
}

/// Validates framing, identity, payload bounds and checksum.
pub fn decode_player_payload(bytes: &[u8]) -> Result<PlayerPayload, StoreError> {
    if bytes.len() < HEADER_LEN {
        return Err(StoreError::Corruption(
            "player file is shorter than its header".into(),
        ));
    }
    if &bytes[..4] != MAGIC {
        return Err(StoreError::Corruption("bad player-file magic".into()));
    }
    let version = u32::from_le_bytes(bytes[4..8].try_into().expect("validated header"));
    if version != VERSION {
        return Err(StoreError::Corruption(format!(
            "unsupported player-file version {version}"
        )));
    }
    let mut player_uuid = [0u8; 16];
    player_uuid.copy_from_slice(&bytes[8..24]);
    let kind = PlayerPayloadKind::try_from(bytes[24])?;
    let raw_len = u64::from_le_bytes(bytes[25..33].try_into().expect("validated header"));
    let payload_len = usize::try_from(raw_len)
        .map_err(|_| StoreError::Corruption("player payload length overflow".into()))?;
    if payload_len > MAX_PLAYER_PAYLOAD_BYTES {
        return Err(StoreError::Corruption(format!(
            "player payload is {payload_len} bytes, above the {MAX_PLAYER_PAYLOAD_BYTES}-byte limit"
        )));
    }
    let expected_checksum = u64::from_le_bytes(bytes[33..41].try_into().expect("validated header"));
    let end = HEADER_LEN
        .checked_add(payload_len)
        .ok_or_else(|| StoreError::Corruption("player payload length overflow".into()))?;
    let payload_bytes = bytes
        .get(HEADER_LEN..end)
        .ok_or_else(|| StoreError::Corruption("truncated player payload".into()))?;
    if bytes.len() != end {
        return Err(StoreError::Corruption(
            "trailing bytes after player payload".into(),
        ));
    }
    if player_checksum(player_uuid, kind, payload_bytes) != expected_checksum {
        return Err(StoreError::Corruption(
            "player payload checksum mismatch".into(),
        ));
    }
    Ok(PlayerPayload::new(
        player_uuid,
        kind,
        payload_bytes.to_vec(),
    ))
}

fn player_checksum(player_uuid: [u8; 16], kind: PlayerPayloadKind, bytes: &[u8]) -> u64 {
    let mut checked = Vec::with_capacity(player_uuid.len() + 1 + bytes.len());
    checked.extend_from_slice(&player_uuid);
    checked.push(kind as u8);
    checked.extend_from_slice(bytes);
    checksum(&checked)
}

/// Crash-safe player files under a dedicated directory.
///
/// File names contain only the resolved UUID bytes; player names never become
/// paths. The store reports interrupted temp files so the caller must make an
/// explicit recovery decision before loading the committed record.
#[derive(Debug, Clone)]
pub struct PlayerStore {
    root: PathBuf,
}

impl PlayerStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn path(&self, player_uuid: [u8; 16]) -> PathBuf {
        self.root
            .join(format!("player-{}.dat", uuid_hex(player_uuid)))
    }

    /// Saves one player payload with the shared atomic-write primitive.
    pub fn save_payload(&self, payload: &PlayerPayload) -> Result<PathBuf, StoreError> {
        if let Some(path) = self.leftover_temp_path(payload.player_uuid)? {
            return Err(StoreError::LeftoverPlayerTemp {
                player: uuid_hex(payload.player_uuid),
                path,
            });
        }
        let bytes = encode_player_payload(payload)?;
        std::fs::create_dir_all(&self.root)?;
        let path = self.path(payload.player_uuid);
        atomic_write(&path, &bytes)?;
        Ok(path)
    }

    /// Loads a player payload, returning `None` when no record exists.
    ///
    /// A leftover temp file is surfaced; callers can discard it explicitly and
    /// retry, preserving the previously committed record.
    pub fn load_payload(&self, player_uuid: [u8; 16]) -> Result<Option<PlayerPayload>, StoreError> {
        if let Some(path) = self.leftover_temp_path(player_uuid)? {
            return Err(StoreError::LeftoverPlayerTemp {
                player: uuid_hex(player_uuid),
                path,
            });
        }
        let path = self.path(player_uuid);
        let Some(bytes) =
            read_if_exists_limited(&path, MAX_PLAYER_FILE_BYTES).map_err(StoreError::Io)?
        else {
            return Ok(None);
        };
        let payload = decode_player_payload(&bytes)?;
        if payload.player_uuid != player_uuid {
            return Err(StoreError::Corruption(format!(
                "player UUID mismatch: file is {}, expected {}",
                uuid_hex(payload.player_uuid),
                uuid_hex(player_uuid)
            )));
        }
        Ok(Some(payload))
    }

    /// Removes only interrupted temps for this player. The committed file is
    /// never changed by recovery.
    pub fn discard_leftover_temps(&self, player_uuid: [u8; 16]) -> Result<usize, StoreError> {
        let entries = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error.into()),
        };
        let prefix = format!(".player-{}.dat.tmp-", uuid_hex(player_uuid));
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

    fn leftover_temp_path(&self, player_uuid: [u8; 16]) -> Result<Option<PathBuf>, StoreError> {
        let entries = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let prefix = format!(".player-{}.dat.tmp-", uuid_hex(player_uuid));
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
}

fn uuid_hex(player_uuid: [u8; 16]) -> String {
    let mut out = String::with_capacity(32);
    for byte in player_uuid {
        write!(&mut out, "{byte:02x}").expect("writing to String cannot fail");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_payload_round_trips_and_is_bound_to_uuid_and_kind() {
        let player_uuid = [0x42; 16];
        let payload = PlayerPayload::new(
            player_uuid,
            PlayerPayloadKind::Inventory,
            b"inventory bytes".to_vec(),
        );
        let encoded = encode_player_payload(&payload).expect("encode");
        assert_eq!(decode_player_payload(&encoded).expect("decode"), payload);
    }

    #[test]
    fn player_payload_refuses_corruption_trailing_bytes_and_unknown_kind() {
        let payload = PlayerPayload::new([0x11; 16], PlayerPayloadKind::Inventory, vec![1, 2, 3]);
        let mut encoded = encode_player_payload(&payload).expect("encode");
        *encoded.last_mut().expect("payload byte") ^= 0x80;
        assert!(matches!(
            decode_player_payload(&encoded),
            Err(StoreError::Corruption(message)) if message.contains("checksum")
        ));

        let mut trailing = encode_player_payload(&payload).expect("encode");
        trailing.push(0);
        assert!(matches!(
            decode_player_payload(&trailing),
            Err(StoreError::Corruption(message)) if message.contains("trailing")
        ));

        let mut unknown_kind = encode_player_payload(&payload).expect("encode");
        unknown_kind[24] = 255;
        assert!(matches!(
            decode_player_payload(&unknown_kind),
            Err(StoreError::Corruption(message)) if message.contains("kind")
        ));
    }

    #[test]
    fn player_store_round_trips_and_reports_temps_before_loading() {
        let directory = tempfile::tempdir().expect("temp directory");
        let store = PlayerStore::new(directory.path());
        let player_uuid = [0x7a; 16];
        let payload = PlayerPayload::new(
            player_uuid,
            PlayerPayloadKind::Inventory,
            b"saved inventory".to_vec(),
        );
        let path = store.save_payload(&payload).expect("atomic save");
        assert_eq!(
            store.load_payload(player_uuid).expect("load"),
            Some(payload.clone())
        );

        let temporary = directory
            .path()
            .join(".player-7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a.dat.tmp-interrupted");
        std::fs::write(&temporary, b"partial").expect("write temp marker");
        assert!(matches!(
            store.load_payload(player_uuid),
            Err(StoreError::LeftoverPlayerTemp { .. })
        ));
        assert_eq!(
            store.discard_leftover_temps(player_uuid).expect("discard"),
            1
        );
        assert_eq!(
            store
                .load_payload(player_uuid)
                .expect("load after recovery"),
            Some(payload)
        );
        assert!(path.is_file());
    }

    #[test]
    fn player_store_uses_only_uuid_bytes_in_the_filename() {
        let store = PlayerStore::new("players");
        let path = store.path([0xab; 16]);
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some("player-abababababababababababababababab.dat")
        );
    }

    #[test]
    fn player_store_refuses_oversized_records_before_reading_them() {
        let directory = tempfile::tempdir().expect("temp directory");
        let store = PlayerStore::new(directory.path());
        let player_uuid = [0x31; 16];
        let path = store.path(player_uuid);
        let file = std::fs::File::create(path).expect("create sparse file");
        file.set_len(MAX_PLAYER_FILE_BYTES + 1)
            .expect("size sparse file");
        assert!(matches!(
            store.load_payload(player_uuid),
            Err(StoreError::Io(error)) if error.kind() == std::io::ErrorKind::InvalidData
        ));
    }
}
