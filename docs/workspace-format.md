# Workspace and result formats

FERRUM keeps the results of working on a series in plain files: JSON and
NIfTI, readable by any tool. This page specifies them:

- `ferrum-annotations` v2: measurements and notes;
- `ferrum-segments` v1: metadata of a label map;
- `ferrum-workspace` v1: a directory that ties results to their source
  data;
- provenance: who created an item and whether a person confirmed it;
- DICOM export: Segmentation and a measurement report for PACS.

They are implemented in `ferrum-io` (`annotations.rs`, `segments.rs`,
`workspace.rs`). The agent skill ([agent-skill.md](agent-skill.md)) and,
later, the desktop review queue build on them.

## 1. Provenance

Every annotation and segment carries a provenance object. Results of
agents and segmentation engines are **proposals** until a person reviews
them, so a proposal is never mistaken for a finding.

```json
{
  "author": { "kind": "engine", "name": "TotalSegmentator", "version": "2.18.0 (total)", "research_only": false },
  "status": "proposed",
  "created": "2026-10-01T12:00:00Z",
  "reviewed_by": null,
  "reviewed": null
}
```

| Field | Values |
|---|---|
| `author.kind` | `human` (drawn in the viewer), `agent` (with `id` from the harness, or `null`), `engine` (with `name`, `version`, `research_only`) |
| `status` | `proposed`, `confirmed` or `rejected` |
| `created` | RFC 3339 UTC time, or `null` if unknown |
| `reviewed_by` | who confirmed or rejected the item, or `null` (the viewer does not ask for a name) |
| `reviewed` | when, or `null` |
| `requested_by` | optional: who asked the author for the item, e.g. `{ "kind": "agent", "id": "run-1" }` for an engine segment the agent asked for; written only when set |

Rules:
- Items drawn in the viewer (including regions of the region tool) are
  `human`, `confirmed`.
- AI results start as `engine`, `proposed`:
  - **Accept** under *Segmentation → AI engine* confirms the current object;
  - **Confirm**, **Reject** and **Reopen** in the *Segments* and
    *Annotations* lists review any item.
  - The author stays the engine after review.
- A missing or `null` provenance means `human`, `confirmed`, which is
  what files written before provenance existed describe.
- Agents may change their own items and engine segments they requested
  (`requested_by.kind = agent`) until a person confirms them; a change
  sets the item back to `proposed`.

## 2. `ferrum-annotations` v2

Written by *Export annotations* and into workspaces. Version 2 adds
`provenance` to each annotation; readers accept versions 1 and 2.

```json
{
  "format": "ferrum-annotations",
  "version": 2,
  "generator": "FERRUM 0.5.0",
  "source": { "name": "lung_053", "path": "/data/lung_053" },
  "study": { "study_instance_uid": "…", "series_instance_uid": "…", "modality": "CT", "…": "…" },
  "volume": { "dims": [512, 512, 252], "spacing_mm": [0.78, 0.78, 1.25], "frame": "LPS voxel grid: …" },
  "coordinates": { "…": "explanations of the coordinate fields" },
  "annotations": [
    {
      "id": 0, "name": "Nodule A", "type": "Distance",
      "plane": "axial", "slice_index": 119, "slice_number": 120,
      "value": 14.2, "unit": "mm", "text": null,
      "points_mm": [[120.4, 98.0], [131.1, 107.3]],
      "points_voxel": [[153.9, 125.1, 119.0], [167.6, 137.1, 119.0]],
      "provenance": { "author": { "kind": "human" }, "status": "confirmed", "created": "2026-10-01T12:00:00Z", "reviewed_by": null, "reviewed": null }
    }
  ]
}
```

| Field | Meaning |
|---|---|
| `type` | `Distance` (2 points), `Angle` (3: arm, vertex, arm), `Area` (polygon, ≥ 3), `Rectangle` (2 corners), `Text` (1 point + `text`) |
| `plane`, `slice_index` | slice the annotation is drawn on; `slice_index` is 0-based, `slice_number` 1-based as shown in the viewer |
| `points_mm` | in-plane millimetres from the top-left corner of the displayed slice, x right, y down. **Readers use these.** |
| `points_voxel` | the same points as continuous voxel coordinates `(i, j, k)`; informative |
| `value`, `unit` | measured value in `mm`, `deg` or `mm2`; informative (recomputed from the points) |

When reading:
- ids, names, slices, geometry and provenance are restored;
- a reader given the volume size rejects a document for another size;
- later annotations get ids above the highest id read.

## 3. `ferrum-segments` v1

