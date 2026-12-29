//! High-throughput, bounded-memory streaming media backend for large files (100GB+).
//!
//! Pure Rust, `#![forbid(unsafe_code)]`:
//! - Uses `File` + `Seek` byte-range reads so memory stays O(chunk_size), never O(file_size).
//! - Supports 8-bit, 10-bit, 12-bit, Float16, and Float32 frame descriptors across major codecs.
//! - True O(1) arena-backed LRU `FrameCache` and always-sorted O(log n) `KeyframeIndex`.
//! - Decides lossless pass-through (`SmartStreamCopy`) when source and target match.
//! - Provides real PCM waveform peak extraction and offline media relinking helpers.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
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
    PngSequence,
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
        && matches!(
            dst.codec,
            CodecFamily::ProRes | CodecFamily::DnxHr | CodecFamily::Raw
        )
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

/// Always-sorted GOP keyframe index. Inserting out-of-order keeps the sorted invariant.
#[derive(Debug, Default, Clone)]
pub struct KeyframeIndex {
    entries: Vec<KeyframeEntry>,
}

impl KeyframeIndex {
    pub fn push(&mut self, entry: KeyframeEntry) {
        if self
            .entries
            .last()
            .is_none_or(|last| entry.pts_frame >= last.pts_frame)
        {
            self.entries.push(entry);
        } else {
            let pos = self
                .entries
                .partition_point(|e| e.pts_frame <= entry.pts_frame);
            self.entries.insert(pos, entry);
        }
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

    /// Returns the nearest keyframe at or before `target_frame` in O(log n).
    #[must_use]
    pub fn lookup_floor(&self, target_frame: i64) -> Option<KeyframeEntry> {
        if self.entries.is_empty() {
            return None;
        }
        let idx = self
            .entries
            .partition_point(|e| e.pts_frame <= target_frame);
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

#[derive(Debug)]
struct LruNode {
    key: FrameKey,
    bytes: Vec<u8>,
    prev: Option<usize>,
    next: Option<usize>,
}

/// True O(1) arena-backed doubly-linked LRU frame cache (`#![forbid(unsafe_code)]`).
#[derive(Debug)]
pub struct FrameCache {
    max_bytes: usize,
    current_bytes: usize,
    nodes: Vec<Option<LruNode>>,
    free_list: Vec<usize>,
    index: HashMap<FrameKey, usize>,
    head: Option<usize>, // least recently used
    tail: Option<usize>, // most recently used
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
            nodes: Vec::new(),
            free_list: Vec::new(),
            index: HashMap::new(),
            head: None,
            tail: None,
            hits: 0,
            misses: 0,
            evictions: 0,
        }
    }

    pub fn get(&mut self, key: &FrameKey) -> Option<&[u8]> {
        let Some(&idx) = self.index.get(key) else {
            self.misses += 1;
            return None;
        };
        self.hits += 1;
        self.move_to_tail(idx);
        self.nodes
            .get(idx)
            .and_then(Option::as_ref)
            .map(|n| n.bytes.as_slice())
    }

    pub fn insert(&mut self, key: FrameKey, bytes: Vec<u8>) {
        let sz = bytes.len();
        if sz > self.max_bytes {
            return;
        }
        if let Some(&existing_idx) = self.index.get(&key) {
            self.remove_node(existing_idx);
        }
        while self.current_bytes + sz > self.max_bytes {
            let Some(victim_idx) = self.head else {
                break;
            };
            self.remove_node(victim_idx);
            self.evictions += 1;
        }
        let idx = self.alloc_node(LruNode {
            key: key.clone(),
            bytes,
            prev: None,
            next: None,
        });
        self.current_bytes += sz;
        self.index.insert(key, idx);
        self.push_tail(idx);
    }

    #[must_use]
    pub fn stats(&self) -> CacheStats {
        CacheStats {
            entries: self.index.len(),
            current_bytes: self.current_bytes,
            max_bytes: self.max_bytes,
            hits: self.hits,
            misses: self.misses,
            evictions: self.evictions,
        }
    }

    fn alloc_node(&mut self, node: LruNode) -> usize {
        if let Some(slot) = self.free_list.pop() {
            self.nodes[slot] = Some(node);
            slot
        } else {
            let slot = self.nodes.len();
            self.nodes.push(Some(node));
            slot
        }
    }

    fn detach(&mut self, idx: usize) {
        let (prev, next) = match self.nodes[idx].as_ref() {
            Some(n) => (n.prev, n.next),
            None => return,
        };
        if let Some(p) = prev {
            if let Some(pn) = self.nodes[p].as_mut() {
                pn.next = next;
            }
        } else {
            self.head = next;
        }
        if let Some(nx) = next {
            if let Some(nn) = self.nodes[nx].as_mut() {
                nn.prev = prev;
            }
        } else {
            self.tail = prev;
        }
        if let Some(n) = self.nodes[idx].as_mut() {
            n.prev = None;
            n.next = None;
        }
    }

    fn push_tail(&mut self, idx: usize) {
        let old_tail = self.tail;
        if let Some(n) = self.nodes[idx].as_mut() {
            n.prev = old_tail;
            n.next = None;
        }
        if let Some(t) = old_tail {
            if let Some(tn) = self.nodes[t].as_mut() {
                tn.next = Some(idx);
            }
        } else {
            self.head = Some(idx);
        }
        self.tail = Some(idx);
    }

    fn move_to_tail(&mut self, idx: usize) {
        if self.tail == Some(idx) {
            return;
        }
        self.detach(idx);
        self.push_tail(idx);
    }

    fn remove_node(&mut self, idx: usize) {
        self.detach(idx);
        if let Some(node) = self.nodes[idx].take() {
            self.current_bytes = self.current_bytes.saturating_sub(node.bytes.len());
            self.index.remove(&node.key);
            self.free_list.push(idx);
        }
    }
}

/// Computes normalized waveform peaks `[0.0, 1.0]` directly from real 16-bit PCM samples.
#[must_use]
pub fn compute_pcm_peaks(samples: &[i16], bins: usize) -> Vec<f32> {
    if samples.is_empty() || bins == 0 {
        return Vec::new();
    }
    let chunk = samples.len().div_ceil(bins);
    samples
        .chunks(chunk)
        .map(|slice| {
            let max_abs = slice.iter().map(|&s| s.unsigned_abs()).max().unwrap_or(0);
            f32::from(max_abs) / f32::from(i16::MAX)
        })
        .collect()
}

/// Searches candidate directories to relink an offline media file by filename.
#[must_use]
pub fn relink_media_path(original_path: &Path, search_dirs: &[PathBuf]) -> Option<PathBuf> {
    if original_path.is_file() {
        return Some(original_path.to_path_buf());
    }
    let file_name = original_path.file_name()?;
    for dir in search_dirs {
        let candidate = dir.join(file_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Probes whether `ffmpeg` is available next to PrismLab or on `PATH` without shell invocation.
#[must_use]
pub fn probe_ffmpeg_version() -> Option<String> {
    let ffmpeg = crate::ffi::resolve_tool("ffmpeg")?;
    let output = Command::new(ffmpeg).arg("-version").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines().next().map(str::to_owned)
}
