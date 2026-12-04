use anyhow::{Context, Result};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use xxhash_rust::xxh3::Xxh3;

/// Content-addressed immutable FileStore inspired by NexusMods.App's FileStore.
///
/// Every file (mod assets and backed-up vanilla game files) is stored at:
/// `<store_root>/<hash[0..2]>/<hash>` where `hash` is 16-char lowercase hex xxh3_64.
#[derive(Debug, Clone)]
pub struct FileStore {
    root: PathBuf,
}

impl FileStore {
    pub fn new(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(&root)
            .with_context(|| format!("Failed to create FileStore directory {:?}", root))?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn blob_path(&self, hash: &str) -> PathBuf {
        let prefix = if hash.len() >= 2 { &hash[..2] } else { "00" };
        self.root.join(prefix).join(hash)
    }

    pub fn contains(&self, hash: &str) -> bool {
        self.blob_path(hash).is_file()
    }

    /// Computes the xxh3_64 hex digest and byte length of a file on disk.
    pub fn hash_file(path: &Path) -> Result<(String, u64)> {
        let mut file = File::open(path)
            .with_context(|| format!("Failed to open file for hashing: {:?}", path))?;
        Self::hash_reader(&mut file)
    }

    /// Computes the xxh3_64 hex digest and byte length of an arbitrary reader.
    pub fn hash_reader<R: Read>(reader: &mut R) -> Result<(String, u64)> {
        let mut hasher = Xxh3::new();
        let mut buf = [0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            total += n as u64;
        }
        Ok((format!("{:016x}", hasher.digest()), total))
    }

    /// Stores a file from disk into the content-addressed store (deduplicated).
    /// Returns `(hash, size_bytes)`.
    pub fn ingest_file(&self, src: &Path) -> Result<(String, u64)> {
        let (hash, size) = Self::hash_file(src)?;
        let dest = self.blob_path(&hash);
        if dest.is_file() {
            return Ok((hash, size));
        }

        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }

        // Write via a unique temp file in the same directory and atomically rename.
        let tmp_name = format!("{}.{}.tmp", hash, uuid::Uuid::new_v4());
        let tmp_path = dest.with_file_name(tmp_name);
        fs::copy(src, &tmp_path).with_context(|| {
            format!("Failed to copy {:?} into FileStore staging {:?}", src, tmp_path)
        })?;

        if let Err(err) = fs::rename(&tmp_path, &dest) {
            let _ = fs::remove_file(&tmp_path);
            // If another thread created the exact same content blob concurrently, that's fine.
            if !dest.is_file() {
                return Err(err).context("Failed to finalize blob in FileStore");
            }
        }
        Ok((hash, size))
    }

    /// Stores raw bytes directly into the content-addressed store.
    pub fn ingest_bytes(&self, bytes: &[u8]) -> Result<(String, u64)> {
        let hash = format!("{:016x}", xxhash_rust::xxh3::xxh3_64(bytes));
        let size = bytes.len() as u64;
        let dest = self.blob_path(&hash);
        if dest.is_file() {
            return Ok((hash, size));
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp_path = dest.with_file_name(format!("{}.{}.tmp", hash, uuid::Uuid::new_v4()));
        {
            let mut f = File::create(&tmp_path)?;
            f.write_all(bytes)?;
            f.flush()?;
        }
        if let Err(err) = fs::rename(&tmp_path, &dest) {
            let _ = fs::remove_file(&tmp_path);
            if !dest.is_file() {
                return Err(err).context("Failed to finalize bytes blob in FileStore");
            }
        }
        Ok((hash, size))
    }

    /// Deploys a blob to `dest`, preferring a hardlink and falling back to copy on cross-volume or unsupported FS.
    /// Returns `Ok(true)` if hardlinked, `Ok(false)` if copied.
    pub fn materialize_blob(
        &self,
        hash: &str,
        dest: &Path,
        prefer_hardlinks: bool,
    ) -> Result<bool> {
        let src = self.blob_path(hash);
        if !src.is_file() {
            anyhow::bail!("Missing blob {} in FileStore ({:?})", hash, src);
        }

        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }

        if dest.exists() {
            // Clear read-only flag if present on Windows before removing.
            make_writable(dest);
            fs::remove_file(dest)
                .with_context(|| format!("Failed to remove existing target file {:?}", dest))?;
        }

        if prefer_hardlinks {
            match fs::hard_link(&src, dest) {
                Ok(()) => return Ok(true),
                Err(e) => {
                    tracing::debug!(
                        "Hardlink failed for {:?} -> {:?} ({}), falling back to copy",
                        src,
                        dest,
                        e
                    );
                }
            }
        }

        fs::copy(&src, dest)
            .with_context(|| format!("Failed to copy blob {} to {:?}", hash, dest))?;
        Ok(false)
    }

    /// Calculates total disk usage of blobs in the FileStore.
    pub fn stats(&self) -> (usize, u64) {
        let mut count = 0usize;
        let mut bytes = 0u64;
        for entry in walkdir::WalkDir::new(&self.root).into_iter().flatten() {
            if entry.file_type().is_file() {
                if let Ok(meta) = entry.metadata() {
                    count += 1;
                    bytes += meta.len();
                }
            }
        }
        (count, bytes)
    }
}

pub fn make_writable(path: &Path) {
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

/// Remove empty parent directories up to (but not including) `stop_at`.
pub fn prune_empty_parents(mut dir: &Path, stop_at: &Path) {
    while dir != stop_at && dir.starts_with(stop_at) {
        match fs::read_dir(dir) {
            Ok(mut entries) => {
                if entries.next().is_none() {
                    if fs::remove_dir(dir).is_err() {
                        break;
                    }
                } else {
                    break;
                }
            }
            Err(_) => break,
        }
        match dir.parent() {
            Some(p) => dir = p,
            None => break,
        }
    }
}

pub fn copy_reader_to_file<R: Read>(reader: &mut R, dest: &Path) -> io::Result<u64> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut out = File::create(dest)?;
    io::copy(reader, &mut out)
}
