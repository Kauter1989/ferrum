//! `engine recommend` and `engine select` (Stage 35): a deterministic,
//! explainable choice over the operator's engine capability catalog
//! (`ferrum-engine-catalog/1`). No LLM and no inference run here — the
//! ranking is a pure function of the catalog, the engines' `info` answers
//! and the caller's constraints, and every criterion contributes a
//! human-readable reason.
//!
//! Gates (an engine that fails one is excluded, with its reason): the engine
//! covers the task (`task_tags`), supports the modality when a reachable
//! engine reports one, fits the GPU budget (measured peak ≤ budget), and is
//! not research-only unless `allow_research_only` (and the operator allows
//! it). Survivors are ranked by determinism, then interactive prompt-kind
//! fit, then measured seconds ascending, tie-break by URL; `prefer` places a
//! matching engine first. `engine select` picks the top and returns it as a
//! proposal the caller passes as `engine` (an explicit `engine` still wins).

use ferrum_domain::SegmentationEngine;
use serde_json::{json, Value};

use super::engine::{check_allowed, engine};
use super::Ctx;
use crate::catalog::{entry_json, known_tasks, CatalogEntry};
use crate::config::AgentConfig;
use crate::envelope::{AgentError, Output};
use crate::params::Params;

/// The caller's task and constraints, shared by recommend and select.
struct Choice {
    task: String,
    modality: Option<String>,
    gpu_budget_mib: Option<u64>,
    allow_research_only: bool,
    prefer: Option<String>,
}

impl Choice {
    fn read(p: &Params) -> Result<Self, AgentError> {
        Ok(Self {
            task: p.req_str("task")?.to_owned(),
            modality: p.str("modality")?.map(str::to_owned),
            gpu_budget_mib: p.u64("gpu_budget_mib")?,
            allow_research_only: p.bool("allow_research_only")?.unwrap_or(false),
            prefer: p.str("prefer")?.map(|s| s.trim_end_matches('/').to_owned()),
        })
    }
}

/// A ranked engine: its score, the reasons, and the catalog record.
struct Ranked {
    engine: String,
    name: Option<String>,
    reachable: bool,
    research_only: bool,
    score: u32,
    reasons: Vec<String>,
    seconds: Option<f64>,
    preferred: bool,
    entry: CatalogEntry,
}

/// An engine left out of the ranking, with the reason.
struct Excluded {
    engine: String,
    reason: String,
}

/// The outcome of ranking: survivors, exclusions and notes.
struct Ranking {
    ranked: Vec<Ranked>,
    excluded: Vec<Excluded>,
    known: Vec<String>,
    warnings: Vec<String>,
}

/// The engines a recommendation may consider: the allow-listed ones (or
/// `FERRUM_ENGINE_URL`), plus catalog entries that pass the allow-list check
/// (so a loopback catalog engine is considered under the default config).
fn candidate_urls(config: &AgentConfig) -> Vec<String> {
    let mut urls = config.engines.clone();
    if urls.is_empty() {
        if let Ok(u) = std::env::var("FERRUM_ENGINE_URL") {
            let u = u.trim_end_matches('/').to_owned();
            // The env fallback obeys the same allow-list as `engine_url`: under
            // the default config only loopback is allowed (docs/agent-cli.md).
            if check_allowed(config, &u).is_ok() {
                urls.push(u);
            }
        }
    }
    for e in &config.engine_catalog {
        if !urls.iter().any(|u| u == &e.url) && check_allowed(config, &e.url).is_ok() {
            urls.push(e.url.clone());
        }
    }
    urls
}

/// Task gate: the catalog entry must cover the task.
fn task_gate(cat: &CatalogEntry, task: &str, reasons: &mut Vec<String>) -> Option<String> {
    if cat.task_tags.iter().any(|t| t == task) {
        reasons.push(format!("covers task {task} (task_tags: {})", cat.task_tags.join(", ")));
        None
    } else {
        Some(format!("task_tags [{}] do not cover {task}", cat.task_tags.join(", ")))
    }
}

/// Modality gate: a reachable engine that reports modalities must include it.
fn modality_gate(
    live: Option<&ferrum_domain::EngineInfo>,
    modality: Option<&str>,
    reasons: &mut Vec<String>,
) -> Option<String> {
    let m = modality?;
    match live {
        Some(i) if !i.modalities.is_empty() && !i.modalities.iter().any(|x| x.eq_ignore_ascii_case(m)) => {
            Some(format!("modality {m} not supported (engine reports {})", i.modalities.join(", ")))
        }
        Some(i) if i.modalities.is_empty() => {
            reasons.push(format!("modality {m} not reported by the engine; not checked"));
            None
        }
        Some(_) => {
            reasons.push(format!("modality {m} supported"));
            None
        }
        None => {
            reasons.push(format!("modality {m} not checked (engine unreachable)"));
            None
        }
    }
}

