//! Contract tests for `annotate nodule` and `annotate move` (Stage 38,
//! 38.1-a / 38.5-a) on a phantom with KNOWN geometry: an ellipsoidal focus
//! inside a lung block, whose axes, pleura distance and volume are computed
//! independently of the code under test (L54). CLI and MCP give identical JSON.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use ferrum_agent::mcp::McpServer;
use ferrum_agent::{Agent, AgentConfig};
use ferrum_domain::{Dims3, Geometry, Volume};
use glam::{Mat3, Vec3};
use serde_json::{json, Value};

/// 40×40×30 voxels of 1×1×2 mm: air (−1000), a lung block (−500) at
/// i 2..=28, j 8..=32, k 6..=24, an ellipsoidal focus (100) centred at voxel
/// (14, 20, 15) with radii 10 mm (i), 6 mm (j), 6 mm (z), and a solid core
/// (400) of radii 5, 3, 4 mm inside it. Returns the volume and the exact
/// voxel counts of the focus and its core (the oracle, counted here at
/// construction, never by the code under test).
fn phantom() -> (Volume, u64, u64) {
    let dims = Dims3::new(40, 40, 30);
    let mut values = vec![-1000.0f32; dims.voxel_count()];
    let (mut focus, mut core) = (0u64, 0u64);
    for k in 0..30u32 {
        for j in 0..40u32 {
            for i in 0..40u32 {
                let idx = dims.index(i, j, k);
                if (2..=28).contains(&i) && (8..=32).contains(&j) && (6..=24).contains(&k) {
                    values[idx] = -500.0;
                }
                let (di, dj, dk) = (f64::from(i) - 14.0, f64::from(j) - 20.0, f64::from(k) - 15.0);
                if di * di / 100.0 + dj * dj / 36.0 + (2.0 * dk) * (2.0 * dk) / 36.0 <= 1.0 {
                    values[idx] = 100.0;
                    focus += 1;
                }
                if di * di / 25.0 + dj * dj / 9.0 + (2.0 * dk) * (2.0 * dk) / 16.0 <= 1.0 {
                    values[idx] = 400.0;
                    core += 1;
                }
            }
        }
    }
    let v = Volume::from_physical(dims, Vec3::new(1.0, 1.0, 2.0), &values).unwrap();
    let v = v.with_geometry(Geometry { origin: Vec3::new(-20.0, -20.0, 100.0), direction: Mat3::IDENTITY });
    (v, focus, core)
}

/// A focus near the lung block's superior face: the nearest surface point is
/// on another axial slice (k=24) than the focus-side closest voxel (k=23), so
/// the pleura line must be projected in-plane. Same grid and block as
/// [`phantom`]; the focus is centred at (14, 20, 21) with radii 6, 6, 4 mm.
fn phantom_cross_slice() -> Volume {
    let dims = Dims3::new(40, 40, 30);
    let mut values = vec![-1000.0f32; dims.voxel_count()];
    for k in 0..30u32 {
        for j in 0..40u32 {
            for i in 0..40u32 {
                let idx = dims.index(i, j, k);
                if (2..=28).contains(&i) && (8..=32).contains(&j) && (6..=24).contains(&k) {
                    values[idx] = -500.0;
                }
                let (di, dj, dk) = (f64::from(i) - 14.0, f64::from(j) - 20.0, f64::from(k) - 21.0);
                if di * di / 36.0 + dj * dj / 36.0 + (2.0 * dk) * (2.0 * dk) / 16.0 <= 1.0 {
                    values[idx] = 100.0;
                }
            }
        }
    }
    let v = Volume::from_physical(dims, Vec3::new(1.0, 1.0, 2.0), &values).unwrap();
    v.with_geometry(Geometry { origin: Vec3::new(-20.0, -20.0, 100.0), direction: Mat3::IDENTITY })
}

struct Fixture {
    _dir: tempfile::TempDir,
    data: PathBuf,
    ws: String,
    agent: Agent,
    focus_voxels: u64,
    core_voxels: u64,
}

fn fixture(config: AgentConfig) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let (v, focus_voxels, core_voxels) = phantom();
    ferrum_io::write_nifti(&v, &data.join("phantom.nii.gz")).unwrap();
    let ws = dir.path().join("ws/ct1").to_string_lossy().into_owned();
    Fixture { _dir: dir, data, ws, agent: Agent::new(config), focus_voxels, core_voxels }
}

