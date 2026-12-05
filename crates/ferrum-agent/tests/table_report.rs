//! `metrics table` and `export report` (Stage 39, criteria 39.1-a and
//! 39.2-a): the aggregate table and the human-readable physician report,
//! through the public envelope on the sphere/cube phantom with known answers
//! (an independent oracle, L54). The report must carry facts only — no
//! diagnosis, category, stage or treatment wording — and no identifiers.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

use ferrum_agent::Agent;
use serde_json::{json, Value};

/// Terms that would turn a measurement into a clinical claim. None may appear
/// in the table or in any report file (the narrative is facts only).
const FORBIDDEN: [&str; 27] = [
    "malignan",
    "benign",
    "cancer",
    "carcinoma",
    "metasta",
    "diagnos",
    "category",
    "categories",
    "stage",
    "staging",
    "lung-rads",
    "lungrads",
    "recist",
    "tnm",
    "recommend",
    "treatment",
    "follow-up",
    "followup",
    "suspicious",
    "likely",
    "likelihood",
    "probability",
    "biopsy",
    "tumour",
    "tumor",
    "neoplasm",
    "therapy",
];

struct Fixture {
    _dir: tempfile::TempDir,
    nifti: PathBuf,
    ws: String,
    agent: Agent,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let nifti = ferrum_agent::evals::write_phantoms(&dir.path().join("in")).unwrap().remove(0);
    let ws = dir.path().join("ws/ct1").to_string_lossy().into_owned();
    Fixture { _dir: dir, nifti, ws, agent: Agent::default() }
}

impl Fixture {
    fn run(&self, command: &str, extra: Value) -> Value {
        let mut p = json!({ "workspace": self.ws });
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        self.agent.run(command, &p)
    }

    fn ok(&self, command: &str, extra: Value) -> Value {
        let e = self.run(command, extra);
        assert_eq!(e["ok"], true, "{command}: {e:#}");
        e["data"].clone()
    }

    fn err(&self, command: &str, extra: Value) -> Value {
        let e = self.run(command, extra);
        assert_eq!(e["ok"], false, "{command} should fail: {e:#}");
        e["error"].clone()
    }

    /// Opens the phantom as CT and cuts the cube (216 voxels of 1000 HU) and
    /// the sphere (radius 8 mm, 100 HU) out of it.
    fn open(&self) {
        self.ok("study open", json!({ "path": self.nifti, "modality": "ct" }));
        self.ok(
            "segment threshold",
            json!({ "seed": { "voxel": [30, 30, 14] }, "min": 500, "max": 1500, "name": "Cube" }),
        );
        self.ok(
            "segment threshold",
            json!({ "seed": { "voxel": [14, 20, 15] }, "min": 50, "max": 150, "name": "Sphere" }),
        );
    }

    fn report_dir(&self) -> PathBuf {
        PathBuf::from(&self.ws).join("export/report")
    }
}

fn value(row: &Value, id: &str) -> f64 {
    row["features"][id]["value"].as_f64().unwrap_or_else(|| panic!("{id}: {:#}", row["features"][id]))
}

fn close(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: {a} != {b}");
}

fn assert_no_forbidden(what: &str, text: &str) {
    let lower = text.to_lowercase();
    for w in FORBIDDEN {
        assert!(!lower.contains(w), "{what} contains the clinical term {w:?}");
    }
}

/// Removes base64 image payloads from HTML before a word scan: random base64
/// can spell a short term by chance, and the pixels are not authored text.
/// Anchored to the full `<img src="data:image/png;base64,` attribute (S4) so a
/// segment named "base64," can never make the scan swallow authored narrative.
fn without_images(html: &str) -> String {
    const ANCHOR: &str = "src=\"data:image/png;base64,";
    let mut out = String::new();
    let mut rest = html;
    while let Some(pos) = rest.find(ANCHOR) {
        out += &rest[..pos + ANCHOR.len()];
        rest = &rest[pos + ANCHOR.len()..];
        match rest.find('"') {
            Some(q) => rest = &rest[q..],
            None => break,
        }
    }
    out += rest;
    out
}