A sidecar of a NIfTI label map (`uint8`, one value per segment). It keeps
what NIfTI cannot hold.

```json
{
  "format": "ferrum-segments",
  "version": 1,
  "generator": "FERRUM 0.5.0",
  "segments": [
    { "label": 1, "name": "liver", "color": [230, 85, 75], "visible": true, "opacity": 0.5,
      "voxels": 18234, "volume_ml": 412.7, "provenance": { "…": "…" } }
  ]
}
```

| Field | Meaning |
|---|---|
| `label` | value in the label map, `1..=255`, unique |
| `name`, `color`, `visible`, `opacity` | display settings; defaults: `Segment {label}`, palette colour, `true`, `0.5` |
| `voxels`, `volume_ml` | informative; readers ignore them |
| `provenance` | see §1 |

Labels present in the label map but missing from the sidecar get default
segments.

## 4. `ferrum-workspace` v1

A directory of results for one series. It lies next to the source data,
never inside it, and is created by the agent interface (`study open`) or,
later, by the viewer.

```text
ws/ct1/
├── workspace.json    # manifest (below)
├── annotations.json  # ferrum-annotations v2 (absent when there are none)
├── segments.nii.gz   # label map on the volume grid, with the patient geometry
├── segments.json     # ferrum-segments v1
├── engine_inputs.json  # ferrum-engine-inputs v1 (absent when there are none)
├── renders/          # images written by the agent interface
├── export/           # export bundle (report.json, …) and export report (report/ below)
├── audit.jsonl       # one JSON object per line
├── lineage.jsonl     # ferrum-lineage/1, content history (absent when empty)
└── narration.jsonl   # ferrum-narration/1, demo commentary (absent when empty)
```

```json
{
  "format": "ferrum-workspace",
  "version": 1,
  "generator": "FERRUM 0.5.0",
  "created": "2026-10-01T12:00:00Z",
  "source": {
    "path": "/data/incoming/series-17",
    "series_id": "1.2.840.…",
    "format": "DICOM",
    "files": [ { "path": "IM0001.dcm", "size": 526336, "sha256": "9f2c…" } ]
  }
}
```

**Volume (version 2):** for a series of several volumes (echoes, b-values,
phases, PET frames; [design](multi-volume.md)), `source.series_id` names
the series and `source.volume` the open volume (`<series id>#v=<key>`).
Such a manifest is written as version 2; one without `source.volume` stays
version 1, and a version 1 manifest of a multi-volume series opens volume
1. Opening another volume of the series switches `source.volume`;
annotations and segments stay, because the volumes share the grid.
Readers that know only version 1 refuse version 2 rather than open the wrong volume.

**Lineage (version 3):** the layout adds the optional `lineage.jsonl`
(`ferrum-lineage/1`, Stage 33), the content history of annotations and
segment metadata. A manifest with a volume is written as version 3; readers
accept every version up to 3. The lineage file is optional like the audit
log: a workspace without it opens unchanged, and saving an empty lineage
removes the file.

**Modality:** the manifest may hold `"modality": "CT"`: the modality
declared for a source that carries none (NIfTI) by `study open
--modality`, or by the person in the desktop app's *Image type* dialog,
which writes it here and reads it when it opens the workspace. A DICOM
series keeps its own.

**Sources:**
- Source files are referenced and hashed (SHA-256), never copied or
  modified.
- File paths are relative to `source.path` when they lie below it, and
  absolute otherwise.
- Before working on a workspace, its sources are verified. A missing file,
  or one whose size or hash differs, fails with `source_changed`, so
  results are never shown on data they were not made for.

**Writing:**
- Files are replaced atomically: written as `.partial-<name>` next to the
  target, then renamed.
- Saving an empty annotation set or segmentation removes its files.

**Engine inputs:** `engine_inputs.json` (`ferrum-engine-inputs` v1)
keeps the prompts behind each interactive engine segment, so the agent
can refine the object later by replaying them
([agent-segmentation.md](agent-segmentation.md)).

```json
{ "format": "ferrum-engine-inputs", "version": 1, "generator": "FERRUM 0.5.0",
  "objects": [ { "label": 7, "created": "2026-10-03T10:00:00Z",
                 "engine": "http://127.0.0.1:8765", "engine_name": "nnInteractive", "engine_version": "2.6.0 (nnInteractive_v1.0)",
                 "roi": { "min": [180, 140, 60], "max": [330, 290, 120] }, "revision": 2, "seeds": 0,
                 "prompts": [ { "type": "point", "positive": true, "voxel": [251, 198, 87] },
                              { "type": "box", "positive": false, "min": [200, 150, 87], "max": [300, 260, 88] },
                              { "type": "lasso", "positive": true, "min": [210, 160, 87], "max": [290, 250, 88], "runs": [0, 12, 80, 9] } ] } ] }
```

