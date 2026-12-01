//! Review use cases of the [`Viewer`]: opening a workspace (results of the
//! agent skill), the queue of proposals, and decisions written back to the
//! workspace and its audit log.

use std::sync::Arc;

use ferrum_domain::{
    AnnotationReport, AnnotationSet, Provenance, ResultStore, ReviewDecision, ReviewItem, ReviewStatus,
    SeriesDescriptor,
};

use super::Viewer;

/// An open workspace and what was last saved to it.
pub struct WorkspaceSession {
    pub(super) store: Arc<dyn ResultStore>,
    saved_annotations: AnnotationSet,
    saved_segments: Option<u64>,
}

/// A row of the review queue.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewEntry {
    /// The item.
    pub item: ReviewItem,
    /// Its name.
    pub name: String,
    /// `Distance`, `Area`, …, or `Segment`.
    pub kind: String,
    /// Who proposed it and when.
    pub provenance: Provenance,
}

impl Viewer {
    /// Opens the study of a workspace: checks the sources, loads the series
    /// in the background and then attaches the workspace's annotations and
    /// segments.
    pub fn open_workspace(&mut self, store: Arc<dyn ResultStore>) -> Result<(), String> {
        store.verify().map_err(|e| format!("Workspace sources changed: {e}"))?;
        let paths = store.source_paths();
        self.status.message = format!("Opening workspace {}…", store.describe());
        self.pending_workspace = Some(store);
        self.open_paths(paths);
        Ok(())
    }

    /// Picks the workspace's series among scanned ones (`None` when no
    /// workspace is being opened). A missing series cancels the opening.
    pub(super) fn take_workspace_series(&mut self, series: &mut Vec<SeriesDescriptor>) -> Option<SeriesDescriptor> {
        let id = self.pending_workspace.as_ref()?.series_id();
        match series.iter().position(|s| s.id == id) {
            Some(i) => Some(series.remove(i)),
            None => {
                self.pending_workspace = None;
                self.status.errors.push("The workspace's series is no longer in its source".into());
                None
            }
        }
    }

    /// Called after a dataset was installed: attaches a workspace being
    /// opened, or closes the open one (another study was loaded).
    pub(super) fn attach_workspace(&mut self) {
        self.workspace = None;
        let (Some(store), Some(d)) = (self.pending_workspace.take(), self.dataset.as_ref()) else {
            return;
        };
        match store.load(&d.volume) {
            Ok((annotations, segments)) => {
                self.adopt_workspace_modality(store.as_ref());
                self.annotations = annotations.unwrap_or_default();
                let has_segments = segments.is_some();
                self.segments.set = segments;
                self.segments.generation = self.bump_revision();
                self.segments.show |= has_segments;
                let pending = self.review_queue().len();
                self.status.message = format!(
                    "Workspace {}: {} annotation(s), {} segment(s), {pending} waiting for review",
                    store.describe(),
                    self.annotations.len(),
                    self.segments.set.as_ref().map_or(0, |s| s.segments().len()),
                );
                self.workspace = Some(WorkspaceSession {
                    store,
                    saved_annotations: self.annotations.clone(),
                    saved_segments: self.segments.set.as_ref().map(|s| s.revision()),
                });
            }
            Err(e) => self.status.errors.push(format!("Workspace: {e}")),
        }
    }

    /// The open workspace, if any (its description).
    pub fn workspace(&self) -> Option<String> {
        self.workspace.as_ref().map(|w| w.store.describe())
    }

    /// The content lineage of the open workspace's annotations and segment
    /// metadata (Stage 33), oldest first; empty when no workspace is open or
    /// it keeps no lineage.
    pub fn lineage(&self) -> Vec<ferrum_domain::lineage::LineageEntry> {
        self.workspace.as_ref().and_then(|w| w.store.lineage().ok()).unwrap_or_default()
    }

    /// `true` if annotations or segments changed since the workspace was
    /// opened or saved.
    pub fn workspace_dirty(&self) -> bool {
        self.workspace.as_ref().is_some_and(|w| {
            w.saved_annotations != self.annotations
                || w.saved_segments != self.segments.set.as_ref().map(|s| s.revision())
        })
    }