impl Fixture {
    fn run(&self, command: &str, mut params: Value) -> Value {
        if params.get("workspace").is_none() && command != "study scan" {
            params["workspace"] = json!(self.ws);
        }
        self.agent.run(command, &params)
    }

    fn ok(&self, command: &str, params: Value) -> Value {
        let env = self.run(command, params);
        assert_eq!(env["ok"], true, "{command}: {env:#}");
        env["data"].clone()
    }

    fn err(&self, command: &str, params: Value) -> String {
        let env = self.run(command, params);
        assert_eq!(env["ok"], false, "{command} should fail: {env:#}");
        env["error"]["code"].as_str().unwrap().to_owned()
    }

    fn open(&self) {
        self.ok("study open", json!({ "path": self.data.join("phantom.nii.gz"), "modality": "CT" }));
    }

    /// The focus (label 1) and the lung block around it (label 2).
    fn make_segments(&self) {
        self.ok(
            "segment threshold",
            json!({ "seed": { "voxel": [14, 20, 15] }, "min": 50, "max": 450, "name": "Focus", "agent": "run-1" }),
        );
        self.ok(
            "segment threshold",
            json!({ "seed": { "voxel": [2, 8, 6] }, "min": -600, "max": -400, "name": "Lung", "agent": "run-1" }),
        );
    }
}

fn close(v: &Value, expected: f64, tol: f64) {
    let x = v.as_f64().unwrap_or(f64::NAN);
    assert!((x - expected).abs() <= tol, "{x} != {expected} ± {tol}");
}

fn ids(d: &Value) -> Vec<u64> {
    d["annotations"].as_array().unwrap().iter().map(|a| a["id"].as_u64().unwrap()).collect()
}

fn named<'a>(d: &'a Value, name: &str) -> &'a Value {
    d["annotations"].as_array().unwrap().iter().find(|a| a["name"] == name).unwrap()
}

#[test]
fn nodule_package_has_known_geometry() {
    // covers 38.1-a — the axes, pleura line and label on the right slice,
    // asserted against the ellipsoid's independent geometry.
    let f = fixture(AgentConfig::default());
    f.open();
    f.make_segments();
    let d = f.ok("annotate nodule", json!({ "segment": 1, "to": 2, "agent": "run-1" }));
    assert_eq!((d["created"].as_u64(), d["updated"].as_u64()), (Some(4), Some(0)));
    assert_eq!(d["annotations"].as_array().unwrap().len(), 4);
    let vol = f.focus_voxels as f64 * 0.002;
    assert_axes(&d);
    assert_pleura_line(&d);
    assert_label(&d, vol);
    assert_measurements(&d, vol);
    assert_created_lineage(&f, &d);
    // the workspace file holds what the desktop app reads
    let saved = ferrum_io::read_annotations(&Path::new(&f.ws).join("annotations.json"), Some([40, 40, 30])).unwrap();
    assert_eq!((saved.len(), saved.pending()), (4, 4));
}

/// The long and short axis are the ellipsoid's major (20 mm) and minor
/// (12 mm) axes on slice k=15, as proposed agent distances.
fn assert_axes(d: &Value) {
    let (long, short) = (named(d, "Nodule Focus long axis"), named(d, "Nodule Focus short axis"));
    for a in [long, short] {
        assert_eq!(
            (a["type"].as_str(), a["plane"].as_str(), a["slice_number"].as_u64()),
            (Some("Distance"), Some("axial"), Some(16))
        );
        assert_eq!(a["provenance"]["author"], json!({ "kind": "agent", "id": "run-1" }));
        assert_eq!(a["provenance"]["status"], "proposed");
    }
    assert_eq!(long["points"][0]["voxel_index"], json!([4, 20, 15]));
    assert_eq!(long["points"][1]["voxel_index"], json!([24, 20, 15]));
    close(&long["value"], 20.0, 1e-3);
    assert_eq!(short["points"][0]["voxel_index"], json!([14, 14, 15]));
    assert_eq!(short["points"][1]["voxel_index"], json!([14, 26, 15]));
    close(&short["value"], 12.0, 1e-3);
}

