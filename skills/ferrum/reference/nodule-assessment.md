# Lung-nodule assessment — end-to-end scenario

The procedure an agent follows from the prompt *"analyze lung-nodule
segmentation metrics, estimate stage, describe for a physician"*. FERRUM
supplies **facts and the table**; a category/stage **proposal** comes from
the separate `clinical-interpretation` skill (outside FERRUM, variant A),
and a qualified person confirms it. This page assembles Stages 35–39 into
one run. The engine workflows are in `segmentation.md`, every command in
`commands.md`, the safety rules in `safety.md`.

The segmentation core is scenario **S3** (detect, then refine) in
`docs/segmentation-scenarios.md`; this page adds engine choice (35),
narration (36), driving the view (28/37), the nodule package (38), the
table and report (39) and review. Parameters below are written as in the
MCP tools; on the command line they are flags (`commands.md`). `view set`,
`view state` and `view events` are agent commands reached on the CLI with
`ferrum-cli run "<command>" --params '<json>'` (or the MCP tools
`ferrum_view_set`, …), not as direct sub-commands.

## Rules for this scenario
- **Agents propose, people confirm.** Every segment, annotation, narration
  step and view change is a *proposal* (`status: proposed`); only a person
  confirms it. Say so, and end with `review list`.
- **Values come from voxels.** Sizes, volumes, HU and distances come from
  `segment …`, `annotate nodule`, `metrics table`, `probe`, `measure` —
  never from grey values or by counting pixels. Renders are for looking.
- **No diagnosis in FERRUM-authored text.** Never state a diagnosis, a
  likelihood of disease, a category, a stage or a treatment directive.
  FERRUM describes location and measured values; the category/stage
  proposal is the separate skill's cited output, for a person to confirm.
- **Research-only badge.** Results from an engine marked `research_only`
  are for research use only; say so. Ask the user before using a
  research-only engine when only it fits the task.
- **Narration is facts and reasoning**, with no patient identifiers and no
  diagnosis (`demo narrate`; the identifier scan covers it).
- **Thin slices.** Check the slice spacing first; above 2.5 mm warn that
  small nodules may be missed and measurements are less reliable.

## 0. Preflight
1. `study scan` with the user's paths; pick the CT series that fits.
2. `study open` with a workspace and the path; for a NIfTI known to be CT,
   `modality: CT` (otherwise values are not HU).
3. `study info`: modality, `value_unit`, spacing, slice counts, warnings.
   **Stop** on the wrong modality, missing coverage or strongly anisotropic
   voxels. If the slice spacing is above 2.5 mm, warn before measuring.

```bash
ferrum-cli study scan /data/incoming
ferrum-cli study open -w ct1 /data/incoming/lung_053.nii.gz --modality CT
ferrum-cli study info -w ct1
ferrum-cli demo narrate -w ct1 "Opened the CT series; checking spacing and coverage before measuring." --phase select
```

## 1. Choose the engine (Stage 35)
Use `engine recommend` / `engine select`, not "the first allow-listed one".
They read the operator catalog (`network.engine_catalog`); without it the
choice cannot be ranked (`engine list` / `engine info` still work).

- Detection of all nodules: task `lung_nodules` (a TotalSegmentator
  sub-task bridge).
- A lesion at a known location: task `lesion_interactive` (nnInteractive,
  box + point).

Show the `reasons`, then pass the chosen URL as `engine` to the segment
command. When **only a research-only engine fits**, tell the user and ask
before passing `allow_research_only`. An explicit `engine` always overrides
the choice. Never claim an engine is "more accurate" without field
measurements.

```bash
ferrum-cli engine recommend lung_nodules --modality CT --gpu-budget-mib 8000
ferrum-cli engine select lung_nodules --modality CT --gpu-budget-mib 8000
ferrum-cli demo narrate -w ct1 "Selected the lung-nodule detection engine; reasons: covers the task, fits the GPU budget, deterministic." --phase select
```

## 2. Detect (S3)
**All nodules:** run the automatic sub-task, then split the candidates.

