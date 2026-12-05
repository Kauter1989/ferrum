//! No identifiers leave FERRUM through the agent: a CT series full of
//! patient data goes through every command, and every envelope, render and
//! exported file is scanned for it.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use dicom_core::{DataElement, PrimitiveValue, VR};
use dicom_dictionary_std::{tags, uids};
use dicom_object::{FileMetaTableBuilder, InMemDicomObject};
use ferrum_agent::{Agent, AgentConfig};
use serde_json::{json, Value};

const STUDY_UID: &str = "1.2.826.0.1.3680043.8.498.12345";
const SERIES_UID: &str = "1.2.826.0.1.3680043.8.498.67890";
/// Strings that must never appear in an output.
const SECRETS: [&str; 9] =
    ["DOE^JANE", "JANE", "MRN-4711", "19700101", "ACC-0815", "20240428", "St Example Hospital", STUDY_UID, SERIES_UID];

/// 16 × 16 × 8 CT in HU with a bright block, and patient data in the header.
/// The last slice is 4 mm from its neighbour instead of 2, so that loading
/// warns (covers 2.7-f).
fn write_ct(dir: &Path) {
    write_images(dir, None);
}

/// [`write_ct`], as the echo `echo` of a multi-echo series when given
/// (Echo Number and Echo Time set, files and instance UIDs of their own).
fn write_images(dir: &Path, echo: Option<u32>) {
    std::fs::create_dir_all(dir).unwrap();
    let n = echo.unwrap_or(0);
    for k in 0..8u32 {
        let pixels: Vec<u16> = (0..256u32)
            .map(|p| {
                let (i, j) = (p % 16, p / 16);
                // stored = HU + 1024
                if (5..11).contains(&i) && (5..11).contains(&j) && (2..6).contains(&k) {
                    1424
                } else {
                    24
                }
            })
            .collect();
        let text = |t, vr, v: &str| DataElement::new(t, vr, PrimitiveValue::from(v));
        let elements = vec![
            text(tags::SOP_CLASS_UID, VR::UI, uids::CT_IMAGE_STORAGE),
            text(tags::SOP_INSTANCE_UID, VR::UI, &format!("{SERIES_UID}.{}", k + 1 + 100 * n)),
            text(tags::MODALITY, VR::CS, "CT"),
            text(tags::PATIENT_NAME, VR::PN, "DOE^JANE"),
            text(tags::PATIENT_ID, VR::LO, "MRN-4711"),
            text(tags::PATIENT_BIRTH_DATE, VR::DA, "19700101"),
            text(tags::ACCESSION_NUMBER, VR::SH, "ACC-0815"),
            text(tags::INSTITUTION_NAME, VR::LO, "St Example Hospital"),
            text(tags::STUDY_INSTANCE_UID, VR::UI, STUDY_UID),
            text(tags::SERIES_INSTANCE_UID, VR::UI, SERIES_UID),
            text(tags::STUDY_DATE, VR::DA, "20240428"),
            text(tags::STUDY_TIME, VR::TM, "101500"),
            text(tags::STUDY_DESCRIPTION, VR::LO, "Chest"),
            text(tags::SERIES_DESCRIPTION, VR::LO, "Axial 2.0"),
            text(tags::INSTANCE_NUMBER, VR::IS, &(k + 1).to_string()),
            text(tags::IMAGE_POSITION_PATIENT, VR::DS, &format!("-8\\-8\\{}", f64::from(k + k / 7) * 2.0)),
            text(tags::IMAGE_ORIENTATION_PATIENT, VR::DS, "1\\0\\0\\0\\1\\0"),
            text(tags::PIXEL_SPACING, VR::DS, "1\\1"),
            text(tags::SLICE_THICKNESS, VR::DS, "2"),
            text(tags::PHOTOMETRIC_INTERPRETATION, VR::CS, "MONOCHROME2"),
            text(tags::RESCALE_SLOPE, VR::DS, "1"),
            text(tags::RESCALE_INTERCEPT, VR::DS, "-1024"),
            DataElement::new(tags::SAMPLES_PER_PIXEL, VR::US, PrimitiveValue::from(1u16)),
            DataElement::new(tags::ROWS, VR::US, PrimitiveValue::from(16u16)),
            DataElement::new(tags::COLUMNS, VR::US, PrimitiveValue::from(16u16)),
            DataElement::new(tags::BITS_ALLOCATED, VR::US, PrimitiveValue::from(16u16)),
            DataElement::new(tags::BITS_STORED, VR::US, PrimitiveValue::from(16u16)),
            DataElement::new(tags::HIGH_BIT, VR::US, PrimitiveValue::from(15u16)),
            DataElement::new(tags::PIXEL_REPRESENTATION, VR::US, PrimitiveValue::from(0u16)),
            DataElement::new(tags::PIXEL_DATA, VR::OW, PrimitiveValue::U16(pixels.into())),
        ];
        let mut obj = InMemDicomObject::from_element_iter(elements);
        if let Some(e) = echo {
            obj.put(text(tags::ECHO_NUMBERS, VR::IS, &e.to_string()));
            obj.put(text(tags::ECHO_TIME, VR::DS, &(20 * e).to_string()));
        }
        let file = obj.with_meta(FileMetaTableBuilder::new().transfer_syntax(uids::EXPLICIT_VR_LITTLE_ENDIAN)).unwrap();
        file.write_to_file(dir.join(format!("{n}-{k:03}.dcm"))).unwrap();
    }
}