// covers 39.1-a — every segment × feature in one table, with known answers
#[test]
fn the_table_aggregates_every_segment_with_known_values() {
    let f = fixture();
    f.open();
    let t = f.ok("metrics table", json!({}));
    assert_eq!((t["profile"]["name"].as_str(), t["profile"]["version"].as_str()), (Some("clinical"), Some("0.3")));
    assert_eq!(t["unit"], "HU");
    let rows = t["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "both segments are tabulated by default");
    // columns are the profile's feature ids, in order
    let columns: Vec<&str> = t["columns"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert_eq!(columns, ferrum_radiomics::CLINICAL.features.to_vec());
    let cube = rows.iter().find(|r| r["segment"] == 1).unwrap();
    let sphere = rows.iter().find(|r| r["segment"] == 2).unwrap();
    assert_eq!((cube["name"].as_str(), sphere["name"].as_str()), (Some("Cube"), Some("Sphere")));
    assert_eq!(cube["provenance"]["status"], "proposed", "the review status travels with the numbers");
    // independent oracle: 6×6×6 voxels of 1×1×2 mm, all 1000 HU
    assert_eq!(value(cube, "size.voxels"), 216.0);
    assert_eq!(value(cube, "size.volume_mm3"), 432.0);
    close(value(cube, "size.volume_ml"), 0.432, 1e-6, "cube volume");
    close(value(cube, "intensity.mean"), 1000.0, 1e-6, "cube mean");
    assert_eq!(cube["features"]["size.volume_ml"]["unit"], "mL");
    assert_eq!(cube["features"]["intensity.mean"]["unit"], "HU");
    // the sphere is 100 HU
    close(value(sphere, "intensity.mean"), 100.0, 1e-6, "sphere mean");
    assert_no_forbidden("metrics table", &t.to_string());
}

// covers 39.1-a, L54 — the table reuses the per-segment computation exactly
#[test]
fn the_table_matches_segment_metrics_feature_for_feature() {
    let f = fixture();
    f.open();
    let t = f.ok("metrics table", json!({ "profile": "clinical" }));
    for row in t["rows"].as_array().unwrap() {
        let label = row["segment"].as_u64().unwrap();
        let e = f.run("segment metrics", json!({ "segment": label, "profile": "clinical" }));
        assert_eq!(e["ok"], true, "{e:#}");
        assert_eq!(row["features"], e["data"]["features"], "segment {label}: the table is the same computation");
        // the envelope adds a global config warning; the row carries the computation warnings
        let inner: Vec<Value> = e["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| !w.as_str().unwrap_or("").contains("no operator configuration"))
            .cloned()
            .collect();
        assert_eq!(row["warnings"], json!(inner), "segment {label}: the same computation warnings");
        assert_eq!(row["provenance"]["status"], e["data"]["segment"]["provenance"]["status"]);
    }
    // and the quick profile too
    let q = f.ok("metrics table", json!({ "profile": "quick" }));
    for row in q["rows"].as_array().unwrap() {
        let label = row["segment"].as_u64().unwrap();
        let e = f.run("segment metrics", json!({ "segment": label, "profile": "quick" }));
        assert_eq!(row["features"], e["data"]["features"], "quick segment {label}");
    }
}

// covers 39.1-a — selection, unknown segment, unknown profile
#[test]
fn segments_select_and_errors_are_specific() {
    let f = fixture();
    f.open();
    let one = f.ok("metrics table", json!({ "segments": [2] }));
    assert_eq!(one["rows"].as_array().unwrap().len(), 1);
    assert_eq!(one["rows"][0]["segment"], 2);
    let both = f.ok("metrics table", json!({ "segments": [1, 2, 1] }));
    assert_eq!(both["rows"].as_array().unwrap().len(), 2, "duplicates collapse");
    let empty = f.ok("metrics table", json!({ "segments": [] }));
    assert_eq!(empty["rows"].as_array().unwrap().len(), 2, "an empty list means all");
    assert_eq!(f.err("metrics table", json!({ "segments": [99] }))["code"], "not_found");
    let bad = f.err("metrics table", json!({ "profile": "everything" }));
    assert_eq!(bad["code"], "bad_request");
    assert!(
        bad.to_string().contains("quick") && bad.to_string().contains("clinical"),
        "known profiles listed: {bad:#}"
    );
    assert_eq!(f.err("metrics table", json!({ "format": "xlsx" }))["code"], "bad_request");
}

// covers 39.1-a — the quick profile has fewer columns
#[test]
fn the_quick_profile_has_only_the_quick_columns() {
    let f = fixture();
    f.open();
    let q = f.ok("metrics table", json!({ "profile": "quick" }));
    let columns: Vec<&str> = q["columns"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert_eq!(columns, ferrum_radiomics::QUICK.features.to_vec());
    assert!(q["rows"][0]["features"].get("shape.sphericity").is_none(), "quick has no shape");
}

// covers 39.1-a — CSV: header with units, one row per segment, empty null cells
#[test]
fn csv_has_the_header_units_and_one_row_per_segment() {
    let f = fixture();
    f.open();
    let d = f.ok("metrics table", json!({ "format": "csv" }));
    assert_eq!(d["format"], "csv");
    assert!(d.get("rows").is_none(), "csv replaces rows with the text");
    let csv = d["csv"].as_str().unwrap();
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines.len(), 3, "header + one row per segment");
    assert!(lines[0].starts_with("segment,name,status,"), "header: {}", lines[0]);
    assert!(lines[0].contains("size.volume_ml (mL)"), "units in the header: {}", lines[0]);
    assert!(lines[0].contains("intensity.mean (HU)"), "units in the header: {}", lines[0]);
    assert!(lines[1].starts_with("1,Cube,proposed,"), "cube row: {}", lines[1]);
    assert!(lines[2].starts_with("2,Sphere,proposed,"), "sphere row: {}", lines[2]);
    assert!(csv.contains("0.432") && csv.contains("1000"), "known values in the csv");
    assert!(csv.contains(",,"), "an undefined value is an empty cell (the cube has null skewness)");
    assert!(!csv.contains("null") && !csv.contains("NaN"), "no JSON nulls leak into the csv");
    assert_no_forbidden("csv", csv);
}

// covers 39.1-a — determinism
#[test]
fn the_same_table_call_gives_the_same_numbers() {
    let f = fixture();
    f.open();
    let (a, b) = (f.ok("metrics table", json!({})), f.ok("metrics table", json!({})));
    assert_eq!(a, b);
}

// covers 39.2-a — the report writes html+json with hashes and key images
#[test]
fn report_writes_html_and_json_with_hashes_and_key_images() {
    let f = fixture();
    f.open();
    let d = f.ok("export report", json!({}));
    assert!(d["directory"].as_str().unwrap().ends_with("report"), "the report directory: {d:#}");
    let files = d["files"].as_array().unwrap();
    let names: Vec<&str> =
        files.iter().map(|x| x["path"].as_str().unwrap().rsplit(['/', '\\']).next().unwrap()).collect();
    for want in ["report.html", "report.json", "key-1.png", "key-2.png"] {
        assert!(names.contains(&want), "missing {want} in {names:?}");
    }
    for x in files {
        assert_eq!(x["sha256"].as_str().unwrap().len(), 64, "a SHA-256 per file");
        assert!(x["bytes"].as_u64().unwrap() > 0);
    }
    assert_eq!(d["unconfirmed_items"], 2);
    assert_eq!(d["segments"], 2);
    // the PNGs are real images
    for label in [1, 2] {
        let png = std::fs::read(f.report_dir().join(format!("key-{label}.png"))).unwrap();
        assert_eq!(&png[0..4], &[0x89, 0x50, 0x4E, 0x47], "PNG magic");
    }
    // the JSON facts
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(f.report_dir().join("report.json")).unwrap()).unwrap();
    assert_eq!((doc["format"].as_str(), doc["version"].as_u64()), (Some("ferrum-metrics-report"), Some(1)));
    assert!(doc["disclaimer"].as_str().unwrap().contains("not a medical device"));
    assert!(doc["disclaimer"].as_str().unwrap().contains("research use only"));
    assert_eq!(doc["study"]["modality"], "CT");
    assert_eq!(doc["study"]["value_unit"], "HU");
    assert_eq!(doc["study"]["dims"], json!([40, 40, 30]));
    // the header is de-identified: no identifier keys at all
    for key in ["study_instance_uid", "series_instance_uid", "study_date", "accession_number", "patient_name", "series"]
    {
        assert!(doc["study"].get(key).is_none(), "the header carries {key}");
    }
    let cube = doc["rows"].as_array().unwrap().iter().find(|r| r["segment"] == 1).unwrap();
    close(value(cube, "size.volume_ml"), 0.432, 1e-6, "report cube volume");
    close(value(cube, "intensity.mean"), 1000.0, 1e-6, "report cube mean");
    assert!(cube["narrative"].as_str().unwrap().contains("review status: proposed"));
    assert_eq!(cube["key_image"]["file"].as_str().unwrap(), "key-1.png");
}

// covers 39.2-a — markdown and self-contained html
#[test]
fn report_markdown_and_html_are_self_contained() {
    let f = fixture();
    f.open();
    f.ok("export report", json!({ "formats": ["html", "md", "json"], "title": "Nodule metrics" }));
    let dir = f.report_dir();
    let md = std::fs::read_to_string(dir.join("report.md")).unwrap();
    assert!(md.contains("# Nodule metrics"));
    assert!(md.contains("## Metrics table") && md.contains("### Segment 1"));
    assert!(md.contains("![axial slice") && md.contains("key-1.png"), "the md references the key image");
    assert!(md.contains("not a medical device"));
    let html = std::fs::read_to_string(dir.join("report.html")).unwrap();
    assert!(html.contains("<style>"), "inline CSS");
    assert!(html.contains("data:image/png;base64,"), "the image is embedded");
    assert!(html.contains("<title>Nodule metrics</title>"));
    for external in ["<link", "<script", "http://", "https://", "@import"] {
        assert!(!html.contains(external), "the html is self-contained, found {external}");
    }
}

// covers 39.2-a — the narrative is facts only; no forbidden words in any file
#[test]
fn report_narrative_is_facts_only_with_no_forbidden_words() {
    let f = fixture();
    f.open();
    f.ok("export report", json!({ "formats": ["html", "md", "json"], "solid_min": 350, "to": 2 }));
    let dir = f.report_dir();
    for name in ["report.json", "report.md"] {
        let text = std::fs::read_to_string(dir.join(name)).unwrap();
        assert_no_forbidden(name, &text);
    }
    let html = std::fs::read_to_string(dir.join("report.html")).unwrap();
    assert_no_forbidden("report.html", &without_images(&html));
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("report.json")).unwrap()).unwrap();
    let cube = doc["rows"].as_array().unwrap().iter().find(|r| r["segment"] == 1).unwrap();
    let n = cube["narrative"].as_str().unwrap();
    for fact in [
        "long axis",
        "short axis",
        "mean diameter",
        "volume",
        "mean density",
        "sphericity",
        "solidity",
        "centroid",
        "largest axial slice",
        "review status",
    ] {
        assert!(n.contains(fact), "the narrative states {fact}: {n}");
    }
}