    /// Saves annotations and segments into the open workspace.
    pub fn save_workspace(&mut self) -> Result<(), String> {
        self.save_workspace_with(None)
    }

    /// Saves and records the content lineage (33.2-a): every item whose
    /// content differs from its last recorded revision appends one entry —
    /// the same record the agent writes. `hint` marks the item just acted on
    /// and the event to record for it (a person's `reviewed` decision naming
    /// them, or a `restored` revision).
    fn save_workspace_with(
        &mut self,
        hint: Option<(ReviewItem, ferrum_domain::lineage::LineageEvent, Option<String>)>,
    ) -> Result<(), String> {
        let (Some(w), Some(d)) = (self.workspace.as_ref(), self.dataset.as_ref()) else {
            return Err("no workspace is open".into());
        };
        let report =
            AnnotationReport::build(d.metadata.source.clone(), d.metadata.study.clone(), &d.volume, &self.annotations);
        let empty;
        let segments = match self.segments.set.as_ref() {
            Some(s) => s,
            None => {
                empty = ferrum_domain::SegmentationSet::new(d.volume.dims());
                &empty
            }
        };
        w.store.save(&report, segments, &d.volume)?;
        let entries = self.lineage_entries(&report, segments, hint);
        w.store.append_lineage(&entries)?;
        let saved_segments = self.segments.set.as_ref().map(|s| s.revision());
        if let Some(w) = self.workspace.as_mut() {
            w.saved_annotations = self.annotations.clone();
            w.saved_segments = saved_segments;
        }
        Ok(())
    }

    /// The lineage entries for the current state against the last recorded
    /// revisions: created, revised, reviewed or deleted (tombstone). One
    /// entry per changed item; unchanged items record nothing.
    fn lineage_entries(
        &self,
        report: &AnnotationReport,
        segments: &ferrum_domain::SegmentationSet,
        hint: Option<(ReviewItem, ferrum_domain::lineage::LineageEvent, Option<String>)>,
    ) -> Vec<ferrum_domain::lineage::LineageEntry> {
        use ferrum_domain::lineage::{
            next_rev, revision_hash, Actor, AnnotationSnapshot, ItemKind, LineageEntry, LineageEvent, LineageState,
            SegmentSnapshot,
        };
        let Some(w) = self.workspace.as_ref() else { return Vec::new() };
        let src = w.store.source_sha256();
        let vol = w.store.volume().unwrap_or_default();
        let existing = w.store.lineage().unwrap_or_default();
        let now = ferrum_domain::Timestamp::now();
        let mut out = Vec::new();
        let last = |kind: ItemKind, id: u64| {
            existing.iter().filter(|e| e.item == kind && e.id == id && !e.is_compaction()).max_by_key(|e| e.rev)
        };
        let mut push =
            |kind: ItemKind, id: u64, item: ReviewItem, state: LineageState, event: LineageEvent, actor: Actor| {
                let hash = revision_hash(&src, &vol, item, report, segments).unwrap_or_default();
                let rev = next_rev(&existing, kind, id);
                out.push(LineageEntry::new(kind, id, rev, now, event, state, hash).with_actor(actor));
            };
        // annotations present now
        for (id, _, _, _) in self.annotations.iter() {
            let Some(snap) = AnnotationSnapshot::of(&self.annotations, id) else { continue };
            let prev = last(ItemKind::Annotation, id);
            let event = match prev {
                None => LineageEvent::Created,
                Some(p) if p.event == LineageEvent::Deleted => LineageEvent::Created,
                Some(p) if p.state.as_ref() == Some(&LineageState::Annotation(snap.clone())) => continue,
                Some(_) => match hint.as_ref() {
                    Some((it, ev, _)) if *it == ReviewItem::Annotation(id) => *ev,
                    _ => LineageEvent::Revised,
                },
            };
            let actor = match (&event, hint.as_ref()) {
                (LineageEvent::Reviewed, Some((_, _, by))) => Actor { kind: "human".into(), name: by.clone() },
                _ => Actor { kind: "human".into(), name: None },
            };
            push(ItemKind::Annotation, id, ReviewItem::Annotation(id), LineageState::Annotation(snap), event, actor);
        }
        // segments present now
        for s in segments.segments() {
            let label = s.label;
            let Some(snap) = SegmentSnapshot::of(segments, label) else { continue };
            let prev = last(ItemKind::Segment, u64::from(label));
            let event = match prev {
                None => LineageEvent::Created,
                Some(p) if p.event == LineageEvent::Deleted => LineageEvent::Created,
                Some(p) if p.state.as_ref() == Some(&LineageState::Segment(snap.clone())) => continue,
                Some(_) => match hint.as_ref() {
                    Some((it, ev, _)) if *it == ReviewItem::Segment(label) => *ev,
                    _ => LineageEvent::Revised,
                },
            };
            let actor = match (&event, hint.as_ref()) {
                (LineageEvent::Reviewed, Some((_, _, by))) => Actor { kind: "human".into(), name: by.clone() },
                _ => Actor { kind: "human".into(), name: None },
            };
            push(
                ItemKind::Segment,
                u64::from(label),
                ReviewItem::Segment(label),
                LineageState::Segment(snap),
                event,
                actor,
            );
        }
        // items recorded before but absent now: a deleted tombstone
        let mut tombstoned: Vec<(ItemKind, u64)> = Vec::new();
        for e in &existing {
            if e.is_compaction() || e.event == LineageEvent::Deleted {
                continue;
            }
            let present = match e.item {
                ItemKind::Annotation => self.annotations.get(e.id).is_some(),
                ItemKind::Segment => u8::try_from(e.id).map(|l| segments.segment(l).is_some()).unwrap_or(false),
            };
            if !present && !tombstoned.contains(&(e.item, e.id)) {
                tombstoned.push((e.item, e.id));
                if let Some(state) = e.state.clone() {
                    let rev = next_rev(&existing, e.item, e.id);
                    out.push(
                        LineageEntry::new(e.item, e.id, rev, now, LineageEvent::Deleted, state, String::new())
                            .with_actor(Actor { kind: "human".into(), name: None }),
                    );
                }
            }
        }
        out
    }