/// Licence gate: research-only engines need both the caller's and the
/// operator's permission.
fn licence_gate(
    config: &AgentConfig,
    cat: &CatalogEntry,
    live: Option<&ferrum_domain::EngineInfo>,
    allow: bool,
    reasons: &mut Vec<String>,
) -> Option<String> {
    let research = cat.research_only || live.is_some_and(|i| i.research_only);
    let licence = cat.licence.clone().or_else(|| live.map(|i| i.license.clone())).unwrap_or_default();
    let licence = if licence.is_empty() { "licence not stated".to_owned() } else { licence };
    if !research {
        reasons.push(format!("licence: {licence}"));
        return None;
    }
    if !config.allow_research_only {
        return Some(
            "research use only; the operator forbids research-only engines (limits.allow_research_only)".into(),
        );
    }
    if !allow {
        return Some(format!("research use only ({licence}); pass allow_research_only to include it"));
    }
    reasons.push(format!("research use only ({licence}), allowed by allow_research_only"));
    None
}

/// VRAM gate: a known measured peak must fit a known budget.
fn vram_gate(
    cat: &CatalogEntry,
    live: Option<&ferrum_domain::EngineInfo>,
    budget: Option<u64>,
    reasons: &mut Vec<String>,
) -> Option<String> {
    let peak = cat.measured_peak_mib.map(u64::from).or_else(|| live.and_then(|i| i.expected_peak_mib));
    match (budget, peak) {
        (Some(b), Some(p)) if p > b => Some(format!("peak {p} MiB exceeds the GPU budget {b} MiB")),
        (Some(b), Some(p)) => {
            reasons.push(format!("peak {p} MiB fits the GPU budget {b} MiB"));
            None
        }
        _ => {
            reasons.push("VRAM fit not assessed (no measured peak or no gpu_budget_mib)".into());
            None
        }
    }
}

/// The ranking criteria of a survivor: determinism (+4), interactive
/// prompt-kind fit (+2), on top of the task match (+8). Measured seconds are
/// a sort key, not a score. Returns the score.
fn score_criteria(cat: &CatalogEntry, live: Option<&ferrum_domain::EngineInfo>, reasons: &mut Vec<String>) -> u32 {
    let mut score = 8; // the task match every survivor passed
    let det = cat.deterministic && live.is_none_or(|i| i.capabilities.deterministic);
    if det {
        score += 4;
        reasons.push("deterministic: identical results on replay".into());
    } else {
        reasons.push("not deterministic: results may differ on replay".into());
    }
    let kinds = &cat.prompt_kinds;
    let fit = kinds.iter().any(|k| k == "point") && kinds.iter().any(|k| k == "box");
    if fit {
        score += 2;
    }
    let shown = if kinds.is_empty() { "none (automatic)".to_owned() } else { kinds.join(", ") };
    reasons.push(format!("prompt kinds: {shown}{}", if fit { " (interactive fit)" } else { "" }));
    match cat.measured_seconds {
        Some(s) => reasons.push(format!("measured {s} s per call (source: {})", cat.source)),
        None => reasons.push(format!("no measured time (source: {})", cat.source)),
    }
    score
}

/// Evaluates one candidate into a ranked engine, an exclusion, or a skip
/// (unreachable and not in the catalog).
fn evaluate(
    url: &str,
    config: &AgentConfig,
    choice: &Choice,
    live: Option<&ferrum_domain::EngineInfo>,
    cat: Option<&CatalogEntry>,
) -> Option<Result<Ranked, Excluded>> {
    let Some(cat) = cat else {
        return if live.is_some() {
            Some(Err(Excluded { engine: url.to_owned(), reason: "no catalog entry: task coverage unknown".into() }))
        } else {
            None // unreachable and uncatalogued: not a candidate
        };
    };
    let mut reasons = Vec::new();
    let gate = |r: Option<String>| -> Option<Result<Ranked, Excluded>> {
        r.map(|reason| Err(Excluded { engine: url.to_owned(), reason }))
    };
    if let Some(e) = gate(task_gate(cat, &choice.task, &mut reasons)) {
        return Some(e);
    }
    if let Some(e) = gate(modality_gate(live, choice.modality.as_deref(), &mut reasons)) {
        return Some(e);
    }
    if let Some(e) = gate(licence_gate(config, cat, live, choice.allow_research_only, &mut reasons)) {
        return Some(e);
    }
    if let Some(e) = gate(vram_gate(cat, live, choice.gpu_budget_mib, &mut reasons)) {
        return Some(e);
    }
    let score = score_criteria(cat, live, &mut reasons);
    Some(Ok(Ranked {
        engine: url.to_owned(),
        name: live.map(|i| i.name.clone()),
        reachable: live.is_some(),
        research_only: cat.research_only || live.is_some_and(|i| i.research_only),
        score,
        reasons,
        seconds: cat.measured_seconds,
        preferred: false,
        entry: cat.clone(),
    }))
}

