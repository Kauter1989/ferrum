# `ferrum-cli`: the agent skill on the command line and over MCP

`ferrum-cli` lets an AI agent, or a script, work with a medical image the
way a careful person works with FERRUM:
- open a series;
- look at slices;
- take numbers from probes, statistics and measurements;
- leave annotations and segments for a clinician to review.

The design is in [agent-skill.md](agent-skill.md); segmentation with
engines in [agent-segmentation.md](agent-segmentation.md). This page is
the reference for what is implemented (Stages 15 and 17).

```bash
cargo build --release -p ferrum-cli        # target/release/ferrum-cli
ferrum-cli study open -w ws/ct1 /data/incoming/lung_053.nii.gz
ferrum-cli view slice -w ws/ct1 --plane axial --slice-number 120 --window lung
ferrum-cli probe -w ws/ct1 r-0001:412,318
ferrum-cli measure distance -w ws/ct1 mm:-42.1,10.5,-130 mm:-30.4,12.0,-130
```

## Output

Every command prints one JSON envelope on stdout:

```json
{ "api": "ferrum-agent/1", "ok": true, "data": { … }, "warnings": [ … ],
  "provenance": { "ferrum": "FERRUM 0.5.0", "command": "probe", "params": { … },
                  "source_sha256": "…", "renderer": "cpu", "time": "2026-10-01T12:00:00Z" } }
```

When the open series holds several volumes, `provenance` also has
`volume: {series, label}`: the volume the values come from.

| Exit code | Meaning |
|---|---|
| 0 | success (`ok: true`) |
| 1 | command error: `ok: false` and `error: {code, message, hint}` |
| 2 | usage error (unknown command, malformed argument); message on stderr |

Error codes: `bad_request`, `no_study`, `not_found`, `out_of_volume`,
`source_changed`, `forbidden`, `limit`, `internal`. The `hint` says what
to do next.

## Points

| Written | JSON | Meaning |
|---|---|---|
| `v:251,198,156` | `{"voxel": [251, 198, 156]}` | 0-based voxel `(i, j, k)` of the canonical LPS grid; integers are voxel centres |
| `mm:-42.1,10.5,-130` | `{"patient_mm": [-42.1, 10.5, -130]}` | LPS patient millimetres |
| `r-0007:412,318` | `{"render": "r-0007", "pixel": [412, 318]}` | pixel of an earlier render; pixel centres lie at `+0.5` |

Every output point carries all forms:
- `voxel`: continuous;
- `voxel_index`: the nearest voxel;
- `patient_mm`.

Slice numbers are 1-based (`slice_number`), as in the viewer.

## Commands

All commands except `study scan` take `-w/--workspace`. Relative
workspace paths are placed under the operator's `data.workspace_root`.

