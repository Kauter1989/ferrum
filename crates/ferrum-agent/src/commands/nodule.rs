//! `annotate nodule`: the measurement package of one segment (Stage 38,
//! 38.1-a) — distance lines for the axial long and short axis on the
//! segment's largest axial slice, an optional distance line to the pleura,
//! and a text label with the key numbers. Everything is computed from the
//! label map (the same measurements as `segment shape` and `segment
//! distance`), proposed by the agent for a person to confirm, and recorded
//! in the lineage. The label carries facts only — no category, stage or
//! diagnosis (that is Stage 39, outside FERRUM). Re-calling refreshes the
//! same-named annotations instead of duplicating them.

use std::path::Path;

use ferrum_domain::analysis::{self, MaskRegion};
use ferrum_domain::lineage::LineageEvent;
use ferrum_domain::{Annotation, Provenance, SliceAxis, SliceKey};
use ferrum_radiomics::ValueUnit;
use glam::{DVec3, Vec2};
use serde_json::{json, Value};

use super::annotate::{agent_provenance, entry, own_annotation};
use super::lineage::{agent_actor, record_annotation};
use super::masks::{region, segment_label, solid_json, surface_distance, voxel_ml};
use super::segment::segment_json;
use super::Ctx;
use crate::config::AgentConfig;
use crate::envelope::{AgentError, Output};
use crate::params::Params;
use crate::points::{describe, voxel_to_plane_mm};
use crate::study::Study;

/// The annotations of the package, in the order they are written.
const KINDS: [&str; 4] = ["long_axis", "short_axis", "pleura", "summary"];

/// What the command does, in the envelope (facts, no interpretation).
const METHOD: &str = "from the label map: the long and short axis are the end points of segment shape on the segment's \
                      largest axial slice; the pleura line joins the two closest points of segment distance (to with its \
                      holes filled), drawn in-plane on the lesion-side slice; volume = voxel count × voxel spacing; the \
                      text label carries these numbers only — no category, stage or diagnosis. Re-calling updates the \
                      same-named annotations (a new lineage revision) instead of duplicating them";

fn round(x: f64, digits: i32) -> f64 {
    let f = 10f64.powi(digits);
    (x * f).round() / f
}

/// `annotate nodule`: marks a segment with its axis lines, an optional
/// pleura distance and a text label of the key numbers, all proposed.
pub fn nodule(ctx: &mut Ctx, p: &Params) -> Result<Output, AgentError> {
    let config = ctx.config;
    let root = ctx.workspace_path(p)?;
    let provenance = agent_provenance(p)?;
    let study = ctx.study(p)?;
    let label = segment_label(study, p, "segment")?;
    let mut kinds = kinds_param(p)?;
    let to = optional_to(study, p)?;
    if to.is_none() && p.get("kinds").is_none() {
        // the default package skips the pleura line when no target is given;
        // an explicit pleura request without to is refused in measure()
        kinds.retain(|k| k != "pleura");
    }
    let solid_min = p.f64("solid_min")?;
    let r = region(&study.segments, label).ok_or_else(|| {
        AgentError::not_found(format!("segment {label} has no voxels"))
            .hint("segment it first: segment threshold, segment interactive or segment auto")
    })?;
    let base = base_name(study, p, label, config, &root)?;
    let facts = measure(study, label, &r, to, solid_min, &kinds)?;
    let plan = plan_annotations(study, &base, &facts, &kinds);
    let applied = apply_plan(study, config, p, provenance, plan)?;
    let created = applied.iter().filter(|(_, c)| *c).count();
    let annotations: Vec<Value> = applied.iter().map(|(id, _)| entry(study, *id)).collect();
    let mut out = Output::new(json!({
        "segment": segment_json(study, label),
        "name": base,
        "annotations": annotations,
        "created": created,
        "updated": applied.len() - created,
        "measurements": measurements_json(study, &facts),
        "method": METHOD,
    }));
    for w in warnings(study, label, &facts) {
        out = out.warn(w);
    }
    Ok(out)
}

