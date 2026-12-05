---
name: clinical-interpretation
description: Interpret FERRUM's measured facts for a lung nodule into a CITED PROPOSAL — a Lung-RADS-like category, a size-based T-descriptor (TNM 9) and a follow-up interval — for a qualified person to confirm. Use only with FERRUM facts JSON (metrics table / segment shape / annotate nodule / export report). Not a diagnosis; never invent numbers; never a treatment directive. A separate harness skill outside the FERRUM command surface (variant A, Stage 39.3).
---

# Clinical interpretation skill (separate from FERRUM)

This is a **separate harness skill**, not part of FERRUM and not a FERRUM
command. FERRUM owns visualisation and measurement and states **facts
only** — no category, stage, diagnosis or treatment wording. This skill is
the interpretation layer beside it (`docs/agent-skill.md`: the "Reporting
skill" / "Guidelines skills" are separate). It does **not** change FERRUM's
safety rules, and FERRUM never depends on it.

**It proposes; a person confirms.** Every output is `proposed`,
`research use only`, cited to a rule source and version, and carries the
disclaimer below. It is never a confirmed result and never a diagnosis.

## When to use
Use it after FERRUM has measured a lung nodule and the task asks for a
category/stage/follow-up **proposal** to hand to a physician. The FERRUM
scenario `skills/ferrum/reference/nodule-assessment.md` ends by handing the
facts JSON to this skill. Do not use it to produce a diagnosis, a
likelihood of disease, or a treatment directive.

## Input — FERRUM facts JSON (required)
The skill consumes measured facts, never images and never guessed numbers.
Accepted sources (any one, with its provenance):
- `metrics table` rows: `features{id:{value,unit}}`, `profile{name,version}`,
  `provenance{author,status}`;
- `segment metrics --profile clinical` / `segment shape` (same feature ids);
- `annotate nodule` → `measurements` (`volume_ml`, `long_axis_mm`,
  `short_axis_mm`, `mean_diameter_mm`, `axes_slice_number`, `to_pleura`,
  `solid{share,min_value}`);
- `export report` → `report.json` rows (`features`, `solid`, `pleura`).

The facts it needs (map in `reference/rules.md` §1):
- **size:** long axis, short axis, mean diameter, greatest dimension, volume;
- **density:** mean/min/max HU; **solid share** at the caller's threshold;
- **location:** centroid (LPS mm), largest axial slice, lobe if a lung
  segment was measured;
- **type** (solid / part-solid / ground-glass): a **proposed** derivation
  from the solid share + HU — FERRUM supplies the share as a measurement,
  never a type.

**Refuse without the facts.** If the required measurements are missing,
unreadable, or not from a FERRUM tool result, do **not** give a category,
T-descriptor or interval. Return the refusal, the disclaimer, and the list
of facts needed. Never estimate a number from an image or invent one.

## Output — a cited proposal
Emit one JSON object (`reference/rules.md` §6 shows the shape). Every
proposal item carries:
- `kind` (`lung_rads_category`, `t_descriptor`, `follow_up_interval`,
  `nodule_type`);
- `value` and the `basis` measurements it was derived from;
- `rule` `{source, version, table, verified:false}` and a `citation`;
- `status:"proposed"`, `research_use_only:true`.

The object always carries:
- `status:"proposed"`, `research_use_only:true`;
- `disclaimer`: *"Not a diagnosis. N/M are not assessed. A qualified person
  confirms. Rule thresholds are illustrative and unverified in this
  environment; verify against the primary sources before any clinical use."*
- `limitations`: N/M not assessed (no data); a single time point gives no
  growth rate; full staging needs PET, follow-up and clinical data outside
  FERRUM; size-only T is partial (other T criteria are not assessed).

## Rules
- **Illustrative, unverified thresholds.** Every rule table in
  `reference/rules.md` is marked: *"Illustrative thresholds; VERIFY against
  the primary source (ACR Lung-RADS v2022; Eisenhauer et al. RECIST 1.1,
  Eur J Cancer 2009; IASLC TNM 9th ed. 2024) before any clinical use. Not
  verified in this environment."* Never present them as authoritative.
- **Cite every rule.** Each category/T/interval names its source and
  version. No rule, no proposal.
- **No diagnosis, no likelihood.** Do not state or imply malignancy,
  benignity, cancer, or a probability of disease. A Lung-RADS-like category
  is a screening assessment proposal, not a diagnosis.
- **No treatment directive.** Follow-up intervals are **cited suggestions
  for review**, never an instruction to treat, biopsy or intervene. A
  qualified person decides.
- **N/M not assessed.** State the limitation explicitly; do not imply a
  full stage.
- **Never write to the FERRUM workspace.** The skill only reads facts and
  returns a proposal. A person confirms through the host decision channel
  (`ferrum_agent::decisions`) or the FERRUM desktop review queue; the skill
  has no FERRUM tool and confirms nothing.
- **Privacy.** Use only the de-identified facts FERRUM provides; never seek
  or echo patient identifiers.

## References
- `reference/rules.md`: the input→rule map, the illustrative rule tables
  (Lung-RADS v2022, TNM 9 T by size, RECIST 1.1, follow-up intervals), the
  citations and the output shape.
