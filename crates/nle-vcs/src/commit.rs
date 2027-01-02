//! Immutable commit records, named branches/tags, working state, and 3-way edit merge.
//! Commits contain structured edit data only — never duplicate video bytes.

use crate::chunker::hash_bytes;
use crate::store::{CasStore, MediaManifest, VcsError};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

pub type CommitId = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthorKind {
    Human,
    Agent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Author {
    pub kind: AuthorKind,
    pub name: String,
    #[serde(default)]
    pub model: Option<String>,
}

/// Immutable commit object pointing to media chunk manifests and serialized edit state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commit {
    pub id: CommitId,
    pub parents: Vec<CommitId>,
    pub author: Author,
    pub message: String,
    pub timestamp_unix: u64,
    /// Structured per-item edit records (key = object id e.g. `"clip:42"`, value = canonical JSON).
    pub edits: BTreeMap<String, String>,
    /// Media manifests referenced by this commit (shared across branches).
    pub media_refs: BTreeMap<String, MediaManifest>,
    /// Optional frame-level override objects (key = `"clip:id:start..end"`).
    #[serde(default)]
    pub frame_edits: BTreeMap<String, MediaManifest>,
}

impl Commit {
    #[must_use]
    pub fn build(
        parents: Vec<CommitId>,
        author: Author,
        message: String,
        timestamp_unix: u64,
        edits: BTreeMap<String, String>,
        media_refs: BTreeMap<String, MediaManifest>,
        frame_edits: BTreeMap<String, MediaManifest>,
    ) -> Self {
        let mut draft = Self {
            id: String::new(),
            parents,
            author,
            message,
            timestamp_unix,
            edits,
            media_refs,
            frame_edits,
        };
        let encoded = serde_json::to_vec(&draft).unwrap_or_default();
        draft.id = hash_bytes(&encoded);
        draft
    }

    /// Collects all chunk hashes referenced by this commit.
    #[must_use]
    pub fn referenced_chunks(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for m in self.media_refs.values().chain(self.frame_edits.values()) {
            for h in &m.chunk_hashes {
                out.insert(h.clone());
            }
        }
        out
    }
}

/// Persisted working state (auto-saved uncommitted edits on the active branch).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct WorkingState {
    pub branch: String,
    pub edits: BTreeMap<String, String>,
    pub dirty: bool,
}

/// Named branches and tags pointing at commit IDs (stored atomically as JSON).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct RefStore {
    pub active_branch: String,
    pub branches: BTreeMap<String, CommitId>,
    pub tags: BTreeMap<String, CommitId>,
}

impl RefStore {
    pub fn load(path: &Path) -> Result<Self, VcsError> {
        if !path.is_file() {
            return Ok(Self {
                active_branch: "Main".to_owned(),
                branches: BTreeMap::new(),
                tags: BTreeMap::new(),
            });
        }
        let raw = fs::read(path).map_err(|e| VcsError::Io(e.to_string()))?;
        serde_json::from_slice(&raw).map_err(|e| VcsError::Serialization(e.to_string()))
    }

    pub fn save(&self, path: &Path) -> Result<(), VcsError> {
        let bytes =
            serde_json::to_vec_pretty(self).map_err(|e| VcsError::Serialization(e.to_string()))?;
        CasStore::write_atomic(path, &bytes)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeConflict {
    pub key: String,
    pub base: Option<String>,
    pub ours: Option<String>,
    pub theirs: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictResolution {
    KeepMain,
    KeepMine,
    KeepBoth,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeOutcome {
    pub merged_edits: BTreeMap<String, String>,
    pub conflicts: Vec<MergeConflict>,
}

/// Three-way merge on structured edit maps (non-overlapping changes auto-merge cleanly).
#[must_use]
pub fn merge_edits(
    base: &BTreeMap<String, String>,
    ours: &BTreeMap<String, String>,
    theirs: &BTreeMap<String, String>,
) -> MergeOutcome {
    let mut keys = BTreeSet::new();
    keys.extend(base.keys().cloned());
    keys.extend(ours.keys().cloned());
    keys.extend(theirs.keys().cloned());

    let mut merged = BTreeMap::new();
    let mut conflicts = Vec::new();
    for k in keys {
        let b = base.get(&k);
        let o = ours.get(&k);
        let t = theirs.get(&k);
        if o == t {
            if let Some(v) = o {
                merged.insert(k, v.clone());
            }
        } else if o == b {
            if let Some(v) = t {
                merged.insert(k, v.clone());
            }
        } else if t == b {
            if let Some(v) = o {
                merged.insert(k, v.clone());
            }
        } else {
            conflicts.push(MergeConflict {
                key: k,
                base: b.cloned(),
                ours: o.cloned(),
                theirs: t.cloned(),
            });
        }
    }
    MergeOutcome {
        merged_edits: merged,
        conflicts,
    }
}