/// The requested kinds (default: all); unknown names are refused.
fn kinds_param(p: &Params) -> Result<Vec<String>, AgentError> {
    let Some(list) = p.list("kinds")? else {
        return Ok(KINDS.iter().map(|k| (*k).to_owned()).collect());
    };
    if list.is_empty() {
        return Err(AgentError::bad_request("kinds must not be empty"));
    }
    let mut out: Vec<String> = Vec::new();
    for v in list {
        let k = v.as_str().ok_or_else(|| AgentError::bad_request("kinds must be a list of names"))?;
        if !KINDS.contains(&k) {
            return Err(AgentError::bad_request(format!("unknown kind {k:?}"))
                .hint("kinds are long_axis, short_axis, pleura and summary"));
        }
        if !out.iter().any(|x| x == k) {
            out.push(k.to_owned());
        }
    }
    Ok(out)
}

/// The optional `to` label, which must name a segment when given.
fn optional_to(study: &Study, p: &Params) -> Result<Option<u8>, AgentError> {
    if p.get("to").is_some() {
        Ok(Some(segment_label(study, p, "to")?))
    } else {
        Ok(None)
    }
}

/// The base name of the package: `name`, else the segment's name. It is
/// persisted and exported, so it must be non-empty, at most 4096 characters
/// and carry no patient identifier of the study.
fn base_name(study: &Study, p: &Params, label: u8, config: &AgentConfig, root: &Path) -> Result<String, AgentError> {
    let name = match p.str("name")? {
        Some(n) => n.trim().to_owned(),
        None => study.segments.segment(label).map_or_else(|| format!("segment {label}"), |s| s.name.clone()),
    };
    if name.is_empty() {
        return Err(AgentError::bad_request("name must not be empty"));
    }
    if name.chars().count() > 4096 {
        return Err(AgentError::bad_request("name must be at most 4096 characters"));
    }
    if !crate::identifiers::scan_identifiers(config, root, &name)?.is_empty() {
        return Err(AgentError::bad_request("name must not contain a patient identifier of the study"));
    }
    Ok(name)
}

/// The measured facts of the package, from the label map.
struct Facts {
    shape: analysis::Shape,
    volume_ml: f64,
    pleura: Option<Pleura>,
    solid: Option<Value>,
    solid_min: Option<f64>,
}

/// The distance to the surface of `to` (the lung/pleura segment).
struct Pleura {
    near: analysis::Nearest,
    inside: bool,
    to: u8,
}

/// Computes the shape, the optional pleura distance and the optional solid
/// part — the same measurements `segment shape` and `segment distance` give.
fn measure(
    study: &Study,
    label: u8,
    r: &MaskRegion,
    to: Option<u8>,
    solid_min: Option<f64>,
    kinds: &[String],
) -> Result<Facts, AgentError> {
    let shape = analysis::shape(r, study.volume.dims(), study.volume.spacing());
    let volume_ml = shape.voxels as f64 * voxel_ml(study);
    let pleura = if kinds.iter().any(|k| k == "pleura") {
        let b = to.ok_or_else(|| {
            AgentError::bad_request("the pleura kind needs to: the label of the lung/pleura segment")
                .hint("give to, or drop pleura from kinds")
        })?;
        let (near, inside) = surface_distance(study, label, b)?;
        Some(Pleura { near, inside, to: b })
    } else {
        None
    };
    let solid = solid_min.map(|t| solid_json(study, r, t));
    Ok(Facts { shape, volume_ml, pleura, solid, solid_min })
}

/// The text label: the key numbers with units, facts only.
fn summary_text(study: &Study, base: &str, f: &Facts) -> String {
    let mut text = format!("Nodule {base}:");
    match (&f.shape.long_axis, &f.shape.short_axis) {
        (Some(l), Some(s)) => {
            text += &format!(" mean {:.1} mm (long {:.1} mm, short {:.1} mm),", (l.mm + s.mm) / 2.0, l.mm, s.mm);
        }
        _ => text += " no measurable axial axes,",
    }
    text += &format!(" {:.2} ml", f.volume_ml);
    if let Some(pl) = &f.pleura {
        text += &format!(", pleura {:.1} mm", pl.near.mm);
    }
    if let (Some(solid), Some(t)) = (&f.solid, f.solid_min) {
        let share = solid["share"].as_f64().unwrap_or(0.0) * 100.0;
        let unit = study.value_unit();
        let threshold = if unit.is_empty() { format!("{t}") } else { format!("{t} {unit}") };
        text += &format!(", solid {share:.0} % (values >= {threshold})");
    }
    text
}

