//! The workspace lineage file (`ferrum-lineage/1`, Stage 33): JSON conversion
//! and compaction of [`LineageEntry`] records. The append/read/compact file
//! operations live on [`crate::workspace::Workspace`]; this module holds the
//! wire shape and the pure compaction policy so both are testable without I/O.

use ferrum_domain::lineage::{
    Actor, AnnotationSnapshot, ItemKind, LineageEntry, LineageEvent, LineageState, SegmentSnapshot,
};
use ferrum_domain::provenance::{ReviewStatus, Timestamp};
use ferrum_domain::slice::SliceAxis;
use serde_json::{json, Value};

/// The lineage wire format tag.
pub const LINEAGE_FORMAT: &str = "ferrum-lineage/1";

/// Serialises an entry to its `ferrum-lineage/1` JSON object.
pub fn entry_to_json(e: &LineageEntry) -> Value {
    let state = match &e.state {
        Some(LineageState::Annotation(a)) => {
            let plane = SliceAxis::from_id(a.axis).map(|ax| ax.as_str()).unwrap_or("axial");
            json!({
                "type": a.kind, "plane": plane, "axis": a.axis, "slice_index": a.slice_index,
                "name": a.name, "text": a.text, "points_mm": a.points_mm, "status": a.status.as_str(),
            })
        }
        Some(LineageState::Segment(s)) => json!({
            "name": s.name, "color": s.color, "visible": s.visible, "opacity": s.opacity,
            "status": s.status.as_str(),
        }),
        None => Value::Null,
    };
    let mut obj = json!({
        "item": e.item.as_str(), "id": e.id, "rev": e.rev, "time": e.time.to_rfc3339(),
        "event": e.event.as_str(), "actor": { "kind": e.actor.kind, "name": e.actor.name },
        "volume": e.volume, "state": state, "hash": e.hash,
    });
    if e.is_compaction() {
        let dropped: Vec<Value> = e.dropped.iter().map(|(id, rev)| json!({ "id": id, "rev": rev })).collect();
        obj["dropped"] = Value::Array(dropped);
    }
    obj
}

/// Parses an entry from its JSON object; the error names the bad field.
pub fn entry_from_json(v: &Value) -> Result<LineageEntry, String> {
    let item = ItemKind::parse(v["item"].as_str().unwrap_or("")).ok_or("item")?;
    let event = LineageEvent::parse(v["event"].as_str().unwrap_or("")).ok_or("event")?;
    let id = v["id"].as_u64().ok_or("id")?;
    let rev = v["rev"].as_u64().ok_or("rev")?;
    let time = Timestamp::parse_rfc3339(v["time"].as_str().unwrap_or("")).ok_or("time")?;
    let actor = Actor {
        kind: v["actor"]["kind"].as_str().unwrap_or("human").to_owned(),
        name: v["actor"]["name"].as_str().map(str::to_owned),
    };
    let volume = v["volume"].as_str().map(str::to_owned);
    let hash = v["hash"].as_str().unwrap_or("").to_owned();
    let state = parse_state(item, &v["state"])?;
    let dropped = parse_dropped(&v["dropped"]);
    Ok(LineageEntry { item, id, rev, time, event, actor, volume, state, hash, dropped })
}