fn scan_text(what: &str, text: &str, found: &mut Vec<String>) {
    for s in SECRETS {
        if text.contains(s) {
            found.push(format!("{s:?} in {what}"));
        }
    }
}

/// Every command once; returns the envelopes.
fn session(agent: &Agent, ws: &str, src: &Path) -> Vec<Value> {
    let calls = [
        ("study scan", json!({ "paths": [src] })),
        ("study open", json!({ "workspace": ws, "path": src })),
        ("study info", json!({ "workspace": ws })),
        ("view slice", json!({ "workspace": ws, "plane": "axial", "slice_number": 4, "overlays": ["segments"] })),
        ("view montage", json!({ "workspace": ws, "plane": "coronal", "size": 128 })),
        ("view mpr", json!({ "workspace": ws, "at": { "voxel": [8, 8, 3] }, "size": 192 })),
        ("view volume", json!({ "workspace": ws, "mode": "isosurface", "threshold": 200, "size": 64 })),
        ("view state", json!({ "workspace": ws })),
        ("view events", json!({ "workspace": ws })),
        // covers 36.4-a — the narration text is agent-authored facts/reasoning
        (
            "demo narrate",
            json!({ "workspace": ws, "text": "selecting the lung window for the demo", "phase": "select", "view_target": { "plane": "axial", "slice_index": 3 }, "segment": 1 }),
        ),
        ("probe", json!({ "workspace": ws, "point": { "voxel": [8, 8, 3] } })),
        ("stats", json!({ "workspace": ws, "sphere": { "center": { "voxel": [8, 8, 3] }, "radius_mm": 3 } })),
        ("profile", json!({ "workspace": ws, "from": { "voxel": [0, 8, 3] }, "to": { "voxel": [15, 8, 3] } })),
        ("measure distance", json!({ "workspace": ws, "points": [{ "voxel": [5, 8, 3] }, { "voxel": [10, 8, 3] }] })),
        (
            "annotate add",
            json!({ "workspace": ws, "kind": "text", "plane": "axial", "text": "block", "points": [{ "voxel": [8, 8, 3] }] }),
        ),
        ("annotate list", json!({ "workspace": ws })),
        ("segment threshold", json!({ "workspace": ws, "seed": { "voxel": [8, 8, 3] }, "min": 300, "max": 500 })),
        ("segment threshold", json!({ "workspace": ws, "seed": { "voxel": [1, 1, 3] }, "min": -1100, "max": -900 })),
        ("segment distance", json!({ "workspace": ws, "segment": 1, "to": 2 })), // covers 17.8-d
        ("segment shape", json!({ "workspace": ws, "segment": 1, "solid_min": 350 })),
        // covers 38.1-a, 38.5-a — the nodule package, its refresh (update path)
        // and a geometry move
        ("annotate nodule", json!({ "workspace": ws, "segment": 1, "to": 2, "solid_min": 350, "agent": "t" })),
        ("annotate nodule", json!({ "workspace": ws, "segment": 1, "to": 2, "solid_min": 350, "agent": "t" })),
        ("annotate move", json!({ "workspace": ws, "id": 0, "points": [{ "voxel": [9, 9, 3] }] })),
        ("segment metrics", json!({ "workspace": ws, "segment": 1, "describe": true })), // covers 18.4-d
        ("segment metrics", json!({ "workspace": ws, "segment": 1, "profile": "clinical", "describe": true })),
        ("segment list", json!({ "workspace": ws })),
        ("review list", json!({ "workspace": ws })),
        ("export bundle", json!({ "workspace": ws, "formats": ["ferrum", "dicom"] })),
    ];
    calls.iter().map(|(c, p)| agent.run(c, p)).collect()
}

