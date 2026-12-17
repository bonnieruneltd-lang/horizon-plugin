//! Crash-safe persistence.
//!
//! Every write is temp file + `fsync` + `rename` + directory `fsync`, so a
//! `kill -9` at any point leaves either the previous complete file or the new
//! complete file. Region snapshots carry a checksum and are validated on load.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub mod dirty;
pub mod player;
pub mod snapshot;
pub mod store;
pub mod timer;

pub use dirty::DirtyTracker;
pub use player::{
    decode_player_payload, encode_player_payload, PlayerPayload, PlayerPayloadKind, PlayerStore,
};
pub use snapshot::{
    decode_region_payload, decode_snapshot, encode_region_payload, encode_snapshot, PayloadKind,
    RegionPayload, Snapshot,
};
pub use store::{RegionStore, StoreError};
pub use timer::{RegionPayloadSource, RegionSnapshotSource, SaveReport, SaveTimer};

/// Maximum on-disk size of a single persisted file. `RegionStore` and
/// [`read_if_exists`] reject files above this limit from metadata before the
/// file body is allocated or read.
pub const MAX_REGION_FILE_BYTES: u64 = 256 * 1024 * 1024;
/// Maximum on-disk size of one player data file. Player records are small and
/// must not inherit the much larger region-file allocation limit.
pub const MAX_PLAYER_FILE_BYTES: u64 = 16 * 1024 * 1024;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Writes `bytes` to `path` atomically. The temp file lives in the same
/// directory (rename is only atomic within a filesystem) and is removed on
/// failure.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("horizon-data");
    let unique = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp_path = dir.join(format!(".{file_name}.tmp-{}-{unique}", std::process::id()));

    let result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp_path, path)?;
        // Persist the directory entry so the rename survives a crash.
        if let Ok(dir_file) = File::open(dir) {
            let _ = dir_file.sync_all();
        }
        Ok(())
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&temp_path);
    }
    result
}

/// Reads a whole file, returning `None` when it does not exist. A file larger
/// than [`MAX_REGION_FILE_BYTES`] is refused from its metadata, so a hostile or
/// corrupt path cannot make the caller allocate a file-sized buffer.
pub fn read_if_exists(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    read_if_exists_limited(path, MAX_REGION_FILE_BYTES)
}

/// Reads a whole file only when it exists and is at most `maximum_bytes`.
///
/// The streaming limit also covers a file that grows after metadata is sampled,
/// avoiding an unbounded allocation if a file changes during the read.
pub(crate) fn read_if_exists_limited(
    path: &Path,
    maximum_bytes: u64,
) -> std::io::Result<Option<Vec<u8>>> {
    match std::fs::metadata(path) {
        Ok(metadata) => {
            if metadata.len() > maximum_bytes {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!(
                        "refusing to read {}: {} bytes exceeds the {}-byte limit",
                        path.display(),
                        metadata.len(),
                        maximum_bytes
                    ),
                ));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    }
    let file = File::open(path)?;
    let size = file.metadata()?.len();
    if size > maximum_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "refusing to read {}: {} bytes exceeds the {}-byte limit",
                path.display(),
                size,
                maximum_bytes
            ),
        ));
    }
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(maximum_bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > maximum_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "refusing to read {}: more than {} bytes",
                path.display(),
                maximum_bytes
            ),
        ));
    }
    Ok(Some(bytes))
}

/// Lists leftover temp files in a directory (should always be empty after a
/// completed save; used by the crash test).
pub fn leftover_temp_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| name.contains(".tmp-"))
        })
        .collect()
}

/// Reads exactly the whole file (used by the crash probe/verifier).
pub fn read_exact_file(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let mut out = Vec::new();
    file.read_to_end(&mut out)?;
    Ok(out)
}