/// The pleura line joins the focus surface to the lung's outer border (2 mm)
/// on the same slice; the summary is a text on that slice.
fn assert_pleura_line(d: &Value) {
    let pleura = named(d, "Nodule Focus to pleura");
    assert_eq!(
        (pleura["type"].as_str(), pleura["plane"].as_str(), pleura["slice_number"].as_u64()),
        (Some("Distance"), Some("axial"), Some(16))
    );
    assert_eq!(pleura["provenance"]["status"], "proposed");
    assert_eq!(pleura["points"][0]["voxel_index"], json!([4, 20, 15]));
    assert_eq!(pleura["points"][1]["voxel_index"], json!([2, 20, 15]));
    close(&pleura["value"], 2.0, 1e-3);
    let summary = named(d, "Nodule Focus summary");
    assert_eq!((summary["type"].as_str(), summary["slice_number"].as_u64()), (Some("Text"), Some(16)));
}

/// The label carries the key numbers with units and no interpretation.
fn assert_label(d: &Value, vol: f64) {
    let text = named(d, "Nodule Focus summary")["text"].as_str().unwrap();
    assert!(text.contains("mean 16.0 mm"), "{text}");
    assert!(text.contains(&format!("{vol:.2} ml")), "{text}");
    assert!(text.contains("pleura 2.0 mm"), "{text}");
    for word in ["malignant", "benign", "category", "stage", "lung-rads", "diagnosis", "recommend"] {
        assert!(!text.to_ascii_lowercase().contains(word), "no interpretation in {text:?}");
    }
}

/// The measurements block agrees with the oracle.
fn assert_measurements(d: &Value, vol: f64) {
    let m = &d["measurements"];
    close(&m["volume_ml"], vol, 1e-6);
    assert_eq!(m["extent_mm"], json!([21.0, 13.0, 14.0]));
    close(&m["long_axis_mm"], 20.0, 1e-9);
    close(&m["short_axis_mm"], 12.0, 1e-9);
    close(&m["mean_diameter_mm"], 16.0, 1e-9);
    assert_eq!(m["axes_slice_number"], 16);
    assert_eq!(m["to_pleura"]["mm"], 2.0);
    assert_eq!(m["to_pleura"]["inside"], true);
    assert_eq!(m["to_pleura"]["slice_number"], 16);
    assert_eq!(m["to_pleura"]["drawn_mm"], 2.0);
    assert_eq!(m["to_pleura"]["to_segment"]["label"], 2);
}

/// Every annotation has a created lineage revision.
fn assert_created_lineage(f: &Fixture, d: &Value) {
    for a in d["annotations"].as_array().unwrap() {
        let h = f.ok("annotation history", json!({ "id": a["id"] }))["history"].as_array().unwrap().clone();
        assert_eq!((h.len(), h[0]["event"].as_str()), (1, Some("created")));
    }
}

#[test]
fn nodule_without_to_skips_the_pleura_line() {
    // covers 38.1-a — no target, no pleura line (never a guess)
    let f = fixture(AgentConfig::default());
    f.open();
    f.make_segments();
    let d = f.ok("annotate nodule", json!({ "segment": 1 }));
    assert_eq!(d["annotations"].as_array().unwrap().len(), 3);
    assert!(d["annotations"].as_array().unwrap().iter().all(|a| a["name"] != "Nodule Focus to pleura"));
    assert!(d["measurements"]["to_pleura"].is_null());
    // an explicit pleura request without a target is refused
    assert_eq!(f.err("annotate nodule", json!({ "segment": 1, "kinds": ["pleura"] })), "bad_request");
    // kinds selects a subset
    let only = f.ok("annotate nodule", json!({ "segment": 1, "kinds": ["short_axis"] }));
    assert_eq!(only["annotations"].as_array().unwrap().len(), 1);
    assert_eq!(only["annotations"][0]["name"], "Nodule Focus short axis");
}

#[test]
fn nodule_solid_share_is_measured_not_classified() {
    // covers 38.1-a — solid_min reports the share of voxels, never a category
    let f = fixture(AgentConfig::default());
    f.open();
    f.make_segments();
    let d = f.ok("annotate nodule", json!({ "segment": 1, "solid_min": 300 }));
    let solid = &d["measurements"]["solid"];
    let share = (f.core_voxels as f64 / f.focus_voxels as f64 * 10000.0).round() / 10000.0;
    close(&solid["share"], share, 1e-9);
    assert_eq!(solid["voxels"], f.core_voxels);
    assert_eq!(solid["min_value"], 300.0);
    close(&solid["long_axis"]["mm"], 10.0, 1e-3);
    close(&solid["short_axis"]["mm"], 6.0, 1e-3);
    let text = named(&d, "Nodule Focus summary")["text"].as_str().unwrap();
    assert!(text.contains(&format!("solid {:.0} % (values >= 300 HU)", share * 100.0)), "{text}");
    assert!(!text.to_ascii_lowercase().contains("category"), "{text}");
}

