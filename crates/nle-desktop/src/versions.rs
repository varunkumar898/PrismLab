//! Host-isolated version book built on `nle-vcs` commit records and 3-way edit merge.
//!
//! Each version stores its own timeline/edit snapshot and parent commit id. Media bytes are
//! never copied into version snapshots; only structured edit records participate in merges.

use eframe::egui::{self, Align2, RichText};
use nle_core::{Clip, EditorEngine, EditorSnapshot, Timeline, TrackKind};
use nle_vcs::{Author, AuthorKind, Commit, MergeConflict, merge_edits};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

/// One isolated version owned by a host/collaborator.
#[derive(Debug, Clone)]
pub struct VersionEntry {
    pub id: String,
    pub label: String,
    pub owner: Option<String>,
    pub host_id: String,
    pub timeline: Timeline,
    /// Stable id of the version this one was started from (used for ancestry).
    pub parent_id: Option<String>,
    /// Timeline snapshot of the parent at the moment this version was started.
    pub base_timeline: Option<Timeline>,
    /// Commit id of the parent at the moment this version was started.
    pub parent_commit: Option<String>,
    pub commit_id: String,
    pub merged: bool,
    pub merged_into: Option<String>,
    pub is_main: bool,
    pub created_at: u64,
    pub modified_tracks: usize,
    pub modified_clips: usize,
}