#[test]
fn outputs_contain_no_identifiers() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("incoming/series");
    write_ct(&src);
    let ws = dir.path().join("ws/ct1");
    let ws_text = ws.to_string_lossy().into_owned();
    let envelopes = session(&Agent::default(), &ws_text, &src);
    let mut found = Vec::new();
    for e in &envelopes {
        assert_eq!(e["ok"], true, "{e:#}");
        let mut clean = e.clone();
        clean["provenance"]["params"] = Value::Null; // the harness's own input, echoed
        scan_text(&format!("envelope of {}", e["provenance"]["command"]), &clean.to_string(), &mut found);
    }
    assert_eq!(envelopes[2]["data"]["value_unit"], "HU", "a real CT series");
    assert!(envelopes[1]["warnings"].to_string().contains("slice spacing is irregular"), "{:#}", envelopes[1]);
    for sub in ["renders", "export"] {
        for entry in std::fs::read_dir(ws.join(sub)).unwrap() {
            let path = entry.unwrap().path();
            let bytes = std::fs::read(&path).unwrap();
            let bytes = if path.extension().is_some_and(|e| e == "gz") { gunzip(&bytes) } else { bytes };
            scan_text(&path.display().to_string(), &String::from_utf8_lossy(&bytes), &mut found);
        }
    }
    // the workspace's own annotation file follows the same rules
    scan_text("annotations.json", &std::fs::read_to_string(ws.join("annotations.json")).unwrap(), &mut found);
    // view set (Stage 28): the envelope and the artifact carry no identifiers
    let view_state = envelopes.iter().find(|e| e["provenance"]["command"] == "view state").unwrap();
    let hash = view_state["data"]["source_hash"].as_str().unwrap();
    let set = Agent::default().run(
        "view set",
        &json!({ "workspace": ws_text, "source_hash": hash, "state": { "plane": "coronal", "slice_index": 3, "window": { "center": 40, "width": 400 }, "overlays": { "segments_shown": true } } }),
    );
    assert_eq!(set["ok"], true, "{set:#}");
    let mut clean = set.clone();
    clean["provenance"]["params"] = Value::Null;
    scan_text("envelope of view set", &clean.to_string(), &mut found);
    scan_text("view.json", &std::fs::read_to_string(ws.join("view.json")).unwrap(), &mut found);
    // demo narrate (Stage 36): the artifact carries the agent's commentary only
    scan_text("narration.jsonl", &std::fs::read_to_string(ws.join("narration.jsonl")).unwrap(), &mut found);
    // annotate nodule (Stage 38): the package name is persisted and exported, so
    // an identifier-bearing name is refused and the refusal carries no identifier
    let bad_name =
        Agent::default().run("annotate nodule", &json!({ "workspace": ws_text, "segment": 1, "name": "DOE^JANE" }));
    assert_eq!(bad_name["ok"], false, "an identifier-bearing name is refused: {bad_name:#}");
    assert_eq!(bad_name["error"]["code"], "bad_request");
    let mut clean = bad_name.clone();
    clean["provenance"]["params"] = Value::Null;
    scan_text("envelope of annotate nodule (identifier name)", &clean.to_string(), &mut found);
    assert!(found.is_empty(), "identifiers leaked: {found:#?}");

    // with the operator's consent, dates and accession numbers may be shared
    let open = AgentConfig {
        expose_dates: true,
        expose_identifiers: true,
        pseudonymise_uids: false,
        ..AgentConfig::default()
    };
    let info = Agent::new(open).run("study info", &json!({ "workspace": ws_text }));
    let ids = &info["data"]["study"];
    assert_eq!((ids["study_date"].as_str(), ids["accession_number"].as_str()), (Some("20240428"), Some("ACC-0815")));
    assert_eq!(ids["study_instance_uid"], STUDY_UID);
    assert!(!info.to_string().contains("DOE^JANE"), "patient names are never read");

    // DICOM objects for the PACS carry the patient only with that consent
    let open_agent = Agent::new(AgentConfig {
        expose_identifiers: true,
        expose_dates: true,
        pseudonymise_uids: false,
        ..AgentConfig::default()
    });
    let env = open_agent.run("export bundle", &json!({ "workspace": ws_text, "formats": ["dicom"] }));
    assert!(!env.to_string().contains("DOE^JANE"), "the envelope still carries no names");
    let seg = std::fs::read(ws.join("export/segmentation.dcm")).unwrap();
    let text = String::from_utf8_lossy(&seg);
    assert!(text.contains("MRN-4711") && text.contains(STUDY_UID) && text.contains(SERIES_UID), "filed with the study");
}