#[test]
fn nodule_is_idempotent_and_refreshes_to_the_new_slice() {
    // covers 38.1-a — re-call updates the same-named annotations, no duplicates
    let f = fixture(AgentConfig::default());
    f.open();
    f.make_segments();
    let first = f.ok("annotate nodule", json!({ "segment": 1, "to": 2 }));
    let id_list = ids(&first);
    let again = f.ok("annotate nodule", json!({ "segment": 1, "to": 2 }));
    assert_eq!((again["created"].as_u64(), again["updated"].as_u64()), (Some(0), Some(4)));
    assert_eq!(ids(&again), id_list, "the same annotations, not new ones");
    assert_eq!(f.ok("annotate list", json!({}))["annotations"].as_array().unwrap().len(), 4);
    let h = f.ok("annotation history", json!({ "id": id_list[0] }))["history"].as_array().unwrap().clone();
    assert_eq!((h.len(), h[1]["event"].as_str()), (2, Some("revised")));
    // refine the focus: cut the top slices so the largest axial slice moves down
    f.ok(
        "segment edit",
        json!({ "segment": 1, "op": "restrict_to_box", "box": { "min": { "voxel": [0, 0, 0] }, "max": { "voxel": [39, 39, 14] } } }),
    );
    let refreshed = f.ok("annotate nodule", json!({ "segment": 1, "to": 2 }));
    assert_eq!(refreshed["measurements"]["axes_slice_number"], 15);
    let long = named(&refreshed, "Nodule Focus long axis");
    assert_eq!(long["id"].as_u64().unwrap(), id_list[0], "still the same annotation");
    assert_eq!(long["slice_number"], 15, "moved to the new largest slice");
    assert!(long["value"].as_f64().unwrap() < 20.0, "the axis is shorter on the cut slice");
    // a custom base name keeps the package stable across segment renames
    let custom = f.ok("annotate nodule", json!({ "segment": 1, "name": "RUL focus" }));
    assert!(custom["annotations"].as_array().unwrap().iter().any(|a| a["name"] == "Nodule RUL focus long axis"));
}

#[test]
fn nodule_ownership_and_bad_requests() {
    // covers 38.1-a — only the agent's own, unconfirmed items are touched
    let f = fixture(AgentConfig::default());
    f.open();
    f.make_segments();
    assert_eq!(f.err("annotate nodule", json!({ "segment": 9 })), "not_found");
    assert_eq!(f.err("annotate nodule", json!({ "segment": 1, "to": 9 })), "not_found");
    assert_eq!(f.err("annotate nodule", json!({ "segment": 1, "to": 1 })), "bad_request");
    assert_eq!(f.err("annotate nodule", json!({ "segment": 1, "kinds": ["bogus"] })), "bad_request");
    assert_eq!(f.err("annotate nodule", json!({ "segment": 1, "kinds": [] })), "bad_request");
    assert_eq!(f.err("annotate nodule", json!({ "segment": 1, "name": "  " })), "bad_request");
    assert_eq!(f.err("annotate nodule", json!({ "segment": 1, "name": "x".repeat(4097) })), "bad_request");
    // an empty segment is not_found
    f.ok(
        "segment threshold",
        json!({ "seed": { "voxel": [30, 30, 3] }, "min": -1100, "max": -900, "name": "Air", "agent": "run-1" }),
    );
    f.ok("segment edit", json!({ "segment": 3, "op": "remove_small", "min_ml": 1000.0 }));
    assert_eq!(f.err("annotate nodule", json!({ "segment": 3 })), "not_found");
    // a person's annotation carrying the package's name and kind is never touched
    let ws = ferrum_io::Workspace::open(Path::new(&f.ws)).unwrap();
    let mut set = ferrum_domain::AnnotationSet::default();
    set.add(
        ferrum_domain::SliceKey::new(ferrum_domain::SliceAxis::Axial, 15),
        ferrum_domain::Annotation::Distance { a: glam::Vec2::ZERO, b: glam::Vec2::new(5.0, 0.0) },
    );
    set.rename(0, "Nodule Focus long axis");
    let report = ferrum_domain::AnnotationReport::build(PathBuf::new(), Default::default(), &phantom().0, &set);
    ws.save_annotations(&report, "test").unwrap();
    assert_eq!(f.err("annotate nodule", json!({ "segment": 1 })), "forbidden");
    // a confirmed agent annotation is not refreshed either
    let g = fixture(AgentConfig { allow_harness_confirmation: true, ..AgentConfig::default() });
    g.open();
    g.make_segments();
    let d = g.ok("annotate nodule", json!({ "segment": 1, "to": 2 }));
    let id = d["annotations"][0]["id"].as_u64().unwrap();
    g.ok("review confirm", json!({ "annotation": id, "by": "dr.k" }));
    assert_eq!(g.err("annotate nodule", json!({ "segment": 1, "to": 2 })), "forbidden");
}