#[derive(Debug, Clone)]
pub struct PendingMerge {
    pub source_id: String,
    pub target_id: String,
    pub merged_edits: BTreeMap<String, String>,
    pub ours_edits: BTreeMap<String, String>,
    pub theirs_edits: BTreeMap<String, String>,
    pub conflicts: Vec<MergeConflict>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeReport {
    pub auto_merged: bool,
    pub conflicts: usize,
    pub target_id: String,
    pub source_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResolutionChoice {
    Host,
    Theirs,
    BothAsNew,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TrackMeta {
    id: u64,
    name: String,
    kind: TrackKind,
    muted: bool,
    solo: bool,
    locked: bool,
}

/// Live version book for the desktop app.
#[derive(Debug)]
pub struct VersionBook {
    pub versions: Vec<VersionEntry>,
    pub active_id: String,
    pub revision: u64,
    pub status: String,
    pub pending_merge: Option<PendingMerge>,
    next_sequence: u64,
    host_label: String,
}

impl VersionBook {
    #[must_use]
    pub fn from_snapshot(snap: &EditorSnapshot) -> Self {
        let project = &snap.project;
        let host_label = {
            let h = project.host_id.trim();
            if h.is_empty() {
                "Host".to_owned()
            } else {
                h.to_owned()
            }
        };
        let id = if project.active_version_id.trim().is_empty() {
            "main".to_owned()
        } else {
            project.active_version_id.clone()
        };
        let label = if project.active_version_label.trim().is_empty() {
            "Main".to_owned()
        } else {
            project.active_version_label.clone()
        };
        let owner = project.owner_label.clone();
        let timeline = project.timeline.clone();
        let edits = timeline_edits(&timeline).unwrap_or_default();
        let commit = build_commit(
            Vec::new(),
            label.as_str(),
            owner.as_deref().unwrap_or(host_label.as_str()),
            now_unix(),
            &edits,
        );
        let entry = VersionEntry {
            id: id.clone(),
            label,
            owner,
            host_id: host_label.clone(),
            timeline,
            parent_id: None,
            base_timeline: None,
            parent_commit: None,
            commit_id: commit.id,
            merged: false,
            merged_into: None,
            is_main: true,
            created_at: now_unix(),
            modified_tracks: 0,
            modified_clips: 0,
        };
        Self {
            versions: vec![entry],
            active_id: id,
            revision: 1,
            status: "Version book ready (host-isolated)".to_owned(),
            pending_merge: None,
            next_sequence: 1,
            host_label,
        }
    }

    #[must_use]
    pub fn entry(&self, id: &str) -> Option<&VersionEntry> {
        self.versions.iter().find(|v| v.id == id)
    }

    /// Captures live engine edits into the active version's isolated snapshot.
    pub fn capture_active(&mut self, engine: &EditorEngine) {
        let snap = engine.snapshot();
        let timeline = snap.project.timeline.clone();
        let Some(idx) = self.versions.iter().position(|v| v.id == self.active_id) else {
            return;
        };
        if self.versions[idx].timeline == timeline {
            return;
        }
        let edits = timeline_edits(&timeline).unwrap_or_default();
        let entry = &self.versions[idx];
        let parent_edits = entry
            .base_timeline
            .as_ref()
            .and_then(|tl| timeline_edits(tl).ok())
            .unwrap_or_default();
        let (modified_tracks, modified_clips) = count_changes(&parent_edits, &edits);
        let commit = build_commit(
            entry.parent_commit.iter().cloned().collect::<Vec<String>>(),
            entry.label.as_str(),
            entry.owner.as_deref().unwrap_or(entry.host_id.as_str()),
            now_unix(),
            &edits,
        );
        if let Some(entry) = self.versions.get_mut(idx) {
            entry.timeline = timeline;
            entry.commit_id = commit.id;
            entry.modified_tracks = modified_tracks;
            entry.modified_clips = modified_clips;
        }
    }

    /// Switches the shared editor timeline to another isolated version.
    pub fn switch_to(&mut self, engine: &mut EditorEngine, id: &str) -> bool {
        if self.entry(id).is_none() {
            self.status = format!("Version '{id}' was not found");
            return false;
        }
        self.capture_active(engine);
        let Some(target) = self.entry(id).cloned() else {
            return false;
        };
        engine.load_version_timeline(
            target.id.as_str(),
            target.label.as_str(),
            target.owner.as_deref(),
            target.host_id.as_str(),
            target.timeline.clone(),
        );
        self.active_id = target.id.clone();
        self.revision = self.revision.saturating_add(1);
        self.status = format!(
            "Opened version '{}' ({})",
            target.label,
            target.owner.as_deref().unwrap_or(target.host_id.as_str())
        );
        true
    }

    /// Starts a new isolated version from `base_id` (or the active version) and switches to it.
    pub fn create_from(
        &mut self,
        engine: &mut EditorEngine,
        base_id: Option<&str>,
        label: Option<&str>,
    ) -> Option<String> {
        self.capture_active(engine);
        let base_id = base_id.unwrap_or(self.active_id.as_str());
        let base = self.entry(base_id)?.clone();
        let sequence = self.next_sequence.max(1);
        self.next_sequence = sequence.saturating_add(1);
        let id = format!("ver-{sequence}");
        let label = label
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("New Version {sequence}"));
        let mut timeline = base.timeline.clone();
        timeline.playhead_frame = 0;
        let edits = timeline_edits(&timeline).unwrap_or_default();
        let commit = build_commit(
            vec![base.commit_id.clone()],
            label.as_str(),
            self.host_label.as_str(),
            now_unix(),
            &edits,
        );
        let entry = VersionEntry {
            id: id.clone(),
            label: label.clone(),
            owner: Some(self.host_label.clone()),
            host_id: self.host_label.clone(),
            timeline: timeline.clone(),
            parent_id: Some(base.id.clone()),
            base_timeline: Some(base.timeline.clone()),
            parent_commit: Some(base.commit_id.clone()),
            commit_id: commit.id,
            merged: false,
            merged_into: None,
            is_main: false,
            created_at: now_unix(),
            modified_tracks: 0,
            modified_clips: 0,
        };
        self.versions.push(entry);
        engine.load_version_timeline(
            id.as_str(),
            label.as_str(),
            Some(self.host_label.as_str()),
            self.host_label.as_str(),
            timeline,
        );
        self.active_id = id.clone();
        self.revision = self.revision.saturating_add(1);
        self.status = format!("Started new version '{label}' from '{}'", base.label);
        Some(id)
    }

    /// Merges `source_id` into `target_id` using `nle_vcs::merge_edits` against their common ancestor.
    pub fn merge_into(
        &mut self,
        engine: &mut EditorEngine,
        source_id: &str,
        target_id: &str,
    ) -> Result<MergeReport, String> {
        if source_id == target_id {
            return Err("Choose two different versions to merge".to_owned());
        }
        self.capture_active(engine);
        let source = self
            .entry(source_id)
            .cloned()
            .ok_or_else(|| "Source version not found".to_owned())?;
        let target = self
            .entry(target_id)
            .cloned()
            .ok_or_else(|| "Target version not found".to_owned())?;
        let base_timeline = self.common_ancestor_timeline(&source, &target);
        let base = timeline_edits(&base_timeline).unwrap_or_default();
        let ours = timeline_edits(&target.timeline)?;
        let theirs = timeline_edits(&source.timeline)?;
        let outcome = merge_edits(&base, &ours, &theirs);
        if outcome.conflicts.is_empty() {
            self.finish_target_merge(
                engine,
                &source,
                &target,
                &outcome.merged_edits,
                format!(
                    "Merged '{}' into '{}' - no conflicts",
                    source.label, target.label
                ),
            )?;
            self.status = format!(
                "Merged '{}' into '{}' (clean merge)",
                source.label, target.label
            );
            self.pending_merge = None;
            Ok(MergeReport {
                auto_merged: true,
                conflicts: 0,
                target_id: target_id.to_owned(),
                source_id: source_id.to_owned(),
            })
        } else {
            let count = outcome.conflicts.len();
            self.pending_merge = Some(PendingMerge {
                source_id: source_id.to_owned(),
                target_id: target_id.to_owned(),
                merged_edits: outcome.merged_edits,
                ours_edits: ours,
                theirs_edits: theirs,
                conflicts: outcome.conflicts,
            });
            self.status = format!(
                "{count} overlapping edit(s) between '{}' and '{}' - choose how to keep them",
                source.label, target.label
            );
            Ok(MergeReport {
                auto_merged: false,
                conflicts: count,
                target_id: target_id.to_owned(),
                source_id: source_id.to_owned(),
            })
        }
    }

    fn resolve_pending(&mut self, engine: &mut EditorEngine, choice: ResolutionChoice) {
        let Some(pending) = self.pending_merge.take() else {
            return;
        };
        let Some(source) = self.entry(&pending.source_id).cloned() else {
            self.status = "Source version no longer exists".to_owned();
            return;
        };
        let Some(target) = self.entry(&pending.target_id).cloned() else {
            self.status = "Target version no longer exists".to_owned();
            return;
        };
        let mut resolved = pending.merged_edits.clone();
        let conflict_note = match choice {
            ResolutionChoice::Host => {
                for c in &pending.conflicts {
                    if let Some(v) = pending.ours_edits.get(&c.key) {
                        resolved.insert(c.key.clone(), v.clone());
                    } else {
                        resolved.remove(&c.key);
                    }
                }
                "Keep Host"
            }
            ResolutionChoice::Theirs => {
                for c in &pending.conflicts {
                    if let Some(v) = pending.theirs_edits.get(&c.key) {
                        resolved.insert(c.key.clone(), v.clone());
                    } else {
                        resolved.remove(&c.key);
                    }
                }
                "Keep Theirs"
            }
            ResolutionChoice::BothAsNew => {
                for c in &pending.conflicts {
                    if let Some(v) = pending.theirs_edits.get(&c.key) {
                        resolved.insert(c.key.clone(), v.clone());
                    } else {
                        resolved.remove(&c.key);
                    }
                }
                "Keep Both as New Version"
            }
        };

        if matches!(choice, ResolutionChoice::BothAsNew) {
            let new_timeline = timeline_from_edits(&resolved, &target.timeline)
                .unwrap_or_else(|_| target.timeline.clone());
            let sequence = self.next_sequence.max(1);
            self.next_sequence = sequence.saturating_add(1);
            let id = format!("ver-{sequence}");
            let label = format!("{} + {}", source.label, target.label);
            let edits = timeline_edits(&new_timeline).unwrap_or_default();
            let commit = build_commit(
                vec![target.commit_id.clone(), source.commit_id.clone()],
                label.as_str(),
                source.owner.as_deref().unwrap_or(self.host_label.as_str()),
                now_unix(),
                &edits,
            );
            let entry = VersionEntry {
                id: id.clone(),
                label: label.clone(),
                owner: Some(
                    source
                        .owner
                        .clone()
                        .unwrap_or_else(|| self.host_label.clone()),
                ),
                host_id: source.host_id.clone(),
                timeline: new_timeline.clone(),
                parent_id: Some(target.id.clone()),
                base_timeline: Some(target.timeline.clone()),
                parent_commit: Some(target.commit_id.clone()),
                commit_id: commit.id,
                merged: true,
                merged_into: None,
                is_main: false,
                created_at: now_unix(),
                modified_tracks: count_changes(&pending.ours_edits, &edits).0,
                modified_clips: count_changes(&pending.ours_edits, &edits).1,
            };
            self.versions.push(entry);
            engine.load_version_timeline(
                id.as_str(),
                label.as_str(),
                source.owner.as_deref(),
                source.host_id.as_str(),
                new_timeline,
            );
            self.active_id = id;
            self.revision = self.revision.saturating_add(1);
            self.status = format!("Kept both edits as new version '{label}'");
            return;
        }

        if let Err(err) = self.finish_target_merge(
            engine,
            &source,
            &target,
            &resolved,
            format!("Merged '{}' into '{}'", source.label, target.label),
        ) {
            self.status = err;
            return;
        }
        self.status = format!(
            "Merged '{}' into '{}' using {conflict_note}",
            source.label, target.label
        );
    }

    fn finish_target_merge(
        &mut self,
        engine: &mut EditorEngine,
        source: &VersionEntry,
        target: &VersionEntry,
        edits: &BTreeMap<String, String>,
        message: String,
    ) -> Result<(), String> {
        let mut merged_timeline = timeline_from_edits(edits, &target.timeline)?;
        merged_timeline.playhead_frame = target
            .timeline
            .playhead_frame
            .clamp(0, merged_timeline.total_duration_frames().max(0));
        let commit = build_commit(
            vec![target.commit_id.clone(), source.commit_id.clone()],
            target.label.as_str(),
            target.owner.as_deref().unwrap_or(target.host_id.as_str()),
            now_unix(),
            edits,
        );
        let (modified_tracks, modified_clips) = {
            let target_edits = timeline_edits(&target.timeline).unwrap_or_default();
            count_changes(&target_edits, edits)
        };
        let Some(target_idx) = self.versions.iter().position(|v| v.id == target.id) else {
            return Err("Target version no longer exists".to_owned());
        };
        if let Some(entry) = self.versions.get_mut(target_idx) {
            entry.timeline = merged_timeline.clone();
            entry.commit_id = commit.id;
            entry.merged = true;
            entry.modified_tracks = modified_tracks;
            entry.modified_clips = modified_clips;
        }
        if let Some(source_entry) = self.versions.iter_mut().find(|v| v.id == source.id) {
            source_entry.merged_into = Some(target.id.clone());
        }
        if self.active_id == target.id {
            engine.replace_timeline_for_merge(merged_timeline);
        }
        self.revision = self.revision.saturating_add(1);
        self.status = message;
        Ok(())
    }

    fn ancestor_chain(&self, id: &str) -> Vec<String> {
        let mut chain = Vec::new();
        let mut seen = BTreeSet::new();
        let mut current = Some(id.to_owned());
        while let Some(cid) = current {
            if !seen.insert(cid.clone()) {
                break;
            }
            chain.push(cid.clone());
            if chain.len() > self.versions.len() + 2 {
                break;
            }
            current = self
                .versions
                .iter()
                .find(|v| v.id == cid)
                .and_then(|v| v.parent_id.clone());
        }
        chain
    }

    fn common_ancestor_timeline(&self, source: &VersionEntry, target: &VersionEntry) -> Timeline {
        // Find the first version along source's ancestry that also appears in target's ancestry.
        let target_chain: BTreeSet<String> = self.ancestor_chain(&target.id).into_iter().collect();
        let source_chain = self.ancestor_chain(&source.id);
        let Some(pos) = source_chain.iter().position(|id| target_chain.contains(id)) else {
            // No shared history: fall back to the source snapshot (nothing silently discarded).
            return source.timeline.clone();
        };
        let common_id = source_chain[pos].clone();
        if pos > 0 {
            // The source-side child directly below the common ancestor snapshots it at branch time.
            let child_id = &source_chain[pos - 1];
            if let Some(base) = self
                .entry(child_id)
                .and_then(|child| child.base_timeline.as_ref())
            {
                return base.clone();
            }
        } else {
            // Source itself is the common ancestor: use the target-side branch snapshot.
            for id in self.ancestor_chain(&target.id) {
                if let Some(entry) = self.entry(&id)
                    && entry.parent_id.as_deref() == Some(common_id.as_str())
                    && let Some(base) = entry.base_timeline.as_ref()
                {
                    return base.clone();
                }
            }
        }
        self.entry(&common_id)
            .map_or_else(|| source.timeline.clone(), |entry| entry.timeline.clone())
    }

    /// Draws the conflict resolution modal when a merge needs a user decision.
    pub fn draw_conflict_modal(&mut self, ctx: &egui::Context, engine: &mut EditorEngine) {
        let Some(pending) = self.pending_merge.as_ref() else {
            return;
        };
        let source_label = self
            .entry(&pending.source_id)
            .map(|v| v.label.clone())
            .unwrap_or_else(|| "Their Version".to_owned());
        let target_label = self
            .entry(&pending.target_id)
            .map(|v| v.label.clone())
            .unwrap_or_else(|| "Host Version".to_owned());
        let conflict_lines: Vec<String> = pending
            .conflicts
            .iter()
            .map(|c| {
                let what = if c.key.starts_with("clip:") {
                    "Clip"
                } else if c.key.starts_with("track:") {
                    "Track"
                } else {
                    "Timeline"
                };
                format!("{what} edit overlaps: {}", c.key)
            })
            .collect();
        let conflict_count = pending.conflicts.len();
        let mut choice: Option<ResolutionChoice> = None;
        egui::Window::new("Merge Conflicts")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(RichText::new("Overlapping edits were not overwritten.").strong());
                ui.label(format!("Host: {target_label}   |   Theirs: {source_label}"));
                ui.add_space(4.0_f32);
                for line in conflict_lines.iter().take(8) {
                    ui.label(RichText::new(line).size(10.5_f32));
                }
                if conflict_count > 8 {
                    ui.label(format!("...and {} more", conflict_count - 8));
                }
                ui.add_space(8.0_f32);
                ui.horizontal(|ui| {
                    if ui.button("Keep Host").clicked() {
                        choice = Some(ResolutionChoice::Host);
                    }
                    if ui.button("Keep Theirs").clicked() {
                        choice = Some(ResolutionChoice::Theirs);
                    }
                    if ui.button("Keep Both as New Version").clicked() {
                        choice = Some(ResolutionChoice::BothAsNew);
                    }
                });
            });
        if let Some(choice) = choice {
            self.resolve_pending(engine, choice);
        }
    }
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn build_commit(
    parents: Vec<String>,
    message: &str,
    author_name: &str,
    timestamp_unix: u64,
    edits: &BTreeMap<String, String>,
) -> Commit {
    Commit::build(
        parents,
        Author {
            kind: AuthorKind::Human,
            name: author_name.to_owned(),
            model: None,
        },
        message.to_owned(),
        timestamp_unix,
        edits.clone(),
        BTreeMap::new(),
        BTreeMap::new(),
    )
}

/// Converts a timeline into structured, media-byte-free edit records for 3-way merge.
pub fn timeline_edits(timeline: &Timeline) -> Result<BTreeMap<String, String>, String> {
    let mut edits = BTreeMap::new();
    let mut skeleton = timeline.clone();
    skeleton.tracks.clear();
    skeleton.playhead_frame = 0;
    let meta = serde_json::to_string(&skeleton).map_err(|e| e.to_string())?;
    edits.insert("timeline".to_owned(), meta);
    for (idx, track) in timeline.tracks.iter().enumerate() {
        let track_meta = TrackMeta {
            id: track.id,
            name: track.name.clone(),
            kind: track.kind,
            muted: track.muted,
            solo: track.solo,
            locked: track.locked,
        };
        let encoded = serde_json::to_string(&track_meta).map_err(|e| e.to_string())?;
        edits.insert(format!("track:{idx:04}:{}", track.id), encoded);
        for clip in &track.clips {
            let encoded = serde_json::to_string(clip).map_err(|e| e.to_string())?;
            edits.insert(format!("clip:{}", clip.id), encoded);
        }
    }
    Ok(edits)
}

/// Rebuilds a timeline from merged edit records, preserving `fallback` for any missing keys.
pub fn timeline_from_edits(
    edits: &BTreeMap<String, String>,
    fallback: &Timeline,
) -> Result<Timeline, String> {
    let mut timeline = if let Some(meta) = edits.get("timeline") {
        serde_json::from_str::<Timeline>(meta).map_err(|e| e.to_string())?
    } else {
        fallback.clone()
    };
    timeline.playhead_frame = fallback.playhead_frame;
    timeline.tracks.clear();

    let mut track_keys: Vec<(&String, &String)> = edits
        .iter()
        .filter(|(k, _)| k.starts_with("track:"))
        .collect();
    track_keys.sort_by(|a, b| a.0.cmp(b.0));
    let mut index_by_track_id: BTreeMap<u64, usize> = BTreeMap::new();
    for (_, encoded) in track_keys {
        let Ok(meta) = serde_json::from_str::<TrackMeta>(encoded) else {
            continue;
        };
        index_by_track_id.insert(meta.id, timeline.tracks.len());
        timeline.tracks.push(nle_core::Track {
            id: meta.id,
            name: meta.name,
            kind: meta.kind,
            muted: meta.muted,
            solo: meta.solo,
            locked: meta.locked,
            clips: Vec::new(),
        });
    }

    let mut clips: Vec<Clip> = Vec::new();
    for (key, encoded) in edits.iter().filter(|(k, _)| k.starts_with("clip:")) {
        let _ = key;
        if let Ok(clip) = serde_json::from_str::<Clip>(encoded) {
            clips.push(clip);
        }
    }
    for mut clip in clips {
        if let Some(&idx) = index_by_track_id.get(&clip.track_id)
            && let Some(track) = timeline.tracks.get_mut(idx)
        {
            clip.track_id = track.id;
            track.clips.push(clip);
        }
    }
    for track in &mut timeline.tracks {
        track.clips.sort_by_key(|c| (c.start_frame, c.id));
    }
    timeline.name = fallback.name.clone();
    Ok(timeline)
}

fn count_changes(
    base: &BTreeMap<String, String>,
    next: &BTreeMap<String, String>,
) -> (usize, usize) {
    let mut keys = BTreeSet::new();
    keys.extend(base.keys().cloned());
    keys.extend(next.keys().cloned());
    let mut tracks = 0_usize;
    let mut clips = 0_usize;
    for key in keys {
        if base.get(&key) == next.get(&key) {
            continue;
        }
        if key.starts_with("track:") {
            tracks += 1;
        } else if key.starts_with("clip:") {
            clips += 1;
        }
    }
    (tracks, clips)
}

/// Stable short id useful for UI badges and summaries.
#[must_use]
pub fn short_commit(id: &str) -> String {
    let mut out = String::new();
    for ch in id.chars().take(8) {
        out.push(ch);
    }
    if out.is_empty() {
        "unknown".to_owned()
    } else {
        out
    }
}

/// Formats a UNIX timestamp as `(YYYY-MM-DD, HH:MM)` in UTC without external crates.
#[must_use]
pub fn format_unix_utc(ts: u64) -> (String, String) {
    let days = (ts / 86_400) as i64;
    let secs = ts % 86_400;
    let (year, month, day) = civil_from_days(days);
    (
        format!("{year:04}-{month:02}-{day:02}"),
        format!("{:02}:{:02}", secs / 3600, (secs % 3600) / 60),
    )
}

fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::{ResolutionChoice, VersionBook};
    use nle_core::{EditorEngine, TrackKind};