/// One planned annotation: its deterministic name, slice and geometry.
struct Planned {
    name: String,
    key: SliceKey,
    annotation: Annotation,
}

/// Builds the package: the axis lines on the largest axial slice, the
/// pleura line on the lesion-side closest point's slice, and the label.
fn plan_annotations(study: &Study, base: &str, f: &Facts, kinds: &[String]) -> Vec<Planned> {
    let vol = &study.volume;
    let axial = SliceAxis::Axial;
    let axes_index = f.shape.largest_slices[0].index;
    let axes_key = SliceKey::new(axial, axes_index);
    let mm = |v: DVec3| voxel_to_plane_mm(vol, axial, v);
    let want = |k: &str| kinds.iter().any(|x| x == k);
    let mut plan = Vec::new();
    if want("long_axis") {
        if let Some(d) = &f.shape.long_axis {
            plan.push(Planned {
                name: format!("Nodule {base} long axis"),
                key: axes_key,
                annotation: Annotation::Distance { a: mm(d.from.as_dvec3()), b: mm(d.to.as_dvec3()) },
            });
        }
    }
    if want("short_axis") {
        if let Some(d) = &f.shape.short_axis {
            plan.push(Planned {
                name: format!("Nodule {base} short axis"),
                key: axes_key,
                annotation: Annotation::Distance { a: mm(d.from.as_dvec3()), b: mm(d.to.as_dvec3()) },
            });
        }
    }
    if let Some(pl) = &f.pleura {
        // an annotation lies on one slice: the surface point is projected
        // into the lesion-side closest point's axial plane
        let key = SliceKey::new(axial, pl.near.from.z);
        let a = mm(pl.near.from.as_dvec3());
        let b = mm(DVec3::new(f64::from(pl.near.to.x), f64::from(pl.near.to.y), f64::from(pl.near.from.z)));
        plan.push(Planned { name: format!("Nodule {base} to pleura"), key, annotation: Annotation::Distance { a, b } });
    }
    if want("summary") {
        let anchor = f.shape.long_axis.as_ref().map_or(f.shape.centroid, |d| d.to.as_dvec3());
        let pos = mm(DVec3::new(anchor.x, anchor.y, f64::from(axes_index))) + Vec2::new(2.0, 2.0);
        plan.push(Planned {
            name: format!("Nodule {base} summary"),
            key: axes_key,
            annotation: Annotation::Text { pos, text: summary_text(study, base, f) },
        });
    }
    plan
}

/// Writes the package: a same-named annotation of the agent's own is updated
/// (a new revision), anything else is created. Rights are checked for every
/// item before anything is written; the lineage records each mutation.
fn apply_plan(
    study: &mut Study,
    config: &AgentConfig,
    p: &Params,
    provenance: Provenance,
    plan: Vec<Planned>,
) -> Result<Vec<(u64, bool)>, AgentError> {
    let mut existing = Vec::new();
    for item in &plan {
        // match by name AND kind, so a same-named annotation of another kind
        // (e.g. a person's Text) is never converted into a package distance
        let id = study
            .annotations
            .iter()
            .find(|(_, _, a, n)| *n == item.name.as_str() && a.kind() == item.annotation.kind())
            .map(|(id, ..)| id);
        if let Some(id) = id {
            own_annotation(study, id)?;
        }
        existing.push(id);
    }
    let actor = agent_actor(p);
    let mut applied = Vec::new();
    for (item, old) in plan.iter().zip(existing) {
        let id = match old {
            Some(id) => {
                *study.annotations.get_mut(id).ok_or_else(|| AgentError::internal("annotation vanished"))? =
                    item.annotation.clone();
                study.annotations.set_slice(id, item.key);
                id
            }
            None => {
                let id = study.annotations.add_with(item.key, item.annotation.clone(), provenance.clone());
                study.annotations.rename(id, &item.name);
                id
            }
        };
        applied.push((id, old.is_none()));
    }
    // The workspace has no cross-file transaction: as in `annotate add`, the
    // annotations are saved first, then each lineage entry is appended. If a
    // record fails mid-loop the annotations are already persisted and the
    // error surfaces (internal); the entries appended so far stay. Rights are
    // checked for every item before any mutation, so a refusal writes nothing.
    study.save_annotations(config)?;
    for (id, created) in &applied {
        let event = if *created { LineageEvent::Created } else { LineageEvent::Revised };
        record_annotation(study, config, *id, event, actor.clone())?;
    }
    Ok(applied)
}