// covers 39.2-a — solid share and pleura distance are measurements, when asked
#[test]
fn report_solid_share_and_pleura_distance_are_measurements() {
    let f = fixture();
    f.open();
    f.ok("export report", json!({ "formats": ["json"], "solid_min": 350, "to": 2 }));
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(f.report_dir().join("report.json")).unwrap()).unwrap();
    let rows = doc["rows"].as_array().unwrap();
    let cube = rows.iter().find(|r| r["segment"] == 1).unwrap();
    let sphere = rows.iter().find(|r| r["segment"] == 2).unwrap();
    // the cube is all 1000 HU: every voxel is solid at >= 350
    close(cube["solid"]["share"].as_f64().unwrap(), 1.0, 1e-6, "cube solid share");
    assert_eq!(cube["solid"]["min_value"], 350.0);
    assert!(cube["narrative"].as_str().unwrap().contains("solid share 100 %"));
    // the pleura distance to segment 2 is a positive measurement
    assert_eq!(cube["pleura"]["to_segment"], 2);
    assert!(cube["pleura"]["mm"].as_f64().unwrap() > 0.0);
    assert!(cube["narrative"].as_str().unwrap().contains("distance to segment 2 surface"));
    // the sphere is 100 HU: nothing solid at >= 350; and it IS the target, so no pleura line
    close(sphere["solid"]["share"].as_f64().unwrap(), 0.0, 1e-6, "sphere solid share");
    assert!(sphere.get("pleura").is_none(), "a segment is not its own pleura target");
    // without solid_min/to those slots are absent
    f.ok("export report", json!({ "formats": ["json"] }));
    let plain: Value =
        serde_json::from_str(&std::fs::read_to_string(f.report_dir().join("report.json")).unwrap()).unwrap();
    let c = plain["rows"].as_array().unwrap().iter().find(|r| r["segment"] == 1).unwrap();
    assert!(c.get("solid").is_none() && c.get("pleura").is_none(), "nothing unasked");
}