#[test]
fn volume_ids_and_labels_contain_no_identifiers() {
    // covers 20.3-e
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("incoming/echoes");
    write_images(&src, Some(1));
    write_images(&src, Some(2));
    let ws = dir.path().join("ws/me").to_string_lossy().into_owned();
    let agent = Agent::default();
    let scan = agent.run("study scan", &json!({ "paths": [src] }));
    let entries = scan["data"]["series"].as_array().unwrap();
    assert_eq!(entries.len(), 2, "{scan:#}");
    assert_eq!(entries[1]["volume"]["label"], "echo 2, TE = 40 ms");
    let second = entries[1]["series"].clone();
    let mut envelopes = vec![scan.clone()];
    envelopes.extend(session(&agent, &ws, &src));
    envelopes.push(agent.run("study open", &json!({ "workspace": ws, "path": src, "series": second })));
    envelopes.push(agent.run("probe", &json!({ "workspace": ws, "point": { "voxel": [8, 8, 3] } })));
    let mut found = Vec::new();
    for e in &envelopes {
        assert_eq!(e["ok"], true, "{e:#}");
        let mut clean = e.clone();
        clean["provenance"]["params"] = Value::Null;
        scan_text(&format!("envelope of {}", e["provenance"]["command"]), &clean.to_string(), &mut found);
    }
    assert_eq!(envelopes.last().unwrap()["provenance"]["volume"]["label"], "echo 2, TE = 40 ms");
    assert!(found.is_empty(), "identifiers leaked: {found:#?}");
}

fn gunzip(bytes: &[u8]) -> Vec<u8> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(bytes).read_to_end(&mut out).unwrap();
    out
}