```bash
ferrum-cli segment auto -w ct1 --engine http://127.0.0.1:8768 --name-prefix candidate/ --modality CT --agent run-1
ferrum-cli segment components -w ct1 3 --min-ml 0.01 --split
ferrum-cli demo narrate -w ct1 "Detection proposed N candidates; splitting them into one segment each, largest first." --phase detect --segment 3
```

**A lesion at a known place:** find it on a render first (`view slice`,
`view mpr`), check it with `probe`/`profile`, then prompt the interactive
engine — a box on its largest slice plus a centre point. Never prompt an
engine for something you have not seen.

```bash
ferrum-cli view mpr -w ct1 v:251,198,156 --window lung
ferrum-cli segment interactive -w ct1 --engine http://127.0.0.1:8765 --name "Nodule 1" \
    --modality CT --agent run-1 +box:v:240,188,156:v:262,208,156 +v:251,198,156
```

Refine at most 20 candidates; list the rest without refining. The vision
model labels each candidate *plausible* or *doubtful* (vessel, scar,
artefact) with a reason; doubtful candidates are kept, with the reason.

## 3. Refine and checks
Refine **the same segment** (`segment: L`, `append: true`): an exclude
point on a leak, an include point on a miss. `undo: true` drops the last
prompt. Stop when `checks.stability` ≥ 0.95, or after 8 prompts — then
report "not converged". A refined volume over 3× the candidate's is a
leak: one exclude round, else report it. Read every `checks` failure
(`segmentation.md` §4) and name it in the answer.

```bash
ferrum-cli segment interactive -w ct1 --engine http://127.0.0.1:8765 --segment 12 --append -v:262,208,156
ferrum-cli segment compare -w ct1 12 20
ferrum-cli demo narrate -w ct1 "Refined the candidate; stability Dice 0.97, no failed checks. The segment is a proposal." --phase refine --segment 20
```

## 4. Measure and annotate (Stage 38)
Take the numbers from voxels and record the nodule package.

