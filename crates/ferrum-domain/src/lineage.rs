//! Content history of annotations and segment metadata (Stage 33).
//!
//! Every mutation of an annotation or a segment's metadata appends a
//! [`LineageEntry`] to the workspace's `lineage.jsonl` (`ferrum-lineage/1`,
//! `docs/annotation-lineage.md`). The entry holds a full content snapshot so
//! any revision reconstructs on its own; mask voxels are a follow-up and are
//! never stored here. The domain defines the record; `ferrum-io` reads,
//! appends and compacts the file; `ferrum-app` records through one use case.

use crate::provenance::{ReviewStatus, Timestamp};

/// Which kind of item a lineage entry describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ItemKind {
    /// A slice annotation (Distance, Angle, Polygon, Rect, Text).
    Annotation,
    /// A segment's metadata (name, colour, visibility, opacity, status).
    Segment,
}

impl ItemKind {
    /// `"annotation"` or `"segment"`.
    pub fn as_str(self) -> &'static str {
        match self {
            ItemKind::Annotation => "annotation",
            ItemKind::Segment => "segment",
        }
    }

    /// Inverse of [`ItemKind::as_str`].
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "annotation" => Some(ItemKind::Annotation),
            "segment" => Some(ItemKind::Segment),
            _ => None,
        }
    }
}

/// What happened to the item at this revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LineageEvent {
    /// The item came into existence (revision 1).
    Created,
    /// Its content or metadata changed.
    Revised,
    /// A person confirmed or rejected it; the hash links the audit decision.
    Reviewed,
    /// The item was removed; the last state is kept as a tombstone.
    Deleted,
    /// A past revision was re-applied as a new mutation.
    Restored,
    /// Compaction dropped older revisions; the entry lists what went.
    Compacted,
}

impl LineageEvent {
    /// The wire name (`created`, `revised`, …).
    pub fn as_str(self) -> &'static str {
        match self {
            LineageEvent::Created => "created",
            LineageEvent::Revised => "revised",
            LineageEvent::Reviewed => "reviewed",
            LineageEvent::Deleted => "deleted",
            LineageEvent::Restored => "restored",
            LineageEvent::Compacted => "compacted",
        }
    }

    /// Inverse of [`LineageEvent::as_str`].
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "created" => Some(LineageEvent::Created),
            "revised" => Some(LineageEvent::Revised),
            "reviewed" => Some(LineageEvent::Reviewed),
            "deleted" => Some(LineageEvent::Deleted),
            "restored" => Some(LineageEvent::Restored),
            "compacted" => Some(LineageEvent::Compacted),
            _ => None,
        }
    }

    /// `true` for the revisions compaction must always keep (33.5-b).
    pub fn is_review_boundary(self) -> bool {
        matches!(self, LineageEvent::Created | LineageEvent::Reviewed)
    }
}

/// Who acted on the item, as recorded in the lineage.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Actor {
    /// `"human"`, `"agent"` or `"engine"`.
    pub kind: String,
    /// Operator- or host-given name, if any. Never a patient identifier.
    pub name: Option<String>,
}

/// A frozen annotation content snapshot (geometry in plane millimetres).
#[derive(Debug, Clone, PartialEq)]
pub struct AnnotationSnapshot {
    /// The annotation kind: `Distance`, `Angle`, `Polygon`, `Rect`, `Text`.
    pub kind: String,
    /// Slice orientation id.
    pub axis: u32,
    /// 0-based slice index.
    pub slice_index: u32,
    /// In-plane millimetre points, x right, y down.
    pub points_mm: Vec<[f32; 2]>,
    /// The annotation's name.
    pub name: String,
    /// Text content for a `Text` annotation.
    pub text: Option<String>,
    /// Review status at this revision.
    pub status: ReviewStatus,
}

/// A frozen segment-metadata snapshot (never the voxel mask).
#[derive(Debug, Clone, PartialEq)]
pub struct SegmentSnapshot {
    /// The segment's name.
    pub name: String,
    /// Display colour, RGB.
    pub color: [u8; 3],
    /// Whether the segment is shown.
    pub visible: bool,
    /// Overlay opacity, 0..=1.
    pub opacity: f32,
    /// Review status at this revision.
    pub status: ReviewStatus,
}

