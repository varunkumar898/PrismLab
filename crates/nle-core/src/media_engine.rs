//! High-throughput, bounded-memory streaming media backend for large files (100GB+).
//!
//! Pure Rust, `#![forbid(unsafe_code)]`:
//! - Uses `File` + `Seek` byte-range reads so memory stays O(chunk_size), never O(file_size).
//! - Supports 8-bit, 10-bit, 12-bit, Float16, and Float32 frame descriptors across major codecs.
//! - Enforces a strict byte-budget LRU `FrameCache` and O(log n) `KeyframeIndex`.
//! - Decides lossless pass-through (`SmartStreamCopy`) when source and target match.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BitDepth {
    Bit8,
    Bit10,
    Bit12,
    Float16,
    Float32,
}

impl BitDepth {
    #[must_use]
    pub const fn bits(self) -> u8 {
        match self {
            Self::Bit8 => 8,
            Self::Bit10 => 10,
            Self::Bit12 => 12,
            Self::Float16 => 16,
            Self::Float32 => 32,
        }
    }

    #[must_use]
    pub const fn bytes_per_component(self) -> usize {
        match self {
            Self::Bit8 => 1,
            Self::Bit10 | Self::Bit12 | Self::Float16 => 2,
            Self::Float32 => 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CodecFamily {
    H264,
    Hevc,
    Av1,
    ProRes,
    DnxHr,
    Vp9,
    Raw,
    Pcm,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ContainerFormat {
    Mov,
    Mp4,
    Mxf,
    Mkv,
    Avi,
    Wav,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamProfile {
    pub container: ContainerFormat,
    pub codec: CodecFamily,
    pub bit_depth: BitDepth,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// Lossless-first export decision preventing unnecessary generation loss.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RenderPolicy {
    /// Source and target container/codec/bit-depth/resolution match: copy packets verbatim.
    SmartStreamCopy,
    /// Lossless intermediate preserving full bit depth (e.g., 10-bit / 12-bit / float).
    LosslessTranscode,
    /// Re-encode required because resolution, codec, or grading transforms differ.
    MasterEncode,
}

#[must_use]
pub fn select_render_policy(
    src: &StreamProfile,
    dst: &StreamProfile,
    has_grade_or_fx: bool,
) -> RenderPolicy {
    if !has_grade_or_fx
        && src.container == dst.container
        && src.codec == dst.codec
        && src.bit_depth == dst.bit_depth
        && src.width == dst.width
        && src.height == dst.height
        && src.fps == dst.fps
    {
        return RenderPolicy::SmartStreamCopy;
    }
    if dst.bit_depth.bits() >= src.bit_depth.bits()
        && matches!(dst.codec, CodecFamily::ProRes | CodecFamily::DnxHr | CodecFamily::Raw)
    {
        return RenderPolicy::LosslessTranscode;
    }
    RenderPolicy::MasterEncode
}

/// O(1)-memory byte-range reader supporting arbitrarily large (100GB+) media files.
#[derive(Debug)]
pub struct ChunkedFileSource {
    file: File,
    len_bytes: u64,
    container: ContainerFormat,
}

impl ChunkedFileSource {
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let len_bytes = file.metadata()?.len();
        let mut header = [0_u8; 16];
        let read = file.read(&mut header)?;
        let container = detect_container(&header[..read]);
        Ok(Self {
            file,
            len_bytes,
            container,
        })
    }

    #[must_use]
    pub const fn len_bytes(&self) -> u64 {
        self.len_bytes
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len_bytes == 0
    }

    #[must_use]
    pub const fn container(&self) -> ContainerFormat {
        self.container
    }

    /// Reads at most `max_len` bytes starting at `offset` into `buf` without loading the file.
    pub fn read_range(&mut self, offset: u64, max_len: usize) -> io::Result<Vec<u8>> {
        if offset >= self.len_bytes || max_len == 0 {
            return Ok(Vec::new());
        }
        let avail = (self.len_bytes - offset).min(max_len as u64) as usize;
        self.file.seek(SeekFrom::Start(offset))?;
        let mut buf = vec![0_u8; avail];
        self.file.read_exact(&mut buf)?;
        Ok(buf)
    }
}

/// Detects container family from leading file signature bytes.
#[must_use]
pub fn detect_container(header: &[u8]) -> ContainerFormat {
    if header.len() >= 12 && &header[4..8] == b"ftyp" {
        if &header[8..12] == b"qt  " {
            return ContainerFormat::Mov;
        }
        return ContainerFormat::Mp4;
    }
    if header.len() >= 4 && header[..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return ContainerFormat::Mkv;
    }
    if header.len() >= 12 && &header[..4] == b"RIFF" {
        if &header[8..12] == b"AVI " {
            return ContainerFormat::Avi;
        }
        if &header[8..12] == b"WAVE" {
            return ContainerFormat::Wav;
        }
    }
    if header.len() >= 4 && header[..4] == [0x06, 0x0E, 0x2B, 0x34] {
        return ContainerFormat::Mxf;
    }
    ContainerFormat::Unknown
}

/// One GOP keyframe entry for instant O(log n) seeking on 100GB+ files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyframeEntry {
    pub pts_frame: i64,
    pub byte_offset: u64,
    pub size_bytes: u32,
}

#[derive(Debug, Default, Clone)]
pub struct KeyframeIndex {
    entries: Vec<KeyframeEntry>,
}

impl KeyframeIndex {
    pub fn push(&mut self, entry: KeyframeEntry) {
        self.entries.push(entry);
    }

    pub fn sort(&mut self) {
        self.entries.sort_by_key(|e| e.pts_frame);
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the nearest keyframe at or before `target_frame` for fast GOP decoding.
    #[must_use]
    pub fn lookup_floor(&self, target_frame: i64) -> Option<KeyframeEntry> {
        if self.entries.is_empty() {
            return None;
        }
        let idx = self.entries.partition_point(|e| e.pts_frame <= target_frame);
        if idx == 0 {
            Some(self.entries[0])
        } else {
            Some(self.entries[idx - 1])
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FrameKey {
    pub asset_id: u64,
    pub pts_frame: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheStats {
    pub entries: usize,
    pub current_bytes: usize,
    pub max_bytes: usize,
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
}

/// Byte-budgeted LRU frame cache preventing OOM on 100GB+ 10-bit/12-bit media.
#[derive(Debug)]
pub struct FrameCache {
    max_bytes: usize,
    current_bytes: usize,
    map: HashMap<FrameKey, Vec<u8>>,
    order: VecDeque<FrameKey>,
    hits: u64,
    misses: u64,
    evictions: u64,
}

impl FrameCache {
    #[must_use]
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes: max_bytes.max(1),
            current_bytes: 0,
            map: HashMap::new(),
            order: VecDeque::new(),
            hits: 0,
            misses: 0,
            evictions: 0,
        }
    }

    pub fn get(&mut self, key: &FrameKey) -> Option<&[u8]> {
        if self.map.contains_key(key) {
            self.hits += 1;
            self.order.retain(|k| k != key);
            self.order.push_back(key.clone());
            return self.map.get(key).map(Vec::as_slice);
        }
        self.misses += 1;
        None
    }

    pub fn insert(&mut self, key: FrameKey, bytes: Vec<u8>) {
        let sz = bytes.len();
        if sz > self.max_bytes {
            return;
        }
        if let Some(old) = self.map.remove(&key) {
            self.current_bytes = self.current_bytes.saturating_sub(old.len());
            self.order.retain(|k| k != &key);
        }
        while self.current_bytes + sz > self.max_bytes {
            let Some(victim) = self.order.pop_front() else {
                break;
            };
            if let Some(removed) = self.map.remove(&victim) {
                self.current_bytes = self.current_bytes.saturating_sub(removed.len());
                self.evictions += 1;
            }
        }
        self.current_bytes += sz;
        self.order.push_back(key.clone());
        self.map.insert(key, bytes);
    }

    #[must_use]
    pub fn stats(&self) -> CacheStats {
        CacheStats {
            entries: self.map.len(),
            current_bytes: self.current_bytes,
            max_bytes: self.max_bytes,
            hits: self.hits,
            misses: self.misses,
            evictions: self.evictions,
        }
    }
}

/// Probes whether `ffmpeg` is available on the host PATH without shell invocation.
#[must_use]
pub fn probe_ffmpeg_version() -> Option<String> {
    let output = Command::new("ffmpeg").arg("-version").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines().next().map(str::to_owned)
}