/// The key numbers as JSON (the annotations carry the same values).
fn measurements_json(study: &Study, f: &Facts) -> Value {
    let s = &f.shape;
    let axis_mm = |d: &Option<analysis::Diameter>| d.as_ref().map(|d| round(d.mm, 2));
    let mean = match (&s.long_axis, &s.short_axis) {
        (Some(l), Some(sh)) => Some(round((l.mm + sh.mm) / 2.0, 2)),
        _ => None,
    };
    let mut data = json!({
        "volume_ml": round(f.volume_ml, 3),
        "extent_mm": s.extent_mm.map(|x| round(x, 2)),
        "long_axis_mm": axis_mm(&s.long_axis),
        "short_axis_mm": axis_mm(&s.short_axis),
        "mean_diameter_mm": mean,
        "axes_slice_number": s.largest_slices[0].index + 1,
    });
    if let Some(pl) = &f.pleura {
        let vol = &study.volume;
        let a = voxel_to_plane_mm(vol, SliceAxis::Axial, pl.near.from.as_dvec3());
        let drawn = DVec3::new(f64::from(pl.near.to.x), f64::from(pl.near.to.y), f64::from(pl.near.from.z));
        let b = voxel_to_plane_mm(vol, SliceAxis::Axial, drawn);
        data["to_pleura"] = json!({
            "to_segment": segment_json(study, pl.to),
            "mm": round(pl.near.mm, 2),
            "from": describe(vol, pl.near.from.as_dvec3()),
            "to": describe(vol, pl.near.to.as_dvec3()),
            "inside": pl.inside,
            "slice_number": pl.near.from.z + 1,
            "drawn_mm": round(f64::from(a.distance(b)), 2),
            "uncertainty_mm": round(f64::from(vol.spacing().max_element()), 3),
        });
    }
    if let Some(solid) = &f.solid {
        data["solid"] = solid.clone();
    }
    data
}

/// What the agent should know about the measurement's limits.
fn warnings(study: &Study, label: u8, f: &Facts) -> Vec<String> {
    let mut out = Vec::new();
    if f.shape.touches_border {
        out.push(format!("segment {label} touches the edge of the volume; its volume is a lower bound"));
    }
    if f.shape.components > 1 {
        out.push(format!(
            "segment {label} has {} components; the axes span all of them on the largest axial slice",
            f.shape.components
        ));
    }
    if let Some(pl) = &f.pleura {
        if pl.near.from.z != pl.near.to.z {
            out.push(format!(
                "the closest points lie on axial slices {} and {}; the pleura line is drawn in-plane on slice {} \
                 (drawn_mm), while mm is the 3D minimum distance",
                pl.near.from.z + 1,
                pl.near.to.z + 1,
                pl.near.from.z + 1
            ));
        }
    }
    if f.solid_min.is_some() {
        if let ValueUnit::Unknown { modality } = ValueUnit::from_modality(&study.metadata.modality) {
            out.push(format!(
                "the voxel values are not known to be HU (modality {}): solid_min was compared with them as stored",
                if modality.is_empty() { "not declared" } else { modality.as_str() }
            ));
        }
    }
    out
}