    /// Annotations and segments waiting for review.
    pub fn review_queue(&self) -> Vec<ReviewEntry> {
        let mut out: Vec<ReviewEntry> = self
            .annotations
            .iter()
            .filter_map(|(id, _, a, name)| {
                let p = self.annotations.provenance(id)?;
                p.is_pending().then(|| ReviewEntry {
                    item: ReviewItem::Annotation(id),
                    name: name.to_owned(),
                    kind: a.kind().to_owned(),
                    provenance: p.clone(),
                })
            })
            .collect();
        if let Some(set) = self.segments.set.as_ref() {
            out.extend(set.segments().iter().filter(|s| s.provenance.is_pending()).map(|s| ReviewEntry {
                item: ReviewItem::Segment(s.label),
                name: s.name.clone(),
                kind: "Segment".into(),
                provenance: s.provenance.clone(),
            }));
        }
        out
    }

    /// Records a review decision by `by`. With a workspace open, the
    /// decision is logged and the results are saved at once.
    pub fn decide(&mut self, item: ReviewItem, status: ReviewStatus, by: Option<&str>) -> Result<(), String> {
        let by = by.map(str::trim).filter(|b| !b.is_empty());
        let name = match item {
            ReviewItem::Annotation(id) => {
                let name = self.annotations.name(id).ok_or("unknown annotation")?.to_owned();
                self.review_annotation(id, status, by);
                name
            }
            ReviewItem::Segment(label) => {
                self.review_segment(label, status, by).map_err(|e| e.to_string())?;
                self.segments.set.as_ref().and_then(|s| s.segment(label)).map(|s| s.name.clone()).unwrap_or_default()
            }
        };
        if let Some(w) = self.workspace.as_ref() {
            let decision = ReviewDecision { item, name, status, by: by.map(str::to_owned) };
            w.store.log(&decision)?;
            self.save_workspace_with(Some((
                item,
                ferrum_domain::lineage::LineageEvent::Reviewed,
                by.map(str::to_owned),
            )))?;
        }
        Ok(())
    }