// covers 39.2-a — the report embeds exactly the metrics table
#[test]
fn report_embeds_the_metrics_table() {
    let f = fixture();
    f.open();
    let t = f.ok("metrics table", json!({ "profile": "clinical" }));
    f.ok("export report", json!({ "formats": ["json"], "profile": "clinical" }));
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(f.report_dir().join("report.json")).unwrap()).unwrap();
    assert_eq!(doc["columns"], t["columns"]);
    assert_eq!(doc["profile"], t["profile"]);
    assert_eq!(doc["unit"], t["unit"]);
    let doc_rows = doc["rows"].as_array().unwrap();
    let t_rows = t["rows"].as_array().unwrap();
    assert_eq!(doc_rows.len(), t_rows.len(), "the report tabulates the same segments");
    for (row, trow) in doc_rows.iter().zip(t_rows) {
        assert_eq!(row["features"], trow["features"], "the report table is the metrics table");
    }
}

// covers 39.2-a — selection, profile, title and errors
#[test]
fn report_selection_profile_and_errors() {
    let f = fixture();
    f.open();
    let d = f.ok("export report", json!({ "formats": ["json"], "segments": [2], "profile": "quick" }));
    assert_eq!(d["segments"], 1);
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(f.report_dir().join("report.json")).unwrap()).unwrap();
    assert_eq!(doc["profile"]["name"], "quick");
    assert_eq!(doc["rows"].as_array().unwrap().len(), 1);
    assert_eq!(doc["rows"][0]["segment"], 2);
    assert_eq!(f.err("export report", json!({ "segments": [99] }))["code"], "not_found");
    assert_eq!(f.err("export report", json!({ "profile": "nope" }))["code"], "bad_request");
    assert_eq!(f.err("export report", json!({ "formats": ["pdf"] }))["code"], "bad_request");
    assert_eq!(f.err("export report", json!({ "to": 99 }))["code"], "not_found");
    // a re-call replaces the report directory (no stale key images)
    f.ok("export report", json!({ "formats": ["json"], "segments": [1] }));
    assert!(!f.report_dir().join("key-2.png").exists(), "the stale key image is gone");
    assert!(f.report_dir().join("key-1.png").exists());
}