/// A mock DICOMweb PACS serving the [`write_ct`] phantom (QIDO + WADO), so the
/// privacy scan covers the PACS commands too (Stage 32, PR 3).
mod pacs_mock {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    pub struct MockPacs {
        pub root: String,
        stop: Arc<AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    /// A WADO-RS `multipart/related` body of Part 10 instances.
    fn multipart(parts: &[Vec<u8>]) -> (Vec<u8>, String) {
        let boundary = "ferrum-privacy-mock";
        let mut body = Vec::new();
        for part in parts {
            body.extend_from_slice(format!("--{boundary}\r\nContent-Type: application/dicom\r\n\r\n").as_bytes());
            body.extend_from_slice(part);
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        (body, format!("multipart/related; type=\"application/dicom\"; boundary={boundary}"))
    }

    impl MockPacs {
        pub fn start(parts: Vec<Vec<u8>>, qido: String) -> Self {
            let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
            let port = match server.server_addr() {
                tiny_http::ListenAddr::IP(addr) => addr.port(),
                _ => panic!("expected an IP listen address"),
            };
            let stop = Arc::new(AtomicBool::new(false));
            let stop_t = stop.clone();
            let handle = std::thread::spawn(move || {
                while !stop_t.load(Ordering::Relaxed) {
                    let Ok(Some(req)) = server.recv_timeout(Duration::from_millis(50)) else { continue };
                    let url = req.url().to_string();
                    let path = url.split('?').next().unwrap_or(&url);
                    let response = if path.ends_with("/series") {
                        tiny_http::Response::from_string(qido.clone())
                            .with_header("Content-Type: application/dicom+json".parse::<tiny_http::Header>().unwrap())
                    } else {
                        let (body, ct) = multipart(&parts);
                        tiny_http::Response::from_data(body)
                            .with_header(format!("Content-Type: {ct}").parse::<tiny_http::Header>().unwrap())
                    };
                    let _ = req.respond(response);
                }
            });
            Self { root: format!("dicomweb://127.0.0.1:{port}/dicom-web"), stop, handle: Some(handle) }
        }
    }

    impl Drop for MockPacs {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }
}

#[test]
fn pacs_outputs_contain_no_identifiers() {
    // covers 32.4-b: a PACS query/retrieve of a series full of patient data
    // pseudonymises the ids and leaks no name/ID/birth date/accession/UID.
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("incoming/series");
    write_ct(&src);
    let mut names: Vec<_> = std::fs::read_dir(&src).unwrap().map(|e| e.unwrap().path()).collect();
    names.sort();
    let parts: Vec<Vec<u8>> = names.iter().map(|p| std::fs::read(p).unwrap()).collect();
    let qido = json!([{
        "00080060": { "vr": "CS", "Value": ["CT"] },
        "0008103E": { "vr": "LO", "Value": ["Axial 2.0"] },
        "0020000D": { "vr": "UI", "Value": [STUDY_UID] },
        "0020000E": { "vr": "UI", "Value": [SERIES_UID] },
        "00201209": { "vr": "IS", "Value": ["8"] },
        "00280010": { "vr": "US", "Value": [16] },
        "00280011": { "vr": "US", "Value": [16] },
    }])
    .to_string();
    let pacs = pacs_mock::MockPacs::start(parts, qido);
    let url = format!("{}?StudyInstanceUID={STUDY_UID}", pacs.root);
    let ws = dir.path().join("ws/pacs").to_string_lossy().into_owned();
    let agent = Agent::default();

    let query = agent.run("pacs query", &json!({ "url": url }));
    assert_eq!(query["ok"], true, "{query:#}");
    assert!(query["data"]["series"][0]["series"].as_str().unwrap().starts_with("anon-"));
    let retrieve = agent.run("pacs retrieve", &json!({ "workspace": ws, "url": url }));
    assert_eq!(retrieve["ok"], true, "{retrieve:#}");
    let info = agent.run("study info", &json!({ "workspace": ws }));
    assert_eq!(info["ok"], true, "{info:#}");

    let mut found = Vec::new();
    for env in [&query, &retrieve, &info] {
        let mut clean = env.clone();
        clean["provenance"]["params"] = Value::Null; // the harness's own input, echoed
        scan_text(&format!("envelope of {}", env["provenance"]["command"]), &clean.to_string(), &mut found);
    }
    assert!(found.is_empty(), "identifiers leaked through PACS commands: {found:#?}");
}

#[test]
fn engine_choice_outputs_contain_no_identifiers() {
    // covers 35.1-c, 35.2-c: the catalog and the ranking carry no identifiers
    use ferrum_agent::catalog::CatalogEntry;
    use ferrum_engines::{EngineServer, MockEngine};
    use std::sync::Arc;
    let server = EngineServer::start(Arc::new(MockEngine::default()), "127.0.0.1:0", None).unwrap();
    let url = server.url();
    let entry = CatalogEntry {
        url: url.clone(),
        task_tags: vec!["lung_nodules".into()],
        labels_or_model: Some("mock region growing".into()),
        licence: Some("MIT".into()),
        research_only: false,
        deterministic: true,
        measured_peak_mib: Some(100),
        measured_seconds: Some(1.0),
        prompt_kinds: vec![],
        source: "measured".into(),
    };
    let agent = Agent::new(AgentConfig {
        engines: vec![url.clone()],
        engine_catalog: vec![entry],
        is_default: false,
        ..AgentConfig::default()
    });
    let calls = [
        ("engine list", json!({})),
        ("engine info", json!({ "engine": url })),
        ("engine recommend", json!({ "task": "lung_nodules" })),
        ("engine select", json!({ "task": "lung_nodules" })),
    ];
    let mut found = Vec::new();
    for (c, p) in calls {
        let e = agent.run(c, &p);
        assert_eq!(e["ok"], true, "{c}: {e:#}");
        let mut clean = e.clone();
        clean["provenance"]["params"] = Value::Null;
        scan_text(&format!("envelope of {c}"), &clean.to_string(), &mut found);
    }
    assert!(found.is_empty(), "identifiers leaked through engine choice: {found:#?}");
}
