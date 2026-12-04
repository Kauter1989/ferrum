//! Operator-side engine capability catalog (`ferrum-engine-catalog/1`,
//! Stage 35). A JSON section of the operator configuration
//! (`network.engine_catalog`) that says which engine covers which task,
//! with its licence, determinism and measured GPU/time figures. It is
//! **operator-side only**: the `ferrum-engine/1` wire protocol is unchanged,
//! and no engine is asked for its task tags.
//!
//! The catalog is optional. Without it `engine list`/`engine info` behave as
//! before plus a "no catalog" warning, and `engine recommend` cannot rank
//! tasks (an unknown task is `bad_request`).
//!
//! ```toml
//! [network]
//! engines = ["http://127.0.0.1:8765"]
//! engine_catalog = [
//!   { url = "http://127.0.0.1:8765", task_tags = ["lung_nodules"],
//!     labels_or_model = "TotalSegmentator lung_nodules", licence = "MIT",
//!     research_only = false, deterministic = true,
//!     measured_peak_mib = 6000, measured_seconds = 42.0,
//!     prompt_kinds = [], source = "measured" },
//! ]
//! ```
//!
//! The value may also be a JSON string (the same array), so a site can keep
//! the catalog in a JSON file and paste it in. Unknown task tags are allowed
//! at load; `engine recommend` refuses a task no entry covers.

use serde_json::{json, Value};

use crate::envelope::{AgentError, ErrorCode};
use crate::schema::{engine_catalog_schema, validate};

/// Value of the catalog's `api` field (operator-side, not a wire protocol).
pub const CATALOG_API: &str = "ferrum-engine-catalog/1";

/// One engine's capability record in the operator catalog.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogEntry {
    /// Engine base URL (`ferrum-engine/1`), trailing slashes trimmed.
    pub url: String,
    /// Tasks this engine covers, e.g. `lung_nodules`, `organs`, `lesion_interactive`.
    pub task_tags: Vec<String>,
    /// Model or label set, e.g. `TotalSegmentator lung_nodules` (optional).
    pub labels_or_model: Option<String>,
    /// Licence notice shown to the user (optional).
    pub licence: Option<String>,
    /// Results are for research use only (e.g. non-commercial weights).
    pub research_only: bool,
    /// Replaying the same inputs gives identical results.
    pub deterministic: bool,
    /// Measured GPU peak of one call, in MiB (optional).
    pub measured_peak_mib: Option<u32>,
    /// Measured seconds of one call (optional).
    pub measured_seconds: Option<f64>,
    /// Interactive prompt kinds the engine takes (`point`, `box`, …).
    pub prompt_kinds: Vec<String>,
    /// Where the figures come from: `measured` (field benchmark) or `passport`
    /// (the engine's own declaration).
    pub source: String,
}

fn invalid(msg: impl Into<String>) -> AgentError {
    AgentError::new(ErrorCode::BadRequest, format!("operator configuration: engine_catalog: {}", msg.into()))
}

/// Converts a TOML value to JSON so the catalog can be schema-validated with
/// the same validator the command parameters use. A TOML table/array maps to
/// a JSON object/array; a datetime becomes its text.
fn to_json(v: &toml::Value) -> Value {
    match v {
        toml::Value::String(s) => json!(s),
        toml::Value::Integer(i) => json!(i),
        toml::Value::Float(f) => json!(f),
        toml::Value::Boolean(b) => json!(b),
        toml::Value::Datetime(d) => json!(d.to_string()),
        toml::Value::Array(a) => Value::Array(a.iter().map(to_json).collect()),
        toml::Value::Table(t) => Value::Object(t.iter().map(|(k, x)| (k.clone(), to_json(x))).collect()),
    }
}

/// A list of strings, or `None` when the value is not one.
fn strings(v: &Value) -> Option<Vec<String>> {
    v.as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
}

/// Reads one validated entry object.
fn entry(o: &Value, idx: usize) -> Result<CatalogEntry, AgentError> {
    let bad = |m: &str| invalid(format!("entry {idx}: {m}"));
    let url = o["url"]
        .as_str()
        .map(|s| s.trim_end_matches('/').to_owned())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad("url must be a non-empty URL"))?;
    let task_tags = strings(&o["task_tags"]).ok_or_else(|| bad("task_tags must be a list of strings"))?;
    let prompt_kinds = strings(&o["prompt_kinds"]).ok_or_else(|| bad("prompt_kinds must be a list of strings"))?;
    let research_only = o["research_only"].as_bool().ok_or_else(|| bad("research_only must be true or false"))?;
    let deterministic = o["deterministic"].as_bool().ok_or_else(|| bad("deterministic must be true or false"))?;
    let source = o["source"].as_str().map(str::to_owned).ok_or_else(|| bad("source must be measured or passport"))?;
    let measured_peak_mib = match o.get("measured_peak_mib").filter(|v| !v.is_null()) {
        Some(v) => Some(
            u32::try_from(v.as_u64().ok_or_else(|| bad("measured_peak_mib must be an integer"))?)
                .map_err(|_| invalid(format!("entry {idx}: measured_peak_mib is too large")))?,
        ),
        None => None,
    };
    Ok(CatalogEntry {
        url,
        task_tags,
        labels_or_model: o.get("labels_or_model").and_then(Value::as_str).map(str::to_owned),
        licence: o.get("licence").and_then(Value::as_str).map(str::to_owned),
        research_only,
        deterministic,
        measured_peak_mib,
        measured_seconds: o.get("measured_seconds").and_then(Value::as_f64),
        prompt_kinds,
        source,
    })
}

