//! Content history of annotations and segment metadata (Stage 33).
//!
//! Every mutation of an annotation or a segment's metadata appends a
//! [`LineageEntry`] to the workspace's `lineage.jsonl` (`ferrum-lineage/1`,
//! `docs/annotation-lineage.md`). The entry holds a full content snapshot so
//! any revision reconstructs on its own; mask voxels are a follow-up and are
//! never stored here. The domain defines the record; `ferrum-io` reads,
//! appends and compacts the file; `ferrum-app` records through one use case.

use crate::analysis::MaskRegion;
use crate::annotation::{Annotation, AnnotationSet};
use crate::provenance::{ReviewStatus, Timestamp};
use crate::report::AnnotationReport;
use crate::review::ReviewItem;
use crate::segmentation::SegmentationSet;
use sha2::{Digest, Sha256};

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

impl AnnotationSnapshot {
    /// The current content of annotation `id`, or `None` when it is absent.
    /// One implementation for every recording path (33.2-a).
    pub fn of(set: &AnnotationSet, id: u64) -> Option<Self> {
        let ann = set.get(id)?;
        let (kind, pts, text) = match ann {
            Annotation::Distance { a, b } => ("Distance", vec![*a, *b], None),
            Annotation::Angle { a, vertex, b } => ("Angle", vec![*a, *vertex, *b], None),
            Annotation::Polygon { points } => ("Polygon", points.clone(), None),
            Annotation::Rect { a, b } => ("Rect", vec![*a, *b], None),
            Annotation::Text { pos, text } => ("Text", vec![*pos], Some(text.clone())),
        };
        let key = set.iter().find(|(i, _, _, _)| *i == id).map(|(_, k, _, _)| k)?;
        let pv = set.provenance(id)?;
        Some(Self {
            kind: kind.to_owned(),
            axis: key.axis,
            slice_index: key.index,
            points_mm: pts.iter().map(|v| [v.x, v.y]).collect(),
            name: set.name(id).unwrap_or("").to_owned(),
            text,
            status: pv.status,
        })
    }
}

impl SegmentSnapshot {
    /// The current metadata of segment `label`, or `None` when it is absent.
    /// The voxel mask is never part of the snapshot.
    pub fn of(set: &SegmentationSet, label: u8) -> Option<Self> {
        let s = set.segment(label)?;
        Some(Self {
            name: s.name.clone(),
            color: s.color,
            visible: s.visible,
            opacity: s.opacity,
            status: s.provenance.status,
        })
    }
}

/// The next revision number for an item (1-based; 1 when it has no history).
pub fn next_rev(entries: &[LineageEntry], item: ItemKind, id: u64) -> u64 {
    entries.iter().filter(|e| e.item == item && e.id == id && !e.is_compaction()).map(|e| e.rev).max().unwrap_or(0) + 1
}

/// Rebuilds the annotation an [`AnnotationSnapshot`] describes (33.2-b).
pub fn annotation_from_snapshot(snap: &AnnotationSnapshot) -> Option<Annotation> {
    let v = |i: usize| snap.points_mm.get(i).map(|p| glam::Vec2::new(p[0], p[1]));
    Some(match snap.kind.as_str() {
        "Distance" => Annotation::Distance { a: v(0)?, b: v(1)? },
        "Angle" => Annotation::Angle { a: v(0)?, vertex: v(1)?, b: v(2)? },
        "Polygon" => {
            Annotation::Polygon { points: snap.points_mm.iter().map(|p| glam::Vec2::new(p[0], p[1])).collect() }
        }
        "Rect" => Annotation::Rect { a: v(0)?, b: v(1)? },
        "Text" => Annotation::Text { pos: v(0)?, text: snap.text.clone()? },
        _ => return None,
    })
}

