//! Content-addressed encrypted media store (`CasStore`).
//! - Lossless bit-for-bit storage: zero re-encoding or resampling.
//! - Atomic temp+rename writes so crashes never leave half-written blobs.
//! - BLAKE3 hash verification on every read to catch corruption immediately.
//! - User-confirmed garbage collection and plain-folder remote sync (partial fetch).

use crate::chunker::{ChunkerConfig, chunk_bytes, hash_bytes};
use crate::crypto::{AeadCipher, CipherKind, EncryptedBlob};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const CHUNK_MAGIC: &[u8; 4] = b"PLVC";
const CHUNK_FORMAT_VERSION: u8 = 1;

fn encode_blob_binary(blob: &EncryptedBlob) -> Vec<u8> {
    let cipher_byte: u8 = match blob.cipher {
        CipherKind::XChaCha20Poly1305 => 1,
        CipherKind::Aes256Gcm => 2,
    };
    let nonce_len = u8::try_from(blob.nonce.len()).unwrap_or(0);
    let mut out = Vec::with_capacity(7 + blob.nonce.len() + blob.ciphertext.len());
    out.extend_from_slice(CHUNK_MAGIC);
    out.push(CHUNK_FORMAT_VERSION);
    out.push(cipher_byte);
    out.push(nonce_len);
    out.extend_from_slice(&blob.nonce);
    out.extend_from_slice(&blob.ciphertext);
    out
}

fn decode_blob_binary(raw: &[u8]) -> Result<EncryptedBlob, String> {
    if raw.len() < 7 || &raw[..4] != CHUNK_MAGIC {
        // Fallback for any legacy JSON-encoded chunk written by format v0.
        return serde_json::from_slice(raw).map_err(|e| e.to_string());
    }
    if raw[4] != CHUNK_FORMAT_VERSION {
        return Err(format!("unsupported chunk format version {}", raw[4]));
    }
    let cipher = match raw[5] {
        1 => CipherKind::XChaCha20Poly1305,
        2 => CipherKind::Aes256Gcm,
        other => return Err(format!("unknown cipher id {other}")),
    };
    let nonce_len = usize::from(raw[6]);
    let nonce_end = 7 + nonce_len;
    if raw.len() < nonce_end {
        return Err("truncated encrypted chunk header".to_owned());
    }
    Ok(EncryptedBlob {
        cipher,
        nonce: raw[7..nonce_end].to_vec(),
        ciphertext: raw[nonce_end..].to_vec(),
    })
}

/// Bounded in-memory LRU cache for decrypted media chunks (never written to disk).
#[derive(Debug)]
pub struct ChunkCache {
    max_bytes: usize,
    used_bytes: usize,
    entries: HashMap<String, Arc<Vec<u8>>>,
    order: VecDeque<String>,
}

impl ChunkCache {
    #[must_use]
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes: max_bytes.max(1024),
            used_bytes: 0,
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    pub fn get(&mut self, hash: &str) -> Option<Arc<Vec<u8>>> {
        let val = self.entries.get(hash).cloned()?;
        self.order.retain(|k| k != hash);
        self.order.push_back(hash.to_owned());
        Some(val)
    }

    pub fn insert(&mut self, hash: String, data: Vec<u8>) -> Arc<Vec<u8>> {
        let len = data.len();
        let arc = Arc::new(data);
        if len > self.max_bytes {
            return arc;
        }
        if let Some(old) = self.entries.remove(&hash) {
            self.used_bytes = self.used_bytes.saturating_sub(old.len());
            self.order.retain(|k| k != &hash);
        }
        while self.used_bytes.saturating_add(len) > self.max_bytes {
            let Some(evict) = self.order.pop_front() else {
                break;
            };
            if let Some(removed) = self.entries.remove(&evict) {
                self.used_bytes = self.used_bytes.saturating_sub(removed.len());
            }
        }
        self.used_bytes = self.used_bytes.saturating_add(len);
        self.order.push_back(hash.clone());
        self.entries.insert(hash, Arc::clone(&arc));
        arc
    }

    #[must_use]
    pub fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VcsError {
    Io(String),
    Crypto(String),
    Serialization(String),
    CorruptChunk { hash: String, reason: String },
    MissingChunk { hash: String },
    MissingRef { name: String },
}

impl fmt::Display for VcsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(m) => write!(f, "storage error: {m}"),
            Self::Crypto(m) => write!(f, "{m}"),
            Self::Serialization(m) => write!(f, "format error: {m}"),
            Self::CorruptChunk { hash, reason } => {
                write!(f, "damaged media chunk {hash}: {reason}")
            }
            Self::MissingChunk { hash } => write!(f, "missing media chunk {hash}"),
            Self::MissingRef { name } => write!(f, "unknown version: {name}"),
        }
    }
}