/// Orders survivors: preferred first, then score descending, then measured
/// seconds ascending (unknown last), then URL ascending.
fn sort_ranked(ranked: &mut [Ranked], prefer: Option<&str>) {
    if let Some(p) = prefer {
        for r in ranked.iter_mut() {
            r.preferred = r.engine == p || r.name.as_deref() == Some(p);
        }
    }
    ranked.sort_by(|a, b| {
        b.preferred
            .cmp(&a.preferred)
            .then(b.score.cmp(&a.score))
            .then(cmp_seconds(a.seconds, b.seconds))
            .then(a.engine.cmp(&b.engine))
    });
}

/// Ascending measured seconds, unknown last.
fn cmp_seconds(a: Option<f64>, b: Option<f64>) -> std::cmp::Ordering {
    match (a, b) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

/// Ranks the candidates for the choice; an unknown task is `bad_request`
/// listing the known tags.
fn rank(config: &AgentConfig, choice: &Choice) -> Result<Ranking, AgentError> {
    let known = known_tasks(&config.engine_catalog);
    if !known.iter().any(|t| t == &choice.task) {
        let listed = if known.is_empty() { "none (no engine catalog configured)".to_owned() } else { known.join(", ") };
        return Err(
            AgentError::bad_request(format!("unknown task {:?}", choice.task)).hint(format!("known tasks: {listed}"))
        );
    }
    let mut ranked = Vec::new();
    let mut excluded = Vec::new();
    let mut warnings = Vec::new();
    for url in candidate_urls(config) {
        let live = engine(&url).info().ok();
        match evaluate(&url, config, choice, live.as_ref(), config.catalog_entry(&url)) {
            Some(Ok(r)) => ranked.push(r),
            Some(Err(e)) => excluded.push(e),
            None => warnings.push(format!("{url} is not reachable and not in the catalog; not considered")),
        }
    }
    sort_ranked(&mut ranked, choice.prefer.as_deref());
    if let Some(p) = &choice.prefer {
        if !ranked.iter().any(|r| r.preferred) {
            warnings.push(format!("prefer {p} did not match a ranked engine; the ranking is unchanged"));
        }
    }
    Ok(Ranking { ranked, excluded, known, warnings })
}

/// One ranked engine as JSON.
fn ranked_json(r: &Ranked) -> Value {
    json!({
        "engine": r.engine,
        "name": r.name,
        "reachable": r.reachable,
        "research_only": r.research_only,
        "score": r.score,
        "reasons": r.reasons,
        "preferred": r.preferred,
        "task_tags": r.entry.task_tags,
        "catalog": entry_json(&r.entry),
    })
}

/// The shared data of recommend and select.
fn ranking_json(r: &Ranking, choice: &Choice) -> Value {
    json!({
        "task": choice.task,
        "known_tasks": r.known,
        "ranked": r.ranked.iter().map(ranked_json).collect::<Vec<_>>(),
        "excluded": r.excluded.iter().map(|e| json!({ "engine": e.engine, "reason": e.reason })).collect::<Vec<_>>(),
    })
}

/// `engine recommend`: the ranked engines for a task, with reasons.
pub fn recommend(ctx: &mut Ctx, p: &Params) -> Result<Output, AgentError> {
    let choice = Choice::read(p)?;
    let r = rank(ctx.config, &choice)?;
    let mut out = Output::new(ranking_json(&r, &choice));
    for w in &r.warnings {
        out = out.warn(w.clone());
    }
    if r.ranked.is_empty() {
        out = out.warn("no engine matches the task and constraints; see excluded for the reasons");
    }
    Ok(out)
}

/// `engine select`: recommend and pick the top (or `prefer`), returning the
/// choice and its reasons. The caller passes the chosen URL as `engine`; an
/// explicit `engine` parameter still overrides it.
pub fn select(ctx: &mut Ctx, p: &Params) -> Result<Output, AgentError> {
    let choice = Choice::read(p)?;
    let r = rank(ctx.config, &choice)?;
    let Some(top) = r.ranked.first() else {
        return Err(AgentError::not_found(format!("no engine matches task {:?}", choice.task)).hint(
            "see engine recommend for the excluded engines and reasons; relax gpu_budget_mib or allow_research_only, or choose another task",
        ));
    };
    let mut data = ranking_json(&r, &choice);
    data["engine"] = json!(top.engine);
    data["name"] = json!(top.name);
    data["reachable"] = json!(top.reachable);
    data["score"] = json!(top.score);
    data["reasons"] = json!(top.reasons);
    data["selected"] = json!(true);
    data["usage"] = json!(
        "pass this engine URL as the engine parameter of segment interactive / segment auto; an explicit engine parameter overrides the choice"
    );
    let mut out = Output::new(data);
    for w in &r.warnings {
        out = out.warn(w.clone());
    }
    let shown = top.name.as_deref().unwrap_or(&top.engine);
    if !top.reachable {
        out = out.warn(format!(
            "{shown} is not reachable; the choice rests on the catalog only — start the bridge before segmenting"
        ));
    }
    if top.research_only {
        let licence =
            top.entry.licence.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| "licence not stated".into());
        out = out.warn(format!("{shown} is for research use only ({licence})"));
    }
    Ok(out)
}
