//! The workspace narration file (`ferrum-narration/1`, Stage 36, 36.4-a):
//! the agent's demo commentary as append-only steps. The append/read file
//! operations live on [`crate::workspace::Workspace`]; this module holds the
//! wire shape and its bounds so both are testable without I/O.
//!
//! A step is agent-authored facts and reasoning — never patient identifiers
//! (the privacy scan covers the text). It is a proposal, not a decision:
//! nothing here confirms or rejects anything.

use ferrum_domain::Timestamp;
use serde_json::{json, Value};

/// The narration wire format tag.
pub const NARRATION_FORMAT: &str = "ferrum-narration/1";

/// How many steps the workspace keeps (oldest evicted first, as the view
/// event ring does). Ids stay monotonic across evictions.
pub const MAX_NARRATION_STEPS: usize = 1024;

/// Largest serialised step (the JSON line, without its newline), in bytes.
/// Bounds the *wire* size, not just the character count: a control character
/// serialises as `\u00XX` (6 bytes) and a multi-byte character as up to 4, so
/// 4096 characters of text can reach ~24 KiB escaped. The caps are mutually
/// consistent: `MAX_NARRATION_STEPS × (MAX_STEP_BYTES + 1)` stays below
/// [`MAX_NARRATION_BYTES`], so a bounded append can never grow the file past
/// its own read cap (which would brick every later append and the feed).
pub const MAX_STEP_BYTES: usize = 32 * 1024;

/// Largest narration file read, in bytes: above the worst-case bounded file
/// (1024 steps of at most [`MAX_STEP_BYTES`] each, ~32 MiB) with headroom.
pub const MAX_NARRATION_BYTES: u64 = 48 << 20;

/// Longest text of one step, in characters: commentary, not a document.
pub const MAX_TEXT_CHARS: usize = 4096;

/// Longest phase or actor name, in characters.
pub const MAX_NAME_CHARS: usize = 64;

/// Longest serialised `view_target`, in bytes.
pub const MAX_VIEW_TARGET_BYTES: usize = 4096;

/// One narration step of a demo session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NarrationStep {
    /// Monotonic id, 1-based; assigned by the workspace on append.
    pub id: u64,
    /// The demo phase (`select`, `detect`, `refine`, `measure`, `report`, …).
    pub phase: String,
    /// The commentary: agent-authored facts and reasoning, no identifiers.
    pub text: String,
    /// When the step was appended (RFC 3339 on the wire).
    pub ts: Timestamp,
    /// Who narrated (`agent` for the agent command).
    pub actor: String,
    /// What the step refers to in the view (a free JSON object), if anything.
    pub view_target: Option<Value>,
    /// The segment label the step refers to, if any.
    pub segment: Option<u8>,
}

/// Serialises a step to its `ferrum-narration/1` JSON object. The optional
/// fields are omitted when absent.
pub fn step_to_json(step: &NarrationStep) -> Value {
    let mut obj = json!({
        "id": step.id,
        "phase": step.phase,
        "text": step.text,
        "ts": step.ts.to_rfc3339(),
        "actor": step.actor,
    });
    if let Some(target) = &step.view_target {
        obj["view_target"] = target.clone();
    }
    if let Some(label) = step.segment {
        obj["segment"] = json!(label);
    }
    obj
}

/// Parses a step from its JSON object; the error names the bad field. The
/// serialised line is bounded by [`MAX_STEP_BYTES`] (escaped control
/// characters and multi-byte text grow past the character counts).
pub fn step_from_json(v: &Value) -> Result<NarrationStep, String> {
    if v.to_string().len() > MAX_STEP_BYTES {
        return Err(format!("step: at most {MAX_STEP_BYTES} serialised bytes"));
    }
    let id = v["id"].as_u64().ok_or("id: a non-negative integer")?;
    let phase = v["phase"].as_str().ok_or("phase: a string")?;
    let text = v["text"].as_str().ok_or("text: a string")?;
    let ts = Timestamp::parse_rfc3339(v["ts"].as_str().ok_or("ts: an RFC 3339 time")?).ok_or("ts: an RFC 3339 time")?;
    let actor = v["actor"].as_str().ok_or("actor: a string")?;
    let view_target = match v.get("view_target") {
        None | Some(Value::Null) => None,
        Some(target) => Some(target.clone()),
    };
    let segment = match v.get("segment") {
        None | Some(Value::Null) => None,
        Some(label) => {
            let n = label.as_u64().ok_or("segment: a label in 1..=255")?;
            Some(u8::try_from(n).map_err(|_| "segment: a label in 1..=255")?)
        }
    };
    validate_fields(phase, text, actor, view_target.as_ref(), segment)?;
    Ok(NarrationStep {
        id,
        phase: phase.to_owned(),
        text: text.to_owned(),
        ts,
        actor: actor.to_owned(),
        view_target,
        segment,
    })
}

