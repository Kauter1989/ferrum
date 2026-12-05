//! `metrics table`: every selected segment × the features of one profile in
//! a single table (Stage 39, criterion 39.1-a). The numbers are the same
//! per-segment computation `segment metrics` runs (`ferrum-radiomics`); this
//! command only aggregates them, so each measure keeps one implementation.
//! The table carries facts — values, units, provenance and warnings — and no
//! category, stage or diagnosis (clinical interpretation is a separate
//! harness skill, Stage 39.3, outside FERRUM).

use ferrum_radiomics::{MetricsError, Profile};
use serde_json::{json, Map, Value};

use super::masks::segment_label;
use super::Ctx;
use crate::envelope::{AgentError, Output};
use crate::params::Params;
use crate::study::Study;

/// Formats of `metrics table`.
const FORMATS: [&str; 2] = ["json", "csv"];

/// The profile error as the agent sees it (an unknown profile lists the known).
fn profile_error(e: MetricsError) -> AgentError {
    match &e {
        MetricsError::UnknownProfile { known, .. } => {
            AgentError::bad_request(e.to_string()).hint(format!("profile is one of: {}", known.join(", ")))
        }
        other => AgentError::bad_request(other.to_string()),
    }
}

/// The labels to tabulate: `segments` when given (each must name a segment),
/// else every segment of the workspace, in segment order. Duplicates collapse.
fn selected_labels(study: &Study, p: &Params) -> Result<Vec<u8>, AgentError> {
    let Some(list) = p.list("segments")?.filter(|l| !l.is_empty()) else {
        return Ok(study.segments.segments().iter().map(|s| s.label).collect());
    };
    let mut out: Vec<u8> = Vec::new();
    for v in list {
        // reuse the single-segment label check: an unknown label is not_found
        let mut one = Map::new();
        one.insert("segment".into(), v.clone());
        let label = segment_label(study, &Params::new(&Value::Object(one))?, "segment")?;
        if !out.contains(&label) {
            out.push(label);
        }
    }
    Ok(out)
}

/// One row of the table: the segment's identity, provenance, features and
/// warnings, taken from the same `segment metrics` envelope.
fn row(out: &Output) -> Value {
    let seg = &out.data["segment"];
    json!({
        "segment": seg["label"],
        "name": seg["name"],
        "provenance": { "author": seg["provenance"]["author"], "status": seg["provenance"]["status"] },
        "features": out.data["features"],
        "warnings": out.warnings,
    })
}

/// The aggregate table as JSON: `{profile, params, unit, rows, columns}`.
/// Shared by `metrics table` and `export report` so the report embeds exactly
/// this table. `columns` are the profile's feature ids in result order.
pub(super) fn build(ctx: &mut Ctx, p: &Params) -> Result<Value, AgentError> {
    let profile_name = p.str("profile")?.unwrap_or("clinical");
    let profile = Profile::by_name(profile_name).map_err(profile_error)?;
    let workspace = p.req_str("workspace")?.to_owned();
    // select the segments and read the fallback unit before the per-segment
    // calls, so the study borrow does not overlap them
    let (labels, fallback_unit) = {
        let study = ctx.study(p)?;
        (selected_labels(study, p)?, study.value_unit().to_owned())
    };
    let columns: Vec<Value> = profile.features.iter().map(|id| json!(id)).collect();
    let mut rows = Vec::new();
    let mut meta: Option<(Value, Value)> = None;
    for label in labels {
        let sp = json!({ "workspace": workspace, "segment": label, "profile": profile_name });
        let out = super::metrics::metrics(ctx, &Params::new(&sp)?)?;
        if meta.is_none() {
            meta = Some((out.data["params"].clone(), out.data["unit"].clone()));
        }
        rows.push(row(&out));
    }
    let (params, unit) = meta.unwrap_or_else(|| (json!({ "preprocessing": "none" }), json!(fallback_unit)));
    Ok(json!({
        "profile": { "name": profile.name, "version": profile.version },
        "params": params,
        "unit": unit,
        "rows": rows,
        "columns": columns,
    }))
}

/// A CSV cell: quoted when it holds a comma, quote or line break (RFC 4180).
fn csv_cell(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

/// The column header of a feature: its id, with the unit in parentheses when
/// it has one (the unit is the same for every segment of the study).
pub(super) fn column_header(id: &str, rows: &[Value]) -> String {
    let unit = rows.first().and_then(|r| r["features"][id]["unit"].as_str()).unwrap_or("");
    if unit.is_empty() {
        id.to_owned()
    } else {
        format!("{id} ({unit})")
    }
}

/// The table as CSV: `segment,name,status,<feature ids…>` header (units in the
/// header), one row per segment; an undefined value is an empty cell.
fn to_csv(table: &Value) -> String {
    let empty = Vec::new();
    let columns = table["columns"].as_array().unwrap_or(&empty);
    let rows = table["rows"].as_array().unwrap_or(&empty);
    let mut header = vec!["segment".to_owned(), "name".to_owned(), "status".to_owned()];
    for id in columns {
        header.push(column_header(id.as_str().unwrap_or(""), rows));
    }
    let mut out = header.iter().map(|h| csv_cell(h)).collect::<Vec<_>>().join(",");
    out.push('\n');
    for r in rows {
        let mut cells = vec![
            csv_cell(&r["segment"].to_string()),
            csv_cell(r["name"].as_str().unwrap_or("")),
            csv_cell(r["provenance"]["status"].as_str().unwrap_or("")),
        ];
        for id in columns {
            let v = &r["features"][id.as_str().unwrap_or("")]["value"];
            cells.push(if v.is_null() { String::new() } else { csv_cell(&v.to_string()) });
        }
        out.push_str(&cells.join(","));
        out.push('\n');
    }
    out
}

/// `metrics table`: every selected segment × the profile's features, as JSON
/// (default) or CSV. Unknown segment → `not_found`; unknown profile →
/// `bad_request` listing the known ones. CLI and MCP give identical JSON.
pub fn table(ctx: &mut Ctx, p: &Params) -> Result<Output, AgentError> {
    let format = p.str("format")?.unwrap_or("json");
    if !FORMATS.contains(&format) {
        return Err(AgentError::bad_request(format!("format: one of {FORMATS:?}")));
    }
    let data = build(ctx, p)?;
    if format == "csv" {
        let csv = to_csv(&data);
        let mut out = data;
        if let Some(m) = out.as_object_mut() {
            m.remove("rows");
            m.insert("format".into(), json!("csv"));
            m.insert("csv".into(), json!(csv));
        }
        return Ok(Output::new(out));
    }
    Ok(Output::new(data))
}