// covers 39.2-a — the report leaves the rest of export/ alone
#[test]
fn report_does_not_disturb_the_bundle() {
    let f = fixture();
    f.open();
    f.ok("export bundle", json!({ "formats": ["ferrum"] }));
    let bundle_report = PathBuf::from(&f.ws).join("export/report.json");
    assert!(bundle_report.exists());
    f.ok("export report", json!({ "formats": ["json"] }));
    assert!(bundle_report.exists(), "export report writes export/report/, not export/report.json");
    assert!(f.report_dir().join("report.json").exists());
}

// covers S3 — a formula-like name is guarded; negative measurements stay numeric
#[test]
fn csv_guards_formula_injection_but_keeps_numbers() {
    let f = fixture();
    f.ok("study open", json!({ "path": f.nifti, "modality": "ct" }));
    f.ok("segment threshold", json!({ "seed": { "voxel": [30, 30, 14] }, "min": 500, "max": 1500, "name": "=1+1" }));
    f.ok("segment threshold", json!({ "seed": { "voxel": [14, 20, 15] }, "min": 50, "max": 150, "name": "Sphere" }));
    let d = f.ok("metrics table", json!({ "format": "csv", "profile": "quick" }));
    let csv = d["csv"].as_str().unwrap();
    assert!(csv.contains("'=1+1"), "a formula-like name is prefixed with ': {csv}");
    assert!(csv.contains('-'), "a negative measurement (the sphere centroid) is present");
    assert!(!csv.contains("'-"), "negative numbers stay numeric, not prefixed: {csv}");
}

