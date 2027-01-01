# PrismLab Pixel Lab — Threat Model (Honest Scope)

## What Is Protected
- **Media chunks and commit data at rest** are encrypted with **XChaCha20-Poly1305** (default, 192-bit random OS nonce per chunk) or **AES-256-GCM** (hardware AES on ARM64/x86_64).
- **Integrity:** Every chunk carries both an AEAD authentication tag and a plaintext **BLAKE3** hash verified on every read. Any flipped bit, truncation, or wrong key fails cleanly — damaged media is never silently played.
- **Deduplication privacy:** Chunk hashes are computed on plaintext inside a single project; remotes receive only encrypted blobs keyed by opaque hashes and cannot inspect media contents.
- **Passphrase hardening:** User passphrases are derived via **Argon2id** with random 16-byte salt. Keys are zeroized in memory on drop (`zeroize`).
- **Key rotation:** `KeyEnvelope::rotate_passphrase` re-wraps the project data key under a new salt/passphrase without rewriting media chunks.

## What Is Not Protected / Known Limits
- **Lost key or forgotten passphrase + lost recovery key = permanent loss of media.** There is no backdoor or cloud escrow.
- **Compromised unlocked machine:** While a project is open and unlocked in RAM, decrypted chunks live briefly in the in-memory read-ahead cache. Full OS compromise can read process memory.
- **Metadata & traffic analysis:** Chunk counts, total encrypted sizes, and remote sync timing are visible to storage providers.
- **Exported files:** Exporting a timeline writes a standard unencrypted video file unless the user encrypts the destination drive.
- **External AI providers:** If a user explicitly connects a hosted model provider and approves sending frames, those frames leave the machine under that provider's terms. Local models never leave the machine.