#[test]
fn move_replaces_geometry_and_records_lineage() {
    // covers 38.5-a — parity with the desktop Move tool, a revised entry,
    // only the agent's own items.
    let f = fixture(AgentConfig::default());
    f.open();
    let added = f.ok(
        "annotate add",
        json!({ "kind": "distance", "plane": "axial", "name": "D", "agent": "run-1",
                "points": [{ "voxel": [6, 20, 15] }, { "voxel": [22, 20, 15] }] }),
    )["annotation"]
        .clone();
    let id = added["id"].as_u64().unwrap();
    close(&added["value"], 16.0, 1e-3);
    let moved = f
        .ok("annotate move", json!({ "id": id, "points": [{ "voxel": [7, 21, 15] }, { "voxel": [23, 21, 15] }] }))
        ["annotation"]
        .clone();
    assert_eq!(moved["id"].as_u64(), Some(id));
    assert_eq!(moved["slice_number"], 16);
    assert_eq!(moved["points"][0]["voxel_index"], json!([7, 21, 15]));
    assert_eq!(moved["points"][1]["voxel_index"], json!([23, 21, 15]));
    close(&moved["value"], 16.0, 1e-3);
    let h = f.ok("annotation history", json!({ "id": id }))["history"].as_array().unwrap().clone();
    assert_eq!((h.len(), h[1]["event"].as_str()), (2, Some("revised")));
    // the slice cannot change; the count must fit the kind; unknown id
    assert_eq!(
        f.err("annotate move", json!({ "id": id, "points": [{ "voxel": [7, 21, 14] }, { "voxel": [23, 21, 14] }] })),
        "bad_request"
    );
    assert_eq!(f.err("annotate move", json!({ "id": id, "points": [{ "voxel": [7, 21, 15] }] })), "bad_request");
    assert_eq!(
        f.err("annotate move", json!({ "id": 999, "points": [{ "voxel": [7, 21, 15] }, { "voxel": [23, 21, 15] }] })),
        "not_found"
    );
    // a text keeps its text and moves its anchor
    let t = f.ok(
        "annotate add",
        json!({ "kind": "text", "plane": "axial", "text": "note", "points": [{ "voxel": [1, 1, 15] }] }),
    )["annotation"]
        .clone();
    let tid = t["id"].as_u64().unwrap();
    let mt = f.ok("annotate move", json!({ "id": tid, "points": [{ "voxel": [2, 2, 15] }] }))["annotation"].clone();
    assert_eq!(mt["text"], "note");
    assert_eq!(mt["points"][0]["voxel_index"], json!([2, 2, 15]));
    // a person's annotation is forbidden
    let ws = ferrum_io::Workspace::open(Path::new(&f.ws)).unwrap();
    let mut set = ferrum_domain::AnnotationSet::default();
    set.add(
        ferrum_domain::SliceKey::new(ferrum_domain::SliceAxis::Axial, 15),
        ferrum_domain::Annotation::Distance { a: glam::Vec2::ZERO, b: glam::Vec2::new(5.0, 0.0) },
    );
    let report = ferrum_domain::AnnotationReport::build(PathBuf::new(), Default::default(), &phantom().0, &set);
    ws.save_annotations(&report, "test").unwrap();
    assert_eq!(
        f.err("annotate move", json!({ "id": 0, "points": [{ "voxel": [7, 21, 15] }, { "voxel": [23, 21, 15] }] })),
        "forbidden"
    );
}

