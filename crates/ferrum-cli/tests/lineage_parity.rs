//! Parity of the content lineage (Stage 33, 33.2-a): the same edit through
//! the desktop `Viewer` and through the agent records identical entries —
//! one implementation in `ferrum-domain`, thin ports on both sides.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use ferrum_agent::{Agent, AgentConfig};
use ferrum_app::Viewer;
use ferrum_domain::lineage::LineageEvent;
use ferrum_domain::{Dims3, NoProgress, Volume, VolumeRepository};
use serde_json::{json, Value};

/// 16×16×8 voxels of 1 mm: air with a block of 100 (voxels 4..12, 4..12, 2..6).
fn phantom() -> Volume {
    let dims = Dims3::new(16, 16, 8);
    let mut values = vec![-1000.0f32; dims.voxel_count()];
    for k in 2..6u32 {
        for j in 4..12u32 {
            for i in 4..12u32 {
                values[dims.index(i, j, k)] = 100.0;
            }
        }
    }
    Volume::from_physical(dims, glam::Vec3::ONE, &values).unwrap()
}

struct Bench {
    _dir: tempfile::TempDir,
    ws: std::path::PathBuf,
    agent: Agent,
}

fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("phantom.nii.gz");
    ferrum_io::write_nifti(&phantom(), &src).unwrap();
    let repo = ferrum_io::CompositeRepository::default();
    let series = repo.scan(std::slice::from_ref(&src), &NoProgress).unwrap().remove(0);
    let ws = dir.path().join("ws");
    ferrum_io::Workspace::create(&ws, &src, &series, "test").unwrap();
    Bench { _dir: dir, ws, agent: Agent::new(AgentConfig::default()) }
}

impl Bench {
    fn run(&self, cmd: &str, mut p: Value) -> Value {
        p["workspace"] = json!(self.ws.to_string_lossy());
        let env = self.agent.run(cmd, &p);
        assert_eq!(env["ok"], true, "{cmd}: {env:#}");
        env["data"].clone()
    }

    fn viewer(&self) -> Viewer {
        let store = ferrum_io::WorkspaceStore::open(&self.ws, "test").unwrap();
        let mut viewer = Viewer::new(Arc::new(ferrum_io::CompositeRepository::default()));
        viewer.open_workspace(Arc::new(store)).unwrap();
        viewer.wait_idle();
        viewer
    }

    fn lineage(&self) -> Vec<ferrum_domain::lineage::LineageEntry> {
        ferrum_io::Workspace::open(&self.ws).unwrap().read_lineage().unwrap()
    }
}

// covers 33.2-a: the same edit through desktop and agent records identically
#[test]
fn the_same_edit_records_identically_through_desktop_and_agent() {
    let b = bench();
    let added = b.run(
        "annotate add",
        json!({ "kind": "distance", "plane": "axial", "points": [{ "voxel": [2, 2, 2] }, { "voxel": [6, 6, 2] }], "name": "A" }),
    );
    let id = added["annotation"]["id"].as_u64().unwrap();
    // the desktop renames and saves
    let mut viewer = b.viewer();
    assert!(viewer.rename_annotation(id, "B"));
    viewer.save_workspace().unwrap();
    // the agent renames to the same name: the same content, the same record
    b.run("annotate rename", json!({ "id": id, "name": "B" }));
    let log = b.lineage();
    let revised: Vec<_> = log.iter().filter(|e| e.event == LineageEvent::Revised).collect();
    assert_eq!(revised.len(), 2, "one desktop revision and one agent revision: {log:#?}");
    let (desktop, agent) = (revised[0], revised[1]);
    assert_eq!(desktop.state, agent.state, "the snapshot is identical");
    assert_eq!(desktop.hash, agent.hash, "the review-revision hash is identical");
    assert_eq!(desktop.item, agent.item);
    assert_eq!(desktop.rev, agent.rev - 1);
    assert_eq!(desktop.actor.kind, "human");
    assert_eq!(agent.actor.kind, "agent");
    // a save that changes nothing records nothing
    viewer.save_workspace().unwrap();
    assert_eq!(b.lineage().len(), log.len(), "a no-op save appends no entry");
}

// covers 33.2-a (segment metadata) and 33.2-c (desktop review links the hash)
#[test]
fn segment_metadata_and_review_record_identically() {
    let b = bench();
    let seg = b.run("segment threshold", json!({ "seed": { "voxel": [8, 8, 4] }, "min": 50, "max": 150, "name": "S" }));
    let label = seg["segment"]["label"].as_u64().unwrap() as u8;
    // the desktop renames the segment and saves
    let mut viewer = b.viewer();
    assert!(viewer.rename_segment(label, "T"));
    viewer.save_workspace().unwrap();
    // the agent renames to the same name
    b.run("segment rename", json!({ "label": label, "name": "T" }));
    let log = b.lineage();
    let revised: Vec<_> = log
        .iter()
        .filter(|e| e.item == ferrum_domain::lineage::ItemKind::Segment && e.event == LineageEvent::Revised)
        .collect();
    assert_eq!(revised.len(), 2);
    assert_eq!(revised[0].state, revised[1].state);
    assert_eq!(revised[0].hash, revised[1].hash);
    // a desktop review records a reviewed entry whose hash is the item's
    // current revision — the same hash the agent computes for a decision
    viewer
        .decide(ferrum_domain::ReviewItem::Segment(label), ferrum_domain::ReviewStatus::Confirmed, Some("dr.k"))
        .unwrap();
    let log = b.lineage();
    let reviewed = log
        .iter()
        .find(|e| e.item == ferrum_domain::lineage::ItemKind::Segment && e.event == LineageEvent::Reviewed)
        .expect("the desktop review is recorded");
    assert_eq!(reviewed.actor.kind, "human");
    assert_eq!(reviewed.actor.name.as_deref(), Some("dr.k"));
    let revision = ferrum_agent::decisions::revision(
        &AgentConfig::default(),
        &b.ws,
        ferrum_agent::decisions::Item::Segment(label),
        None,
    )
    .unwrap();
    assert_eq!(reviewed.hash, revision, "the reviewed entry links the audit revision");
    // exactly one reviewed entry — the save after the decision adds no duplicate
    assert_eq!(log.iter().filter(|e| e.event == LineageEvent::Reviewed).count(), 1, "the decision records once");
}

// covers 33.2-b: a restore through the desktop and through the agent records
// identically, and appends rather than rewrites
#[test]
fn restore_records_identically_through_desktop_and_agent() {
    let b = bench();
    let added = b.run(
        "annotate add",
        json!({ "kind": "distance", "plane": "axial", "points": [{ "voxel": [2, 2, 2] }, { "voxel": [6, 6, 2] }], "name": "A" }),
    );
    let id = added["annotation"]["id"].as_u64().unwrap();
    b.run("annotate rename", json!({ "id": id, "name": "B" }));
    let mut viewer = b.viewer();
    viewer.restore_annotation(id, 1).unwrap();
    b.run("annotate restore", json!({ "id": id, "rev": 1 }));
    let log = b.lineage();
    let restored: Vec<_> = log.iter().filter(|e| e.event == LineageEvent::Restored).collect();
    assert_eq!(restored.len(), 2, "one desktop restore and one agent restore");
    assert_eq!(restored[0].state, restored[1].state);
    assert_eq!(restored[0].hash, restored[1].hash);
    assert_eq!(restored[0].actor.kind, "human");
    assert_eq!(restored[1].actor.kind, "agent");
}
