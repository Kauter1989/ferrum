//! `annotation history` / `segment history` (read-only) and the recording of
//! lineage entries on agent mutations (Stage 33, T2). The history commands
//! read `lineage.jsonl`; the recording helpers append a full content snapshot
//! with the item's `ferrum-review-revision/1` hash, so a review entry links the
//! audit decision (33.2-c). Agents read history but never edit or purge it
//! (33.4-b): there is no such command.

use ferrum_domain::lineage::{
    Actor, AnnotationSnapshot, ItemKind, LineageEntry, LineageEvent, LineageState, SegmentSnapshot,
};
use ferrum_domain::Annotation;
use serde_json::{json, Value};

use super::Ctx;
use crate::decisions::{item_revision, Item};
use crate::envelope::{AgentError, Output};
use crate::params::Params;
use crate::study::Study;

/// The next revision number for an item (1-based; 1 when it has no history).
fn next_rev(study: &Study, item: ItemKind, id: u64) -> u64 {
    study
        .workspace
        .read_lineage()
        .unwrap_or_default()
        .iter()
        .filter(|e| e.item == item && e.id == id && !e.is_compaction())
        .map(|e| e.rev)
        .max()
        .unwrap_or(0)
        + 1
}

/// The actor recorded for an agent mutation.
pub(crate) fn agent_actor(p: &Params) -> Actor {
    Actor { kind: "agent".into(), name: p.str("agent").ok().flatten().map(str::to_owned) }
}

pub(crate) fn annotation_snapshot(study: &Study, id: u64) -> Option<AnnotationSnapshot> {
    let ann = study.annotations.get(id)?;
    let (kind, pts, text) = match ann {
        Annotation::Distance { a, b } => ("Distance", vec![*a, *b], None),
        Annotation::Angle { a, vertex, b } => ("Angle", vec![*a, *vertex, *b], None),
        Annotation::Polygon { points } => ("Polygon", points.clone(), None),
        Annotation::Rect { a, b } => ("Rect", vec![*a, *b], None),
        Annotation::Text { pos, text } => ("Text", vec![*pos], Some(text.clone())),
    };
    let key = study.annotations.iter().find(|(i, _, _, _)| *i == id).map(|(_, k, _, _)| k)?;
    let pv = study.annotations.provenance(id)?;
    Some(AnnotationSnapshot {
        kind: kind.to_owned(),
        axis: key.axis,
        slice_index: key.index,
        points_mm: pts.iter().map(|v| [v.x, v.y]).collect(),
        name: study.annotations.name(id).unwrap_or("").to_owned(),
        text,
        status: pv.status,
    })
}

pub(crate) fn segment_snapshot(study: &Study, label: u8) -> Option<SegmentSnapshot> {
    let s = study.segments.segment(label)?;
    Some(SegmentSnapshot {
        name: s.name.clone(),
        color: s.color,
        visible: s.visible,
        opacity: s.opacity,
        status: s.provenance.status,
    })
}

/// Records an annotation revision (created/revised/reviewed). The item must
/// exist; a delete is recorded with [`record_annotation_deleted`].
pub(crate) fn record_annotation(
    study: &Study,
    config: &crate::config::AgentConfig,
    id: u64,
    event: LineageEvent,
    actor: Actor,
) -> Result<(), AgentError> {
    let Some(state) = annotation_snapshot(study, id) else { return Ok(()) };
    let hash = item_revision(config, study, Item::Annotation(id))?;
    let rev = next_rev(study, ItemKind::Annotation, id);
    let entry = LineageEntry::new(
        ItemKind::Annotation,
        id,
        rev,
        ferrum_domain::Timestamp::now(),
        event,
        LineageState::Annotation(state),
        hash,
    )
    .with_actor(actor);
    study.workspace.append_lineage(&entry).map_err(|e| AgentError::internal(e.to_string()))
}

/// Records an annotation delete, keeping the last state as a tombstone.
pub(crate) fn record_annotation_deleted(
    study: &Study,
    config: &crate::config::AgentConfig,
    id: u64,
    state: AnnotationSnapshot,
    actor: Actor,
) -> Result<(), AgentError> {
    let hash = item_revision(config, study, Item::Annotation(id)).unwrap_or_default();
    let rev = next_rev(study, ItemKind::Annotation, id);
    let entry = LineageEntry::new(
        ItemKind::Annotation,
        id,
        rev,
        ferrum_domain::Timestamp::now(),
        LineageEvent::Deleted,
        LineageState::Annotation(state),
        hash,
    )
    .with_actor(actor);
    study.workspace.append_lineage(&entry).map_err(|e| AgentError::internal(e.to_string()))
}

