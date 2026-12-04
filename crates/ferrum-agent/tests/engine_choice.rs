//! Stage 35 contract tests: `engine recommend` / `engine select` over the
//! mock engine and operator catalog fixtures, and CLI = MCP parity.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use ferrum_agent::catalog::CatalogEntry;
use ferrum_agent::mcp::McpServer;
use ferrum_agent::{Agent, AgentConfig};
use ferrum_domain::{EngineError, EngineInfo, InteractiveSession, SegmentationEngine, Volume};
use ferrum_engines::{EngineServer, MockEngine};
use serde_json::{json, Value};

/// A mock engine whose `info` answers are tuned for the ranking gates.
struct Tuned {
    inner: MockEngine,
    research_only: bool,
    deterministic: bool,
    modalities: Vec<String>,
    name: Option<String>,
    peak: Option<u64>,
}

impl Tuned {
    fn plain() -> Self {
        Self {
            inner: MockEngine::default(),
            research_only: false,
            deterministic: true,
            modalities: Vec::new(),
            name: None,
            peak: None,
        }
    }
}

impl SegmentationEngine for Tuned {
    fn info(&self) -> Result<EngineInfo, EngineError> {
        let mut i = self.inner.info()?;
        i.research_only = self.research_only;
        i.capabilities.deterministic = self.deterministic;
        i.modalities = self.modalities.clone();
        i.expected_peak_mib = self.peak;
        if let Some(n) = &self.name {
            i.name = n.clone();
        }
        if self.research_only {
            i.license = "CC BY-NC-SA 4.0 (test)".into();
        }
        Ok(i)
    }
    fn open_session(&self, volume: &Volume, modality: &str) -> Result<Box<dyn InteractiveSession>, EngineError> {
        self.inner.open_session(volume, modality)
    }
}

fn serve(t: Tuned) -> EngineServer {
    EngineServer::start(Arc::new(t), "127.0.0.1:0", None).unwrap()
}

/// A catalog entry with the fields the ranking reads.
fn entry(
    url: &str,
    tags: &[&str],
    research: bool,
    det: bool,
    kinds: &[&str],
    peak: Option<u32>,
    secs: Option<f64>,
) -> CatalogEntry {
    CatalogEntry {
        url: url.trim_end_matches('/').to_owned(),
        task_tags: tags.iter().map(|s| (*s).to_owned()).collect(),
        labels_or_model: None,
        licence: if research { Some("CC BY-NC-SA 4.0 (test)".into()) } else { Some("MIT".into()) },
        research_only: research,
        deterministic: det,
        measured_peak_mib: peak,
        measured_seconds: secs,
        prompt_kinds: kinds.iter().map(|s| (*s).to_owned()).collect(),
        source: "measured".into(),
    }
}

fn configured(urls: Vec<String>, catalog: Vec<CatalogEntry>) -> Agent {
    Agent::new(AgentConfig { engines: urls, engine_catalog: catalog, is_default: false, ..AgentConfig::default() })
}

fn ok(agent: &Agent, command: &str, params: Value) -> Value {
    let e = agent.run(command, &params);
    assert_eq!(e["ok"], true, "{command}: {e:#}");
    e
}

fn code(agent: &Agent, command: &str, params: Value) -> String {
    let e = agent.run(command, &params);
    assert_eq!(e["ok"], false, "{command} should fail: {e:#}");
    e["error"]["code"].as_str().unwrap().to_owned()
}

fn ranked_urls(e: &Value) -> Vec<String> {
    e["data"]["ranked"].as_array().unwrap().iter().map(|r| r["engine"].as_str().unwrap().to_owned()).collect()
}

fn excluded_urls(e: &Value) -> Vec<String> {
    e["data"]["excluded"].as_array().unwrap().iter().map(|r| r["engine"].as_str().unwrap().to_owned()).collect()
}