// covers S1 — a workspace with zero segments gives an empty table, not an error
#[test]
fn a_workspace_with_no_segments_gives_an_empty_table() {
    let f = fixture();
    f.ok("study open", json!({ "path": f.nifti, "modality": "ct" }));
    let t = f.ok("metrics table", json!({}));
    assert_eq!(t["rows"].as_array().unwrap().len(), 0);
    assert_eq!(t["columns"].as_array().unwrap().len(), ferrum_radiomics::CLINICAL.features.len());
    assert_eq!(t["unit"], "HU");
    assert_eq!(t["params"]["preprocessing"], "none", "the fallback params branch");
    let d = f.ok("export report", json!({ "formats": ["json"] }));
    assert_eq!(d["segments"], 0);
    assert_eq!(d["unconfirmed_items"], 0);
}

// covers S1 — an emptied segment among valid ones is skipped with a warning
#[test]
fn an_emptied_segment_is_skipped_with_a_warning() {
    let f = fixture();
    f.open();
    // empty the sphere (label 2) by restricting it to a box elsewhere
    f.ok("segment edit", json!({ "segment": 2, "op": "restrict_to_box", "box": { "min": { "voxel": [0, 0, 0] }, "max": { "voxel": [1, 1, 1] } } }));
    let e = f.run("metrics table", json!({}));
    assert_eq!(e["ok"], true, "{e:#}");
    assert_eq!(e["data"]["rows"].as_array().unwrap().len(), 1, "only the cube remains");
    assert_eq!(e["data"]["rows"][0]["segment"], 1);
    assert!(e["warnings"].to_string().contains("no voxels"), "the skip is reported: {e:#}");
    let d = f.ok("export report", json!({ "formats": ["json"] }));
    assert_eq!(d["segments"], 1, "the report skips the empty segment too");
}

// covers S1 — the unit-unknown refusal still propagates through the table
#[test]
fn a_study_without_a_modality_is_refused_through_the_table() {
    let f = fixture();
    f.ok("study open", json!({ "path": f.nifti }));
    f.ok("segment threshold", json!({ "seed": { "voxel": [30, 30, 14] }, "min": 500, "max": 1500, "name": "Cube" }));
    let e = f.err("metrics table", json!({}));
    assert_eq!(e["code"], "bad_request");
    assert!(e["message"].as_str().unwrap().contains("unit of the voxel values is unknown"), "{e:#}");
    assert_eq!(f.err("export report", json!({ "formats": ["json"] }))["code"], "bad_request");
}

// covers S2 — a caller name with HTML/newlines is neutralized in md and html
#[test]
fn markdown_neutralizes_a_hostile_segment_name() {
    let f = fixture();
    f.ok("study open", json!({ "path": f.nifti, "modality": "ct" }));
    f.ok("segment threshold", json!({ "seed": { "voxel": [30, 30, 14] }, "min": 500, "max": 1500, "name": "Bad\nName <script>alert(1)</script>" }));
    f.ok("export report", json!({ "formats": ["md", "html", "json"] }));
    let md = std::fs::read_to_string(f.report_dir().join("report.md")).unwrap();
    assert!(!md.contains("<script>"), "raw HTML is not injected into the md");
    assert!(md.contains("&lt;script&gt;"), "the name is escaped in the md");
    let html = std::fs::read_to_string(f.report_dir().join("report.html")).unwrap();
    assert!(!html.contains("<script>alert"), "the html escapes the name too");
    assert!(html.contains("&lt;script&gt;"));
}