- Coordinates are voxels of the full grid; boxes are half-open.
- Scribble and lasso masks are `runs`: (start, length) pairs of the inside
  voxels of their box, `i` fastest.
- `roi` is the region uploaded to the engine; `seeds` counts leading
  lasso prompts derived from an earlier mask.
- An entry belongs to the segment with the same `label` and provenance
  `created` time; entries of deleted or replaced segments are ignored and
  dropped on the next save.

**Audit log:** `audit.jsonl` is append-only.
- Each line is a JSON object; a `time` field (RFC 3339) is added first
  when missing.
- The agent interface writes one line per command (command, parameters,
  outputs, hashes). Review decisions are logged there too.
- A decision a host recorded through `ferrum_agent::decisions` (16.7) has
  `"source": "host"`; `params` holds the item (`segment` or `annotation`),
  `by` (the name the host gave), `revision` (the item's revision when it
  was shown) and `shown_sha256` (the host's hash of what it showed). Like
  an agent command's entry, it has `source_sha256` and, for a multi-volume
  series, `volume` (`{"series", "label"}`) at the top level. The entry is
  written before the decision; if writing the decision then fails, a
  second entry with `"ok": false` follows. `.decisions.lock` in the
  workspace serialises decisions of several hosts.

  ```json
  {"time":"…","command":"review confirm","source":"host","params":{"segment":3,"by":"Dr. K. Example","revision":"9a…","shown_sha256":"5f…"},"ok":true,"source_sha256":"c1…"}
  ```

**Content lineage (Stage 33):** `lineage.jsonl` (`ferrum-lineage/1`) is
append-only, one JSON object per revision event of an annotation or a
segment's metadata. It complements the audit log: the audit records commands
and decisions, the lineage records the item's content over time. The mask
voxels are a follow-up and are never stored here. See
[annotation-lineage.md](annotation-lineage.md) and
[ADR 0022](decisions/0022-annotation-lineage.md).

```json
{"item":"annotation","id":3,"rev":2,"time":"2026-11-28T12:00:00Z","event":"revised","actor":{"kind":"human","name":null},"volume":null,"state":{"type":"Distance","plane":"axial","axis":2,"slice_index":119,"name":"Nodule A","text":null,"points_mm":[[120.4,98.0],[131.1,107.3]],"status":"proposed"},"hash":"9a…"}
```

| Field | Meaning |
|---|---|
| `item` | `annotation` or `segment` |
| `id` | annotation id, or segment label |
| `rev` | monotonic per item, 1-based; `created` is revision 1 |
| `event` | `created`, `revised`, `reviewed`, `deleted`, `restored`, `compacted` |
| `actor` | `kind` (`human`/`agent`/`engine`) and an optional operator/host `name` |
| `volume` | the volume key for a multi-volume series, else `null` |
| `state` | the full content snapshot (annotation: type/plane/axis/slice/points_mm/name/text/status; segment: name/color/visible/opacity/status); `null` for a `compacted` marker |
| `hash` | `ferrum-review-revision/1` of the content; links the audit decision |
| `dropped` | for a `compacted` marker: the `{"id","rev"}` pairs removed |

- A `deleted` entry keeps the last state as a tombstone; the history stays
  queryable.
- Compaction keeps every `created`/`reviewed` boundary and the last K per
  item, rewrites the file atomically and appends a `compacted` marker — never
  a silent drop.
- Actor names are operator/host-given; the file passes the identifier scan.

**Narration (Stage 36):** `narration.jsonl` (`ferrum-narration/1`) is
append-only, one JSON object per demo commentary step the agent appends
with `demo narrate` (36.4-a). The view host serves it at
`GET /api/narration` and the browser panel polls it as a feed (36.4-b).
The recorded session and its replay are a later PR (36.4-c).

```json
{"id":1,"phase":"detect","text":"a 4 mm focus in the right upper lobe","ts":"2026-12-01T12:00:00Z","actor":"agent","view_target":{"plane":"axial","slice_index":12},"segment":3}
```

| Field | Meaning |
|---|---|
| `id` | monotonic, 1-based; assigned on append, never reused |
| `phase` | the demo phase (`select`, `detect`, `refine`, `measure`, `report`, …; default `step`) |
| `text` | agent-authored facts and reasoning — no patient identifiers (the privacy scan covers it); non-empty, at most 4096 characters |
| `ts` | RFC 3339, set on append |
| `actor` | who narrated (`agent` for the agent command) |
| `view_target` | optional object: what the step refers to in the view |
| `segment` | optional segment label (1..=255) the step refers to |

- The workspace keeps the last 1024 steps; an over-cap file is rewritten
  atomically (oldest evicted first, by bytes as well as count) and ids stay
  monotonic across evictions.
- The caps are mutually consistent: each step is at most 32 KiB serialised
  (escaped control characters and multi-byte text count), so the worst
  bounded file (~32 MiB) stays below the 48 MiB read cap — a bounded append
  can never grow the file past what the reader accepts.
- Reads are bounded: regular files only (a dangling symlink is refused, not
  treated as absent), at most 48 MiB; a malformed line is an error, never a
  silent skip.
- A step is a proposal, not a decision: it confirms or rejects nothing.
- Concurrent appends are serialised by the workspace lock (the agent takes
  it, as `view set` does).

**Change notifications (16.8):** `ferrum_io::workspace::changes` tells
the agent, the viewer and a host's panels what changed in a workspace.
Changes are computed by comparing the files with the state read before,
so they are the same whichever process wrote them:
- `subscribe(root)` returns a `Subscription`. Every save through
  `Workspace` in this process sends its changes before the save returns,
  together with what other processes changed since the last save. The
  workspace need not exist yet. Dropping the subscription unsubscribes.
  The channel is unbounded, so the host drains it.
- `WorkspaceWatcher::poll()` finds changes made by other processes. It
  reads a file again only when its size, modification time or (on Unix)
  inode changed. A same-size rewrite within the clock's resolution of a
  filesystem with coarse times (FAT, some network mounts) can be missed.
  A label map that changed while `segments.json` did not is held back for
  one poll, because a save may be between its two renames. The watcher
  also reports this process's own saves, so a host that uses both gets
  those twice.

The kinds are:
- a segment added, removed, revised (name, colour, visibility, opacity or
  voxels) or reviewed (new status);
- an annotation added, removed, revised (kind, plane, slice, points, text,
  name) or reviewed;
- the open volume switched, with its key: the part after `#v=` when it
  has the form FERRUM generates (`b1000`, `te80-e2`, `n3`), otherwise
  `other`;
- a file that cannot be read.

Only regular files are read: no symbolic links, FIFOs or devices. JSON
files are limited to 64 MiB and the label map to 2 GiB decompressed, and
only `uint8` label maps are read. An unreadable file is reported once,
and its items keep their last state. Changes hold labels, ids, statuses
and the volume key only. They never hold names, texts, UIDs, paths or the
reviewer.

**Item revision (`ferrum-review-revision/1`):** SHA-256 over, in order,
strings as a u64 little-endian byte length and their UTF-8 bytes, and
integers as u64 little-endian:
- the tag `ferrum-review-revision/1`, the source hash, the open volume's id
  (empty for a single-volume series);
- an annotation: `"annotation"`, its id, type, plane, name, text, unit, the
  slice index, its value with 3 decimals (empty without one), the number
  of points and each point in voxels as `"i,j,k"` with 3 decimals;
- a segment: `"segment"`, its label, its name, its box (min then max, six
  integers) and one byte (0 or 1) per voxel of the box, `i` fastest
  (`"empty"` instead of box and bytes for a segment without voxels).

Review state and display properties (colour, opacity, visibility) are not
part of it. A change of the encoding changes the tag.

**Privacy:**
- The manifest holds paths and hashes only.
- `annotations.json` copies the study identification (UIDs, date,
  description) from the source header, as the annotation export does.
- `narration.jsonl` holds agent-authored facts and reasoning only — no
  patient identifiers; the privacy scan covers the text (Stage 36).
- Keep workspaces where the source data may live.

### Metrics report (`export report`, Stage 39)

`export report` writes `export/report/` (it replaces that subdirectory only;
`export bundle` still replaces all of `export/`). Every file carries a
SHA-256 in the command's envelope, and the identifier scan covers them all.

| File | Content |
|---|---|
| `report.json` | structured facts (`ferrum-metrics-report` v1): a de-identified `study` header (modality, dims, spacing, value unit, slice counts — no name, id, birth date, accession, UID, date or description), the `metrics table` (`profile`, `params`, `unit`, `columns`, `rows`), and per row a facts-only `narrative`, the review `provenance`, optional `solid`/`pleura` measurements and a `key_image` reference; `disclaimer`, `unconfirmed_items` |
| `report.md` | the same report as Markdown (the table, per-segment descriptions, `![...](key-<label>.png)` images, the disclaimer) |
| `report.html` | self-contained HTML: inline CSS, the table and descriptions, key images embedded as base64 data URIs — no external resources |
| `key-<label>.png` | a CPU-rendered axial slice at the segment's largest slice (the `view slice` path), the visible segments outlined; a source flagged `BurnedInAnnotation` is masked first (Clean Pixel Data, the conservative whole-volume mask) so burned-in identifiers never leave FERRUM — the `key_image.mask` block records what was applied |

The narrative is descriptive facts only — size, density, shape, location,
optional solid share and distance to a target segment, review status, warnings.
A segment with no voxels is skipped with a warning. Caller-supplied title/names
are echoed and neutralized (control characters and HTML escaped, the bundle's
trust model); the CSV guards formula-like text cells. It carries
**no diagnosis, likelihood, category, stage or treatment wording** in
FERRUM-authored text: clinical interpretation is a separate harness skill
(variant A, Stage 39.3) outside FERRUM. The report writer formalises the
`Exporter` notion minimally as a trait in `ferrum-agent` (`commands/report.rs`);
no new dependency and no `ferrum-domain` I/O port are added here.

## 5. DICOM export

`export bundle` with the `dicom` format writes two DICOM objects next to
the JSON report, so results can be stored in a PACS and read by DICOM
viewers. Implemented in `ferrum-io` (`dicom/export.rs`).

| File | Object |
|---|---|
| `segmentation.dcm` | Segmentation (SEG, `1.2.840.10008.5.1.4.1.1.66.4`), binary |
| `measurements.dcm` | Comprehensive 3D SR (`1.2.840.10008.5.1.4.1.1.88.34`), TID 1500 *Imaging Measurement Report* |

**Segmentation:**
- One segment per FERRUM segment with voxels, numbered from 1 in label
  order; the FERRUM label is in the segment description.
- One frame per segment and slice that holds it, on the volume grid:
  rows along `j`, columns along `i`, 1-bit pixels.
- Shared groups: pixel spacing and orientation; per-frame groups:
  position, segment number and, when source UIDs are kept, the source
  image of the slice (Derivation Image).
- Algorithm type from the author: `MANUAL` (human), `SEMIAUTOMATIC`
  (agent) or `AUTOMATIC` (engine, with its name and version).
- Category and type are generic (*Anatomical Structure*, *Tissue*): FERRUM
  does not know what a segment is.
- Display colour as CIELab.

**Measurement report** (TID 1500):
- Observer: device *FERRUM*; language en-US; procedure *Imaging
  procedure*.
- One Measurement Group (TID 1501) per distance, area or rectangle: a
  *Length* (mm) or *Area* (mm²) inferred from a 3D polyline or polygon in
  patient coordinates on the frame of reference of the segmentation.
  Angles and text notes are not exported.
- One Volumetric ROI group (TID 1411) per exported segment: *Referenced
  Segment* in the SEG, the source series, and *Volume* in ml.
- Every group has a tracking identifier (the item's name) and a stable
  tracking UID.
- `VerificationFlag` is `UNVERIFIED`; `CompletionFlag` is `PARTIAL` while
  any item is unconfirmed.

**Review status:**
- Rejected items are left out of both objects.
- Proposed items are exported and marked: in the segment description
  (`proposed by engine …; unconfirmed`) and, in the report, by a code in
  FERRUM's private scheme `99FERRUM`:

| Concept | Values |
|---|---|
| `(review-status, 99FERRUM, "Review status")` | `proposed`, `confirmed`, `rejected` |
| `(provenance, 99FERRUM, "Provenance")` | text: author and reviewer |

**Privacy:** what is copied from the source follows the operator's
configuration (`ferrum-agent.toml`):

| Setting | Off (default) | On |
|---|---|---|
| `expose_identifiers` | patient name and ID empty, `PatientIdentityRemoved` = `YES` | patient name, ID, sex, accession number, study ID copied |
| `expose_dates` | study date and time empty | copied (and the birth date, with identifiers) |
| `pseudonymise_uids` | study, series and frame-of-reference UIDs replaced by salted hashes (`2.25.…`); source images not referenced | source UIDs kept; frames reference their source images |

Sources that are not DICOM (NIfTI) get a new study and frame of
reference; patient attributes stay empty.

**Validation:** the objects are read back with
[highdicom](https://github.com/ImagingDataCommons/highdicom) in CI
(`scripts/validate_dicom_export.py`).
