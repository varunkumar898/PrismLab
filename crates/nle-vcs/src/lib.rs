//! Content-addressed encrypted version control engine for PrismLab Pixel Lab.
//!
//! Pure Rust, zero `unsafe`, zero network telemetry.
//! - Content-defined chunking (Gear-hash FastCDC) for intra-file video deduplication.
//! - BLAKE3 content hashing verified on every read for lossless bit-for-bit integrity.
//! - Authenticated encryption at rest via vetted RustCrypto crates (`XChaCha20-Poly1305`
//!   default and `AES-256-GCM` for hardware AES on ARM64/x86_64).
//! - Argon2id passphrase key derivation, recovery key formatting, and envelope key rotation.
//! - Immutable commit records, named branch/tag refs, 3-way edit merge with conflict reporting,
//!   garbage collection preview/sweep, and plain-folder remote push/partial fetch.

pub mod chunker;
pub mod commit;
pub mod crypto;
pub mod store;

pub use chunker::{ChunkSlice, ChunkerConfig, chunk_bytes, hash_bytes};
pub use commit::{
    Author, AuthorKind, Commit, CommitId, ConflictResolution, MergeConflict, MergeOutcome,
    RefStore, WorkingState, merge_edits,
};
pub use crypto::{
    AeadCipher, CipherKind, EncryptedBlob, KEY_LEN, KeyEnvelope, KeyMaterial, derive_key_argon2id,
    format_recovery_key, parse_recovery_key,
};
pub use store::{CasStore, ChunkCache, GcReport, MediaManifest, RemoteSyncReport, VcsError};
