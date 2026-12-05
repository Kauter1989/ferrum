//! `demo narrate` (Stage 36, 36.4-a): the agent's commentary for the demo
//! panel feed. Appends one step to the workspace's narration artifact
//! (`ferrum-narration/1`); the view host serves it at `/api/narration` and
//! the panel polls it. The text is agent-authored facts and reasoning — no
//! patient identifiers (the privacy scan covers it). A step is a proposal,
//! never a decision: nothing here confirms or rejects anything. The recorded
//! session and its replay are a later PR (36.4-c).

use serde_json::json;

use super::Ctx;
use crate::decisions::DecisionLock;
use crate::envelope::{AgentError, Output};
use crate::params::Params;

/// `demo narrate`: appends one narration step under the workspace lock (a
/// concurrent append cannot take the same id) and returns the stored step
/// with the number of steps kept. The actor is always `agent`: this is the
/// agent's own commentary.
pub fn narrate(ctx: &mut Ctx, p: &Params) -> Result<Output, AgentError> {
    let root = ctx.workspace_path(p)?;
    let study = ctx.study(p)?;
    let text = p.req_str("text")?;
    let phase = p.str("phase")?.unwrap_or("step");
    let view_target = match p.get("view_target") {
        Some(v) if v.is_object() => Some(v.clone()),
        Some(_) => return Err(AgentError::bad_request("view_target must be an object")),
        None => None,
    };
    let segment = match p.u64("segment")? {
        Some(n) => Some(u8::try_from(n).map_err(|_| AgentError::bad_request("segment must be a label in 1..=255"))?),
        None => None,
    };
    // Field bounds are the caller's fault, not an internal error: check them
    // before the append so an empty text is a bad_request naming the field.
    ferrum_io::narration::validate_fields(phase, text, "agent", view_target.as_ref(), segment)
        .map_err(AgentError::bad_request)?;

    let _lock = DecisionLock::take(&root)?;
    let (step, count) = study.workspace.append_narration(phase, text, "agent", view_target, segment)?;
    Ok(Output::new(json!({
        "format": ferrum_io::NARRATION_FORMAT,
        "step": ferrum_io::step_to_json(&step),
        "count": count,
    })))
}