    fn clip_duration(engine: &EditorEngine, clip_id: u64) -> Option<i64> {
        engine
            .snapshot()
            .project
            .timeline
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .find(|c| c.id == clip_id)
            .map(|c| c.duration_frames)
    }

    #[test]
    fn version_book_merges_non_overlapping_edits_after_switching() -> Result<(), String> {
        let mut engine =
            EditorEngine::new_empty_named("VersionMergeTest").map_err(|e| e.to_string())?;
        let v1 = engine.add_track("V1", TrackKind::Video);
        let v2 = engine.add_track("V2", TrackKind::Video);
        let c1 = engine
            .add_title_clip(v1, 0, 24, "One")
            .ok_or_else(|| "clip one".to_owned())?;
        let c2 = engine
            .add_title_clip(v2, 0, 24, "Two")
            .ok_or_else(|| "clip two".to_owned())?;
        let mut book = VersionBook::from_snapshot(&engine.snapshot());

        let branch_id = book
            .create_from(&mut engine, None, Some("Host Edit"))
            .ok_or_else(|| "create version".to_owned())?;
        // Host-side version trims clip 1.
        if !engine.trim_clip(c1, "right", -8) {
            return Err("trim clip 1 failed".to_owned());
        }
        if !book.switch_to(&mut engine, "main") {
            return Err("switch to main failed".to_owned());
        }
        // Main trims clip 2 (non-overlapping with the host version edit).
        if !engine.trim_clip(c2, "right", -12) {
            return Err("trim clip 2 failed".to_owned());
        }

        let report = book.merge_into(&mut engine, &branch_id, "main")?;
        if !report.auto_merged || report.conflicts != 0 {
            return Err(format!("expected clean merge, got {report:?}"));
        }
        // The common ancestor is Main's snapshot at branch time, so both edits survive.
        if clip_duration(&engine, c1) != Some(16) {
            return Err(format!(
                "host edit lost after merge: {:?}",
                clip_duration(&engine, c1)
            ));
        }
        if clip_duration(&engine, c2) != Some(12) {
            return Err(format!(
                "main edit lost after merge: {:?}",
                clip_duration(&engine, c2)
            ));
        }
        let main = book
            .entry("main")
            .ok_or_else(|| "main missing".to_owned())?;
        if !main.merged {
            return Err("main should be marked as merged".to_owned());
        }
        let source = book
            .entry(&branch_id)
            .ok_or_else(|| "branch missing".to_owned())?;
        if source.merged_into.as_deref() != Some("main") {
            return Err("source should record that it merged into main".to_owned());
        }
        Ok(())
    }

