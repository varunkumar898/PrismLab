//! Deterministic Gear-hash FastCDC content-defined chunking and BLAKE3 hashing.
//! Pure Rust, fast on both ARM64 and x86_64, and resilient to byte shifts in media files.

use serde::{Deserialize, Serialize};

/// Tunable bounds for content-defined chunking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkerConfig {
    pub min_size: usize,
    pub avg_size: usize,
    pub max_size: usize,
}

impl Default for ChunkerConfig {
    fn default() -> Self {
        Self {
            min_size: 256 * 1024,      // 256 KiB
            avg_size: 1024 * 1024,     // 1 MiB
            max_size: 4 * 1024 * 1024, // 4 MiB
        }
    }
}

/// One content-addressed chunk slice pointing into a byte buffer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkSlice {
    pub offset: usize,
    pub len: usize,
    /// Lowercase hex BLAKE3 digest of the plaintext chunk bytes.
    pub hash: String,
}

/// Computes the BLAKE3 hex digest of `bytes`.
#[must_use]
pub fn hash_bytes(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

/// Fixed deterministic 256-entry gear table derived via splitmix64.
const fn build_gear_table() -> [u64; 256] {
    let mut table = [0_u64; 256];
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut i = 0;
    while i < 256 {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        table[i] = z ^ (z >> 31);
        i += 1;
    }
    table
}

const GEAR: [u64; 256] = build_gear_table();

/// Splits `data` using normalized Gear-hash FastCDC boundaries and hashes each chunk with BLAKE3.
#[must_use]
pub fn chunk_bytes(data: &[u8], cfg: ChunkerConfig) -> Vec<ChunkSlice> {
    if data.is_empty() {
        return Vec::new();
    }
    let min_sz = cfg.min_size.max(16);
    let max_sz = cfg.max_size.max(min_sz);
    let avg_sz = cfg.avg_size.clamp(min_sz, max_sz);
    let bits = (usize::BITS - avg_sz.leading_zeros())
        .saturating_sub(1)
        .clamp(4, 30);
    // Normalized FastCDC: slightly tighter mask before avg, looser after avg.
    let mask_s = (1_u64 << (bits + 1)) - 1;
    let mask_l = (1_u64 << (bits.saturating_sub(1))) - 1;

    let mut out = Vec::new();
    let mut offset = 0usize;
    while offset < data.len() {
        let remaining = data.len() - offset;
        let len = if remaining <= min_sz {
            remaining
        } else {
            let max_end = remaining.min(max_sz);
            let normal = remaining.min(avg_sz);
            let mut h: u64 = 0;
            let mut cut = max_end;
            let mut pos = min_sz;
            let slice = &data[offset..offset + max_end];
            while pos < normal {
                h = (h << 1).wrapping_add(GEAR[slice[pos] as usize]);
                if (h & mask_s) == 0 {
                    cut = pos;
                    break;
                }
                pos += 1;
            }
            if cut == max_end {
                while pos < max_end {
                    h = (h << 1).wrapping_add(GEAR[slice[pos] as usize]);
                    if (h & mask_l) == 0 {
                        cut = pos;
                        break;
                    }
                    pos += 1;
                }
            }
            cut
        };
        let chunk = &data[offset..offset + len];
        out.push(ChunkSlice {
            offset,
            len,
            hash: hash_bytes(chunk),
        });
        offset += len;
    }
    out
}