/// Parses and schema-validates the `network.engine_catalog` value: a TOML
/// array of tables (inline or `[[network.engine_catalog]]`) or a JSON string
/// holding the same array. An unknown task tag is not an error here.
pub fn parse(v: &toml::Value) -> Result<Vec<CatalogEntry>, AgentError> {
    let json = match v.as_str() {
        Some(text) => serde_json::from_str::<Value>(text).map_err(|e| invalid(format!("not valid JSON: {e}")))?,
        None => to_json(v),
    };
    validate(&engine_catalog_schema(), &json, "engine_catalog").map_err(invalid)?;
    let items = json.as_array().ok_or_else(|| invalid("must be a list of entries"))?;
    items.iter().enumerate().map(|(i, o)| entry(o, i)).collect()
}

/// One entry as JSON (the `catalog` block of `engine list`/`engine info` and
/// of a ranked recommendation).
pub fn entry_json(e: &CatalogEntry) -> Value {
    json!({
        "api": CATALOG_API,
        "url": e.url,
        "task_tags": e.task_tags,
        "labels_or_model": e.labels_or_model,
        "licence": e.licence,
        "research_only": e.research_only,
        "deterministic": e.deterministic,
        "measured_peak_mib": e.measured_peak_mib,
        "measured_seconds": e.measured_seconds,
        "prompt_kinds": e.prompt_kinds,
        "source": e.source,
    })
}

/// Every task tag the catalog covers, sorted and deduplicated (the known
/// tasks `engine recommend` accepts).
pub fn known_tasks(entries: &[CatalogEntry]) -> Vec<String> {
    let mut tags: Vec<String> = entries.iter().flat_map(|e| e.task_tags.iter().cloned()).collect();
    tags.sort();
    tags.dedup();
    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toml(text: &str) -> toml::Value {
        text.parse().unwrap()
    }

    #[test]
    fn parses_a_toml_array_and_a_json_string() {
        let array = toml(
            r#"[{ url = "http://127.0.0.1:8765/", task_tags = ["lung_nodules", "organs"],
                research_only = false, deterministic = true, prompt_kinds = [],
                source = "measured", measured_peak_mib = 6000, measured_seconds = 42.0 }]"#,
        );
        let entries = parse(&array).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].url, "http://127.0.0.1:8765", "trailing slash trimmed");
        assert_eq!(entries[0].task_tags, ["lung_nodules", "organs"]);
        assert_eq!(entries[0].measured_peak_mib, Some(6000));
        assert_eq!(known_tasks(&entries), ["lung_nodules", "organs"]);

        let json_text = r#"[{"url":"http://127.0.0.1:9","task_tags":["t"],"research_only":true,
            "deterministic":false,"prompt_kinds":["point"],"source":"passport"}]"#;
        let from_json = parse(&toml::Value::String(json_text.into())).unwrap();
        assert_eq!(from_json[0].url, "http://127.0.0.1:9");
        assert!(from_json[0].research_only && !from_json[0].deterministic);
        assert_eq!(from_json[0].measured_peak_mib, None);
    }

    #[test]
    fn rejects_mistyped_or_unknown_fields() {
        for bad in [
            // missing required field
            r#"[{ url = "http://x", task_tags = [], research_only = false, deterministic = true, source = "measured" }]"#,
            // unknown field
            r#"[{ url = "http://x", task_tags = [], research_only = false, deterministic = true, prompt_kinds = [], source = "measured", nope = 1 }]"#,
            // wrong source
            r#"[{ url = "http://x", task_tags = [], research_only = false, deterministic = true, prompt_kinds = [], source = "guess" }]"#,
            // research_only not a bool
            r#"[{ url = "http://x", task_tags = [], research_only = "yes", deterministic = true, prompt_kinds = [], source = "measured" }]"#,
        ] {
            assert_eq!(parse(&toml(bad)).unwrap_err().code, ErrorCode::BadRequest, "{bad}");
        }
        assert_eq!(parse(&toml::Value::String("not json".into())).unwrap_err().code, ErrorCode::BadRequest);
        // an unknown task tag is fine at load
        let ok = parse(&toml(
            r#"[{ url = "http://x", task_tags = ["anything_goes"], research_only = false, deterministic = true, prompt_kinds = [], source = "passport" }]"#,
        ))
        .unwrap();
        assert_eq!(ok[0].task_tags, ["anything_goes"]);
    }
}