/// The content an entry snapshots, matching its [`ItemKind`].
#[derive(Debug, Clone, PartialEq)]
pub enum LineageState {
    /// An annotation's content.
    Annotation(AnnotationSnapshot),
    /// A segment's metadata.
    Segment(SegmentSnapshot),
}

/// One revision event in an item's history.
#[derive(Debug, Clone, PartialEq)]
pub struct LineageEntry {
    /// The kind of item.
    pub item: ItemKind,
    /// Annotation id, or segment label.
    pub id: u64,
    /// Monotonic per item, 1-based; `Created` is revision 1.
    pub rev: u64,
    /// When the event happened.
    pub time: Timestamp,
    /// What happened.
    pub event: LineageEvent,
    /// Who acted.
    pub actor: Actor,
    /// The volume key for a multi-volume series, else `None`.
    pub volume: Option<String>,
    /// The content snapshot; `None` for a `Compacted` marker.
    pub state: Option<LineageState>,
    /// `ferrum-review-revision/1` of the content; links the audit decision.
    pub hash: String,
    /// For a `Compacted` marker: the (id, rev) pairs dropped, never silent.
    pub dropped: Vec<(u64, u64)>,
}

impl LineageEntry {
    /// A content-bearing entry (created/revised/reviewed/deleted/restored).
    /// The actor defaults to a person; set it with [`LineageEntry::with_actor`].
    pub fn new(
        item: ItemKind,
        id: u64,
        rev: u64,
        time: Timestamp,
        event: LineageEvent,
        state: LineageState,
        hash: String,
    ) -> Self {
        Self {
            item,
            id,
            rev,
            time,
            event,
            actor: Actor::default(),
            volume: None,
            state: Some(state),
            hash,
            dropped: Vec::new(),
        }
    }

    /// The same entry, recording who acted.
    #[must_use]
    pub fn with_actor(mut self, actor: Actor) -> Self {
        self.actor = actor;
        self
    }

    /// A compaction marker listing the revisions it dropped (33.5-b).
    pub fn compaction(time: Timestamp, dropped: Vec<(u64, u64)>) -> Self {
        Self {
            item: ItemKind::Annotation,
            id: 0,
            rev: 0,
            time,
            event: LineageEvent::Compacted,
            actor: Actor::default(),
            volume: None,
            state: None,
            hash: String::new(),
            dropped,
        }
    }

    /// `true` when this entry is a compaction marker.
    pub fn is_compaction(&self) -> bool {
        self.event == LineageEvent::Compacted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_and_event_wire_names_round_trip() {
        for k in [ItemKind::Annotation, ItemKind::Segment] {
            assert_eq!(ItemKind::parse(k.as_str()), Some(k));
        }
        assert_eq!(ItemKind::parse("mask"), None);
        for e in [
            LineageEvent::Created,
            LineageEvent::Revised,
            LineageEvent::Reviewed,
            LineageEvent::Deleted,
            LineageEvent::Restored,
            LineageEvent::Compacted,
        ] {
            assert_eq!(LineageEvent::parse(e.as_str()), Some(e));
        }
        assert_eq!(LineageEvent::parse("merged"), None);
    }

    #[test]
    fn review_boundaries_are_created_and_reviewed() {
        assert!(LineageEvent::Created.is_review_boundary());
        assert!(LineageEvent::Reviewed.is_review_boundary());
        assert!(!LineageEvent::Revised.is_review_boundary());
        assert!(!LineageEvent::Deleted.is_review_boundary());
        assert!(!LineageEvent::Compacted.is_review_boundary());
    }

    #[test]
    fn a_compaction_marker_carries_no_state() {
        let m = LineageEntry::compaction(Timestamp(10), vec![(3, 2), (3, 4)]);
        assert!(m.is_compaction());
        assert!(m.state.is_none());
        assert_eq!(m.dropped, vec![(3, 2), (3, 4)]);
    }
}