/// Checks the fields a writer supplies; the error names the field. The text
/// is agent-authored commentary: non-empty and bounded, like every other
/// field, so a crafted file cannot flood a reader.
pub fn validate_fields(
    phase: &str,
    text: &str,
    actor: &str,
    view_target: Option<&Value>,
    segment: Option<u8>,
) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("text: non-empty commentary".into());
    }
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(format!("text: at most {MAX_TEXT_CHARS} characters"));
    }
    if phase.trim().is_empty() || phase.chars().count() > MAX_NAME_CHARS {
        return Err(format!("phase: a non-empty name of at most {MAX_NAME_CHARS} characters"));
    }
    if actor.trim().is_empty() || actor.chars().count() > MAX_NAME_CHARS {
        return Err(format!("actor: a non-empty name of at most {MAX_NAME_CHARS} characters"));
    }
    if let Some(target) = view_target {
        if !target.is_object() {
            return Err("view_target: an object".into());
        }
        if target.to_string().len() > MAX_VIEW_TARGET_BYTES {
            return Err(format!("view_target: at most {MAX_VIEW_TARGET_BYTES} bytes"));
        }
    }
    if segment == Some(0) {
        return Err("segment: a label in 1..=255 (0 is the background)".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step() -> NarrationStep {
        NarrationStep {
            id: 7,
            phase: "detect".into(),
            text: "a 4 mm focus in the right upper lobe".into(),
            ts: Timestamp(1_800_000_000),
            actor: "agent".into(),
            view_target: Some(json!({ "plane": "axial", "slice_index": 12 })),
            segment: Some(3),
        }
    }

    // covers 36.4-a
    #[test]
    fn a_full_step_round_trips() {
        let s = step();
        let json = step_to_json(&s);
        assert_eq!(step_from_json(&json).unwrap(), s);
        assert_eq!(json["ts"], s.ts.to_rfc3339());
    }

    // covers 36.4-a
    #[test]
    fn optional_fields_are_omitted_and_default_to_none() {
        let mut s = step();
        s.view_target = None;
        s.segment = None;
        let json = step_to_json(&s);
        assert!(json.get("view_target").is_none() && json.get("segment").is_none());
        let back = step_from_json(&json).unwrap();
        assert_eq!(back, s);
        // an explicit null is absent too
        let mut with_nulls = json.clone();
        with_nulls["view_target"] = Value::Null;
        with_nulls["segment"] = Value::Null;
        assert_eq!(step_from_json(&with_nulls).unwrap(), s);
    }

    // covers 36.4-a — crafted values are refused, naming the field
    #[test]
    fn bad_fields_are_refused() {
        let base = step_to_json(&step());
        let bad = |key: &str, value: Value| {
            let mut v = base.clone();
            v[key] = value;
            step_from_json(&v).unwrap_err()
        };
        assert!(bad("id", json!(-1)).contains("id"));
        assert!(bad("phase", json!("")).contains("phase"));
        assert!(bad("text", json!("   ")).contains("text"));
        assert!(bad("text", json!("x".repeat(MAX_TEXT_CHARS + 1))).contains("text"));
        assert!(bad("ts", json!("yesterday")).contains("ts"));
        assert!(bad("actor", json!("")).contains("actor"));
        assert!(bad("view_target", json!([1, 2])).contains("view_target"));
        assert!(bad("view_target", json!({ "x": "y".repeat(MAX_VIEW_TARGET_BYTES) })).contains("view_target"));
        assert!(bad("segment", json!(0)).contains("segment"));
        assert!(bad("segment", json!(256)).contains("segment"));
        assert!(bad("segment", json!("three")).contains("segment"));
        assert!(step_from_json(&json!({})).is_err());
    }

    // covers 36.4-a — the caps are mutually consistent: a bounded file of
    // max-size steps always stays below the read cap, so an append can never
    // grow the file past what read_narration accepts (no brick).
    #[test]
    fn the_caps_are_mutually_consistent() {
        let worst_file = (MAX_NARRATION_STEPS as u64) * (MAX_STEP_BYTES as u64 + 1);
        assert!(worst_file < MAX_NARRATION_BYTES, "worst bounded file {worst_file} vs read cap {MAX_NARRATION_BYTES}");
    }

    // covers 36.4-a — a worst-case step (control characters escape to 6
    // bytes each, plus a max view_target) is accepted and stays bounded.
    #[test]
    fn a_worst_case_step_stays_within_the_byte_cap() {
        let s = NarrationStep {
            id: u64::MAX,
            phase: "\u{1}".repeat(MAX_NAME_CHARS),
            text: "\u{1}".repeat(MAX_TEXT_CHARS),
            ts: Timestamp(1_800_000_000),
            actor: "\u{1}".repeat(MAX_NAME_CHARS),
            view_target: Some(json!({ "x": "y".repeat(MAX_VIEW_TARGET_BYTES - 8) })),
            segment: Some(255),
        };
        let line = step_to_json(&s).to_string();
        assert!(line.len() <= MAX_STEP_BYTES, "worst case {} bytes vs cap {MAX_STEP_BYTES}", line.len());
        assert_eq!(step_from_json(&serde_json::from_str::<Value>(&line).unwrap()).unwrap(), s);
        // one byte past the cap is refused, naming the bound
        let mut big = step_to_json(&s);
        big["extra"] = json!("z".repeat(MAX_STEP_BYTES));
        assert!(step_from_json(&big).unwrap_err().contains("serialised bytes"));
    }
}