- `segment shape` — volume, extent, largest slices, axial long/short axis
  with end points; with `solid_min`, the solid share (a measurement at the
  caller's threshold, never a category).
- `annotate nodule` — the package: Distance lines for the axial long/short
  axis on the largest axial slice, a Distance to the pleura (with `to`),
  and a Text summary with the key numbers. All `proposed`, idempotent
  (a re-call updates the same-named items). Facts only — no category,
  stage or diagnosis in the label.
- `segment metrics --profile clinical` — the full quantitative profile
  (size, shape, hull, connectivity, HU distribution).
- `segment distance` — the shortest distance to a target's outer surface
  (e.g. the lung/pleura), with the two closest points and uncertainty.

```bash
ferrum-cli segment shape -w ct1 20 --solid-min 300
ferrum-cli annotate nodule -w ct1 20 --to 2 --solid-min 300 --name "Nodule 1" --agent run-1
ferrum-cli segment metrics -w ct1 20 --profile clinical
ferrum-cli segment distance -w ct1 20 --to 2
ferrum-cli demo narrate -w ct1 "Nodule 1: long axis 16.0 mm, short axis 12.0 mm, mean 14.0 mm, volume 2.1 ml, 2.0 mm from the pleura; solid share measured at >= 300 HU. Values from voxels." --phase measure --segment 20
```

The `annotate nodule` result carries `measurements` (`volume_ml`,
`long_axis_mm`, `short_axis_mm`, `mean_diameter_mm`, `axes_slice_number`,
`to_pleura`, `solid`) — these are the facts handed to the table, the report
and the separate interpretation skill.

## 5. Drive the view (Stages 28/37)
Make the panel follow the assessment. Read `view state` for the current
`source_hash`, then `view set` with the lung window and the nodule's slice.
`slice_index` is 0-based, so the largest axial slice `N` (1-based, from
`segment shape` / `annotate nodule`) is `slice_index: N - 1`. A stale
`source_hash` is `source_changed`; the person takes over at any time. A
view change is not a decision.

```bash
ferrum-cli run "view state" --params '{"workspace":"ct1"}'
ferrum-cli run "view set" --params '{"workspace":"ct1","source_hash":"<hash>","state":{"plane":"axial","slice_index":15,"window":{"center":-600,"width":1500},"overlays":["segments"],"selected_segment":20}}'
ferrum-cli demo narrate -w ct1 "Showing the nodule on axial slice 16 in the lung window." --phase measure --view-target '{"plane":"axial","slice_index":15}' --segment 20
```

## 6. Aggregate: table and report (Stage 39)
- `metrics table` — every segment × the profile's features in one table
  (JSON or CSV), the same numbers as `segment metrics`. Facts only.
- `export report --format html` — a de-identified physician report: the
  table, a per-segment narrative **from facts**, a key image at each
  segment's largest slice, and a disclaimer. `--solid-min` and `--to` add
  the solid share and the distance to a target as measurements. The
  identifier scan covers every file; no diagnosis/category/stage wording.

```bash
ferrum-cli metrics table -w ct1 --profile clinical
ferrum-cli export report -w ct1 --format html --solid-min 300 --to 2
ferrum-cli demo narrate -w ct1 "Aggregated the metrics table and wrote the physician report (facts, key image, disclaimer)." --phase report
```

## 7. Clinical interpretation — a separate skill (Stage 39.3, variant A)
FERRUM stops at facts. For a **category/stage proposal**, hand the facts
JSON (`metrics table` rows, `export report` `report.json`, or the
`annotate nodule` `measurements`) to the separate `clinical-interpretation`
skill (`skills/clinical-interpretation/`, outside the FERRUM command
surface). It returns a Lung-RADS-like category, a T-descriptor by size and
a follow-up interval — each **cited**, marked `proposed` and `research use
only`, with the disclaimer that it is not a diagnosis, N/M are not
assessed, and a qualified person confirms.

- Do **not** assert a diagnosis, likelihood or treatment directive
  yourself, and do not present the skill's proposal as a confirmed result.
- The skill never writes to the FERRUM workspace; a person confirms through
  the host decision channel or the desktop review queue.
- Its rule thresholds are **illustrative and unverified** in this
  environment; the skill cites the primary sources and marks them for
  verification before any clinical use.

```bash
ferrum-cli demo narrate -w ct1 "Handed the measured facts to the separate clinical-interpretation skill for a cited category/stage proposal; a qualified person confirms it. FERRUM states no diagnosis." --phase report
```

## 8. Review and hand-off
List the proposals, then a person confirms them (desktop app *Open
workspace* → *Review*, or the host decision channel). `review confirm` /
`review reject` work only if the operator allows harness review, always
naming the person (`by`). After confirmation, `export bundle` for hand-off;
unconfirmed items are marked as proposed in every format, so confirm first
for a clean bundle. End the answer with the items that need review and the
workspace path.

```bash
ferrum-cli review list -w ct1
ferrum-cli export bundle -w ct1 --format ferrum --format dicom
ferrum-cli demo narrate -w ct1 "Listed the proposed segments and annotations for review; the bundle marks unconfirmed items. A clinician confirms them in FERRUM." --phase report
```

## Narration templates (Stage 36.4)
One `demo narrate` per step: facts and reasoning, no identifiers, no
diagnosis. `--phase` names the demo phase; `--segment` and `--view-target`
(view coordinates only) tie the step to the panel.

| Phase | Template |
|---|---|
| `select` | "Opened the CT series; spacing {z} mm, {n} slices. Selected the {task} engine; reasons: {reasons}." |
| `detect` | "Detection proposed {n} candidates; splitting them, largest first." |
| `refine` | "Refined candidate {label}: stability Dice {d}, failed checks {none/list}. A proposal." |
| `measure` | "{name}: long axis {L} mm, short axis {S} mm, mean {M} mm, volume {V} ml, {P} mm from the pleura. Values from voxels." |
| `report` | "Aggregated the table and wrote the report (facts, key image, disclaimer). Handed the facts to the separate interpretation skill for a cited proposal; a person confirms." |
| `report` | "Listed {n} proposed items for review; the workspace is {path}. A clinician confirms them in FERRUM." |

Every number in a narration comes from a tool result, with its unit. The
narration is a proposal, never a decision; it confirms or rejects nothing.
