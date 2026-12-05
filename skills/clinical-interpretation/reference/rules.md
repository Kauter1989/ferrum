# Interpretation rules — ILLUSTRATIVE and UNVERIFIED

> **Every table on this page is illustrative.** The thresholds below are
> widely-established approximations, **not verified in this environment**
> (web search was unavailable when they were written). **VERIFY against the
> primary source — ACR Lung-RADS v2022; Eisenhauer et al. RECIST 1.1, Eur J
> Cancer 2009; IASLC TNM 9th ed. 2024 — before any clinical use.** They are
> a template for a cited proposal, never an authoritative rule and never a
> diagnosis. A qualified person confirms every output.

The skill reads FERRUM facts and returns a **proposal**. No rule → no
proposal. Missing facts → refuse (§7). It never writes to the FERRUM
workspace and never states a diagnosis, a likelihood, or a treatment
directive.

## 1. Input → rule map (FERRUM feature ids)
FERRUM supplies measurements; this skill maps them to rules. Feature ids
are from `metrics table` / `segment metrics --profile clinical`
(`ferrum-radiomics`, profile `clinical` v0.3); the solid share and mean
diameter come from `annotate nodule` / `segment shape --solid-min` /
`export report --solid-min`.

| Fact | FERRUM source | Used by |
|---|---|---|
| long axis (axial), mm | `size.long_axis_mm` | RECIST measurability; mean diameter |
| short axis (axial), mm | `size.short_axis_mm` | mean diameter |
| mean diameter, mm | `annotate nodule` `measurements.mean_diameter_mm` (= (long+short)/2) | Lung-RADS-like category |
| greatest dimension, mm | `size.max_diameter_mm` (or `size.long_axis_mm`) | TNM 9 T by size |
| volume, mL | `size.volume_ml` | context (not a category rule) |
| solid share | `solid.share` at `solid.min_value` (caller's HU threshold) | type; part-solid solid-component size |
| solid-component axes, mm | `annotate nodule` `measurements.solid.long_axis.mm` / `short_axis.mm` | part-solid category |
| mean / min / max HU | `intensity.mean` / `intensity.min` / `intensity.max` | type (ground-glass range) |
| location | `size.centroid_x_mm`/`_y_mm`/`_z_mm` (LPS), `size.largest_slice_axial`; lobe if a lung segment was measured | narrative, not a category rule |
| pleura distance, mm | `annotate nodule` `measurements.to_pleura.mm` / `segment distance` | context |

The **type** (solid / part-solid / ground-glass) is **not** a FERRUM
output; it is this skill's proposed derivation from the solid share + HU
(§3). FERRUM reports the share as a measurement at the caller's threshold,
never a category.

## 2. Lung-RADS-like category (screening context)
> **Illustrative thresholds; VERIFY against ACR Lung-RADS v2022 before any
> clinical use. Not verified in this environment.**

A screening assessment proposal by **mean diameter** (mm), not a diagnosis.
Growth/stability modifies the category, but a single time point cannot
establish growth (§8) — propose conservatively and state the limitation.

Solid nodule (new):
| Mean diameter | Proposed category |
|---|---|
| < 6 mm | 2 |
| ≥ 6 to < 8 mm | 3 |
| ≥ 8 to < 15 mm | 4A |
| ≥ 15 mm | 4B |

Part-solid nodule (by **solid-component** mean diameter):
| Finding | Proposed category |
|---|---|
| total < 6 mm | 2 |
| total ≥ 6 mm, solid component < 6 mm | 3 |
| solid component ≥ 6 to < 8 mm | 4A |
| solid component ≥ 8 mm | 4B |

Pure ground-glass nodule:
| Mean diameter | Proposed category |
|---|---|
| < 30 mm | 2 |
| ≥ 30 mm | 3 |

Cite: `ACR Lung-RADS v2022` (version `2022`, `verified:false`). A category
4B/4X is a proposal for **further evaluation by a qualified person**, never
a treatment directive.

## 3. Nodule type — a proposed derivation
> **Illustrative thresholds; VERIFY against the primary source before any
> clinical use. Not verified in this environment.**

Derived from the measured solid share (at the caller's `solid_min`) and HU;
the threshold is the caller's measurement, the type is this skill's
proposal. State the threshold used.

| Solid share | Mean HU (illustrative) | Proposed type |
|---|---|---|
| ≈ 1 (≥ 0.95) | soft-tissue | solid |
| 0 < share < 0.95 | mixed | part-solid |
| ≈ 0 (< 0.05) | ground-glass range (≈ −700 to −300 HU) | ground-glass |

If the share or HU is missing, do not propose a type; ask for the facts.

## 4. T-descriptor by size (TNM 9)
> **Illustrative thresholds; VERIFY against IASLC TNM 9th ed. 2024 before
> any clinical use. Not verified in this environment.**

By **greatest dimension** (`size.max_diameter_mm`, or the long axis). This
is a **partial, size-only** descriptor: T2–T4 also have non-size criteria
(pleural invasion, bronchus involvement, atelectasis, separate nodules)
that FERRUM cannot assess, and **N/M are not assessed**. Never imply a full
stage.

| Greatest dimension | Proposed T (size only) |
|---|---|
| ≤ 1 cm | T1a |
| > 1 to ≤ 2 cm | T1b |
| > 2 to ≤ 3 cm | T1c |
| > 3 to ≤ 4 cm | T2a |
| > 4 to ≤ 5 cm | T2b |
| > 5 to ≤ 7 cm | T3 |
| > 7 cm | T4 |

T1mi (minimally invasive) requires pathology, not size — it is **not**
proposed here. Cite: `IASLC TNM 9th ed. 2024` (version `2024`,
`verified:false`).

## 5. RECIST 1.1 — measurement convention
> **Illustrative thresholds; VERIFY against Eisenhauer et al. RECIST 1.1,
> Eur J Cancer 2009 before any clinical use. Not verified in this
> environment.**

RECIST is a **treatment-response** convention in known disease, not a
screening category; applying it needs clinical context outside FERRUM.
- Measurable (CT, slice ≤ 5 mm): long axis **≥ 10 mm**; below that,
  non-measurable. Record the long axis as the baseline measurement.
- Response needs **≥ 2 time points** (sum of long axes): CR disappearance;
  PR ≥ 30 % decrease; PD ≥ 20 % increase **and** ≥ 5 mm absolute rise; SD
  neither. A single nodule at one time point gives **no response category**
  — only measurability and the baseline long axis.

Cite: `Eisenhauer et al. RECIST 1.1, Eur J Cancer 2009` (version `1.1`,
`verified:false`).

## 6. Follow-up interval — cited suggestions for review
> **Illustrative thresholds; VERIFY against ACR Lung-RADS v2022 before any
> clinical use. Not verified in this environment.**

These are **cited suggestions for a qualified person to review**, never a
treatment directive and never an instruction to intervene.

| Proposed category | Suggested interval (for review) |
|---|---|
| 1 / 2 | 12 months (routine screening) |
| 3 | 6 months |
| 4A | 3 months |
| 4B / 4X | further evaluation per the cited guideline — a person decides |

Cite: `ACR Lung-RADS v2022` (version `2022`, `verified:false`).

## 7. Refusal (no facts, no proposal)
If the required measurements are absent, unreadable, or not from a FERRUM
tool result, return:
```json
{ "format": "clinical-interpretation-proposal", "version": 1,
  "status": "refused", "research_use_only": true,
  "disclaimer": "Not a diagnosis. N/M are not assessed. A qualified person confirms. Rule thresholds are illustrative and unverified in this environment; verify against the primary sources before any clinical use.",
  "reason": "missing required facts",
  "needs": ["size.long_axis_mm", "size.short_axis_mm", "size.volume_ml", "intensity.mean", "solid.share", "size.centroid_x_mm"] }
```
Never estimate a number from an image or invent one.

## 8. Output shape (a cited proposal)
```json
{ "format": "clinical-interpretation-proposal", "version": 1,
  "status": "proposed", "research_use_only": true,
  "disclaimer": "Not a diagnosis. N/M are not assessed. A qualified person confirms. Rule thresholds are illustrative and unverified in this environment; verify against the primary sources before any clinical use.",
  "input_facts": { "source": "metrics table", "profile": {"name":"clinical","version":"0.3"},
                   "mean_diameter_mm": 6.0, "long_axis_mm": 8.0, "short_axis_mm": 4.0,
                   "volume_ml": 0.10, "solid_share": 1.0, "solid_min_hu": 300,
                   "mean_hu": 120.0, "centroid_lps_mm": [-6.0, 0.0, 130.0], "largest_axial_slice": 16 },
  "proposals": [
    { "kind": "nodule_type", "value": "solid", "basis": {"solid_share":1.0,"mean_hu":120.0},
      "rule": {"source":"ACR Lung-RADS v2022","version":"2022","table":"§3","verified":false},
      "citation": "ACR Lung-RADS v2022 (illustrative; unverified)", "status":"proposed", "research_use_only":true },
    { "kind": "lung_rads_category", "value": "3", "basis": {"mean_diameter_mm":6.0,"type":"solid"},
      "rule": {"source":"ACR Lung-RADS v2022","version":"2022","table":"§2","verified":false},
      "citation": "ACR Lung-RADS v2022 (illustrative; unverified)", "status":"proposed", "research_use_only":true },
    { "kind": "t_descriptor", "value": "T1a", "basis": {"greatest_dimension_mm":8.0},
      "rule": {"source":"IASLC TNM 9th ed. 2024","version":"2024","table":"§4","verified":false},
      "citation": "IASLC TNM 9th ed. 2024 (illustrative; unverified)", "status":"proposed", "research_use_only":true },
    { "kind": "follow_up_interval", "value": "6 months", "basis": {"lung_rads_category":"3"},
      "rule": {"source":"ACR Lung-RADS v2022","version":"2022","table":"§6","verified":false},
      "citation": "ACR Lung-RADS v2022 (illustrative; unverified)", "note":"cited suggestion for review, not a treatment directive",
      "status":"proposed", "research_use_only":true } ],
  "limitations": ["N/M not assessed (no data)", "single time point: no growth rate",
                  "size-only T is partial; other T criteria not assessed",
                  "full staging needs PET, follow-up and clinical data outside FERRUM",
                  "thresholds illustrative and unverified; verify before clinical use"],
  "review": "A qualified person confirms via the host decision channel or the FERRUM desktop review queue. This skill never writes to the FERRUM workspace." }
```
The example numbers are illustrative; a real proposal uses only the facts
FERRUM measured. Every item keeps `status:"proposed"`,
`research_use_only:true`, a `citation` and `rule.verified:false`.

## 9. Citations (primary sources to verify against)
- **ACR Lung-RADS v2022** — American College of Radiology, Lung-RADS®
  Assessment Categories, version 2022. (Categories §2, type §3, intervals §6.)
- **RECIST 1.1** — Eisenhauer EA, et al. *New response evaluation criteria
  in solid tumours: Revised RECIST guideline (version 1.1).* Eur J Cancer.
  2009;45(2):228–247. (§5.)
- **IASLC TNM 9th ed. 2024** — International Association for the Study of
  Lung Cancer, TNM Classification, 9th edition (2024). (§4.)

All thresholds here are **illustrative and unverified in this environment**.
Fix the primary sources and verify every threshold before any clinical use;
until then the output is a research-use-only proposal for a person to
confirm, never a diagnosis or a directive.