    #[test]
    fn version_book_reports_conflicts_and_never_silently_overwrites() -> Result<(), String> {
        let mut engine =
            EditorEngine::new_empty_named("VersionConflictTest").map_err(|e| e.to_string())?;
        let track = engine.add_track("V1", TrackKind::Video);
        let clip = engine
            .add_title_clip(track, 0, 24, "One")
            .ok_or_else(|| "clip".to_owned())?;
        let mut book = VersionBook::from_snapshot(&engine.snapshot());

        let branch_id = book
            .create_from(&mut engine, None, Some("Their Edit"))
            .ok_or_else(|| "create version".to_owned())?;
        if !engine.trim_clip(clip, "right", -4) {
            return Err("trim branch failed".to_owned());
        }
        if !book.switch_to(&mut engine, "main") {
            return Err("switch to main failed".to_owned());
        }
        if !engine.trim_clip(clip, "right", -10) {
            return Err("trim main failed".to_owned());
        }
        let before = clip_duration(&engine, clip);

        let report = book.merge_into(&mut engine, &branch_id, "main")?;
        if report.auto_merged || report.conflicts != 1 {
            return Err(format!("expected one conflict, got {report:?}"));
        }
        // Nothing was overwritten while the conflict waits for a user decision.
        if clip_duration(&engine, clip) != before || book.pending_merge.is_none() {
            return Err("conflict must not overwrite main before resolution".to_owned());
        }

        // Keep Host keeps main's version of the overlapping clip.
        book.resolve_pending(&mut engine, ResolutionChoice::Host);
        if clip_duration(&engine, clip) != Some(14) {
            return Err(format!(
                "Keep Host should preserve host trim: {:?}",
                clip_duration(&engine, clip)
            ));
        }
        Ok(())
    }
}