/// Records a segment-metadata revision (created/revised/reviewed).
pub(crate) fn record_segment(
    study: &Study,
    config: &crate::config::AgentConfig,
    label: u8,
    event: LineageEvent,
    actor: Actor,
) -> Result<(), AgentError> {
    let Some(state) = segment_snapshot(study, label) else { return Ok(()) };
    let hash = item_revision(config, study, Item::Segment(label))?;
    let rev = next_rev(study, ItemKind::Segment, u64::from(label));
    let entry = LineageEntry::new(
        ItemKind::Segment,
        u64::from(label),
        rev,
        ferrum_domain::Timestamp::now(),
        event,
        LineageState::Segment(state),
        hash,
    )
    .with_actor(actor);
    study.workspace.append_lineage(&entry).map_err(|e| AgentError::internal(e.to_string()))
}

/// Records a segment delete, keeping the last metadata as a tombstone.
pub(crate) fn record_segment_deleted(
    study: &Study,
    config: &crate::config::AgentConfig,
    label: u8,
    state: SegmentSnapshot,
    actor: Actor,
) -> Result<(), AgentError> {
    let hash = item_revision(config, study, Item::Segment(label)).unwrap_or_default();
    let rev = next_rev(study, ItemKind::Segment, u64::from(label));
    let entry = LineageEntry::new(
        ItemKind::Segment,
        u64::from(label),
        rev,
        ferrum_domain::Timestamp::now(),
        LineageEvent::Deleted,
        LineageState::Segment(state),
        hash,
    )
    .with_actor(actor);
    study.workspace.append_lineage(&entry).map_err(|e| AgentError::internal(e.to_string()))
}

/// The lineage entries of one item kind, optionally filtered by id, oldest
/// first, as `ferrum-lineage/1` JSON objects.
fn history(study: &Study, item: ItemKind, id: Option<u64>) -> Vec<Value> {
    study
        .workspace
        .read_lineage()
        .unwrap_or_default()
        .iter()
        .filter(|e| e.item == item && id.is_none_or(|i| e.id == i))
        .map(ferrum_io::lineage::entry_to_json)
        .collect()
}

/// `annotation history`: the content history of annotations (all, or one id).
pub fn annotation_history(ctx: &mut Ctx, p: &Params) -> Result<Output, AgentError> {
    let study = ctx.study(p)?;
    let id = p.u64("id")?;
    if let Some(i) = id {
        if study.annotations.get(i).is_none()
            && !history(study, ItemKind::Annotation, Some(i)).iter().any(|e| e["event"] == "deleted")
        {
            return Err(AgentError::not_found(format!("unknown annotation {i}")).hint("see annotate list"));
        }
    }
    Ok(Output::new(json!({ "annotation": id, "history": history(study, ItemKind::Annotation, id) })))
}

/// `segment history`: the metadata history of segments (all, or one label).
pub fn segment_history(ctx: &mut Ctx, p: &Params) -> Result<Output, AgentError> {
    let study = ctx.study(p)?;
    let label = p.u64("label")?;
    if let Some(l) = label {
        let ok = u8::try_from(l).map(|b| study.segments.segment(b).is_some()).unwrap_or(false);
        if !ok && !history(study, ItemKind::Segment, Some(l)).iter().any(|e| e["event"] == "deleted") {
            return Err(AgentError::not_found(format!("unknown segment {l}")).hint("see segment list"));
        }
    }
    Ok(Output::new(json!({ "segment": label, "history": history(study, ItemKind::Segment, label) })))
}

/// Records a review decision as a `reviewed` entry whose hash is the revision
/// the person decided on — the same hash the audit entry carries (33.2-c).
pub(crate) fn record_review(study: &Study, item: Item, hash: String, actor: Actor) -> Result<(), AgentError> {
    let (kind, id, state) = match item {
        Item::Annotation(id) => {
            (ItemKind::Annotation, id, annotation_snapshot(study, id).map(LineageState::Annotation))
        }
        Item::Segment(label) => {
            (ItemKind::Segment, u64::from(label), segment_snapshot(study, label).map(LineageState::Segment))
        }
    };
    let Some(state) = state else { return Ok(()) };
    let rev = next_rev(study, kind, id);
    let entry = LineageEntry::new(kind, id, rev, ferrum_domain::Timestamp::now(), LineageEvent::Reviewed, state, hash)
        .with_actor(actor);
    study.workspace.append_lineage(&entry).map_err(|e| AgentError::internal(e.to_string()))
}