/// Data without what legitimately differs: times, workspace paths.
fn comparable(envelope: &Value, ws_root: &str) -> Value {
    let mut v = envelope.clone();
    if let Some(p) = v.get_mut("provenance") {
        p["time"] = Value::Null;
        p["params"] = Value::Null;
    }
    let escaped = ws_root.replace('\\', "\\\\");
    let mut text = v.to_string().replace(&escaped, "<ws>");
    text = text.replace(ws_root, "<ws>");
    let mut v: Value = serde_json::from_str(&text).unwrap();
    walk(&mut v);
    v
}

/// Provenance `created`/`reviewed` times differ between runs.
fn walk(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                if k == "created" || k == "reviewed" {
                    *x = Value::Null;
                } else {
                    walk(x);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(walk),
        _ => {}
    }
}

fn call(server: &mut McpServer, id: u64, command: &str, args: &Value) -> Value {
    let name = format!("ferrum_{}", command.replace(' ', "_"));
    let msg =
        json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": args } });
    server.handle(&msg).unwrap()["result"].clone()
}

#[test]
fn nodule_and_move_cli_equals_mcp() {
    // covers 38.1-a, 38.5-a — CLI = MCP: identical JSON over both transports
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    ferrum_io::write_nifti(&phantom().0, &data.join("p.nii.gz")).unwrap();
    let (cli_ws, mcp_ws) = (dir.path().join("cli"), dir.path().join("mcp"));
    let agent = Agent::default();
    let mut server = McpServer::new(Agent::default());
    let cli_root = cli_ws.to_string_lossy().into_owned();
    let mcp_root = mcp_ws.to_string_lossy().into_owned();
    let script = |ws: &str| {
        vec![
            ("study open", json!({ "workspace": ws, "path": data.join("p.nii.gz"), "modality": "CT" })),
            (
                "segment threshold",
                json!({ "workspace": ws, "seed": { "voxel": [14, 20, 15] }, "min": 50, "max": 450, "name": "Focus", "agent": "t" }),
            ),
            (
                "segment threshold",
                json!({ "workspace": ws, "seed": { "voxel": [2, 8, 6] }, "min": -600, "max": -400, "name": "Lung", "agent": "t" }),
            ),
            ("annotate nodule", json!({ "workspace": ws, "segment": 1, "to": 2, "solid_min": 300, "agent": "t" })),
            ("annotate nodule", json!({ "workspace": ws, "segment": 1, "to": 2, "solid_min": 300, "agent": "t" })),
            (
                "annotate move",
                json!({ "workspace": ws, "id": 0, "points": [{ "voxel": [5, 20, 15] }, { "voxel": [23, 20, 15] }] }),
            ),
        ]
    };
    for (i, ((c, a), (_, b))) in script(&cli_root).into_iter().zip(script(&mcp_root)).enumerate() {
        let direct = agent.run(c, &a);
        let result = call(&mut server, i as u64, c, &b);
        let via_mcp = &result["structuredContent"];
        assert_eq!(comparable(&direct, &cli_root), comparable(via_mcp, &mcp_root), "{c}");
        assert_eq!(result["isError"], direct["ok"] != true);
    }
}