/// Applies an annotation snapshot as a new mutation (33.2-b): geometry, name
/// and text return to the recorded state; the review status is not rewound.
/// `false` when the annotation is absent.
pub fn apply_annotation_snapshot(set: &mut AnnotationSet, id: u64, snap: &AnnotationSnapshot) -> bool {
    let Some(ann) = annotation_from_snapshot(snap) else { return false };
    let Some(slot) = set.get_mut(id) else { return false };
    *slot = ann;
    set.rename(id, &snap.name);
    true
}

/// Applies a segment-metadata snapshot as a new mutation (33.2-b): name,
/// colour, visibility and opacity return to the recorded state; the review
/// status and the voxel mask are not touched. `false` when the segment is
/// absent.
pub fn apply_segment_snapshot(set: &mut SegmentationSet, label: u8, snap: &SegmentSnapshot) -> bool {
    if set.segment(label).is_none() {
        return false;
    }
    set.rename(label, &snap.name);
    let _ = set.set_color(label, snap.color);
    let _ = set.set_visible(label, snap.visible);
    let _ = set.set_opacity(label, snap.opacity);
    true
}

/// Tag of the revision encoding; a change of the encoding changes it.
pub const REVISION_FORMAT: &str = "ferrum-review-revision/1";

/// Feeds `ferrum-review-revision/1` fields: strings length-prefixed (u64 LE),
/// integers as u64 LE. Public so the encoding can be pinned by tests.
pub struct RevisionEncoder(pub Sha256);

impl RevisionEncoder {
    /// A length-prefixed string field.
    pub fn str(&mut self, s: &str) {
        self.int(s.len() as u64);
        self.0.update(s.as_bytes());
    }

    /// A u64 little-endian integer field.
    pub fn int(&mut self, n: u64) {
        self.0.update(n.to_le_bytes());
    }

    /// The hex digest of the fields fed so far.
    pub fn hex(self) -> String {
        self.0.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// Rounds to 1e-3 exactly as the annotation JSON does, so the revision
/// encoding is byte-identical whichever path computes it.
fn round3(v: f32) -> f64 {
    (f64::from(v) * 1e3).round() / 1e3
}

/// The `ferrum-review-revision/1` hash of an item's content — one
/// implementation for the agent, the desktop and the hosts (33.2-a). The
/// fields are the same the audit decision carries, so a lineage entry and a
/// review decision link by this hash.
pub fn revision_hash(
    source_sha256: &str,
    volume_key: &str,
    item: ReviewItem,
    report: &AnnotationReport,
    segments: &SegmentationSet,
) -> Result<String, String> {
    let mut h = RevisionEncoder(Sha256::new());
    h.str(REVISION_FORMAT);
    h.str(source_sha256);
    h.str(volume_key);
    match item {
        ReviewItem::Annotation(id) => {
            let a = report.annotations.iter().find(|a| a.id == id).ok_or_else(|| format!("unknown annotation {id}"))?;
            h.str("annotation");
            h.int(id);
            h.str(a.kind);
            h.str(&a.plane.label().to_lowercase());
            h.str(&a.name);
            h.str(a.text.as_deref().unwrap_or_default());
            h.str(a.unit);
            h.int(u64::from(a.slice_index));
            h.str(&a.value.map_or_else(String::new, |v| format!("{:.3}", round3(v))));
            h.int(a.points_voxel.len() as u64);
            for p in &a.points_voxel {
                h.str(&format!("{:.3},{:.3},{:.3}", round3(p.x), round3(p.y), round3(p.z)));
            }
        }
        ReviewItem::Segment(label) => {
            let segment = segments.segment(label).ok_or_else(|| format!("unknown segment {label}"))?;
            h.str("segment");
            h.int(u64::from(label));
            h.str(&segment.name);
            match MaskRegion::of_label(segments.labels(), label) {
                Some(r) => {
                    for c in r.bx.min.to_array().into_iter().chain(r.bx.max.to_array()) {
                        h.int(u64::from(c));
                    }
                    h.0.update(r.to_u8());
                }
                None => h.str("empty"),
            }
        }
    }
    Ok(h.hex())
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