// covers 35.1-b, 35.1-c
#[test]
fn catalog_enriches_list_and_info_and_unknown_task_is_bad_request() {
    let a = serve(Tuned::plain());
    let url = a.url();
    let agent =
        configured(vec![url.clone()], vec![entry(&url, &["lung_nodules"], false, true, &[], Some(6000), Some(40.0))]);
    let info = ok(&agent, "engine info", json!({ "engine": url }));
    assert_eq!(info["data"]["task_tags"], json!(["lung_nodules"]));
    assert_eq!(info["data"]["catalog"]["source"], "measured");
    assert_eq!(info["data"]["catalog"]["measured_peak_mib"], 6000);
    let list = ok(&agent, "engine list", json!({}));
    assert_eq!(list["data"]["engines"][0]["task_tags"], json!(["lung_nodules"]));
    // an unknown task lists the known ones
    let e = agent.run("engine recommend", &json!({ "task": "nope" }));
    assert_eq!(e["error"]["code"], "bad_request");
    assert!(e["error"]["hint"].as_str().unwrap().contains("lung_nodules"), "{e:#}");
}

// covers 35.1-b
#[test]
fn without_a_catalog_list_and_info_warn_and_recommend_cannot_rank() {
    let a = serve(Tuned::plain());
    let url = a.url();
    let agent = configured(vec![url.clone()], vec![]);
    for cmd in ["engine list", "engine info"] {
        let params = if cmd == "engine info" { json!({ "engine": url }) } else { json!({}) };
        let e = ok(&agent, cmd, params);
        assert!(
            e["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("no engine catalog")),
            "{cmd}: {e:#}"
        );
        // no catalog fields on the engine record (per command, so the check can fail)
        let record = if cmd == "engine list" { &e["data"]["engines"][0] } else { &e["data"] };
        assert!(record.get("task_tags").is_none(), "{cmd}: task_tags leaked without a catalog: {e:#}");
        assert!(record.get("catalog").is_none(), "{cmd}: catalog block leaked without a catalog: {e:#}");
    }
    // no catalog: every task is unknown
    assert_eq!(code(&agent, "engine recommend", json!({ "task": "lung_nodules" })), "bad_request");
}

// covers 35.2-a (licence gate), 35.2-c
#[test]
fn research_only_is_gated_unless_allowed() {
    let a = serve(Tuned::plain());
    let b = serve(Tuned { research_only: true, ..Tuned::plain() });
    let (ua, ub) = (a.url(), b.url());
    let catalog = vec![
        entry(&ua, &["lung_nodules"], false, true, &[], Some(6000), Some(40.0)),
        entry(&ub, &["lung_nodules"], true, true, &["point", "box"], Some(4000), Some(20.0)),
    ];
    let agent = configured(vec![ua.clone(), ub.clone()], catalog);
    // default: the research-only engine is excluded
    let e = ok(&agent, "engine recommend", json!({ "task": "lung_nodules" }));
    assert_eq!(ranked_urls(&e), [ua.as_str()]);
    assert_eq!(excluded_urls(&e), [ub.as_str()]);
    assert!(e["data"]["excluded"][0]["reason"].as_str().unwrap().contains("research use only"));
    // allowed: both rank; the research-only one wins on prompt fit + time
    let e = ok(&agent, "engine recommend", json!({ "task": "lung_nodules", "allow_research_only": true }));
    assert_eq!(ranked_urls(&e), [ub.clone(), ua.clone()]);
    // the operator can forbid research-only engines outright
    let strict = Agent::new(AgentConfig {
        engines: vec![ua.clone(), ub.clone()],
        engine_catalog: agent.config().engine_catalog.clone(),
        allow_research_only: false,
        is_default: false,
        ..AgentConfig::default()
    });
    let e = ok(&strict, "engine recommend", json!({ "task": "lung_nodules", "allow_research_only": true }));
    assert_eq!(ranked_urls(&e), [ua]);
    assert!(e["data"]["excluded"][0]["reason"].as_str().unwrap().contains("operator forbids"));
}

// covers 35.2-a (VRAM fit), 35.2-c
#[test]
fn vram_budget_excludes_a_too_big_engine() {
    let a = serve(Tuned::plain());
    let url = a.url();
    let agent =
        configured(vec![url.clone()], vec![entry(&url, &["lung_nodules"], false, true, &[], Some(6000), Some(40.0))]);
    let e = ok(&agent, "engine recommend", json!({ "task": "lung_nodules", "gpu_budget_mib": 5000 }));
    assert!(ranked_urls(&e).is_empty());
    assert_eq!(excluded_urls(&e), [url.as_str()]);
    assert!(e["data"]["excluded"][0]["reason"].as_str().unwrap().contains("exceeds the GPU budget"));
    assert!(e["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("no engine matches")));
    // a budget that fits keeps it
    let e = ok(&agent, "engine recommend", json!({ "task": "lung_nodules", "gpu_budget_mib": 6000 }));
    assert_eq!(ranked_urls(&e), [url]);
}

// covers 35.2-a (determinism), 35.2-c
#[test]
fn determinism_ranks_first() {
    let a = serve(Tuned::plain());
    let b = serve(Tuned { deterministic: false, ..Tuned::plain() });
    let (ua, ub) = (a.url(), b.url());
    let agent = configured(
        vec![ua.clone(), ub.clone()],
        vec![
            entry(&ua, &["t"], false, true, &[], None, Some(10.0)),
            entry(&ub, &["t"], false, false, &[], None, Some(10.0)),
        ],
    );
    let e = ok(&agent, "engine recommend", json!({ "task": "t" }));
    assert_eq!(ranked_urls(&e), [ua.clone(), ub.clone()]);
    assert!(e["data"]["ranked"][0]["score"].as_u64().unwrap() > e["data"]["ranked"][1]["score"].as_u64().unwrap());
    assert!(e["data"]["ranked"][1]["reasons"].to_string().contains("not deterministic"));
}

// covers 35.2-a (tie-break by name/url)
#[test]
fn equal_engines_tie_break_by_url() {
    let a = serve(Tuned::plain());
    let b = serve(Tuned::plain());
    let (ua, ub) = (a.url(), b.url());
    let agent = configured(
        vec![ua.clone(), ub.clone()],
        vec![
            entry(&ua, &["t"], false, true, &[], None, Some(10.0)),
            entry(&ub, &["t"], false, true, &[], None, Some(10.0)),
        ],
    );
    let e = ok(&agent, "engine recommend", json!({ "task": "t" }));
    let urls = ranked_urls(&e);
    let mut sorted = urls.clone();
    sorted.sort();
    assert_eq!(urls, sorted, "ascending URL tie-break");
}

// covers 35.2-a (modality compatibility)
#[test]
fn modality_gate_excludes_an_incompatible_engine() {
    let a = serve(Tuned { modalities: vec!["MR".into()], ..Tuned::plain() });
    let url = a.url();
    let agent = configured(vec![url.clone()], vec![entry(&url, &["t"], false, true, &[], None, None)]);
    let e = ok(&agent, "engine recommend", json!({ "task": "t", "modality": "CT" }));
    assert!(ranked_urls(&e).is_empty());
    assert!(e["data"]["excluded"][0]["reason"].as_str().unwrap().contains("modality CT not supported"));
    // a matching modality keeps it
    let e = ok(&agent, "engine recommend", json!({ "task": "t", "modality": "MR" }));
    assert_eq!(ranked_urls(&e), [url]);
}

// covers 35.2-b
#[test]
fn select_picks_the_top_or_prefer_and_reports_no_match() {
    let a = serve(Tuned::plain());
    let b = serve(Tuned::plain());
    let (ua, ub) = (a.url(), b.url());
    let agent = configured(
        vec![ua.clone(), ub.clone()],
        vec![
            entry(&ua, &["t"], false, true, &[], Some(6000), Some(10.0)),
            entry(&ub, &["t"], false, true, &[], Some(6000), Some(20.0)),
        ],
    );
    // top by measured time: a (10 s) before b (20 s)
    let e = ok(&agent, "engine select", json!({ "task": "t" }));
    assert_eq!(e["data"]["engine"], ua);
    assert_eq!(e["data"]["selected"], true);
    assert!(e["data"]["reasons"].as_array().unwrap().len() >= 4);
    assert!(e["data"]["usage"].as_str().unwrap().contains("engine parameter"));
    // prefer overrides the order
    let e = ok(&agent, "engine select", json!({ "task": "t", "prefer": ub }));
    assert_eq!(e["data"]["engine"], ub);
    assert_eq!(e["data"]["ranked"][0]["engine"], ub);
    // a prefer that matches nothing warns and keeps the ranking
    let e = ok(&agent, "engine select", json!({ "task": "t", "prefer": "http://127.0.0.1:1" }));
    assert_eq!(e["data"]["engine"], ua);
    assert!(e["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("did not match")));
    // nothing matches: not_found, not a crash
    assert_eq!(code(&agent, "engine select", json!({ "task": "t", "gpu_budget_mib": 1 })), "not_found");
}

// covers 35.2-b (research-only choice carries the warning)
#[test]
fn select_warns_when_the_choice_is_research_only() {
    let a = serve(Tuned { research_only: true, ..Tuned::plain() });
    let url = a.url();
    let agent = configured(vec![url.clone()], vec![entry(&url, &["t"], true, true, &[], None, None)]);
    let e = ok(&agent, "engine select", json!({ "task": "t", "allow_research_only": true }));
    assert_eq!(e["data"]["engine"], url);
    assert!(e["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("research use only")));
}

// covers 35.2-a (unreachable catalog engine), 35.2-b (select warns it is unreachable)
#[test]
fn an_unreachable_catalog_engine_is_considered_and_select_warns() {
    let url = "http://127.0.0.1:9".to_owned(); // nothing listens here
    let agent = configured(vec![url.clone()], vec![entry(&url, &["t"], false, true, &[], None, None)]);
    let e = ok(&agent, "engine recommend", json!({ "task": "t", "modality": "CT" }));
    assert_eq!(ranked_urls(&e), [url.as_str()]);
    assert_eq!(e["data"]["ranked"][0]["reachable"], false);
    assert!(e["data"]["ranked"][0]["reasons"].to_string().contains("modality CT not checked (engine unreachable)"));
    let s = ok(&agent, "engine select", json!({ "task": "t" }));
    assert_eq!(s["data"]["engine"], url);
    assert_eq!(s["data"]["reachable"], false);
    assert!(s["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("not reachable")));
}

// covers 35.2-a (the catalog-addition branch obeys the allow-list under the default config)
#[test]
fn default_config_considers_loopback_catalog_urls_only() {
    let loopback = "http://127.0.0.1:9".to_owned();
    let remote = "http://10.0.0.5:8765".to_owned();
    let agent = Agent::new(AgentConfig {
        engine_catalog: vec![
            entry(&loopback, &["t"], false, true, &[], None, None),
            entry(&remote, &["t"], false, true, &[], None, None),
        ],
        ..AgentConfig::default()
    });
    let e = ok(&agent, "engine recommend", json!({ "task": "t" }));
    let ranked = ranked_urls(&e);
    let excluded = excluded_urls(&e);
    assert!(ranked.contains(&loopback), "a loopback catalog engine is considered: {e:#}");
    assert!(
        !ranked.contains(&remote) && !excluded.contains(&remote),
        "a non-loopback catalog URL is not allow-listed: {e:#}"
    );
}

// covers 35.2-a (prefer matches by name, not only URL)
#[test]
fn prefer_matches_by_name_not_only_url() {
    let a = serve(Tuned { name: Some("Alpha".into()), ..Tuned::plain() });
    let b = serve(Tuned { name: Some("Beta".into()), ..Tuned::plain() });
    let (ua, ub) = (a.url(), b.url());
    let agent = configured(
        vec![ua.clone(), ub.clone()],
        vec![
            entry(&ua, &["t"], false, true, &[], None, Some(10.0)),
            entry(&ub, &["t"], false, true, &[], None, Some(20.0)),
        ],
    );
    // by measured time Alpha (10 s) would win; prefer the NAME Beta
    let e = ok(&agent, "engine recommend", json!({ "task": "t", "prefer": "Beta" }));
    assert_eq!(ranked_urls(&e), [ub.as_str(), ua.as_str()]);
    assert_eq!(e["data"]["ranked"][0]["preferred"], true);
    let s = ok(&agent, "engine select", json!({ "task": "t", "prefer": "Beta" }));
    assert_eq!(s["data"]["engine"], ub);
}

// covers 35.2-a (VRAM falls back to the engine's passport peak when the catalog has none)
#[test]
fn vram_falls_back_to_the_engine_passport_peak() {
    let a = serve(Tuned { peak: Some(7000), ..Tuned::plain() });
    let url = a.url();
    let agent = configured(vec![url.clone()], vec![entry(&url, &["t"], false, true, &[], None, None)]);
    let e = ok(&agent, "engine recommend", json!({ "task": "t", "gpu_budget_mib": 6000 }));
    assert!(ranked_urls(&e).is_empty());
    assert!(e["data"]["excluded"][0]["reason"].as_str().unwrap().contains("peak 7000 MiB exceeds the GPU budget 6000"));
    let e = ok(&agent, "engine recommend", json!({ "task": "t", "gpu_budget_mib": 7000 }));
    assert_eq!(ranked_urls(&e), [url.as_str()]);
}

// covers 35.2-a (a reachable engine with no catalog entry cannot be ranked)
#[test]
fn a_reachable_engine_without_a_catalog_entry_is_excluded() {
    let a = serve(Tuned::plain());
    let url = a.url();
    // the catalog covers the task, but for ANOTHER engine
    let agent = configured(vec![url.clone()], vec![entry("http://127.0.0.1:9", &["t"], false, true, &[], None, None)]);
    let e = ok(&agent, "engine recommend", json!({ "task": "t" }));
    assert!(ranked_urls(&e).is_empty());
    assert_eq!(excluded_urls(&e), [url.as_str()]);
    assert!(e["data"]["excluded"][0]["reason"].as_str().unwrap().contains("no catalog entry"));
}

// covers 35.2-a (modality matching is case-insensitive)
#[test]
fn modality_matching_is_case_insensitive() {
    let a = serve(Tuned { modalities: vec!["CT".into()], ..Tuned::plain() });
    let url = a.url();
    let agent = configured(vec![url.clone()], vec![entry(&url, &["t"], false, true, &[], None, None)]);
    let e = ok(&agent, "engine recommend", json!({ "task": "t", "modality": "ct" }));
    assert_eq!(ranked_urls(&e), [url.as_str()]);
    assert!(e["data"]["ranked"][0]["reasons"].to_string().contains("modality ct supported"));
}

// covers 35.2-c — CLI and MCP give identical JSON
#[test]
fn cli_and_mcp_give_identical_json() {
    let a = serve(Tuned::plain());
    let b = serve(Tuned { research_only: true, ..Tuned::plain() });
    let (ua, ub) = (a.url(), b.url());
    let config = AgentConfig {
        engines: vec![ua.clone(), ub.clone()],
        engine_catalog: vec![
            entry(&ua, &["lung_nodules"], false, true, &[], Some(6000), Some(40.0)),
            entry(&ub, &["lung_nodules"], true, true, &["point", "box"], Some(4000), Some(20.0)),
        ],
        is_default: false,
        ..AgentConfig::default()
    };
    let agent = Agent::new(config.clone());
    let mut server = McpServer::new(Agent::new(config));
    let calls = [
        ("engine recommend", json!({ "task": "lung_nodules" })),
        ("engine recommend", json!({ "task": "lung_nodules", "allow_research_only": true, "gpu_budget_mib": 8000 })),
        ("engine select", json!({ "task": "lung_nodules", "allow_research_only": true, "prefer": ub })),
        ("engine recommend", json!({ "task": "nope" })),
        ("engine select", json!({ "task": "lung_nodules", "gpu_budget_mib": 1 })),
    ];
    for (i, (command, params)) in calls.iter().enumerate() {
        let direct = agent.run(command, params);
        let msg = json!({ "jsonrpc": "2.0", "id": i, "method": "tools/call",
            "params": { "name": format!("ferrum_{}", command.replace(' ', "_")), "arguments": params } });
        let result = server.handle(&msg).unwrap()["result"].clone();
        let via_mcp = &result["structuredContent"];
        assert_eq!(comparable(&direct), comparable(via_mcp), "{command}");
        assert_eq!(result["isError"], direct["ok"] != true);
        let text: Value = serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(&text, via_mcp, "text and structured content agree");
    }
}

/// Data without what legitimately differs between runs: the provenance time
/// and the echoed params.
fn comparable(envelope: &Value) -> Value {
    let mut v = envelope.clone();
    if let Some(p) = v.get_mut("provenance") {
        p["time"] = Value::Null;
        p["params"] = Value::Null;
    }
    v
}