    /// Re-applies a past revision of an annotation as a new mutation (33.2-b):
    /// geometry, name and text return to the recorded state, a `restored`
    /// entry is appended and the history is never rewritten.
    pub fn restore_annotation(&mut self, id: u64, rev: u64) -> Result<(), String> {
        let snap = self.lineage_snapshot(ferrum_domain::lineage::ItemKind::Annotation, id, rev)?;
        let ferrum_domain::lineage::LineageState::Annotation(snap) = snap else {
            return Err("the revision carries no annotation state".into());
        };
        if !ferrum_domain::lineage::apply_annotation_snapshot(&mut self.annotations, id, &snap) {
            return Err(format!("unknown annotation {id}"));
        }
        self.save_workspace_with(Some((
            ReviewItem::Annotation(id),
            ferrum_domain::lineage::LineageEvent::Restored,
            None,
        )))
    }

    /// Re-applies a past metadata revision of a segment as a new mutation
    /// (33.2-b); the voxel mask and the review status are not touched.
    pub fn restore_segment(&mut self, label: u8, rev: u64) -> Result<(), String> {
        let snap = self.lineage_snapshot(ferrum_domain::lineage::ItemKind::Segment, u64::from(label), rev)?;
        let ferrum_domain::lineage::LineageState::Segment(snap) = snap else {
            return Err("the revision carries no segment state".into());
        };
        let Some(set) = self.segments.set.as_mut() else { return Err(format!("unknown segment {label}")) };
        if !ferrum_domain::lineage::apply_segment_snapshot(set, label, &snap) {
            return Err(format!("unknown segment {label}"));
        }
        self.save_workspace_with(Some((
            ReviewItem::Segment(label),
            ferrum_domain::lineage::LineageEvent::Restored,
            None,
        )))
    }

    /// The recorded state of one revision, or an error.
    fn lineage_snapshot(
        &self,
        kind: ferrum_domain::lineage::ItemKind,
        id: u64,
        rev: u64,
    ) -> Result<ferrum_domain::lineage::LineageState, String> {
        self.lineage()
            .into_iter()
            .find(|e| e.item == kind && e.id == id && e.rev == rev && !e.is_compaction())
            .and_then(|e| e.state)
            .ok_or_else(|| format!("no revision {rev} of {} {id}", kind.as_str()))
    }

    /// Shows a past revision's geometry on its slice as a ghost overlay
    /// (33.1-b): the view switches to the recorded plane and slice.
    pub fn show_lineage_preview(&mut self, id: u64, rev: u64) -> Result<(), String> {
        let state = self.lineage_snapshot(ferrum_domain::lineage::ItemKind::Annotation, id, rev)?;
        let ferrum_domain::lineage::LineageState::Annotation(snap) = state else {
            return Err("the revision carries no annotation state".into());
        };
        let ann = ferrum_domain::lineage::annotation_from_snapshot(&snap)
            .ok_or_else(|| "the snapshot cannot be rebuilt".to_string())?;
        let axis = ferrum_domain::SliceAxis::from_id(snap.axis)
            .ok_or_else(|| "the snapshot's plane is unknown".to_string())?;
        let key = ferrum_domain::SliceKey::new(axis, snap.slice_index);
        self.lineage_preview = Some(super::LineagePreview { key, annotation: ann, label: format!("rev {rev}") });
        self.slices.axis = axis;
        self.set_slice_index(axis, key.index);
        Ok(())
    }

    /// Hides the past-revision overlay.
    pub fn clear_lineage_preview(&mut self) {
        self.lineage_preview = None;
    }

    /// The past revision currently shown as a ghost overlay, if any.
    pub fn lineage_preview(&self) -> Option<&super::LineagePreview> {
        self.lineage_preview.as_ref()
    }
}