impl std::error::Error for VcsError {}

/// Immutable manifest describing a stored media file (or frame-level edit object).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaManifest {
    pub full_hash: String,
    pub total_bytes: u64,
    pub chunk_hashes: Vec<String>,
}

/// Summary returned before/after garbage collection.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GcReport {
    pub unreferenced_chunks: Vec<String>,
    pub reclaimable_bytes: u64,
    pub removed_chunks: usize,
}

/// Summary of pushing or pulling missing chunks against a folder remote.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemoteSyncReport {
    pub transferred_chunks: usize,
    pub skipped_existing: usize,
    pub transferred_bytes: u64,
}

/// Encrypted content-addressed chunk store rooted at `<project>/.prismlab_store`.
pub struct CasStore {
    root: PathBuf,
    chunks_dir: PathBuf,
    cipher: AeadCipher,
    cache: Mutex<ChunkCache>,
}

impl fmt::Debug for CasStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CasStore")
            .field("root", &self.root)
            .field("cipher", &self.cipher)
            .finish()
    }
}

impl CasStore {
    pub fn open(root: &Path, cipher: AeadCipher) -> Result<Self, VcsError> {
        let chunks_dir = root.join("chunks");
        fs::create_dir_all(&chunks_dir).map_err(|e| VcsError::Io(e.to_string()))?;
        Ok(Self {
            root: root.to_path_buf(),
            chunks_dir,
            cipher,
            cache: Mutex::new(ChunkCache::new(64 * 1024 * 1024)), // 64 MiB decrypted RAM read-ahead cache
        })
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn chunk_path(&self, hash: &str) -> PathBuf {
        let prefix = if hash.len() >= 2 { &hash[..2] } else { "00" };
        self.chunks_dir.join(prefix).join(hash)
    }

    /// Writes `bytes` atomically via temp file + rename.
    pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), VcsError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| VcsError::Io(e.to_string()))?;
        }
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, bytes).map_err(|e| VcsError::Io(e.to_string()))?;
        fs::rename(&tmp, path).map_err(|e| VcsError::Io(e.to_string()))?;
        Ok(())
    }

    /// Stores one plaintext chunk if absent (content-addressed deduplication).
    pub fn put_chunk(&self, plaintext: &[u8]) -> Result<(String, bool), VcsError> {
        let hash = hash_bytes(plaintext);
        let path = self.chunk_path(&hash);
        if path.is_file() {
            return Ok((hash, false));
        }
        let blob = self.cipher.encrypt(plaintext).map_err(VcsError::Crypto)?;
        let encoded = encode_blob_binary(&blob);
        Self::write_atomic(&path, &encoded)?;
        Ok((hash, true))
    }

    /// Reads, decrypts, and verifies the BLAKE3 hash of one chunk.
    /// Uses the bounded in-memory decrypted cache for fast streaming playback.
    /// Returns `VcsError::CorruptChunk` if a single bit changed.
    pub fn get_chunk(&self, hash: &str) -> Result<Vec<u8>, VcsError> {
        if let Ok(mut cache) = self.cache.lock()
            && let Some(hit) = cache.get(hash)
        {
            return Ok((*hit).clone());
        }
        let path = self.chunk_path(hash);
        if !path.is_file() {
            return Err(VcsError::MissingChunk {
                hash: hash.to_owned(),
            });
        }
        let raw = fs::read(&path).map_err(|e| VcsError::Io(e.to_string()))?;
        let blob = decode_blob_binary(&raw).map_err(|reason| VcsError::CorruptChunk {
            hash: hash.to_owned(),
            reason,
        })?;
        let plain = self.cipher.decrypt(&blob).map_err(VcsError::Crypto)?;
        let actual = hash_bytes(&plain);
        if actual != hash {
            return Err(VcsError::CorruptChunk {
                hash: hash.to_owned(),
                reason: "plaintext hash mismatch after decrypt".to_owned(),
            });
        }
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(hash.to_owned(), plain.clone());
        }
        Ok(plain)
    }

    /// Imports raw bytes losslessly using FastCDC chunking + deduplication.
    pub fn store_bytes(&self, data: &[u8], cfg: ChunkerConfig) -> Result<MediaManifest, VcsError> {
        let full_hash = hash_bytes(data);
        let slices = chunk_bytes(data, cfg);
        let mut chunk_hashes = Vec::with_capacity(slices.len());
        for s in slices {
            let chunk = &data[s.offset..s.offset + s.len];
            let (h, _) = self.put_chunk(chunk)?;
            chunk_hashes.push(h);
        }
        Ok(MediaManifest {
            full_hash,
            total_bytes: data.len() as u64,
            chunk_hashes,
        })
    }

    /// Reads back and verifies every chunk AND the full-file BLAKE3 hash.
    pub fn load_bytes(&self, manifest: &MediaManifest) -> Result<Vec<u8>, VcsError> {
        let mut out = Vec::with_capacity(manifest.total_bytes as usize);
        for h in &manifest.chunk_hashes {
            let chunk = self.get_chunk(h)?;
            out.extend_from_slice(&chunk);
        }
        let actual = hash_bytes(&out);
        if actual != manifest.full_hash {
            return Err(VcsError::CorruptChunk {
                hash: manifest.full_hash.clone(),
                reason: "reassembled file hash mismatch".to_owned(),
            });
        }
        Ok(out)
    }

    /// Lists all chunk hashes currently stored on disk.
    pub fn list_chunks(&self) -> Result<Vec<(String, u64)>, VcsError> {
        let mut items = Vec::new();
        if !self.chunks_dir.is_dir() {
            return Ok(items);
        }
        for sub in fs::read_dir(&self.chunks_dir).map_err(|e| VcsError::Io(e.to_string()))? {
            let sub = sub.map_err(|e| VcsError::Io(e.to_string()))?;
            if !sub.path().is_dir() {
                continue;
            }
            for entry in fs::read_dir(sub.path()).map_err(|e| VcsError::Io(e.to_string()))? {
                let entry = entry.map_err(|e| VcsError::Io(e.to_string()))?;
                let p = entry.path();
                if p.is_file() && p.extension().and_then(|e| e.to_str()) != Some("tmp") {
                    let name = entry.file_name().to_string_lossy().to_string();
                    let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    items.push((name, size));
                }
            }
        }
        Ok(items)
    }

    /// Computes (and optionally deletes) chunks not reachable from `reachable`.
    pub fn garbage_collect(
        &self,
        reachable: &BTreeSet<String>,
        confirm_delete: bool,
    ) -> Result<GcReport, VcsError> {
        let mut report = GcReport::default();
        for (hash, size) in self.list_chunks()? {
            if !reachable.contains(&hash) {
                report.reclaimable_bytes = report.reclaimable_bytes.saturating_add(size);
                if confirm_delete {
                    let p = self.chunk_path(&hash);
                    fs::remove_file(&p).map_err(|e| VcsError::Io(e.to_string()))?;
                    report.removed_chunks += 1;
                }
                report.unreferenced_chunks.push(hash);
            }
        }
        Ok(report)
    }

    /// Pushes only missing encrypted chunks to a plain-folder remote.
    pub fn push_missing(
        &self,
        remote_root: &Path,
        hashes: &[String],
    ) -> Result<RemoteSyncReport, VcsError> {
        let remote_chunks = remote_root.join("chunks");
        fs::create_dir_all(&remote_chunks).map_err(|e| VcsError::Io(e.to_string()))?;
        let mut report = RemoteSyncReport::default();
        for h in hashes {
            let src = self.chunk_path(h);
            if !src.is_file() {
                return Err(VcsError::MissingChunk { hash: h.clone() });
            }
            let prefix = if h.len() >= 2 { &h[..2] } else { "00" };
            let dst = remote_chunks.join(prefix).join(h);
            if dst.is_file() {
                report.skipped_existing += 1;
                continue;
            }
            let bytes = fs::read(&src).map_err(|e| VcsError::Io(e.to_string()))?;
            Self::write_atomic(&dst, &bytes)?;
            report.transferred_chunks += 1;
            report.transferred_bytes += bytes.len() as u64;
        }
        Ok(report)
    }

    /// Pulls only missing encrypted chunks from a plain-folder remote (partial fetch).
    pub fn fetch_missing(
        &self,
        remote_root: &Path,
        hashes: &[String],
    ) -> Result<RemoteSyncReport, VcsError> {
        let remote_chunks = remote_root.join("chunks");
        let mut report = RemoteSyncReport::default();
        for h in hashes {
            let dst = self.chunk_path(h);
            if dst.is_file() {
                report.skipped_existing += 1;
                continue;
            }
            let prefix = if h.len() >= 2 { &h[..2] } else { "00" };
            let src = remote_chunks.join(prefix).join(h);
            if !src.is_file() {
                return Err(VcsError::MissingChunk { hash: h.clone() });
            }
            let bytes = fs::read(&src).map_err(|e| VcsError::Io(e.to_string()))?;
            Self::write_atomic(&dst, &bytes)?;
            report.transferred_chunks += 1;
            report.transferred_bytes += bytes.len() as u64;
        }
        Ok(report)
    }
}
