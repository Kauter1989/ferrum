//! `annotation history` / `segment history` (read-only) and the recording of
//! lineage entries on agent mutations (Stage 33, T2). The history commands
//! read `lineage.jsonl`; the recording helpers append a full content snapshot
//! with the item's `ferrum-review-revision/1` hash, so a review entry links the
//! audit decision (33.2-c). Agents read history but never edit or purge it
//! (33.4-b): there is no such command.

use ferrum_domain::lineage::{
    Actor, AnnotationSnapshot, ItemKind, LineageEntry, LineageEvent, LineageState, SegmentSnapshot,
};
use serde_json::{json, Value};

use super::Ctx;
use crate::decisions::{item_revision, Item};
use crate::envelope::{AgentError, Output};
use crate::params::Params;
use crate::study::Study;

/// The next revision number for an item (1-based; 1 when it has no history).
fn next_rev(study: &Study, item: ItemKind, id: u64) -> u64 {
    ferrum_domain::lineage::next_rev(&study.workspace.read_lineage().unwrap_or_default(), item, id)
}

/// The actor recorded for an agent mutation.
pub(crate) fn agent_actor(p: &Params) -> Actor {
    Actor { kind: "agent".into(), name: p.str("agent").ok().flatten().map(str::to_owned) }
}

pub(crate) fn annotation_snapshot(study: &Study, id: u64) -> Option<AnnotationSnapshot> {
    AnnotationSnapshot::of(&study.annotations, id)
}

pub(crate) fn segment_snapshot(study: &Study, label: u8) -> Option<SegmentSnapshot> {
    SegmentSnapshot::of(&study.segments, label)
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

/// The recorded entry of one revision, or `not_found`.
fn revision_entry(study: &Study, kind: ItemKind, id: u64, rev: u64) -> Result<LineageEntry, AgentError> {
    study
        .workspace
        .read_lineage()
        .map_err(|e| AgentError::internal(e.to_string()))?
        .into_iter()
        .find(|e| e.item == kind && e.id == id && e.rev == rev && !e.is_compaction())
        .ok_or_else(|| {
            AgentError::not_found(format!("no revision {rev} of {} {id}", kind.as_str()))
                .hint("see annotation history / segment history")
        })
}

/// `annotate restore`: re-apply a past revision of an annotation as a new
/// mutation (33.2-b). A deleted annotation is re-created under a new id. The
/// history is never rewritten — a `restored` entry is appended.
pub fn annotation_restore(ctx: &mut Ctx, p: &Params) -> Result<Output, AgentError> {
    let config = ctx.config;
    let study = ctx.study(p)?;
    let id = p.u64("id")?.ok_or_else(|| AgentError::bad_request("id is required"))?;
    let rev = p.u64("rev")?.ok_or_else(|| AgentError::bad_request("rev is required"))?;
    let entry = revision_entry(study, ItemKind::Annotation, id, rev)?;
    let Some(LineageState::Annotation(snap)) = entry.state.clone() else {
        return Err(AgentError::bad_request("the revision carries no annotation state"));
    };
    let actor = agent_actor(p);
    if study.annotations.get(id).is_some() {
        super::annotate::own_annotation(study, id)?;
        if !ferrum_domain::lineage::apply_annotation_snapshot(&mut study.annotations, id, &snap) {
            return Err(AgentError::bad_request("the snapshot cannot be applied"));
        }
        study.save_annotations(config)?;
        record_annotation(study, config, id, LineageEvent::Restored, actor)?;
        Ok(Output::new(
            json!({ "annotation": { "id": id, "name": study.annotations.name(id).unwrap_or("") }, "restored_from": { "id": id, "rev": rev } }),
        ))
    } else {
        let axis = ferrum_domain::SliceAxis::from_id(snap.axis)
            .ok_or_else(|| AgentError::bad_request("the snapshot's plane is unknown"))?;
        let ann = ferrum_domain::lineage::annotation_from_snapshot(&snap)
            .ok_or_else(|| AgentError::bad_request("the snapshot cannot be rebuilt"))?;
        let provenance = super::annotate::agent_provenance(p)?;
        let new_id = study.annotations.add_with(ferrum_domain::SliceKey::new(axis, snap.slice_index), ann, provenance);
        study.annotations.rename(new_id, &snap.name);
        study.save_annotations(config)?;
        record_annotation(study, config, new_id, LineageEvent::Restored, actor)?;
        Ok(Output::new(
            json!({ "annotation": { "id": new_id, "name": study.annotations.name(new_id).unwrap_or("") }, "restored_from": { "id": id, "rev": rev } }),
        ))
    }
}

/// `segment restore`: re-apply a past metadata revision of a segment as a new
/// mutation (33.2-b). The voxel mask is not stored, so a deleted segment
/// cannot be restored (mask history is a follow-up).
pub fn segment_restore(ctx: &mut Ctx, p: &Params) -> Result<Output, AgentError> {
    let config = ctx.config;
    let study = ctx.study(p)?;
    let label = p.u64("label")?.ok_or_else(|| AgentError::bad_request("label is required"))?;
    let label = u8::try_from(label).map_err(|_| AgentError::not_found(format!("unknown segment {label}")))?;
    let rev = p.u64("rev")?.ok_or_else(|| AgentError::bad_request("rev is required"))?;
    super::segment::changeable_segment(study, label)?;
    let entry = revision_entry(study, ItemKind::Segment, u64::from(label), rev)?;
    let Some(LineageState::Segment(snap)) = entry.state.clone() else {
        return Err(AgentError::bad_request("the revision carries no segment state"));
    };
    if !ferrum_domain::lineage::apply_segment_snapshot(&mut study.segments, label, &snap) {
        return Err(AgentError::not_found(format!("unknown segment {label}")));
    }
    study.save_segments()?;
    record_segment(study, config, label, LineageEvent::Restored, agent_actor(p))?;
    Ok(Output::new(
        json!({ "segment": super::segment::segment_json(study, label), "restored_from": { "label": label, "rev": rev } }),
    ))
}