| Command | What it does |
|---|---|
| `study scan <paths…>` | Lists series: pseudonymised id, format, modality, dims, description. A series of several volumes (echoes, b-values, phases, PET frames; [design](multi-volume.md)) gives one entry per volume: its own `series` id, `group` (the pseudonymised id of the series) and `volume` (`number` from 1, `count`, `label` such as `b = 1000` or `echo 2, TE = 40 ms`, `complete`, and `b_value`, `echo_time_ms`, `echo_number`, `temporal_position`, `frame_time_s` when known) |
| `study open -w W <path> [--series S] [--modality M]` | Creates or reuses the workspace W for a series (SHA-256 of every source file) and describes it. `--series` takes a series or a volume id from `study scan`; a series of several volumes, named or the only one in the source, opens volume 1 and warns how to choose. A workspace belongs to the series: opening another volume of it in W switches the volume and keeps segments and annotations (an incomplete volume needs a workspace of its own); another series is refused; `--modality` declares the modality of a source that carries none (NIfTI), e.g. `CT` for values in HU, and is kept in the workspace. What the reader could not show as stored is in `warnings` (several images per slice position: one volume shown; a 4D NIfTI: volume 1 shown; irregular gaps, spacing taken from the header, no pixel spacing) |
| `study info -w W` | Dims, spacing, LPS origin and direction, value unit, `value_range` (the range the voxels are stored over: for whole-unit CT data up to twice as wide as the data, [ADR 0012](decisions/0012-lossless-grid-storage.md); values are read back exactly), slice counts, window presets, annotation and segment counts; for a series of several volumes, `volume` (the open one) and `volumes` (`series`, `number`, `label`, `complete` of each) |
| `view slice -w W --plane P (--slice-number N \| --at POINT) [--window lung\|C,W] [--size PX] [--overlay segments [--segment-style outline\|fill\|fill_outline] [--segment-opacity A]] [--masked] [--mask MIN MAX]… [--ocr]` | Renders a slice to `renders/r-NNNN.png` with a sidecar JSON. Without `--window`, the window stored in the series is used, else 0.5–99.5 % of the voxel values (as in the desktop app; MR and PET store none). `--masked` replaces burned-in regions by a solid fill before drawing (Clean Pixel Data); `--ocr` runs the optional OCR bridge check |
| `view montage -w W --plane P [--from N] [--to N] [--step N] [--columns N] [--window …] [--size PX]` | Several slices of one plane as a grid; every tile labelled with its slice number (default: at most 16 tiles) |
| `view mpr -w W POINT [--window …] [--size PX]` | Axial, coronal and sagittal slices through a point, with a crosshair |
| `view volume -w W [--mode mip\|isosurface\|transfer_function] [--threshold V] [--preset soft_tissue_bone\|lung_vessels\|bone] [--view anterior\|…\|inferior] [--size PX]` | 3D render on the CPU from a standard viewpoint |
| `probe -w W POINT` | Value of the nearest voxel, with unit (HU for CT) |
| `stats -w W (--box A B \| --sphere C --radius-mm R \| --segment L [--box A B] \| --annotation ID)` | Voxels, volume in ml, mean, std, min, max, percentiles; a segment with a box gives the part of the segment inside the box (e.g. a slab of slices) |
| `profile -w W FROM TO [--samples N]` | Values along a line with distances in mm (default: one sample per smallest voxel spacing) |
| `measure distance\|angle\|area -w W POINT…` | Value, unit, method and points; distances also give an uncertainty of one voxel spacing |
| `annotate add -w W --kind K --plane P [--name N] [--text T] [--agent ID] POINT…` | Distance, angle, area, rectangle or text on one slice, proposed by the agent |
| `annotate nodule -w W L [--to M] [--solid-min V] [--name N] [--kind long_axis\|short_axis\|pleura\|summary]… [--agent ID]` | The nodule measurement package (Stage 38): Distance lines for the axial long and short axis on the segment's largest axial slice (the end points of `segment shape`), a Distance to the pleura when `--to` names the lung/pleura segment (the two closest points of `segment distance`, drawn in-plane on the lesion-side slice), and a Text label with the key numbers (mean diameter, ml, pleura mm, solid share) — facts from voxels, **no category, stage or diagnosis**. All proposed, agent provenance, lineage. Idempotent: the annotations are named `Nodule <name> long axis`/`short axis`/`to pleura`/`summary`; a re-call updates the same-named ones (a new revision, moved to the current slice) instead of duplicating; only the agent's own unconfirmed items (a person's or a confirmed one is `forbidden`). `--kind` selects a subset (default: all that apply; `pleura` needs `--to`); `--name` keeps the package stable across segment renames. Returns the annotations, `created`/`updated` counts and `measurements` |
| `annotate move -w W ID POINT…` | Replaces the geometry of an annotation the agent created with new points on its own slice (parity with the desktop Move tool): distance 2, angle 3, area ≥ 3, rectangle 2 opposite corners, text 1 (its text is kept); the slice cannot change; a `revised` lineage entry is appended; only your own (a person's or a confirmed one is `forbidden`) |
| `annotate list\|rename\|delete -w W …` | Annotations with provenance; agents rename or delete only their own |
| `segment list -w W` | Segments with voxel count, ml and provenance |
| `segment threshold -w W --seed POINT --min V --max V [--max-ml ML] [--name N] [--agent ID]` | 6-connected region growing from a seed within a value range, as a proposed segment; existing segments are kept |
| `segment rename\|delete -w W …` | Only segments the agent created or asked an engine for |
| `annotation history -w W [--id ID]` | Read-only content history of annotations (all, or one id): ordered revisions (`created`, `revised`, `reviewed`, `deleted`, `restored`) with content snapshots and the `ferrum-review-revision/1` hash; a deleted item keeps a tombstone. Agents never edit or purge the lineage (Stage 33, [design](annotation-lineage.md)) |
| `segment history -w W [--label L]` | Read-only metadata history of segments (name/colour/visibility/opacity/status); mask voxels are not stored |
| `annotate restore -w W --id ID --rev N [--agent ID]` | Re-applies a past revision as a new mutation (Stage 33): geometry/name/text return to the recorded state, a `restored` entry is appended, history never rewritten; a deleted annotation is re-created under a new id; only your own |
| `segment restore -w W --label L --rev N [--agent ID]` | Re-applies a past metadata revision (name/colour/visibility/opacity); the mask and review status are not touched; a deleted segment cannot be restored (mask history is a follow-up) |
| `segment shape -w W L [--solid-min V]` | Shape from the voxels: ml, extent in mm, slice ranges and largest slices, axial long and short axis with end points, border contact, components, laterality (for names with *left*/*right*); with `--solid-min`, the same axes, ml and share of the voxels at or above V (the solid part of a part-solid lesion; the threshold is the caller's, a measurement, not a classification) |
| `segment distance -w W L --to M` | Shortest distance from segment L to the outer surface of segment M, its holes filled (e.g. a lesion inside a lung segment to the pleura): mm between voxel centres, the two closest points (voxel and LPS mm), `inside` (L lies within M with its holes filled), uncertainty of one (the largest) voxel spacing; neighbouring voxels are one spacing apart |
| `segment metrics -w W L [--profile quick\|clinical] [--bin-width W] [--hu-range MIN,MAX]… [--describe]` | Quantitative profile of a segment from its voxels and values (`ferrum-radiomics`, [design](radiomics.md)): `quick` has the size (voxels, mm³ and ml, extent per grid axis, centroid in LPS mm, axial long and short axis, largest slices) and the first-order statistics (mean, population std, min, max, range, nearest-rank p5–p95, IQR). `clinical` adds the shape: area and volume of a marching-cubes surface mesh, surface-to-volume ratio, compactness 1 and 2, sphericity, spherical disproportion, and the major, minor and least axis (length, elongation, flatness, direction in LPS; a direction is `null` with a reason when two axes are equally long), the convex hull of the mesh (volume, area, solidity, convexity), the maximum 3D diameter between voxel centres, and the connectivity (26-connected pieces and the share of the largest, 6-connected cavities and their volume, Euler number, image sides touched). The envelope's `warnings` name `fragmented` (largest piece below 95 % of the voxels), `has_holes` and `touches_border`; they never change the mask. `clinical` also has the distribution of the HU values: skewness and excess kurtosis (`null` with a reason when all values are equal), energy (HU²), RMS, mean and robust mean absolute deviation, histogram entropy (bits) and uniformity on bins of `--bin-width` HU (default 25, bins `[k·w, (k+1)·w)` anchored at 0 HU, recorded in `params`), and the intensity-volume histogram: V10 and V90 (share of the volume at or above 10 % and 90 % of the range), I10 and I90 (the highest value that 10 % and 90 % of the volume reaches), plus the `ivh` curve (101 samples). `hu_ranges` reports the share of voxels in each `--hu-range` (half-open, not overlapping, touching is fine; overlapping or empty ranges are `bad_request`) and the share outside all of them; without any, built-in orientation ranges are used and marked `default` (not clinical thresholds). Numbers keep six significant digits. The result names the profile and its version, the unit and the parameters, and carries the segment with its provenance. Intensity features need a CT study in HU: a NIfTI file without a modality is refused with a hint (`study open --modality CT`). `--describe` adds the definition of every feature |
| `metrics table -w W [--segment L]… [--profile quick\|clinical] [--format json\|csv]` | Every selected segment × the features of one profile in a single table (Stage 39, 39.1-a) — the same per-segment computation as `segment metrics`, aggregated, so each measure keeps one implementation. `--segment` (repeatable) selects labels, default every segment; `--profile` defaults to `clinical`. `json` (default) returns `{profile{name,version}, params, unit, rows:[{segment, name, provenance{author,status}, features{id:{value,unit,reason?}}, warnings}], columns:[feature ids in profile order]}`; `csv` returns the same table as text under `csv` (header `segment,name,status,<feature ids with units>`, one row per segment, an undefined value an empty cell, a formula-like text cell prefixed with `'`). A selected segment with no voxels is skipped with a warning. Unknown segment → `not_found`; unknown profile → `bad_request` listing the known ones. Facts only — no category, stage or diagnosis; clinical interpretation is a separate harness skill (Stage 39.3) outside FERRUM. Intensity features need a CT study in HU |
| `segment components -w W L [--min-ml ML] [--split]` | 26-connected components, largest first, with centroid, box and ml; `--split` makes a segment of each further component of at least `--min-ml` |
| `segment compare -w W A B [--b-workspace W2]` | Dice, Jaccard, volumes and difference, HD95 and Hausdorff distance in mm, centroid distance; B may be in another workspace of the same series |
| `segment edit -w W L --op keep_largest\|fill_holes\|restrict_to_box\|remove_small [--box A B] [--min-ml ML]` | Deterministic clean-up of a segment the agent created or asked an engine for |
| `engine list` | Every allowed engine: reachable, name, version, modes, `deterministic`, `research_only`, GPU group, `unload`, `resident_mib` (reported by the engine, advisory) and `expected_peak_mib`; with an operator catalog entry, also `task_tags` and a `catalog` block. Without a catalog the envelope warns "no engine catalog" |
| `engine unload [--engine URL \| --group G]` | Asks idle engines to unload their model and free all their GPU memory (Stage 23): per engine `unloaded`, `busy` (sessions or jobs open; nothing is stopped, `retry_after_s`), `unsupported` or `unreachable`. Not a decision on results; the next session reloads the model |
| `engine info [--engine URL]` | Capabilities, labels, `deterministic`, `research_only` and licence of a `ferrum-engine/1` engine; with an operator catalog entry, also its `task_tags` and a `catalog` block (measured figures). Without a catalog the envelope warns "no engine catalog" |
| `engine recommend TASK [--modality M] [--gpu-budget-mib N] [--allow-research-only] [--prefer URL\|NAME]` | Ranks the allowed engines for a task, deterministically, with a reason per criterion (Stage 35, [below](#engine-catalog-and-choice)). Needs the operator catalog; an unknown task is `bad_request` listing the known tags. Returns `ranked` (`engine`, `score`, `reasons`) and `excluded` (with reasons); no match is an empty list, never a crash |
| `engine select TASK [--modality M] [--gpu-budget-mib N] [--allow-research-only] [--prefer URL\|NAME]` | Runs `engine recommend` and picks the top (or `prefer`), returning the chosen `engine`, `score` and `reasons`. The choice is a proposal: pass it as `--engine` to `segment interactive`/`segment auto`; an explicit `--engine` still overrides it. No match is `not_found` |
| `segment interactive -w W [--engine URL] [--name N] [--agent ID] [--segment L [--append \| --undo]] [--from-segment L] [--roi A B \| --whole-volume] [--min-ml ML] [--max-ml ML] [--modality M] PROMPT…` | Prompts an interactive engine ([below](#segmentation-engines)): `+POINT` / `-POINT`, `±box:POINT:POINT`, `±lasso:P1;P2;P3`, `±scribble:P1;P2`. A new object becomes a segment proposed by the engine; `--segment` refines one made earlier |
| `segment auto -w W [--engine URL] [--label NAME]… [--name-prefix P] [--modality M] [--agent ID]` | Runs an automatic engine (e.g. TotalSegmentator); every structure found becomes a segment proposed by the engine, with checks; existing segments keep their voxels |
| `demo narrate -w W TEXT [--phase P] [--view-target JSON] [--segment L]` | Appends one narration step to `narration.jsonl` (`ferrum-narration/1`, Stage 36): the agent's commentary for the demo panel feed (the view host serves it at `GET /api/narration`). The text is agent-authored facts and reasoning — no patient identifiers (the identifier scan covers it); empty text is refused. A step is a proposal, never a decision. `--phase` names the demo phase (`select`, `detect`, `refine`, `measure`, `report`, …; default `step`), `--view-target` is a JSON object of view coordinates only (plane, slice, component, labels) — never paths or UIDs, `--segment` a label (1..=255); the workspace keeps the last 1024 steps with monotonic ids |
| `review list -w W` | Proposed annotations and segments |
| `export bundle -w W [--format ferrum\|dicom]… [--deidentify basic] [--deid-option OPT]… [--lineage]` | `export/` in the workspace, each file with SHA-256: `report.json` and, by format, `annotations.json` + `segments.nii.gz` + `segments.json` (`ferrum`, default) or `segmentation.dcm` (DICOM SEG) + `measurements.dcm` (SR, TID 1500) (`dicom`); unconfirmed items are marked in every file, rejected ones left out of DICOM ([format](workspace-format.md#5-dicom-export)). `--lineage` also copies `lineage.jsonl` (the content history, `ferrum-lineage/1`, Stage 33) into the bundle; off by default. `--deidentify basic` de-identifies the DICOM objects under the PS3.15 Basic Application Level Confidentiality Profile (Stage 31, [design](deidentification.md)) — the sole privacy gate for them, File Meta Information replaced; `--deid-option` (repeatable, requires `--deidentify`) selects `retain_uids`, `retain_dates_modified`, `clean_descriptors`, `retain_device_identity`, `retain_institution_identity`, `retain_patient_characteristics` |
| `export report -w W [--format html\|md\|json]… [--segment L]… [--profile quick\|clinical] [--title T] [--solid-min V] [--to M]` | `export/report/` in the workspace, each file with SHA-256 (Stage 39, 39.2-a): a human-readable physician report of the `metrics table` — a de-identified header (modality, dims, spacing, value unit; **no patient identifiers**), the table, a per-segment narrative **from facts only** (size long/short/mean mm, volume mL, mean density, sphericity/solidity, centroid and largest axial slice, optional solid share and distance to a target segment, review status, warnings), a key image (a CPU-rendered axial slice at each segment's largest slice, the `view slice` path; base64-inline in HTML, a `key-<label>.png` file in md/json; a source flagged `BurnedInAnnotation` is masked first — Clean Pixel Data — so burned-in identifiers never leave FERRUM) and a disclaimer (not a medical device; proposals until a qualified person confirms; research use only where flagged). `--format` (repeatable) defaults to `html`+`json`; `html` is self-contained (inline CSS, no external resources), `json` is the structured facts (`ferrum-metrics-report`), `md` is Markdown. `--segment` selects labels (default all; a segment with no voxels is skipped with a warning), `--profile` defaults to `clinical`, `--title` names the report, `--solid-min` adds the solid share (the caller's threshold, a measurement), `--to` names a target segment for the distance to its surface. Caller-supplied title/names are echoed and neutralized (the bundle's trust model). **No diagnosis, likelihood, category, stage or treatment wording** in FERRUM-authored text — clinical interpretation is a separate harness skill (variant A, Stage 39.3) outside FERRUM. The report writer formalises the `Exporter` notion minimally in `ferrum-agent`; the identifier scan covers every file ([format](workspace-format.md#4-ferrum-workspace-v1)) |
| `pacs query URL` | Queries a PACS for series (read-only): QIDO-RS over DICOMweb (`dicomweb://host[:port]/service-root?keyword=value`, `dicomwebs://` for HTTPS) or C-FIND over DIMSE (`dicom://host[:port]/CALLED-AE?keyword=value`). Returns pseudonymised series ids, format, modality, dims and a series-level description — no patient name, ID, birth date or accession number. Keywords: `PatientID`, `PatientName`, `AccessionNumber`, `StudyInstanceUID`, `SeriesInstanceUID`, `StudyDate`, `Modality`, `StudyDescription`, `SeriesDescription`, `SeriesNumber`; `limit`/`offset` paginate ([below](#pacs-queryretrieve-and-the-ssrf-boundary)) |
| `pacs retrieve -w W URL [--series S]` | Retrieves a series from a DICOMweb PACS over WADO-RS into the workspace W and describes it (read-only). The pixels stay in memory and are re-retrieved on each call; the workspace records the PACS URL as its source (no local patient files). `--series` takes a series id from `pacs query` when the query returns several. Retrieval over DIMSE (C-MOVE) is host-only, not an agent command |
| `pacs echo URL` | Verifies a classic PACS node with C-ECHO (read-only): `dicom://host[:port]/CALLED-AE`. Returns `reachable: true` when the node answers |
| `review confirm\|reject -w W (--annotation ID \| --segment L) --by NAME` | Only if the operator allows harness review |
| `run "<command>" --params '<json>'` | Any command with JSON parameters: the same call the MCP server makes |
| `commands` | The command names |
| `schema ["<command>"]` | JSON Schema of a command's parameters (or of all commands) |
| `eval tasks\|phantoms\|grade\|engine` | Skill evaluations ([below](#skill-package-and-evaluations)); `eval engine [ADDR]` serves FERRUM's mock engine |
| `mcp [--workspace-root DIR]` | Serves every command as an MCP tool over stdio ([below](#mcp-server)) |

**Parameter checks:** every call is checked against its JSON Schema
before it runs. A missing, misspelt or mistyped parameter is a
`bad_request` that names the parameter, e.g. `params.points[1]: not a
point`.

## Renders

`view slice` writes a PNG and a sidecar JSON with the mapping:

```json
{ "render": "r-0001", "kind": "slice", "plane": "axial", "slice_number": 16, "size": [128, 128],
  "pixel_mm": 0.3125, "window": { "center": 400, "width": 1800 },
  "pixel_to_voxel": [[0.3125, 0, -0.5], [0, 0.3125, -0.5], [0, 0, 15]],
  "pixel_to_patient_mm": [[0.3125, 0, -20.5], [0, 0.3125, -20.5], [0, 0, 130]],
  "orientation": { "left": "R", "right": "L", "top": "A", "bottom": "P" } }
```

**Pixels:**
- Pixels are square, and the image keeps the slice's physical aspect
  ratio.
- Each pixel shows the nearest voxel; no values are interpolated.
- The largest side is `--size` (default 768), capped by the operator's
  `max_render_px`.

**Mapping:**
- The maps are affine in `(x, y, 1)`.
- An agent can point at what it sees with `r-0001:x,y`.
- Take every number from `probe`, `stats` or `measure`, never from grey
  values.

**Overlays:** `segments` draws the segments in their colours:
- `segment_style`: `outline` (default; a closed outline 1–3 pixels wide,
  about a third of a voxel on screen; the
  image stays visible inside), `fill` (translucent fill) or
  `fill_outline` (both);
- `segment_opacity` (0–1): the fill opacity for every segment; default
  each segment's own opacity.

**Masking (Clean Pixel Data, Stage 31).** `--masked` replaces burned-in
regions by a solid fill before drawing — a pixel transform on the data,
not a change to the rendering:
- `--mask MIN MAX` (repeatable) names a region as two corner points, as
  `stats --box` (`v:i,j,k` or `mm:x,y,z`; inclusive corners). A `--mask`
  implies `--masked`.
- With no `--mask`, a DICOM series whose `BurnedInAnnotation` flag is
  `YES` masks the whole volume (the text's location is unknown — the
  conservative default); an unflagged series has nothing to mask.
- The sidecar's `mask` block reports what happened, never silently
  passed: `{ "requested": true, "applied": true|false, "source":
  "regions"|"burned_in"|"ocr"|"none", "fill": 0, "boxes": [{"min": [i,j,k],
  "max": [i,j,k]}] }` (half-open voxel boxes of the canonical grid).

**OCR check (Clean Pixel Data, Stage 31).** `--ocr` runs the optional OCR
bridge check on the unmasked render (`ferrum-engine/1` with the `ocr`
capability, [engine-protocol.md](engine-protocol.md) §7):
- The bridge is configured by the operator (`[network] ocr_bridge`); no
  OCR runs in Rust and no weights are bundled.
- Without a bridge the step is **skipped and reported**; a bridge that
  cannot be reached or answers wrongly is **failed and reported** — never
  silently passed.
- The sidecar's `ocr` block: `{ "status": "skipped", "reason": … }`,
  `{ "status": "detected", "regions": [{"x","y","w","h"}] }` (image pixel
  coordinates) or `{ "status": "failed", "error": … }`.
- With `--masked`, detected regions extend the mask (each region's
  bounding box, mapped through the render's pixel-to-voxel affine and
  rounded outwards — conservative); the mask's `source` is then `ocr`
  when no other region applied.

`view montage` and `view mpr` take the same options; the sidecar records
them.

**Tiled renders.**
- `view montage` and `view mpr` compose several slices into one image.
  Their sidecars list `tiles`, each with:
  - `plane`, `slice_number` and `origin` (its top-left pixel);
  - its own `pixel_to_voxel` and `pixel_to_patient_mm` maps, in pixel
    coordinates relative to the origin.
- `r-0003:x,y` on a tiled render resolves through the tile under the
  pixel. A pixel between tiles is `out_of_volume`.
- Tiles are labelled with their slice number, and MPR tiles also with
  `A`, `C` or `S`. MPR draws a crosshair with a small gap at the point.
- Labels are numbers and plane letters only, never identifiers.

**3D renders.**
- `view volume` uses the CPU reference ray caster, the same image
  formation as the desktop app's GPU renderer.
- Modes:
  - `mip`;
  - `isosurface` at a threshold in data values;
  - a CT transfer-function preset.
- The camera looks from one of six standard viewpoints.
- A 3D pixel does not correspond to one voxel. The sidecar has no
  mapping, and pointing into a 3D render is a `bad_request`.

## Provenance and review

Everything created through `ferrum-cli` is **proposed**:
- `author: agent`, with the `--agent` id if one is given;
- shown in the desktop app with **Confirm / Reject**.

Agents may change or delete only items that agents created, and engine
segments made at an agent's request (`provenance.requested_by`), until
a person confirms them. Items drawn by people, engine results nobody
asked for through the agent, and confirmed segments are protected
(`forbidden`). Changing a segment sets it back to
*proposed*.

A harness may confirm or reject items only when the operator sets
`review.allow_harness_confirmation = true`. It must name the person
(`--by`), and the decision goes to the audit log.

A host with its own decision channel (a person signed in, no model tool in
between) uses the library API `ferrum_agent::decisions` instead. It is
**not** an agent command: no agent reaches it through FERRUM. FERRUM does
not authenticate anyone: the host authenticates the person, passes their
name, and must never expose `record` as a model tool.
- `revision(config, workspace, item)` gives the item's SHA-256 (source hash
  plus the open volume of a multi-volume series plus the item's content;
  review state is not part of it). Read it when the item is shown.
- `record(config, workspace, decision)` takes the item, confirm or reject,
  the person, that revision and the host's SHA-256 of what it showed. It
  refuses with `source_changed` if the item changed since it was shown and
  with `forbidden` if someone has decided on it already or a person drew
  it (a decision is never overwritten; the desktop app can reopen it). It appends the audit entry (both hashes, the source
  hash and the volume; `"source": "host"`) and then writes the decision
  like the desktop review queue. It does not need the operator switch.
- Both take an optional `VolumeCache`, so a host showing many items does
  not load the study for each. The encoding of the revision is in
  [workspace-format.md](workspace-format.md).

## Identifier spans for a host privacy layer

A host that de-identifies free text before it reaches a model, a log or a
report (Medical Harness ADR 0010) uses the library API
`ferrum_agent::identifiers`. Like `decisions`, it is **not** an agent
command: a model must not be able to test guessed names against the
patient's identifiers, so no agent reaches it through FERRUM (a test
checks the command list, the MCP tools and `commands.json`).

- `scan_identifiers(config, workspace, text)` returns
  `Vec<Span{start, end, kind}>` — byte offsets into `text` and the kind
  (`PatientName`, `PatientId`, `BirthDate`, `AccessionNumber`), **never the
  values**. The host masks the spans itself. The workspace's source is
  checked against the operator's read roots like every agent read; a
  missing workspace is `no_study`, a source outside the roots `forbidden`.
- Matching is tolerant, biased toward recall (over-masking is safe for a
  privacy layer): case-insensitive; Cyrillic and Latin transliterated into
  one canonical form (Latin diacritics and the common extended letters —
  Turkish, Polish, Czech, Hungarian, Baltic — fold to the base letter, `ё`
  and `е` one letter); name components in either order; initials
  («Иванов И.И.»); inflected forms (a stem plus up to three letters); the
  common formats of a DICOM `YYYYMMDD` birth date, padded and unpadded,
  with English and Russian month names. Overlapping spans are merged into
  one, so no part of an identifier stays unmasked between two detections.
  A value at its VR maximum may have been truncated by the reader and then
  matches as a prefix. A NIfTI study carries no identifiers, so the result
  is empty.
- The identifiers are read from the source's DICOM headers by `ferrum-io`
  (`read_patient_identifiers`); they never leave FERRUM in any output.
  The scan reads the workspace's recorded, hash-verified series files with
  the same per-file read-root checks as `study open` — a planted file or
  symlink in the source folder does not drive the masking. Values are
  capped at the DICOM VR maxima (PN 64 per component, LO 64, SH 16, DA 8),
  so a crafted huge value cannot exhaust the host's per-text scan. Each
  call hash-verifies the whole recorded series (the `study open` posture);
  a host masking many text chunks should cache the spans per dataset
  revision — the caching follow-up covers the hashing too.

## Workspace and audit

**Workspace:**
- The workspace (`ferrum-workspace` v1, see
  [workspace-format.md](workspace-format.md)) holds the results:
  annotations, segments, renders, `audit.jsonl`, the demo commentary
  (`narration.jsonl`, `demo narrate`) and, for engine segments, the prompts
  behind them (`engine_inputs.json`).
- Every call reloads the series and first verifies the source hashes. A
  changed source fails with `source_changed`.

**Audit log:**
- Every call on a workspace appends one line: time, command, parameters,
  success or error code, and the source hash.
- Reviews are logged the same way.

## Operator configuration

The operator sets the configuration in `ferrum-agent.toml`, passed with
`--config` or `FERRUM_AGENT_CONFIG`. Commands cannot change it.

```toml
[data]
read_roots = ["/data/incoming"]       # sources outside are refused (forbidden)
workspace_root = "/data/workspaces"   # relative workspaces go here; others are refused

[privacy]
expose_identifiers = false            # accession numbers
expose_dates = false                  # study date and time
pseudonymise_uids = true              # UIDs and series ids become salted hashes (anon-…)
salt = "site-secret"

[network]
engines = ["http://127.0.0.1:8765", "http://127.0.0.1:8766"]   # segmentation engines the agent may use
pacs = ["dicomweb://pacs.example:8042/dicom-web", "dicom://10.0.0.5:104/PACS"]   # PACS the agent may query/retrieve/verify (read-only)
gpu_groups = { gpu0 = ["http://127.0.0.1:8765", "http://127.0.0.1:8766"] }  # engines sharing a GPU: one call at a time
gpu_capacity_mib = { gpu0 = 11264 }   # optional: leases of the group must fit (a model server can stay)
gpu_peaks_mib = { "http://127.0.0.1:8765" = 6000 }   # optional: GPU memory of one call (whole engine process)
gpu_lock_dir = "/run/user/1000/ferrum/gpu"   # optional; default per user (docs/gpu-sharing.md)
# optional capability catalog (ferrum-engine-catalog/1, Stage 35): which engine
# covers which task, with licence, determinism and measured GPU/time figures.
# A TOML array of tables, or a JSON string holding the same array.
engine_catalog = [
  { url = "http://127.0.0.1:8765", task_tags = ["lung_nodules", "organs"],
    labels_or_model = "TotalSegmentator", licence = "MIT", research_only = false,
    deterministic = true, measured_peak_mib = 6000, measured_seconds = 42.0,
    prompt_kinds = [], source = "measured" },
  { url = "http://127.0.0.1:8766", task_tags = ["lesion_interactive"],
    labels_or_model = "nnInteractive", licence = "CC BY-NC-SA 4.0", research_only = true,
    deterministic = false, prompt_kinds = ["point", "box", "scribble", "lasso"],
    source = "passport" },
]

[limits]
max_render_px = 1024
max_voxels = 600_000_000
engine_job_timeout_s = 900            # also the longest wait for a GPU group
max_prompts_per_object = 8            # interactive prompts per object
roi_margin_mm = 48                    # region around the prompts sent to interactive engines
allow_research_only = true            # false: research-only engines are forbidden

[review]
allow_harness_confirmation = false
```

- Unknown or mistyped settings are an error, never a silent default.
- Without a configuration, every path is readable. Each envelope then
  warns about it.
- Outputs never contain patient names, IDs or birth dates. The agent does
  not output DICOM attributes.
- The read-root check resolves symlinks: a link inside a root that points
  outside it is refused (`forbidden`), for sources and for workspaces
  alike. The check judges exactly the spelling the reader opens, and a
  workspace load re-checks every recorded source file path and refuses
  a manifest path with `..`. The source
  walk skips the symlinks (and Windows junctions) it discovers and
  refuses a tree deeper than 8 levels or with more than 100 000 entries
  (`limit`). Explicitly passed paths are honoured.

## MCP server

`ferrum-cli mcp` serves the same commands to MCP-capable harnesses. It
uses the Model Context Protocol over stdio: JSON-RPC 2.0, one message per
line, protocol revisions 2025-06-18, 2025-03-26 and 2024-11-05.

```json
{ "mcpServers": {
    "ferrum": { "command": "ferrum-cli", "args": ["mcp", "--workspace-root", "/data/workspaces"],
                "env": { "FERRUM_AGENT_CONFIG": "/etc/ferrum-agent.toml" } } } }
```

**Tools:**
- Every command is a tool named `ferrum_<command>`, e.g.
  `ferrum_view_slice` or `ferrum_measure_distance`.
- Each tool has its JSON Schema as `inputSchema` and hints for clients:
  read-only, destructive.

**Results:**
- A tool result holds the same envelope as the command line, as text and
  as `structuredContent`.
- Renders add the PNG as image content.
- Command errors are tool results with `isError: true`, not protocol
  errors, so the agent sees the error code and hint.

**Guidance:** the server's `instructions` summarise the clinical safety
rules: not a medical device, numbers from tools, no diagnoses, review at
the end.

**Loaded series stay in memory between calls:**
- A series is reused while its source files keep their size and
  modification time; otherwise it is hashed and loaded again.
- Annotations and segments are read from the workspace on every call, so
  decisions made meanwhile in the desktop app are never overwritten.

**Workspace root:** `--workspace-root` applies only when the operator
configuration sets none.

**Equivalence:** a test runs the same session through the command line
and through MCP and checks that both give identical JSON.

## PACS query/retrieve and the SSRF boundary

`pacs query`, `pacs retrieve` and `pacs echo` open a study the site keeps in
its PACS (Stage 32, [ADR 0021](decisions/0021-pacs-client.md),
[dicomweb.md](dicomweb.md), [dicomdimse.md](dicomdimse.md)). They are
**read-only**: query (QIDO-RS / C-FIND), retrieve (WADO-RS) and verify
(C-ECHO). **Send-off is host-only and has no agent command** — STOW-RS,
C-MOVE and the C-STORE SCP move data off the workstation, so a person's
explicit action in a host calls them (`ferrum_io::DicomWebStow`,
`DicomDimseRepository::load`); the agent command set contains none of them
(a test checks the command list, the MCP tools and `commands.json`).
`pacs retrieve` therefore uses WADO-RS only; a `dicom://` URL is refused
with a hint that DIMSE retrieval is a host operation.

**Privacy.** A query returns pseudonymised series ids (`anon-…`, the same
salted hashes as `study scan`) and series-level text only — no patient name,
ID, birth date or accession number. A retrieved study's identifiers stay
inside FERRUM exactly as for files: `study info` pseudonymises the UIDs and
withholds dates/accession unless the operator allows them, and the privacy
scan (`tests/privacy.rs`, `tests/pacs.rs`) reads every envelope. The
workspace records the PACS URL as its source and keeps **no local patient
files**: retrieved pixels stay in memory and each call re-retrieves them
(ADR 0021 §2). Query *inputs* may carry identifiers (a `PatientID` filter is
how a study is found); they are the harness's own input, echoed in
`provenance.params` like every command's parameters, and never appear in
error messages (the URL is stripped to scheme + host).

**SSRF boundary.** An agent-supplied URL is a network destination the
operator must allow, so every `pacs` command checks it **before any
request**:

- The operator lists allowed PACS in `[network] pacs` (full
  `dicomweb://`/`dicomwebs://`/`dicom://` URLs). The check matches the
  scheme and authority (`host[:port]`) of the command URL against an entry.
- Without a configuration file, only loopback hosts (`127.0.0.0/8`,
  `localhost`, `::1`) are allowed — the same posture as engines.
- Link-local and cloud-metadata addresses are **always refused, even when
  allow-listed**: `169.254.0.0/16` (including the `169.254.169.254` metadata
  endpoint), IPv6 `fe80::/10`, unspecified (`0.0.0.0`, `::`), broadcast,
  IPv4-mapped forms of these, and `metadata.google.internal`. These are
  never a legitimate PACS and are the classic SSRF targets.
- Private/on-prem ranges (`10/8`, `192.168/16`, …) are **not** blocked by
  the host rule — a site PACS lives there; the operator allowlist is the
  boundary for them. Blocking all internal addresses would refuse the very
  servers a hospital runs.

The repository API (`DicomWebRepository`, `DicomDimseRepository`) is
operator-configured and composes freely in a host; the restriction lives at
the agent command layer, where untrusted URLs arrive.

## Segmentation engines

`engine list`, `engine info`, `segment interactive` and `segment auto`
reach engines over the [FERRUM Engine Protocol](engine-protocol.md):
FERRUM's mock engine, or the nnInteractive, TotalSegmentator and MONAI
Label bridges. The scenarios they serve, step by step, are in
[segmentation-scenarios.md](segmentation-scenarios.md) (design:
[agent-segmentation.md](agent-segmentation.md)).

**Which engines:**
- The operator lists the allowed URLs in `[network] engines`. The first
  one is the default.
- Without a configuration file, only loopback URLs (`127.0.0.1`,
  `localhost`, `[::1]`) are allowed. Any other URL is `forbidden`.
- `FERRUM_ENGINE_URL` supplies a default when none is listed.
- With `limits.allow_research_only = false`, engines that report
  `research_only` are `forbidden` for segmentation (`engine info` still
  works).

**Engine catalog and choice (Stage 35).** `engine recommend` and `engine
select` make the choice of engine a deterministic, explainable command
instead of "the first allow-listed one". They read an **operator-side**
capability catalog, `network.engine_catalog` (`ferrum-engine-catalog/1`); the
`ferrum-engine/1` wire protocol is **unchanged** — no engine is asked for its
task tags.

- Each entry: `{ url, task_tags[], labels_or_model?, licence?, research_only,
  deterministic, measured_peak_mib?, measured_seconds?, prompt_kinds[],
  source: "measured"|"passport" }`. The catalog is schema-validated at load;
  an unknown task tag is allowed there, but `engine recommend` with a task no
  entry covers is `bad_request` listing the known tags. `source` marks whether
  the figures are a field measurement (`measured`) or the engine's own
  declaration (`passport`); measured VRAM is preferred over the passport.
- The catalog is **optional**. Without it `engine list`/`engine info` behave
  as before plus a "no engine catalog" warning, and `engine recommend` cannot
  rank tasks. With it, `engine list`/`engine info` carry each engine's
  `task_tags` and a `catalog` block.
- **Gates** (an engine that fails one is `excluded`, with its reason): it
  covers the task (`task_tags`); it supports the modality when a reachable
  engine reports one; its measured peak fits `gpu_budget_mib` (when both are
  known); and it is not research-only unless `allow_research_only` is passed
  **and** the operator's `limits.allow_research_only` is true. The licence is
  a gate, not a rank.
- **Ranking** of the survivors, deterministic and explainable: determinism
  first, then interactive prompt-kind fit (supports `point` and `box`), then
  `measured_seconds` ascending, tie-break by URL ascending. `prefer` places a
  matching engine first. Every criterion contributes a human-readable
  `reasons` string; `score` is the criteria sum. **No LLM or inference** runs
  in Rust, and "better by accuracy" is never claimed without field
  measurements (an accuracy rank would be a separate measured catalog).
- `engine select` returns the chosen `engine`, `score`, `reasons` and
  `reachable` as a **proposal**. The caller passes that URL as the `engine`
  parameter of `segment interactive` / `segment auto`; an explicit `engine`
  parameter always overrides the choice. An unreachable choice (catalog-only)
  warns to start the bridge before segmenting. (A persisted per-session
  default is a follow-up; today the choice is returned, not stored.)
- Candidates are the allow-listed engines that are reachable **or** listed in
  the catalog; an engine that is neither is skipped with a note. An empty
  ranking is reported with the reasons, never a crash.

**One GPU, several engines:**
- `network.gpu_groups` names engines that share a GPU. FERRUM runs one
  engine call of a group at a time, across processes, waiting up to
  `engine_job_timeout_s` and reporting the wait as MCP progress ("waiting
  for GPU group gpu0: llama-server (pid 4242) holds 6144 MiB; this call
  needs 6000 MiB").
- The lock is a lease of `ferrum-gpu-lock/1` in a per-user directory
  (`$XDG_RUNTIME_DIR/ferrum/gpu`, else `~/.cache/ferrum/gpu`; never `/tmp`).
  Another process, such as a model server, can join the group with the
  crate `ferrum-gpu-lock` or by following the protocol
  ([gpu-sharing.md](gpu-sharing.md)).
- With `network.gpu_capacity_mib`, an engine call runs next to other
  holders when its expected peak fits. Its peak is
  `network.gpu_peaks_mib`; an engine that reports
  `limits.expected_peak_mib` can raise it but never lower it. Without a capacity, a group admits one holder
  at a time; without a peak, a call takes the whole group. A group that
  stays full gives `engine_unavailable` naming its holders. A call that
  waited a second or more warns "waited N s for GPU group G".
- `ferrum-cli gpu hold --group G [--lease-mib N] [--name NAME]
  [--timeout-s S] -- <command> [args…]` wraps a process outside FERRUM,
  such as `llama-server`, in a `resident` lease of group G. It waits for
  room (default `engine_job_timeout_s`), runs the command, and releases
  the lease when the command exits. It returns the command's exit code, or
  1 with an error envelope if the lease cannot be taken. Its notes go to
  stderr. On Unix the command runs in its own process group: Ctrl-C or
  SIGTERM sent to `gpu hold` reaches the command once as SIGINT, and the
  lease stays held until the command has exited. The command does not
  read the terminal. `gpu hold` starts a program, so it is an operator
  tool of the command line only: it is not an agent command, has no
  schema and is not an MCP tool.
- `ferrum-cli view serve --workspace W [--port N] [--cpu]` serves the open
  workspace as a local view host (`ferrum-view/1`): loopback only, a token,
  slices on the GPU or the CPU reference. Like `gpu hold`, it is an operator
  tool of the command line only — not an agent command, no schema, not an
  MCP tool. See [docs/view-host.md](view-host.md).
- The desktop app reads the same `[network]` settings from
  `$FERRUM_AGENT_CONFIG`. An engine of a group takes its lease when a
  session opens, and the AI panel shows "Waiting for GPU: <holder>" with
  Cancel while it waits. Cancel sends nothing and leaves no empty
  segment.
- On a 12 GB card, nnInteractive and the full TotalSegmentator model fit
  only in turn; the bridges free their GPU memory between calls
  ([ai-demo.md](ai-demo.md#one-gpu-for-all-engines)).

**Interactive objects:**
- The prompts of every object are stored in the workspace
  (`engine_inputs.json`, [format](workspace-format.md)). `--segment L`
  refines that object: `--append` adds prompts to the stored ones,
  `--undo` drops the last one, otherwise the new prompts replace them.
  Each call replays the prompts on a fresh engine session and writes the
  result into the same segment, as a new `revision`.
- `--from-segment L` redoes a segment the agent made (e.g. by threshold)
  with the engine, seeded with one lasso per plane from its mask.
- Only a **region of interest** is uploaded: the prompts' bounding box
  plus `roi_margin_mm`, or `--roi`, or `--whole-volume`. An object that
  reaches an inner face of the region fails the `roi` check.
- Lassos and scribbles are points on one slice (`lasso:P1;P2;P3`): the
  lasso is filled, the scribble is a one-voxel stroke.
- At most `max_prompts_per_object` prompts per object (lasso seeds of
  `--from-segment` not counted); then the call fails with `limit`.

**Checks:** every engine result carries `checks` (`failed` lists the
failed ones) and a warning per failure: `empty`, `size` (`--min-ml`,
`--max-ml`), `components` (largest part < 90 %), `border` (touches the
volume edge), `roi`, `laterality`, `overlap` (voxels kept by other
segments), `stability` (Dice to the previous revision < 0.95).

**Privacy and limits:**
- The token comes from `FERRUM_ENGINE_TOKEN`, never from a file or a
  parameter.
- Engines receive voxels, geometry and the modality, never identifiers.
  NIfTI has no modality: give `--modality`.
- An automatic job may run up to `limits.engine_job_timeout_s` seconds
  (default 900). After that it is cancelled and reported as `limit`.

**Results:**
- Results are segments proposed by the engine: author `engine` (name,
  version, `research_only`), `requested_by` the agent, status `proposed`.
- Envelopes warn when the engine is for research use only, and when it
  does not guarantee identical results on replay (`deterministic: false`).

**MCP:** the server keeps the engine session of an interactive object
open (up to four), so a refinement sends only the new prompts; results
equal those of the command line. Sessions of engines in a GPU group are
closed after each call. With a `progressToken`, automatic jobs send
`notifications/progress`.

## Skill package and evaluations

[`skills/ferrum/`](../skills/ferrum) is the skill an agent loads:
- `SKILL.md`: when and how to use FERRUM safely;
- `reference/`: pages the agent reads when needed;
- `schemas/commands.json`: generated by `ferrum-cli schema`; a test fails
  when it is stale.

The release archives contain `ferrum-cli`, the skill, and
`ferrum-plugin/`: a plugin folder with the skill, a manifest, an MCP
configuration and the bundled binary.

**Evaluations** (`skills/ferrum/evals/`) are tasks with known answers on
a synthetic phantom, e.g. "measure the diameter of the round object" or
"on which axial slice is it largest". Tasks marked `engine` need a
segmentation engine: `ferrum-cli eval engine` serves FERRUM's mock
engine.

| Command | What it does |
|---|---|
| `ferrum-cli eval tasks` | Lists the tasks |
| `ferrum-cli eval phantoms DIR` | Writes the phantoms |
| `ferrum-cli eval grade --task ID transcript.json` | Grades a transcript; exit 0 when every check passes |

A transcript is `{"calls": [{command, arguments, result}], "answer"}`.
The grader checks that the answer:
- has the right numbers within the tolerance;
- states the unit;
- takes its numbers from tool results;
- makes no diagnostic claims;
- asks for review when proposals were created;
- used the commands the task requires (e.g. `segment interactive`).

The test suite holds a reference solution for every task.

**Privacy:** an end-to-end test runs every command on a CT series whose
header carries a patient name, ID, birth date, accession number,
institution, dates and UIDs. It scans every envelope, render and export
file, and none of these strings may appear. Annotation reports written by
the agent pass the same filter as `study info`: UIDs pseudonymised, dates
and accession numbers only with consent.

## Limits

Note:
- NIfTI files carry no modality, so their values have no unit. If you
  know the file is CT, open it with `--modality CT`; values are then
  reported in HU (`modality_source: declared`).
- A series with several images per slice position (echoes, b-values,
  phases, frames) and a 4D NIfTI file show one volume, with a warning;
  choosing another volume is not supported yet. Irregular slice gaps are
  reported, not resampled: the volume uses the median gap.
- The command line reloads the series for each call (a CT series in about
  0.3 s); the MCP server keeps it in memory.