fn parse_state(item: ItemKind, s: &Value) -> Result<Option<LineageState>, String> {
    if s.is_null() {
        return Ok(None);
    }
    let status = ReviewStatus::parse(s["status"].as_str().unwrap_or("")).ok_or("state.status")?;
    match item {
        ItemKind::Annotation => {
            let points = s["points_mm"]
                .as_array()
                .ok_or("state.points_mm")?
                .iter()
                .map(|p| {
                    let a = p.as_array().ok_or("point")?;
                    Ok([a[0].as_f64().ok_or("point.x")? as f32, a[1].as_f64().ok_or("point.y")? as f32])
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok(Some(LineageState::Annotation(AnnotationSnapshot {
                kind: s["type"].as_str().ok_or("state.type")?.to_owned(),
                axis: s["axis"].as_u64().ok_or("state.axis")? as u32,
                slice_index: s["slice_index"].as_u64().ok_or("state.slice_index")? as u32,
                points_mm: points,
                name: s["name"].as_str().unwrap_or("").to_owned(),
                text: s["text"].as_str().map(str::to_owned),
                status,
            })))
        }
        ItemKind::Segment => {
            let c = s["color"].as_array().ok_or("state.color")?;
            let color = [
                c[0].as_u64().ok_or("color.r")? as u8,
                c[1].as_u64().ok_or("color.g")? as u8,
                c[2].as_u64().ok_or("color.b")? as u8,
            ];
            Ok(Some(LineageState::Segment(SegmentSnapshot {
                name: s["name"].as_str().unwrap_or("").to_owned(),
                color,
                visible: s["visible"].as_bool().ok_or("state.visible")?,
                opacity: s["opacity"].as_f64().ok_or("state.opacity")? as f32,
                status,
            })))
        }
    }
}

fn parse_dropped(v: &Value) -> Vec<(u64, u64)> {
    v.as_array()
        .map(|a| a.iter().filter_map(|d| Some((d["id"].as_u64()?, d["rev"].as_u64()?))).collect())
        .unwrap_or_default()
}

/// The compaction policy (33.5-b): keep every review-boundary revision
/// (`created`, `reviewed`) and the last `keep_last` per item, drop the rest.
/// `None` keeps everything. Compaction markers are always kept. Returns the
/// kept entries in their original order and the `(id, rev)` pairs dropped.
pub fn compact_entries(entries: &[LineageEntry], keep_last: Option<usize>) -> (Vec<LineageEntry>, Vec<(u64, u64)>) {
    let Some(k) = keep_last else {
        return (entries.to_vec(), Vec::new());
    };
    let mut keep = vec![true; entries.len()];
    let mut groups: std::collections::BTreeMap<(ItemKind, u64), Vec<usize>> = std::collections::BTreeMap::new();
    for (i, e) in entries.iter().enumerate() {
        if !e.is_compaction() {
            groups.entry((e.item, e.id)).or_default().push(i);
        }
    }
    let mut dropped = Vec::new();
    for idxs in groups.values() {
        let mut sorted = idxs.clone();
        sorted.sort_by_key(|&i| entries[i].rev);
        let n = sorted.len();
        for (pos, &i) in sorted.iter().enumerate() {
            let boundary = entries[i].event.is_review_boundary();
            let in_last_k = pos + k >= n;
            if !boundary && !in_last_k {
                keep[i] = false;
                dropped.push((entries[i].id, entries[i].rev));
            }
        }
    }
    let kept = entries.iter().enumerate().filter(|(i, _)| keep[*i]).map(|(_, e)| e.clone()).collect();
    (kept, dropped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ann(id: u64, rev: u64, event: LineageEvent) -> LineageEntry {
        LineageEntry::new(
            ItemKind::Annotation,
            id,
            rev,
            Timestamp(rev as i64),
            event,
            LineageState::Annotation(AnnotationSnapshot {
                kind: "Distance".into(),
                axis: 2,
                slice_index: 1,
                points_mm: vec![[0.0, 0.0], [3.0, 4.0]],
                name: "N".into(),
                text: None,
                status: ReviewStatus::Confirmed,
            }),
            format!("hash-{id}-{rev}"),
        )
        .with_actor(Actor { kind: "human".into(), name: None })
    }

    #[test]
    fn json_round_trip_annotation_and_segment() {
        let a = ann(3, 2, LineageEvent::Revised);
        assert_eq!(entry_from_json(&entry_to_json(&a)).unwrap(), a);
        let s = LineageEntry::new(
            ItemKind::Segment,
            1,
            1,
            Timestamp(5),
            LineageEvent::Created,
            LineageState::Segment(SegmentSnapshot {
                name: "spleen".into(),
                color: [230, 85, 75],
                visible: true,
                opacity: 0.5,
                status: ReviewStatus::Proposed,
            }),
            "h".into(),
        )
        .with_actor(Actor { kind: "engine".into(), name: Some("nnInteractive".into()) });
        assert_eq!(entry_from_json(&entry_to_json(&s)).unwrap(), s);
    }

    #[test]
    fn compaction_marker_round_trips() {
        let m = LineageEntry::compaction(Timestamp(9), vec![(3, 2), (3, 4)]);
        let back = entry_from_json(&entry_to_json(&m)).unwrap();
        assert!(back.is_compaction());
        assert_eq!(back.dropped, vec![(3, 2), (3, 4)]);
    }

    // covers 33.5-b: compaction keeps review boundaries and the last K, marks
    // what went, and never drops a boundary.
    #[test]
    fn compaction_keeps_boundaries_and_last_k() {
        let entries = vec![
            ann(3, 1, LineageEvent::Created),
            ann(3, 2, LineageEvent::Revised),
            ann(3, 3, LineageEvent::Revised),
            ann(3, 4, LineageEvent::Reviewed),
            ann(3, 5, LineageEvent::Revised),
            ann(3, 6, LineageEvent::Revised),
        ];
        let (kept, dropped) = compact_entries(&entries, Some(2));
        let revs: Vec<u64> = kept.iter().map(|e| e.rev).collect();
        assert_eq!(revs, vec![1, 4, 5, 6], "created(1) + reviewed(4) boundaries, last 2 (5,6)");
        assert_eq!(dropped, vec![(3, 2), (3, 3)]);
    }

    #[test]
    fn keep_none_keeps_everything() {
        let entries = vec![ann(3, 1, LineageEvent::Created), ann(3, 2, LineageEvent::Revised)];
        let (kept, dropped) = compact_entries(&entries, None);
        assert_eq!(kept.len(), 2);
        assert!(dropped.is_empty());
    }

    #[test]
    fn bad_json_names_the_field() {
        assert!(entry_from_json(&json!({})).is_err());
        let mut v = entry_to_json(&ann(1, 1, LineageEvent::Created));
        v["state"]["status"] = json!("maybe");
        assert_eq!(entry_from_json(&v).unwrap_err(), "state.status");
    }
}
