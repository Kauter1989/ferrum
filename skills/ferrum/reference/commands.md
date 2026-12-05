# Commands

Each command is an MCP tool named `ferrum_<command>` (spaces become
underscores) and a `ferrum-cli` sub-command. The parameters are listed in
`../schemas/commands.json`. On the command line, points are written:
- `v:i,j,k` for a voxel;
- `mm:x,y,z` for patient millimetres;
- `r-0001:x,y` for a pixel of an earlier render.

## Study
| Command | Key parameters | Returns |
|---|---|---|
| `study scan` | `paths` | series: pseudonymised id, format, modality, dims, description; one entry per volume of a multi-volume series, with `group` (its series) and `volume` (`number`, `count`, `label`, `complete`, `b_value`, `echo_time_ms`, `echo_number`, `temporal_position`, `frame_time_s`) |
| `study open` | `workspace`, `path`, `series?` (a series or volume id; another volume of the workspace's series switches to it, keeping segments and annotations), `modality?` (for NIfTI, e.g. `CT`) | dims, spacing, LPS origin and direction, value unit, slice counts, window presets; `warnings` when the series could not be shown as stored (one volume of several, irregular or assumed spacing) |
| `study info` | `workspace` | the same, plus annotation and segment counts with pending reviews; `volume` and `volumes` of a multi-volume series (value provenance names the `volume`) |

## Looking
| Command | Key parameters | Returns |
|---|---|---|
| `view slice` | `plane`, `slice_number` or `at`, `window?` (default: the series' own, else 0.5–99.5 % of the values), `size?`, `overlays?` (`segments`), `segment_style?` (`outline`, `fill`, `fill_outline`), `segment_opacity?`, `masked?`, `masks?` (voxel boxes), `ocr?` (Clean Pixel Data) | PNG + sidecar with `pixel_to_voxel`, `pixel_to_patient_mm`; with `masked`, a `mask` block; with `ocr`, an `ocr` block (skipped/detected/failed — never silently passed) |
| `view montage` | `plane`, `from?`, `to?`, `step?`, `columns?`, `window?` | grid of labelled slices, one mapping per tile |
| `view mpr` | `at`, `window?` | axial, coronal and sagittal through a point, crosshair |
| `view volume` | `mode` (`mip`, `isosurface` + `threshold`, `transfer_function` + `preset`), `view` | 3D render; no pixel mapping |

## Driving the view
| Command | Key parameters | Returns |
|---|---|---|
| `view state` | `workspace` | the current view state (`component`, `plane`, `slice_index`, `window`, `overlays`, `selected_segment`, `tool`, `camera`), its `revision` and `source_hash` |
| `view set` | `workspace`, `state` (the fields above), `source_hash?` (stale → `source_changed`) | the stored state, `revision`, `source_hash`; the live viewer applies it, the person takes over at any time; no decision |
| `view events` | `workspace`, `since?` | the person's events (`point_picked`, `roi_drawn`, `slice_changed`, `window_changed`, `camera_changed`, `plane_changed`, `segments_changed`) after a sequence number, with `next`/`dropped`; no event is a decision |

## Demo narration
| Command | Key parameters | Returns |
|---|---|---|
| `demo narrate` | `workspace`, `text` (agent-authored facts/reasoning, no patient identifiers; non-empty), `phase?` (default `step`), `view_target?` (object: view coordinates only, never paths/UIDs), `segment?` (label 1..=255) | the stored step (`id`, `phase`, `text`, `ts`, `actor`, optional `view_target`/`segment`) and `count`; appended to `narration.jsonl` (`ferrum-narration/1`), served by the view host at `/api/narration` for the panel feed. A proposal, never a decision; the last 1024 steps are kept, ids monotonic |

## Measuring
| Command | Key parameters | Returns |
|---|---|---|
| `probe` | `point` | value of the nearest voxel, unit, point in all forms |
| `stats` | one of `box {min, max}`, `sphere {center, radius_mm}`, `segment` (optionally with `box`: the part inside it), `annotation` | voxels, volume ml, mean, std, min, max, percentiles |
| `profile` | `from`, `to`, `samples?` | values along the line with distances |
| `measure distance` | `points` (2) | mm, uncertainty ± one voxel spacing |
| `measure angle` | `points` (3, vertex in the middle) | degrees |
| `measure area` | `points` (≥ 3, planar) | mm² |

## Recording
| Command | Key parameters | Returns |
|---|---|---|
| `annotate add` | `kind` (`distance`, `angle`, `area`, `rectangle`, `text`), `plane`, `points` on one slice, `name?`, `text?`, `agent?` | the annotation, proposed |
| `annotate nodule` | `segment`, `to?` (lung/pleura label), `solid_min?`, `name?` (≤ 4096 chars), `kinds?` (`long_axis`, `short_axis`, `pleura`, `summary`), `agent?` | the measurement package (Stage 38): Distance lines for the axial long/short axis on the segment's largest axial slice, a Distance to the pleura (the closest points of `segment distance`, drawn in-plane on the lesion-side slice; only with `to`), and a Text label with the key numbers (mean diameter, ml, pleura mm, solid share) — facts from voxels, **no category/stage/diagnosis**. All `proposed`, agent provenance, lineage. Idempotent: named `Nodule <name> long axis`/`short axis`/`to pleura`/`summary`; a re-call updates the same-named ones (new revision, current slice), never duplicates; only your own unconfirmed items. Returns the annotations, `created`/`updated` counts and `measurements` |
| `annotate move` | `id`, `points` (on the annotation's own slice) | replaces the geometry of an annotation you created (parity with the desktop Move tool): distance 2, angle 3, area ≥ 3, rectangle 2, text 1 (text kept); the slice cannot change; a `revised` lineage entry; only your own (a person's or a confirmed one is `forbidden`) |
| `annotate list`, `annotate rename`, `annotate delete` | `id`, `name` | annotations with provenance; only your own can change |
| `segment threshold` | `seed`, `min`, `max`, `max_ml?`, `name?`, `agent?` | a proposed segment with voxels and ml |
| `segment list`, `segment rename`, `segment delete` | `label`, `name` | segments with ml and provenance; you may change your own and engine segments you asked for |
| `annotation history`, `segment history` | `id?` / `label?` (all when omitted) | read-only content history: ordered revisions with snapshots and the review-revision hash; you never edit or purge it |
| `annotate restore`, `segment restore` | `id`/`label`, `rev`, `agent?` | re-apply a past revision as a new mutation (`restored` entry appended, history never rewritten); annotation geometry/name/text or segment metadata; only your own items |

## Measuring segments
| Command | Key parameters | Returns |
|---|---|---|
| `segment shape` | `segment`, `solid_min` | ml; extent in mm; slice ranges and largest slices; axial long and short axis with end points and slice number; border contact; components; laterality for names with left/right; with `solid_min`, `solid`: the same axes, ml and share of the voxels ≥ that value (you choose the threshold; report it as a measurement, never as a category) |
| `segment distance` | `segment`, `to` | shortest distance in mm from `segment` to the outer surface of `to` (holes filled: a lesion in a lung segment is measured to the lung's border), the two closest points, `inside`, `uncertainty_mm`; measure distances between structures with this, not with picked points; report share, axes and distances as measured, never map them to a nodule category or stage |
| `segment metrics` | `segment`, `profile?` (`quick` or `clinical`), `bin_width?` (HU, default 25), `hu_ranges?` (`[[min, max], …]`, half-open, not overlapping), `describe?` | profile name and version; unit; per feature `value`, `unit` (and `reason` if undefined): size (voxels, mm³, ml, extent per grid axis, centroid in LPS mm, axial long and short axis, largest slices) and first-order HU statistics (mean, std, min, max, range, p5–p95, IQR); `clinical` adds the shape (surface area, compactness, sphericity, principal axes with elongation, flatness and directions, a direction is `null` with a reason when two axes are equally long), the convex hull (volume, area, solidity, convexity), the maximum 3D diameter, and the connectivity (pieces, largest-piece share, cavities and their volume, Euler number, image sides touched; `warnings` name `fragmented`, `has_holes`, `touches_border`) and the HU distribution (skewness and kurtosis, energy, RMS, deviations, histogram entropy and uniformity on `bin_width`, V10/V90/I10/I90 and the `ivh` curve, `hu_ranges` shares with the share outside; the defaults are marked `default` and are not clinical thresholds); `describe` adds each definition. Needs a CT study: declare NIfTI with `study open --modality CT` |
| `segment components` | `segment`, `min_ml?`, `split?` | components (largest first) with centroid, box, ml; `split` makes a segment of each further one |
| `segment compare` | `a`, `b`, `b_workspace?` | Dice, Jaccard, volumes and difference, HD95, Hausdorff, centroid distance |
| `segment edit` | `segment`, `op` (`keep_largest`, `fill_holes`, `restrict_to_box` + `box`, `remove_small` + `min_ml`) | ml before and after |
| `metrics table` | `segments?` (labels; default all), `profile?` (`quick` or `clinical`, default `clinical`), `format?` (`json` default, or `csv`) | every selected segment × the profile's features in one table — the same numbers as `segment metrics`, aggregated. `json`: `{profile{name,version}, params, unit, rows:[{segment, name, provenance{author,status}, features{id:{value,unit,reason?}}, warnings}], columns:[feature ids]}`; `csv`: the same table as text under `csv` (header `segment,name,status,<feature ids with units>`, one row per segment, an undefined value an empty cell, a formula-like text cell prefixed with `'`). A selected segment with no voxels is skipped with a warning. Unknown segment → `not_found`; unknown profile → `bad_request` listing the known. Facts only — no category, stage or diagnosis (clinical interpretation is a separate skill). Needs a CT study for intensity features |

## Segmentation engines
| Command | Key parameters | Returns |
|---|---|---|
| `engine list` | — | every allowed engine: reachable, name, modes, `research_only`, `gpu_group`, `unload`, `resident_mib` (reported by the engine), `expected_peak_mib`; with an operator catalog entry also `task_tags` and a `catalog` block. Without a catalog: a "no engine catalog" warning |
| `engine unload` | `engine` or `group` | asks idle engines to free their GPU memory: per engine `unloaded`, `busy` (open sessions; nothing is stopped), `unsupported`, `unreachable`. Use it when a heavier engine or another program needs the card; the next call reloads the model |
| `engine info` | `engine?` | capabilities (prompts, labels), `deterministic`, `research_only`, licence; with a catalog entry also `task_tags` and a `catalog` block. Without a catalog: a "no engine catalog" warning |
| `engine recommend` | `task`, `modality?`, `gpu_budget_mib?`, `allow_research_only?`, `prefer?` | ranked engines for a task (`engine`, `score`, `reasons[]`) plus `excluded` (with reasons), from the operator catalog (`network.engine_catalog`). Deterministic: capability/modality/VRAM/licence gates, then determinism → prompt-kind fit → measured time → URL. Unknown task → `bad_request` listing known tags; no match → empty list. No LLM/inference |
| `engine select` | `task`, `modality?`, `gpu_budget_mib?`, `allow_research_only?`, `prefer?` | recommend + pick the top (or `prefer`): the chosen `engine`, `score`, `reasons`. Pass it as `engine` to `segment interactive`/`segment auto`; an explicit `engine` overrides it. No match → `not_found` |
| `segment interactive` | `prompts` (`point`, `box`, `scribble`/`lasso` with `points` on one slice), `name?`, `segment?` + `append?`/`undo?`, `from_segment?`, `roi?`/`whole_volume?`, `min_ml?`/`max_ml?`, `modality?`, `agent?`, `engine?` | the segment (new or refined), `revision`, `roi`, `checks` |
| `segment auto` | `labels?`, `name_prefix?`, `modality?`, `agent?`, `engine?` | one segment per structure found, each with `checks` |

Engines are separate programs (e.g. nnInteractive, TotalSegmentator, MONAI
Label bridges). The operator decides which ones you may use. Say "research
use only" when the engine is marked so. Workflows: `segmentation.md`.

To choose an engine for a task, use `engine recommend` (or `engine select` to
pick one) rather than assuming the first engine. They read the operator's
capability catalog (`network.engine_catalog`); without it the choice cannot be
ranked. Show the `reasons`, and when only a research-only engine fits, ask the
user before passing `allow_research_only`. Pass the chosen URL as `engine` to
the segment command; an explicit `engine` always wins. Never claim an engine
is "more accurate" without field measurements.

## Review and hand-off
| Command | Key parameters | Returns |
|---|---|---|
| `review list` | — | proposed annotations and segments |
| `review confirm`, `review reject` | `annotation` or `segment`, `by` | only if the operator allows harness review |
| `export bundle` | `formats`: `ferrum` (default), `dicom`; `deidentify`: `basic` (PS3.15 Basic Profile, DICOM objects); `deid_options`: `retain_uids`, `retain_dates_modified`, `clean_descriptors`, `retain_device_identity`, `retain_institution_identity`, `retain_patient_characteristics`; `lineage`: `true` copies lineage.jsonl (Stage 33) | `export/`: report.json; annotations.json, segments.nii.gz + .json (ferrum); segmentation.dcm + measurements.dcm (dicom); lineage.jsonl with `lineage`; SHA-256 each; with `deidentify` the DICOM objects are de-identified (File Meta replaced) |
| `export report` | `formats?`: `html`, `md`, `json` (default `html`+`json`); `segments?` (labels; default all), `profile?` (`quick`/`clinical`, default `clinical`), `title?`, `solid_min?` (HU; the solid share, a measurement), `to?` (target label for the distance to its surface) | `export/report/` with SHA-256 each: a human-readable physician report — a de-identified header (modality as a code, dims, spacing, value unit; no patient identifiers), the `metrics table`, a per-segment narrative **from facts only** (size long/short/mean mm, volume mL, mean density, sphericity/solidity, centroid and largest axial slice, optional solid share and distance to a target segment, review status, warnings), a key image (CPU-rendered axial slice at each segment's largest slice; base64-inline in HTML, a PNG file in md/json; a source flagged `BurnedInAnnotation` is masked first — Clean Pixel Data — so burned-in identifiers never leave FERRUM) and a disclaimer (not a medical device; proposals until a qualified person confirms; research use only where flagged). A segment with no voxels is skipped with a warning. `html` is self-contained (inline CSS, no external resources); `json` is the structured facts (`ferrum-metrics-report`). Caller-supplied title/names are echoed and neutralized (the bundle's trust model). **No diagnosis, likelihood, category, stage or treatment wording** in FERRUM-authored text — clinical interpretation is a separate harness skill (variant A) outside FERRUM. The identifier scan covers every file |

## PACS (read-only)
| Command | Key parameters | Returns |
|---|---|---|
| `pacs query` | `url` (`dicomweb://host[:port]/root?Keyword=value`, `dicomwebs://` HTTPS, or `dicom://host[:port]/CALLED-AE?Keyword=value`) | series: pseudonymised id, format, modality, dims, series-level description (QIDO-RS or C-FIND). No patient name/ID/birth date/accession. Keywords: PatientID, PatientName, AccessionNumber, StudyInstanceUID, SeriesInstanceUID, StudyDate, Modality, StudyDescription, SeriesDescription, SeriesNumber; limit/offset |
| `pacs retrieve` | `workspace`, `url` (dicomweb:// or dicomwebs://), `series?` (id from pacs query when several) | opens the series into the workspace over WADO-RS and describes it (dims, spacing, unit, …). Pixels stay in memory; the workspace records the URL, no local patient files. DIMSE retrieval (C-MOVE) is host-only |
| `pacs echo` | `url` (`dicom://host[:port]/CALLED-AE`) | `reachable: true` when the node answers C-ECHO |

The operator allows PACS in `network.pacs`; without a configuration only
loopback hosts are allowed, and link-local/metadata addresses
(169.254.169.254, …) are always refused (SSRF). **Send-off (STOW/C-MOVE/
C-STORE) is host-only and is not a command** — a person hands results back
from the host. See `docs/agent-cli.md` §PACS.

## Examples
```bash
ferrum-cli study open -w ct1 /data/incoming/lung_053.nii.gz
ferrum-cli pacs query "dicomweb://127.0.0.1:8042/dicom-web?PatientID=123&Modality=CT"
ferrum-cli pacs retrieve -w ct1 "dicomweb://127.0.0.1:8042/dicom-web?StudyInstanceUID=1.2.3"
ferrum-cli pacs echo "dicom://127.0.0.1:104/PACS"
ferrum-cli view montage -w ct1 --plane axial --window lung
ferrum-cli view slice -w ct1 --plane axial --slice-number 120 --window lung
ferrum-cli probe -w ct1 r-0002:412,318
ferrum-cli measure distance -w ct1 r-0002:400,310 r-0002:431,322
ferrum-cli segment threshold -w ct1 --seed r-0002:412,318 --min -100 --max 200 --max-ml 50 --name "Nodule"
ferrum-cli engine info
ferrum-cli engine recommend lung_nodules --modality CT --gpu-budget-mib 8000
ferrum-cli engine select lung_nodules --modality CT --gpu-budget-mib 8000
ferrum-cli segment interactive -w ct1 --name "Nodule" --agent run-1 +r-0002:412,318
ferrum-cli segment interactive -w ct1 --segment 3 --append -r-0002:430,340
ferrum-cli segment interactive -w ct1 --segment 3 --undo
ferrum-cli segment interactive -w ct1 --name "Lesion" "lasso:r-0002:400,300;r-0002:430,300;r-0002:430,330"
ferrum-cli segment shape -w ct1 3
ferrum-cli segment auto -w ct1 --label liver --label spleen --name-prefix ts/
ferrum-cli segment compare -w ct1 4 9
ferrum-cli demo narrate -w ct1 "a 4 mm focus in the right upper lobe" --phase detect --segment 3
ferrum-cli export bundle -w ct1
```