#[test]
fn move_refuses_a_confirmed_annotation() {
    // covers 38.5-a, B1/S1 — a person-confirmed agent annotation is never
    // moved (nor renamed/deleted/restored); geometry and lineage unchanged.
    let f = fixture(AgentConfig { allow_harness_confirmation: true, ..AgentConfig::default() });
    f.open();
    let added = f.ok(
        "annotate add",
        json!({ "kind": "distance", "plane": "axial", "agent": "run-1",
                "points": [{ "voxel": [6, 20, 15] }, { "voxel": [22, 20, 15] }] }),
    )["annotation"]
        .clone();
    let id = added["id"].as_u64().unwrap();
    f.ok("review confirm", json!({ "annotation": id, "by": "dr.k" }));
    let before = f.ok("annotation history", json!({ "id": id }))["history"].as_array().unwrap().len();
    assert_eq!(
        f.err("annotate move", json!({ "id": id, "points": [{ "voxel": [7, 21, 15] }, { "voxel": [23, 21, 15] }] })),
        "forbidden"
    );
    let a = f.ok("annotate list", json!({}))["annotations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == id)
        .unwrap()
        .clone();
    assert_eq!(a["points"][0]["voxel_index"], json!([6, 20, 15]), "geometry unchanged");
    assert_eq!(a["points"][1]["voxel_index"], json!([22, 20, 15]));
    assert_eq!(
        f.ok("annotation history", json!({ "id": id }))["history"].as_array().unwrap().len(),
        before,
        "no new lineage entry"
    );
    // the shared guard covers the other agent verbs too
    assert_eq!(f.err("annotate rename", json!({ "id": id, "name": "x" })), "forbidden");
    assert_eq!(f.err("annotate delete", json!({ "id": id })), "forbidden");
    assert_eq!(f.err("annotate restore", json!({ "id": id, "rev": 1 })), "forbidden");
}

#[test]
fn nodule_pleura_line_projects_across_slices() {
    // covers 38.1-a, S2 — the nearest pleura point lies on another axial slice:
    // the line is drawn in-plane on the lesion-side slice (drawn_mm < mm) with
    // a warning; independent oracle (focus near the lung's superior face).
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    ferrum_io::write_nifti(&phantom_cross_slice(), &data.join("p.nii.gz")).unwrap();
    let ws = dir.path().join("ws").to_string_lossy().into_owned();
    let agent = Agent::new(AgentConfig::default());
    let ok = |c: &str, mut p: Value| {
        p["workspace"] = json!(ws);
        let e = agent.run(c, &p);
        assert_eq!(e["ok"], true, "{c}: {e:#}");
        e
    };
    ok("study open", json!({ "path": data.join("p.nii.gz"), "modality": "CT" }));
    ok("segment threshold", json!({ "seed": { "voxel": [14, 20, 21] }, "min": 50, "max": 150, "name": "Focus" }));
    ok("segment threshold", json!({ "seed": { "voxel": [2, 8, 6] }, "min": -600, "max": -400, "name": "Lung" }));
    let env = ok("annotate nodule", json!({ "segment": 1, "to": 2 }));
    let d = &env["data"];
    let pl = &d["measurements"]["to_pleura"];
    close(&pl["mm"], 2.0, 1e-9);
    close(&pl["drawn_mm"], 0.0, 1e-9);
    assert!(pl["drawn_mm"].as_f64().unwrap() < pl["mm"].as_f64().unwrap(), "in-plane < 3D minimum");
    assert_eq!(pl["slice_number"], 24, "the lesion-side closest slice (k=23)");
    assert_eq!(pl["inside"], true);
    assert_eq!(d["measurements"]["axes_slice_number"], 22, "the axes stay on their own slice");
    let line = named(d, "Nodule Focus to pleura");
    assert_eq!(line["slice_number"], 24);
    assert_eq!(line["points"][0]["voxel_index"], json!([14, 20, 23]));
    assert_eq!(line["points"][1]["voxel_index"], json!([14, 20, 23]), "the surface point projected in-plane");
    close(&line["value"], 0.0, 1e-9);
    assert!(env["warnings"].to_string().contains("closest points lie on axial slices"), "{env:#}");
}

#[test]
fn nodule_does_not_convert_a_same_named_other_kind() {
    // covers 38.1-a, NIT b — a person's Text carrying a package name is left
    // alone; the package creates its own Distance, never converts the Text.
    let f = fixture(AgentConfig::default());
    f.open();
    f.make_segments();
    let ws = ferrum_io::Workspace::open(Path::new(&f.ws)).unwrap();
    let mut set = ferrum_domain::AnnotationSet::default();
    set.add(
        ferrum_domain::SliceKey::new(ferrum_domain::SliceAxis::Axial, 15),
        ferrum_domain::Annotation::Text { pos: glam::Vec2::ONE, text: "radiologist".into() },
    );
    set.rename(0, "Nodule Focus long axis");
    let report = ferrum_domain::AnnotationReport::build(PathBuf::new(), Default::default(), &phantom().0, &set);
    ws.save_annotations(&report, "test").unwrap();
    let d = f.ok("annotate nodule", json!({ "segment": 1 }));
    assert_eq!(named(&d, "Nodule Focus long axis")["type"], "Distance");
    let list = f.ok("annotate list", json!({}))["annotations"].as_array().unwrap().clone();
    let text = list.iter().find(|a| a["id"] == 0).unwrap();
    assert_eq!(text["type"], "Text", "the person's Text is not converted");
    assert_eq!(text["text"], "radiologist");
    assert_eq!(text["provenance"]["author"]["kind"], "human");
}
