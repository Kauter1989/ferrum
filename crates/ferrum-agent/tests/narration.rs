//! Contract tests of `demo narrate` (Stage 36, 36.4-a): the narration
//! artifact round trip through the command, monotonic ids, refused bad
//! fields, CLI = MCP, and that no step creates a decision.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

use ferrum_agent::{Agent, AgentConfig};
use ferrum_domain::{Dims3, Volume};
use glam::Vec3;
use serde_json::{json, Value};

fn phantom() -> Volume {
    let dims = Dims3::new(16, 16, 8);
    let values = vec![100.0f32; dims.voxel_count()];
    Volume::from_physical(dims, Vec3::ONE, &values).unwrap()
}

struct Fixture {
    _dir: tempfile::TempDir,
    data: PathBuf,
    ws: String,
    agent: Agent,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    ferrum_io::write_nifti(&phantom(), &data.join("phantom.nii.gz")).unwrap();
    let ws = dir.path().join("ws/ct1").to_string_lossy().into_owned();
    Fixture { _dir: dir, data, ws, agent: Agent::new(AgentConfig::default()) }
}

impl Fixture {
    fn run(&self, command: &str, mut params: Value) -> Value {
        if params.get("workspace").is_none() {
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
        self.ok("study open", json!({ "path": self.data.join("phantom.nii.gz") }));
    }
}

// covers 36.4-a
#[test]
fn narration_appends_monotonic_steps_and_reads_them_back() {
    let f = fixture();
    f.open();
    let k = 4;
    for i in 0..k {
        let data = f.ok("demo narrate", json!({ "text": format!("commentary {i}") }));
        assert_eq!(data["format"], "ferrum-narration/1");
        assert_eq!(data["step"]["id"], i + 1, "ids are monotonic from 1");
        assert_eq!(data["step"]["phase"], "step", "the default phase");
        assert_eq!(data["step"]["actor"], "agent");
        assert_eq!(data["step"]["text"], format!("commentary {i}"));
        assert!(data["step"]["ts"].as_str().unwrap().contains('T'), "an RFC 3339 time");
        assert_eq!(data["count"], i + 1);
    }
    // the optional fields travel with the step
    let data = f.ok(
        "demo narrate",
        json!({ "text": "the focus measures 4 mm", "phase": "measure", "view_target": { "plane": "axial", "slice_index": 3 }, "segment": 2 }),
    );
    assert_eq!(data["step"]["id"], k + 1);
    assert_eq!(data["step"]["phase"], "measure");
    assert_eq!(data["step"]["view_target"], json!({ "plane": "axial", "slice_index": 3 }));
    assert_eq!(data["step"]["segment"], 2);
    assert_eq!(data["count"], k + 1);

    // the artifact holds the same steps, oldest first
    let ws = ferrum_io::Workspace::open(std::path::Path::new(&f.ws)).unwrap();
    let steps = ws.read_narration().unwrap();
    assert_eq!(steps.len(), k + 1);
    let ids: Vec<u64> = steps.iter().map(|s| s.id).collect();
    assert_eq!(ids, vec![1, 2, 3, 4, 5]);
    assert_eq!(steps[4].segment, Some(2));
    assert_eq!(steps[4].view_target, Some(json!({ "plane": "axial", "slice_index": 3 })));
}

// covers 36.4-a — an empty text and bad fields are bad_request, nothing appended
#[test]
fn empty_text_and_bad_fields_are_refused() {
    let f = fixture();
    f.open();
    assert_eq!(f.err("demo narrate", json!({ "text": "" })), "bad_request");
    assert_eq!(f.err("demo narrate", json!({ "text": "   " })), "bad_request");
    assert_eq!(f.err("demo narrate", json!({})), "bad_request");
    assert_eq!(f.err("demo narrate", json!({ "text": "x", "segment": 0 })), "bad_request");
    assert_eq!(f.err("demo narrate", json!({ "text": "x", "segment": 256 })), "bad_request");
    assert_eq!(f.err("demo narrate", json!({ "text": "x", "view_target": [1, 2] })), "bad_request");
    assert_eq!(f.err("demo narrate", json!({ "text": "x", "phase": "" })), "bad_request");
    assert_eq!(f.err("demo narrate", json!({ "text": "x", "bogus": 1 })), "bad_request");
    let ws = ferrum_io::Workspace::open(std::path::Path::new(&f.ws)).unwrap();
    assert!(ws.read_narration().unwrap().is_empty(), "a refused call appends nothing");
}

// covers 36.4-b — a step is a proposal, never a decision
#[test]
fn narration_creates_no_decision() {
    let f = fixture();
    f.open();
    f.ok("segment threshold", json!({ "seed": { "voxel": [8, 8, 4] }, "min": 50, "max": 150, "name": "Focus" }));
    let before = f.ok("review list", json!({}));
    f.ok("demo narrate", json!({ "text": "the focus is proposed for review", "phase": "report", "segment": 1 }));
    let after = f.ok("review list", json!({}));
    assert_eq!(before, after, "demo narrate must not confirm or reject anything");
    let seg = &f.ok("segment list", json!({}))["segments"][0]["provenance"];
    assert_eq!(seg["status"], "proposed");
}

// covers 36.4-a — CLI = MCP: the same call gives the same JSON. Each side
// appends into its own workspace of the same series, so both answer step 1;
// only the timestamp is each call's own and is normalised before comparing.
#[test]
fn cli_and_mcp_give_identical_json() {
    let f = fixture();
    f.open();
    let cli = f.ok("demo narrate", json!({ "text": "selecting the lung window", "phase": "select" }));

    let ws2 = f._dir.path().join("ws/ct2").to_string_lossy().into_owned();
    let mut mcp = ferrum_agent::mcp::McpServer::new(Agent::new(AgentConfig::default()));
    mcp.handle(&json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "ferrum_study_open", "arguments": { "workspace": ws2, "path": f.data.join("phantom.nii.gz") } }
    }));
    let resp = mcp
        .handle(&json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": { "name": "ferrum_demo_narrate", "arguments": { "workspace": ws2, "text": "selecting the lung window", "phase": "select" } }
        }))
        .unwrap();
    let mcp_data = &resp["result"]["structuredContent"]["data"];
    let mut cli_clean = cli.clone();
    let mut mcp_clean = mcp_data.clone();
    cli_clean["step"]["ts"] = Value::Null;
    mcp_clean["step"]["ts"] = Value::Null;
    assert_eq!(cli_clean, mcp_clean, "CLI and MCP must give identical JSON");
}
