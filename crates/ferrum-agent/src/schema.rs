//! JSON Schemas (draft 2020-12 subset) of every command's parameters.
//!
//! The MCP server publishes them as tool input schemas, `ferrum-cli schema`
//! prints them, and [`validate`] checks every call before it runs, so a
//! misspelt parameter is an error instead of being ignored.

use serde_json::{json, Map, Value};

const POINT_HINT: &str =
    r#"points are {"voxel": [i, j, k]}, {"patient_mm": [x, y, z]} or {"render": "r-0001", "pixel": [x, y]}"#;

fn obj(props: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": props, "required": required, "additionalProperties": false })
}

fn numbers(n: usize, description: &str) -> Value {
    json!({ "type": "array", "items": { "type": "number" }, "minItems": n, "maxItems": n, "description": description })
}

/// A point in one of the three accepted forms.
pub fn point(description: &str) -> Value {
    json!({
        "description": description,
        "oneOf": [
            obj(json!({ "voxel": numbers(3, "0-based voxel (i, j, k) of the canonical LPS grid; integers are voxel centres") }), &["voxel"]),
            obj(json!({ "patient_mm": numbers(3, "LPS patient millimetres") }), &["patient_mm"]),
            obj(
                json!({
                    "render": { "type": "string", "pattern": "^r-[0-9]+$", "description": "id of an earlier render" },
                    "pixel": numbers(2, "pixel (x, y) of that render; pixel centres lie at +0.5"),
                }),
                &["render", "pixel"],
            ),
        ],
    })
}

fn points(min: usize, description: &str) -> Value {
    json!({ "type": "array", "items": point("a point"), "minItems": min, "description": description })
}

fn workspace() -> Value {
    json!({ "type": "string", "description": "workspace directory; relative paths go below the operator's workspace root" })
}

fn text(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

fn integer(min: u64, description: &str) -> Value {
    json!({ "type": "integer", "minimum": min, "description": description })
}

fn number(description: &str) -> Value {
    json!({ "type": "number", "description": description })
}

fn plane() -> Value {
    json!({ "type": "string", "enum": ["axial", "coronal", "sagittal"], "description": "slice orientation" })
}

fn agent() -> Value {
    text("id of the agent or harness session, recorded in the provenance of what it creates")
}

fn engine_param() -> Value {
    text("engine base URL (default: the first one the operator allows)")
}

fn ws_only() -> Value {
    obj(json!({ "workspace": workspace() }), &["workspace"])
}

fn view_slice() -> (&'static str, Value) {
    (
            "Renders one slice to a PNG with a sidecar mapping pixels to voxels and patient mm. Look with images; take numbers from probe, stats and measure. With masked, burned-in regions are replaced by a solid fill before drawing (Clean Pixel Data); the sidecar's mask block reports what was applied.",
            obj(
                json!({
                    "workspace": workspace(),
                    "plane": plane(),
                    "slice_number": integer(1, "1-based slice number"),
                    "at": point("the slice through this point (instead of slice_number)"),
                    "window": {
                        "description": "window preset or explicit window (default: the series' own, else 0.5–99.5 % of the voxel values, as in the desktop app)",
                        "oneOf": [
                            { "type": "string", "enum": ["full_range", "brain", "soft_tissue", "lung", "bone"] },
                            obj(json!({ "center": number("window centre"), "width": number("window width") }), &["center", "width"]),
                        ],
                    },
                    "size": integer(16, "largest image side in pixels (capped by the operator)"),
                    "overlays": overlays_param(),
                    "segment_style": segment_style_param(),
                    "segment_opacity": segment_opacity_param(),
                    "masked": { "type": "boolean", "description": "mask burned-in regions before drawing (Clean Pixel Data): the masks boxes, else the whole volume when the DICOM BurnedInAnnotation flag is YES, else the OCR-detected regions (with ocr), else nothing (reported in the sidecar's mask block)" },
                    "masks": { "type": "array", "items": corners(), "description": "mask regions as voxel boxes (two inclusive corners, as stats boxes); implies masked" },
                    "ocr": { "type": "boolean", "description": "run the optional OCR bridge check on the render (Clean Pixel Data); detected regions extend the mask when masked. Without a configured bridge ([network] ocr_bridge) the step is skipped and reported in the sidecar's ocr block, never silently passed" },
                }),
                &["workspace", "plane"],
            ),
    )
}

fn window_param() -> Value {
    json!({
        "description": "window preset or explicit window (default: the series' own, else 0.5–99.5 % of the voxel values, as in the desktop app)",
        "oneOf": [
            { "type": "string", "enum": ["full_range", "brain", "soft_tissue", "lung", "bone"] },
            obj(json!({ "center": number("window centre"), "width": number("window width") }), &["center", "width"]),
        ],
    })
}

fn overlays_param() -> Value {
    json!({ "type": "array", "items": { "type": "string", "enum": ["segments"] }, "description": "drawn on top: segments (see segment_style)" })
}

fn segment_style_param() -> Value {
    json!({ "type": "string", "enum": ["outline", "fill", "fill_outline"], "description": "with overlays [segments]: outline (default), translucent fill, or both" })
}

fn segment_opacity_param() -> Value {
    json!({ "type": "number", "minimum": 0, "maximum": 1, "description": "fill opacity for every segment (default: each segment's own opacity)" })
}

type Described = (&'static str, Value);

fn views() -> (Described, Described) {
    let montage = (
        "Renders several slices of one plane as a labelled grid (PNG + sidecar with a mapping per tile). Use it to find where something is, then view slice for detail.",
        obj(
            json!({
                "workspace": workspace(),
                "plane": plane(),
                "from": integer(1, "first slice number (default 1)"),
                "to": integer(1, "last slice number (default: the last)"),
                "step": integer(1, "every n-th slice (default: at most 16 tiles)"),
                "columns": integer(1, "tiles per row (default: a square grid)"),
                "window": window_param(),
                "size": integer(16, "largest image side in pixels (capped by the operator)"),
                "overlays": overlays_param(),
                "segment_style": segment_style_param(),
                "segment_opacity": segment_opacity_param(),
            }),
            &["workspace", "plane"],
        ),
    );
    let mpr = (
        "Renders axial, coronal and sagittal slices through a point side by side, with a crosshair at the point (PNG + sidecar with a mapping per tile).",
        obj(
            json!({
                "workspace": workspace(),
                "at": point("the point the three planes pass through"),
                "window": window_param(),
                "size": integer(16, "largest image side in pixels (capped by the operator)"),
                "overlays": overlays_param(),
                "segment_style": segment_style_param(),
                "segment_opacity": segment_opacity_param(),
            }),
            &["workspace", "at"],
        ),
    );
    (montage, mpr)
}

fn volume_view() -> (&'static str, Value) {
    (
            "Renders the volume in 3D on the CPU from a standard viewpoint (PNG). Shows shape and context; its pixels do not map to voxels, so measure on slices.",
            obj(
                json!({
                    "workspace": workspace(),
                    "mode": { "type": "string", "enum": ["mip", "isosurface", "transfer_function"], "description": "maximum intensity projection (default), shaded isosurface at threshold, or a CT transfer-function preset" },
                    "threshold": number("isosurface value, e.g. 300 for bone in HU"),
                    "preset": { "type": "string", "enum": ["soft_tissue_bone", "lung_vessels", "bone"], "description": "CT transfer-function preset (mode transfer_function)" },
                    "view": { "type": "string", "enum": ["anterior", "posterior", "left", "right", "superior", "inferior"], "description": "viewpoint (default anterior)" },
                    "size": integer(16, "image side in pixels (default 512, capped by the operator)"),
                    "overlays": overlays_param(),
                }),
                &["workspace"],
            ),
    )
}

fn stats() -> (&'static str, Value) {
    (
        "Statistics of the values in one region: voxels, volume in ml, mean, std, min, max, percentiles. A segment together with a box gives the part of the segment inside the box (e.g. a slab of slices).",
        obj(
            json!({
                "workspace": workspace(),
                "box": obj(json!({ "min": point("one corner"), "max": point("the opposite corner") }), &["min", "max"]),
                "sphere": obj(json!({ "center": point("centre"), "radius_mm": number("radius in mm") }), &["center", "radius_mm"]),
                "segment": integer(1, "segment label"),
                "annotation": integer(0, "id of an area or rectangle annotation"),
            }),
            &["workspace"],
        ),
    )
}

/// JSON Schema of the operator-side engine capability catalog
/// (`ferrum-engine-catalog/1`, Stage 35): the `network.engine_catalog` value.
/// Task tags are free strings (an unknown tag is not an error at load);
/// `source` is `measured` (a field benchmark) or `passport` (the engine's own
/// declaration). The `ferrum-engine/1` wire protocol is unchanged.
pub fn engine_catalog_schema() -> Value {
    json!({
        "type": "array",
        "description": "ferrum-engine-catalog/1: per-engine capability records the operator declares",
        "items": obj(
            json!({
                "url": text("engine base URL (ferrum-engine/1); trailing slashes are trimmed"),
                "task_tags": { "type": "array", "items": { "type": "string" }, "description": "tasks this engine covers, e.g. lung_nodules, organs, lesion_interactive" },
                "labels_or_model": text("model or label set, e.g. TotalSegmentator lung_nodules"),
                "licence": text("licence notice shown to the user"),
                "research_only": { "type": "boolean", "description": "results are for research use only" },
                "deterministic": { "type": "boolean", "description": "replaying the same inputs gives identical results" },
                "measured_peak_mib": { "type": "integer", "minimum": 0, "description": "measured GPU peak of one call, in MiB" },
                "measured_seconds": { "type": "number", "minimum": 0, "description": "measured seconds of one call" },
                "prompt_kinds": { "type": "array", "items": { "type": "string" }, "description": "interactive prompt kinds (point, box, scribble, lasso)" },
                "source": { "type": "string", "enum": ["measured", "passport"], "description": "where the figures come from: a field measurement or the engine's passport" },
            }),
            &["url", "task_tags", "research_only", "deterministic", "prompt_kinds", "source"],
        ),
    })
}

/// Schemas of the engine commands.
fn engine_schema(command: &str) -> Option<(&'static str, Value)> {
    Some(match command {
        "engine info" => (
            "Capabilities, labels and licence of a segmentation engine (ferrum-engine/1). Engines marked research_only are for research use only.",
            obj(json!({ "engine": engine_param() }), &[]),
        ),
        "engine list" => (
            "Every engine the operator allows: whether it answers, name, version, modes, research_only, GPU group, whether it can unload, and the GPU memory it reports holding (resident_mib, advisory) and expects per call (expected_peak_mib).",
            obj(json!({}), &[]),
        ),
        "engine unload" => (
            "Asks idle engines to unload their model and free all of their GPU memory, so another program (a local model server) or a heavier engine has room on a shared card. Give engine (one URL) or group (every engine of a GPU group); without either, the default engine. Each engine answers unloaded, busy (it has open sessions or jobs: nothing is stopped), unsupported, unreachable or error (with the message). The next session loads the model again, which takes time. Never touches results.",
            obj(
                json!({
                    "engine": engine_param(),
                    "group": { "type": "string", "description": "a GPU group of the operator configuration (network.gpu_groups)" },
                }),
                &[],
            ),
        ),
        "engine recommend" => (
            "Ranks the allowed engines for a task, deterministically and with a reason per criterion (Stage 35). Needs the operator's capability catalog (network.engine_catalog): an unknown task is bad_request listing the known tags. Gates: the engine must cover the task (task_tags), support the modality when known, and fit the GPU budget (measured peak <= gpu_budget_mib); research-only engines are excluded unless allow_research_only (the operator must also allow them). Survivors are ranked by determinism, then interactive prompt-kind fit, then measured seconds ascending, tie-break by URL; prefer places a matching engine first. No LLM or inference: a pure function of the catalog and the engines' answers. The result lists ranked engines (engine, score, reasons) and excluded ones with their reasons; an empty ranked list is reported, never a crash.",
            obj(
                json!({
                    "task": text("task tag to cover, e.g. lung_nodules (see the catalog / engine list)"),
                    "modality": text("modality the engine must support, e.g. CT (checked against a reachable engine's info)"),
                    "gpu_budget_mib": { "type": "integer", "minimum": 0, "description": "GPU memory budget of one call in MiB; an engine whose measured peak exceeds it is excluded" },
                    "allow_research_only": { "type": "boolean", "description": "include research-only engines (default false; the operator's limits.allow_research_only must also be true)" },
                    "prefer": text("engine URL or name to place first when it passes the gates"),
                }),
                &["task"],
            ),
        ),
        "engine select" => (
            "Runs engine recommend and picks the best engine for a task (the top of the ranking, or prefer when it matches), returning the choice and its reasons (Stage 35). The choice is a proposal: pass the returned engine URL as the engine parameter of segment interactive / segment auto; an explicit engine parameter always overrides it. No engine matches gives not_found with the reasons in engine recommend. Same inputs and gates as engine recommend; no LLM or inference.",
            obj(
                json!({
                    "task": text("task tag to cover, e.g. lung_nodules (see the catalog / engine list)"),
                    "modality": text("modality the engine must support, e.g. CT"),
                    "gpu_budget_mib": { "type": "integer", "minimum": 0, "description": "GPU memory budget of one call in MiB" },
                    "allow_research_only": { "type": "boolean", "description": "include research-only engines (default false; the operator must also allow them)" },
                    "prefer": text("engine URL or name to pick when it passes the gates"),
                }),
                &["task"],
            ),
        ),
        "segment interactive" => (
            "Prompts an interactive engine (points, boxes, scribbles, lassos). A new object becomes a segment proposed by the engine; segment refines an object made earlier (append adds to its stored prompts, undo drops the last); from_segment redoes a segment you made, seeded with lassos from its mask. Only a region around the prompts is uploaded. The result carries quality checks.",
            obj(
                json!({
                    "workspace": workspace(),
                    "engine": engine_param(),
                    "prompts": {
                        "type": "array",
                        "description": "applied in order",
                        "items": {
                            "oneOf": [
                                obj(json!({ "type": { "type": "string", "enum": ["point"] }, "point": point("a voxel of (positive) or outside (negative) the object"), "positive": { "type": "boolean" } }), &["type", "point"]),
                                obj(json!({ "type": { "type": "string", "enum": ["box"] }, "min": point("one corner"), "max": point("the opposite corner"), "positive": { "type": "boolean" } }), &["type", "min", "max"]),
                                obj(json!({ "type": { "type": "string", "enum": ["scribble", "lasso"] }, "points": points(2, "points on one slice: a stroke (scribble) or the outline of a region (lasso, at least 3)"), "plane": plane(), "positive": { "type": "boolean" } }), &["type", "points"]),
                            ],
                        },
                    },
                    "name": text("segment name"),
                    "segment": integer(1, "refine this segment (made by segment interactive)"),
                    "append": { "type": "boolean", "description": "with segment: add the prompts to the stored ones (default: replace them)" },
                    "undo": { "type": "boolean", "description": "with segment: drop the last stored prompt and recompute" },
                    "from_segment": integer(1, "redo this segment (one you made or asked an engine for) with the engine, seeded with lassos from its mask"),
                    "roi": corners(),
                    "whole_volume": { "type": "boolean", "description": "upload the whole volume instead of a region around the prompts" },
                    "min_ml": number("smallest plausible volume (checks.size)"),
                    "max_ml": number("largest plausible volume (checks.size)"),
                    "modality": text("modality sent to the engine (default: the study's; NIfTI has none)"),
                    "agent": agent(),
                }),
                &["workspace"],
            ),
        ),
        "segment auto" => (
            "Runs an automatic engine (e.g. TotalSegmentator) on the study; each structure found becomes a segment proposed by the engine, with quality checks. Existing segments are kept.",
            obj(
                json!({
                    "workspace": workspace(),
                    "engine": engine_param(),
                    "labels": { "type": "array", "items": { "type": "string" }, "description": "structures to segment (default: all; see engine info)" },
                    "name_prefix": text("put before every segment name, e.g. monai/ for a second engine"),
                    "modality": text("modality sent to the engine (default: the study's; NIfTI has none)"),
                    "agent": agent(),
                }),
                &["workspace"],
            ),
        ),
        _ => return None,
    })
}

fn corners() -> Value {
    obj(json!({ "min": point("one corner"), "max": point("the opposite corner") }), &["min", "max"])
}

/// Schemas of the mask-analysis commands.
fn mask_schema(command: &str) -> Option<(&'static str, Value)> {
    let label = || integer(1, "segment label");
    Some(match command {
        "segment shape" => (
            "Shape of a segment from its voxels: volume, extent in mm, slice ranges and largest slices, axial long and short axis with end points, border contact, components and, for segments named left or right, the side it lies on. With solid_min, also the axial long and short axis, volume and share of the segment's voxels at or above that value (the solid part of a part-solid lesion); the caller chooses the threshold, and the result is a measurement, not a classification. Measure segments with this, never from images.",
            obj(
                json!({
                    "workspace": workspace(),
                    "segment": label(),
                    "solid_min": { "type": "number", "description": "measure the voxels of the segment with a value at or above this (HU on CT), e.g. the solid part of a part-solid lesion; no default" },
                }),
                &["workspace", "segment"],
            ),
        ),
        "segment distance" => (
            "Shortest distance in mm from a segment to the surface of another (e.g. a lesion to the pleura or a fissure), from their voxels: the two closest voxel centres with voxel and LPS mm coordinates, whether the segment lies inside the other, and an uncertainty of one voxel spacing. The other segment's holes are filled first, so a lesion inside a lung segment is measured to the lung's border. Measure distances between structures with this, not with picked points.",
            obj(
                json!({
                    "workspace": workspace(),
                    "segment": label(),
                    "to": integer(1, "label of the segment whose surface the distance is measured to"),
                }),
                &["workspace", "segment", "to"],
            ),
        ),
        "segment metrics" => (
            "Quantitative profile of a segment from its voxels and values: size (volume, extent, centroid in LPS mm, axial axes, largest slices), with profile clinical also shape (surface area, compactness, sphericity, principal axes and their directions), and first-order HU statistics (mean, std, min, max, percentiles, range, IQR); clinical adds the distribution of the values (skewness, kurtosis, energy, deviations, histogram entropy and uniformity, intensity-volume histogram) and the share of voxels in HU ranges. The result names the profile and its version and records every parameter. Intensity features need a CT study in HU: a NIfTI file without a declared modality is refused (declare it with study open --modality CT). Never read these numbers off an image.",
            obj(
                json!({
                    "workspace": workspace(),
                    "segment": label(),
                    "profile": { "type": "string", "enum": ferrum_radiomics::PROFILES.iter().map(|p| p.name).collect::<Vec<_>>(), "description": "which features to compute (default quick: size and first-order statistics; clinical adds the shape)" },
                    "describe": { "type": "boolean", "description": "add the definition text of every feature to the result" },
                    "bin_width": { "type": "number", "exclusiveMinimum": 0, "description": "histogram bin width in HU for entropy and uniformity (default 25); bins are [k * width, (k + 1) * width)" },
                    "hu_ranges": {
                        "type": "array",
                        "items": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 },
                        "description": "HU ranges as [min, max] pairs, half-open (min <= value < max), not overlapping, to report the share of voxels in each (profile clinical); omit for the built-in orientation ranges, which are marked as defaults and are not clinical thresholds",
                    },
                }),
                &["workspace", "segment"],
            ),
        ),
        "segment components" => (
            "Connected components (26-connected) of a segment, largest first, with centroid, box and volume. With split, every further component of at least min_ml becomes a new segment; the largest stays.",
            obj(
                json!({
                    "workspace": workspace(),
                    "segment": label(),
                    "min_ml": number("smallest component to split off (default: all)"),
                    "split": { "type": "boolean", "description": "make segments of the components (only segments you created or asked an engine for)" },
                }),
                &["workspace", "segment"],
            ),
        ),
        "segment compare" => (
            "Agreement of two segments: Dice, Jaccard, volumes and their difference, HD95 and Hausdorff distance in mm, centroid distance. b may be in another workspace of the same series (b_workspace).",
            obj(
                json!({
                    "workspace": workspace(),
                    "a": label(),
                    "b": label(),
                    "b_workspace": text("workspace of segment b, opened on the same series (default: this one)"),
                }),
                &["workspace", "a", "b"],
            ),
        ),
        "segment edit" => (
            "Deterministic clean-up of a segment you created or asked an engine for: keep_largest (largest component), fill_holes (enclosed background), restrict_to_box, remove_small (components below min_ml).",
            obj(
                json!({
                    "workspace": workspace(),
                    "segment": label(),
                    "op": { "type": "string", "enum": ["keep_largest", "fill_holes", "restrict_to_box", "remove_small"] },
                    "box": corners(),
                    "min_ml": number("remove_small: smallest component to keep"),
                }),
                &["workspace", "segment", "op"],
            ),
        ),
        "metrics table" => (
            "Every selected segment × the features of one profile in a single table (Stage 39, 39.1-a): the same per-segment computation as segment metrics, aggregated — facts only, no category, stage or diagnosis (clinical interpretation is a separate harness skill outside FERRUM). json (default) gives {profile{name,version}, params, unit, rows:[{segment, name, provenance{author,status}, features{id:{value,unit,reason?}}, warnings}], columns:[feature ids in profile order]}; csv gives the same table as text (header segment,name,status,<feature ids with units>, one row per segment, an undefined value an empty cell, a formula-like text cell prefixed with ') under a csv field. segments selects labels (default: every segment); a selected segment with no voxels is skipped with a warning rather than aborting the table. profile quick or clinical (default clinical). Unknown segment → not_found; unknown profile → bad_request listing the known ones. Intensity features need a CT study in HU (declare NIfTI with study open --modality CT).",
            obj(
                json!({
                    "workspace": workspace(),
                    "segments": { "type": "array", "items": { "type": "integer", "minimum": 1, "maximum": 255, "description": "segment label" }, "description": "segment labels to tabulate (default: every segment of the workspace); a segment with no voxels is skipped with a warning" },
                    "profile": { "type": "string", "enum": ferrum_radiomics::PROFILES.iter().map(|p| p.name).collect::<Vec<_>>(), "description": "which features to compute (default clinical: size, shape, connectivity, statistics and distribution)" },
                    "format": { "type": "string", "enum": ["json", "csv"], "description": "output serialization (default json)" },
                }),
                &["workspace"],
            ),
        ),
        _ => return None,
    })
}

/// Schemas of the view-state commands (`view set/state/events`, Stage 28).
fn view_state_schema(command: &str) -> Option<(&'static str, Value)> {
    Some(match command {
        "view set" => (
            "Sets what the person sees (component, plane, slice, window, overlays, selected segment, tool, camera) by writing the workspace's view-state artifact; the live viewer applies it and the person takes over at any time. source_hash (from view state) is required: a stale one is refused with source_changed. No decision is created.",
            obj(
                json!({
                    "workspace": workspace(),
                    "source_hash": text("the source_hash read with view state; a stale one refuses the set (fail-closed)"),
                    "state": view_state_object(),
                }),
                &["workspace", "state", "source_hash"],
            ),
        ),
        "view state" => (
            "The current view state (component, plane, slice, window, overlays, selected segment, tool, camera) with its revision and the source_hash to pass back to view set.",
            ws_only(),
        ),
        "view events" => (
            "What the person did in the viewer (point_picked, roi_drawn, slice_changed, window_changed, camera_changed, plane_changed, segments_changed), after a sequence number. No event is a decision.",
            obj(json!({ "workspace": workspace(), "since": integer(0, "only events after this sequence number (default 0)") }), &["workspace"]),
        ),
        _ => return None,
    })
}

/// The view-state object of `view set` (`ferrum-view/1`, Stage 28).
fn view_state_object() -> Value {
    json!({
        "type": "object",
        "description": "what the person sees; missing fields keep their default",
        "additionalProperties": false,
        "properties": {
            "component": { "type": "string", "enum": ["slice", "mpr", "volume"], "description": "one slice, the MPR grid, or the 3D view" },
            "plane": plane(),
            "slice_index": integer(0, "0-based slice index, clamped to the volume"),
            "window": obj(json!({ "center": number("window centre"), "width": number("window width (> 0)") }), &["center", "width"]),
            "overlays": obj(
                json!({
                    "segments_shown": { "type": "boolean", "description": "show the segment overlay" },
                    "fill_opacity": { "type": "number", "minimum": 0, "maximum": 1, "description": "fill opacity" },
                    "style": { "type": "string", "enum": ["outline", "fill", "fill_outline"], "description": "how segments are drawn" },
                }),
                &[],
            ),
            "selected_segment": { "type": ["integer", "null"], "minimum": 0, "maximum": 255, "description": "selected segment label, or null" },
            "tool": { "type": "string", "enum": ["pan", "window_level", "probe", "distance", "angle", "area", "rect", "text", "move", "delete", "ai_point", "ai_box", "ai_scribble", "ai_lasso", "region"], "description": "the active tool" },
            "camera": obj(
                json!({
                    "orientation": numbers(4, "quaternion x, y, z, w (normalized; a zero quaternion is refused)"),
                    "distance": number("orbit distance (clamped to the camera's 0.2..10 range)"),
                    "target": numbers(3, "orbit centre in model space"),
                    "fov_y": number("vertical field of view in radians, within (0, pi)"),
                }),
                &["orientation", "distance", "target", "fov_y"],
            ),
        },
    })
}

/// Schema of the demo narration command (`demo narrate`, Stage 36, 36.4-a).
fn demo_schema(command: &str) -> Option<(&'static str, Value)> {
    Some(match command {
        "demo narrate" => (
            "Appends one narration step to the workspace's narration.jsonl (ferrum-narration/1, Stage 36): the agent's commentary for the demo panel feed (the view host serves it at /api/narration). The text is agent-authored facts and reasoning — no patient identifiers; the identifier scan covers it. view_target carries view coordinates only (plane, slice, component, labels) — never paths or UIDs. A step is a proposal, never a decision. Empty text is refused; the workspace keeps the last 1024 steps.",
            obj(
                json!({
                    "workspace": workspace(),
                    "text": text("the commentary: facts and reasoning, no patient identifiers (non-empty, at most 4096 characters)"),
                    "phase": text("demo phase, e.g. select/detect/refine/measure/report (default: step)"),
                    "view_target": { "type": "object", "description": "what the step refers to in the view: view coordinates only (e.g. {\"plane\":\"axial\",\"slice_index\":12}), never paths or UIDs (optional)" },
                    "segment": { "type": "integer", "minimum": 1, "maximum": 255, "description": "segment label the step refers to (optional)" },
                }),
                &["workspace", "text"],
            ),
        ),
        _ => return None,
    })
}

/// The `export bundle` schema (Stage 31 de-identification options).
fn export_schema(command: &str) -> Option<(&'static str, Value)> {
    match command {
        "export bundle" => Some((
            "Writes export/ in the workspace, with SHA-256 of every file: report.json (study, measurements, segments with volumes; unconfirmed items marked) and, by format, annotations.json + segments.nii.gz + segments.json (ferrum) or a DICOM SEG + Comprehensive 3D SR measurement report (dicom). Rejected items are left out of DICOM; proposed ones are marked. With deidentify=basic the DICOM objects are de-identified under the PS3.15 Basic Application Level Confidentiality Profile (the sole privacy gate for them), with the selected deid_options; the File Meta Information is replaced consistently.",
            obj(
                json!({
                    "workspace": workspace(),
                    "formats": { "type": "array", "items": { "type": "string", "enum": ["ferrum", "dicom"] }, "minItems": 1, "description": "formats besides report.json (default [\"ferrum\"])" },
                    "deidentify": { "type": "string", "enum": ["basic"], "description": "de-identify the DICOM objects (SEG/SR) under the PS3.15 Basic Profile (Stage 31); applies to the dicom format" },
                    "deid_options": { "type": "array", "items": { "type": "string", "enum": ["retain_uids", "retain_dates_modified", "clean_descriptors", "retain_device_identity", "retain_institution_identity", "retain_patient_characteristics"] }, "description": "Basic Profile options on top of the default conservative profile; requires deidentify" },
                    "lineage": { "type": "boolean", "description": "also copy lineage.jsonl (the content history of annotations and segment metadata, ferrum-lineage/1) into the bundle (Stage 33); off by default" },
                }),
                &["workspace"],
            ),
        )),
        "export report" => Some((
            "Writes export/report/ in the workspace with SHA-256 of every file (Stage 39, 39.2-a): a human-readable physician report of the metrics table — a de-identified header (modality as a code, dims, spacing, value unit; no patient identifiers), the table from metrics table, a per-segment narrative built from facts only (size long/short/mean mm, volume mL, mean density, shape sphericity/solidity, centroid and largest axial slice, optional solid share and distance to a target segment, review status, warnings), a key image (a CPU-rendered axial slice at each segment's largest slice, the view slice path; a source flagged BurnedInAnnotation is masked first — Clean Pixel Data — so burned-in identifiers never leave FERRUM) and a disclaimer (not a medical device; proposals until a qualified person confirms; research use only where flagged). Formats: html (self-contained, inline CSS and base64 images, no external resources), md, json (structured facts); default [html, json]. segments selects labels (default all; a segment with no voxels is skipped with a warning), profile quick or clinical (default clinical), title names the report. solid_min adds the solid share (the caller's threshold, a measurement, not a classification); to names a target segment for the distance to its surface. Caller-supplied title/names are echoed and neutralized (the bundle's trust model); the no-diagnosis guarantee covers FERRUM-authored text. No diagnosis, likelihood, category, stage or treatment wording — clinical interpretation is a separate harness skill (variant A) outside FERRUM. The identifier scan covers every report file.",
            obj(
                json!({
                    "workspace": workspace(),
                    "formats": { "type": "array", "items": { "type": "string", "enum": ["html", "md", "json"] }, "minItems": 1, "description": "output formats (default [\"html\", \"json\"])" },
                    "segments": { "type": "array", "items": { "type": "integer", "minimum": 1, "maximum": 255, "description": "segment label" }, "description": "segment labels to report (default: every segment of the workspace); a segment with no voxels is skipped with a warning" },
                    "profile": { "type": "string", "enum": ferrum_radiomics::PROFILES.iter().map(|p| p.name).collect::<Vec<_>>(), "description": "which features to compute (default clinical)" },
                    "title": { "type": "string", "maxLength": 4096, "description": "report title (default \"FERRUM metrics report\"; at most 4096 characters); caller-supplied, echoed and neutralized like the bundle's names" },
                    "solid_min": { "type": "number", "description": "also report the share of the segment's voxels at or above this value (HU on CT); the caller's threshold, a measurement, not a classification" },
                    "to": integer(1, "lung/pleura segment label: the distance from each segment to its outer surface (holes filled) is reported"),
                }),
                &["workspace"],
            ),
        )),
        _ => None,
    }
}

/// Schemas of the PACS query/retrieve/verify commands (Stage 32, PR 3).
/// Read-only only: send-off (STOW/C-MOVE/C-STORE) is host-only and has no
/// command (ADR 0021 §5).
fn pacs_schema(command: &str) -> Option<(&'static str, Value)> {
    Some(match command {
        "pacs query" => (
            "Queries a PACS for series (read-only): QIDO-RS over DICOMweb (dicomweb://host[:port]/service-root?keyword=value, dicomwebs:// for HTTPS) or C-FIND over DIMSE (dicom://host[:port]/CALLED-AE?keyword=value). Returns pseudonymised series ids, format, modality, dims and a series-level description — no patient name, ID, birth date or accession number. Query keywords: PatientID, PatientName, AccessionNumber, StudyInstanceUID, SeriesInstanceUID, StudyDate, Modality, StudyDescription, SeriesDescription, SeriesNumber; limit and offset paginate. The operator allows the PACS in network.pacs; without a configuration only loopback hosts are allowed.",
            obj(json!({ "url": text("PACS query URL (dicomweb://, dicomwebs:// or dicom://) with matching keywords") }), &["url"]),
        ),
        "pacs retrieve" => (
            "Retrieves a series from a DICOMweb PACS over WADO-RS into a workspace and describes it (read-only). The pixels stay in memory and are re-retrieved on each call; the workspace records the PACS URL as its source. Give the query URL and, when it returns several series, the series id from pacs query. Retrieval over DIMSE (C-MOVE) is host-only and not an agent command.",
            obj(
                json!({
                    "workspace": workspace(),
                    "url": text("DICOMweb query URL (dicomweb:// or dicomwebs://)"),
                    "series": text("series id from pacs query, when the query returns several"),
                }),
                &["workspace", "url"],
            ),
        ),
        "pacs echo" => (
            "Verifies a classic PACS node with C-ECHO (read-only): dicom://host[:port]/CALLED-AE. Returns reachable true when the node answers the verification.",
            obj(json!({ "url": text("DIMSE node URL (dicom://host[:port]/CALLED-AE)") }), &["url"]),
        ),
        _ => return None,
    })
}

/// Schemas of the read-only content-lineage history commands (Stage 33).
fn lineage_schema(command: &str) -> Option<(&'static str, Value)> {
    Some(match command {
        "annotation history" => (
            "Content history of annotations (all, or one id): ordered revisions with content snapshots and the review-revision hash. Read-only; agents never edit or purge it.",
            obj(json!({ "workspace": workspace(), "id": integer(0, "annotation id (optional; all when omitted)") }), &["workspace"]),
        ),
        "segment history" => (
            "Metadata history of segments (all, or one label): ordered revisions of name/colour/visibility/opacity/status. Read-only; mask voxels are not stored.",
            obj(json!({ "workspace": workspace(), "label": integer(0, "segment label (optional; all when omitted)") }), &["workspace"]),
        ),
        "annotate restore" => (
            "Re-applies a past revision of an annotation as a new mutation (Stage 33): geometry, name and text return to the recorded state; a restored entry is appended, the history is never rewritten. A deleted annotation is re-created under a new id. Only your own annotations; a confirmed one is refused.",
            obj(json!({ "workspace": workspace(), "id": integer(0, "annotation id"), "rev": integer(1, "revision to restore"), "agent": agent() }), &["workspace", "id", "rev"]),
        ),
        "segment restore" => (
            "Re-applies a past metadata revision of a segment as a new mutation (Stage 33): name, colour, visibility and opacity return to the recorded state; the voxel mask and review status are not touched. A deleted segment cannot be restored (mask history is a follow-up). Only segments you created or requested.",
            obj(json!({ "workspace": workspace(), "label": integer(0, "segment label"), "rev": integer(1, "revision to restore"), "agent": agent() }), &["workspace", "label", "rev"]),
        ),
        _ => return None,
    })
}

/// Schemas of the annotation commands (`annotate add|nodule|move|list|rename|delete`).
fn annotate_schema(command: &str) -> Option<(&'static str, Value)> {
    Some(match command {
        "annotate add" => (
            "Adds an annotation on one slice, proposed by the agent for review.",
            obj(
                json!({
                    "workspace": workspace(),
                    "kind": { "type": "string", "enum": ["distance", "angle", "area", "rectangle", "text"] },
                    "plane": plane(),
                    "points": points(1, "points on one slice: distance 2, angle 3, area ≥ 3, rectangle 2 opposite corners, text 1"),
                    "name": text("name shown in the viewer"),
                    "text": text("text of a text annotation"),
                    "agent": agent(),
                }),
                &["workspace", "kind", "plane", "points"],
            ),
        ),
        "annotate nodule" => (
            "Marks a segment as a nodule (Stage 38): Distance annotations for the axial long and short axis on the segment's largest axial slice (the end points of segment shape), a Distance to the pleura when to names the lung/pleura segment (the two closest points of segment distance, drawn in-plane on the lesion-side slice), and a Text label with the key numbers (mean diameter, volume, pleura distance, solid share) — facts from voxels, no category or stage. All proposed by the agent for a person to confirm, with lineage. Idempotent: the annotations are named Nodule <name> long axis / short axis / to pleura / summary; a re-call updates the same-named ones (a new revision) instead of duplicating them, and moves them to the current slice. Only the agent's own annotations are touched; a person's or a confirmed one is refused. kinds selects a subset (default: all that apply; pleura needs to).",
            obj(
                json!({
                    "workspace": workspace(),
                    "segment": integer(1, "segment label of the nodule"),
                    "to": integer(1, "lung/pleura segment label: the distance to its outer surface (holes filled) is drawn; without it there is no pleura line"),
                    "solid_min": { "type": "number", "description": "also measure the voxels of the segment at or above this value (HU on CT) and report their share in the label; the caller's threshold, a measurement, not a classification" },
                    "name": text("base name of the annotations (default: the segment name; at most 4096 characters); keep it stable to refresh the same package across segment renames"),
                    "kinds": { "type": "array", "items": { "type": "string", "enum": ["long_axis", "short_axis", "pleura", "summary"] }, "description": "which annotations to write (default: all that apply; pleura needs to)" },
                    "agent": agent(),
                }),
                &["workspace", "segment"],
            ),
        ),
        "annotate move" => (
            "Replaces the geometry of an annotation the agent created with new points on its own slice (parity with the desktop Move tool): distance 2, angle 3, area ≥ 3, rectangle 2 opposite corners, text 1 (its text is kept). The slice cannot change. A revised lineage entry is appended. Only your own annotations; a person's or a confirmed one is refused.",
            obj(
                json!({
                    "workspace": workspace(),
                    "id": integer(0, "annotation id"),
                    "points": points(1, "the new control points, on the annotation's own slice: distance 2, angle 3, area ≥ 3, rectangle 2, text 1"),
                }),
                &["workspace", "id", "points"],
            ),
        ),
        "annotate list" => ("Lists annotations with values, points and provenance.", ws_only()),
        "annotate rename" => (
            "Renames an annotation the agent created; a person's or a confirmed one is refused.",
            obj(json!({ "workspace": workspace(), "id": integer(0, "annotation id"), "name": text("new name") }), &["workspace", "id", "name"]),
        ),
        "annotate delete" => (
            "Deletes an annotation the agent created; a person's or a confirmed one is refused.",
            obj(json!({ "workspace": workspace(), "id": integer(0, "annotation id") }), &["workspace", "id"]),
        ),
        _ => return None,
    })
}

/// Description and parameter schema of `command`, or `None` if unknown.
pub fn command_schema(command: &str) -> Option<(&'static str, Value)> {
    if let Some(s) = engine_schema(command)
        .or_else(|| mask_schema(command))
        .or_else(|| view_state_schema(command))
        .or_else(|| demo_schema(command))
        .or_else(|| export_schema(command))
        .or_else(|| pacs_schema(command))
        .or_else(|| lineage_schema(command))
        .or_else(|| annotate_schema(command))
    {
        return Some(s);
    }
    let measure = |n: usize, what: &'static str| {
        (what, obj(json!({ "workspace": workspace(), "points": points(n, "the points") }), &["workspace", "points"]))
    };
    Some(match command {
        "study scan" => (
            "Lists the series in files and folders: pseudonymised id, format, modality, size, description. A series with several volumes (echoes, b-values, phases, PET frames) gives one entry per volume, with volume (number, label, keys) and its series as group.",
            obj(json!({ "paths": { "type": "array", "items": text("a DICOM folder or file, or a NIfTI file"), "minItems": 1 } }), &["paths"]),
        ),
        "study open" => (
            "Opens a series into a workspace (created if needed; the source files are hashed) and describes it. Another volume of the series open in the workspace switches to it, keeping segments and annotations. NIfTI files carry no modality: give modality (e.g. CT) so values are taken as Hounsfield units.",
            obj(
                json!({ "workspace": workspace(), "path": text("DICOM folder or NIfTI file"), "series": text("series or volume from study scan, when the source holds several; a series with several volumes opens volume 1"), "modality": text("modality of a source that carries none (NIfTI), e.g. CT; saved in the workspace") }),
                &["workspace", "path"],
            ),
        ),
        "study info" => ("Describes the open study: size, spacing, patient geometry, value unit, window presets, annotation and segment counts, and the open volume and all volumes of a multi-volume series.", ws_only()),
        "view slice" => view_slice(),
        "view montage" => views().0,
        "view mpr" => views().1,
        "view volume" => volume_view(),
        "profile" => (
            "Values along a line between two points (nearest voxel at evenly spaced samples), with distances in mm.",
            obj(
                json!({
                    "workspace": workspace(),
                    "from": point("start"),
                    "to": point("end"),
                    "samples": { "type": "integer", "minimum": 2, "maximum": 2000, "description": "number of samples (default: one per smallest voxel spacing)" },
                }),
                &["workspace", "from", "to"],
            ),
        ),
        "probe" => (
            "Value of the voxel nearest to a point, with unit (HU for CT).",
            obj(json!({ "workspace": workspace(), "point": point("where to probe") }), &["workspace", "point"]),
        ),
        "stats" => stats(),
        "measure distance" => measure(2, "Distance between two points in mm, with an uncertainty of one voxel spacing."),
        "measure angle" => measure(3, "Angle at the second of three points, in degrees."),
        "measure area" => measure(3, "Area of a planar polygon through the points, in mm²."),
        "segment list" => ("Lists segments with voxel count, volume in ml and provenance.", ws_only()),
        "segment threshold" => (
            "Region growing (6-connected) from a seed within a value range; the result is a new segment proposed by the agent. Existing segments are kept.",
            obj(
                json!({
                    "workspace": workspace(),
                    "seed": point("seed point; probe it first"),
                    "min": number("lowest value (e.g. HU)"),
                    "max": number("highest value"),
                    "max_ml": number("refuse regions larger than this"),
                    "name": text("segment name"),
                    "agent": agent(),
                }),
                &["workspace", "seed", "min", "max"],
            ),
        ),
        "segment rename" => (
            "Renames a segment the agent created.",
            obj(json!({ "workspace": workspace(), "label": integer(1, "segment label"), "name": text("new name") }), &["workspace", "label", "name"]),
        ),
        "segment delete" => (
            "Deletes a segment the agent created.",
            obj(json!({ "workspace": workspace(), "label": integer(1, "segment label") }), &["workspace", "label"]),
        ),
        "review list" => ("Lists the annotations and segments waiting for a person's review.", ws_only()),
        "review confirm" | "review reject" => (
            if command == "review confirm" {
                "Confirms an item in the name of a person; only if the operator allows harness review."
            } else {
                "Rejects an item in the name of a person; only if the operator allows harness review."
            },
            obj(
                json!({
                    "workspace": workspace(),
                    "annotation": integer(0, "annotation id"),
                    "segment": integer(1, "segment label"),
                    "by": text("the person who decided"),
                }),
                &["workspace", "by"],
            ),
        ),
        _ => return None,
    })
}

/// Checks `value` against `schema`; the error names the offending path.
pub fn validate(schema: &Value, value: &Value, path: &str) -> Result<(), String> {
    if let Some(alts) = schema["oneOf"].as_array() {
        let ok = alts.iter().filter(|s| validate(s, value, path).is_ok()).count();
        return match ok {
            1 => Ok(()),
            0 if alts.iter().any(|a| a["properties"].get("voxel").is_some()) => {
                Err(format!("{path}: not a point; {POINT_HINT}"))
            }
            0 => Err(format!("{path}: does not match any allowed form")),
            _ => Err(format!("{path}: matches several forms")),
        };
    }
    if let Some(t) = schema["type"].as_str() {
        let fits = match t {
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "number" => value.as_f64().is_some_and(f64::is_finite),
            "integer" => value.is_u64() || value.is_i64(),
            "boolean" => value.is_boolean(),
            _ => true,
        };
        if !fits {
            return Err(format!("{path}: expected {t}, got {value}"));
        }
    }
    if let Some(e) = schema["enum"].as_array() {
        if !e.contains(value) {
            return Err(format!("{path}: {value} is not one of {}", Value::Array(e.clone())));
        }
    }
    if let (Some(min), Some(x)) = (schema["minimum"].as_f64(), value.as_f64()) {
        if x < min {
            return Err(format!("{path}: {x} is below the minimum {min}"));
        }
    }
    if let (Some(max), Some(x)) = (schema["maximum"].as_f64(), value.as_f64()) {
        if x > max {
            return Err(format!("{path}: {x} is above the maximum {max}"));
        }
    }
    if let Some(pattern_ok) = schema["pattern"].as_str().map(|_| value.as_str().is_some_and(is_render_id)) {
        if !pattern_ok {
            return Err(format!("{path}: {value} is not a render id like r-0001"));
        }
    }
    if let Some(a) = value.as_array() {
        validate_array(schema, a, path)?;
    }
    if let Some(o) = value.as_object() {
        validate_object(schema, o, path)?;
    }
    Ok(())
}

fn is_render_id(s: &str) -> bool {
    s.strip_prefix("r-").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn validate_array(schema: &Value, a: &[Value], path: &str) -> Result<(), String> {
    if let Some(min) = schema["minItems"].as_u64() {
        if (a.len() as u64) < min {
            return Err(format!("{path}: needs at least {min} items, got {}", a.len()));
        }
    }
    if let Some(max) = schema["maxItems"].as_u64() {
        if (a.len() as u64) > max {
            return Err(format!("{path}: allows at most {max} items, got {}", a.len()));
        }
    }
    if schema.get("items").is_some() {
        for (i, item) in a.iter().enumerate() {
            validate(&schema["items"], item, &format!("{path}[{i}]"))?;
        }
    }
    Ok(())
}

fn validate_object(schema: &Value, o: &Map<String, Value>, path: &str) -> Result<(), String> {
    for r in schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if o.get(r).is_none_or(Value::is_null) {
            return Err(format!("{path}.{r} is required"));
        }
    }
    let props = schema["properties"].as_object();
    for (k, v) in o {
        match props.and_then(|p| p.get(k)) {
            Some(_) if v.is_null() => {}
            Some(s) => validate(s, v, &format!("{path}.{k}"))?,
            None if schema["additionalProperties"] == false => {
                let known: Vec<&str> = props.map(|p| p.keys().map(String::as_str).collect()).unwrap_or_default();
                return Err(format!("{path}.{k} is not a parameter; known: {}", known.join(", ")));
            }
            None => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_has_a_schema() {
        for name in crate::Agent::commands() {
            let (description, schema) = command_schema(name).unwrap_or_else(|| panic!("{name}"));
            assert!(!description.is_empty());
            assert_eq!(schema["type"], "object", "{name}");
            assert_eq!(schema["additionalProperties"], false, "{name}");
        }
        assert!(command_schema("frobnicate").is_none());
    }

    #[test]
    fn validation_errors_name_the_path() {
        let (_, s) = command_schema("measure distance").unwrap();
        let ok =
            json!({ "workspace": "w", "points": [{ "voxel": [0, 0, 0] }, { "render": "r-0001", "pixel": [1.5, 2] }] });
        assert_eq!(validate(&s, &ok, "params"), Ok(()));
        let cases = [
            (json!({ "points": [] }), "params.workspace is required"),
            (
                json!({ "workspace": "w", "points": [{ "voxel": [0, 0] }, { "voxel": [0, 0, 0] }] }),
                "params.points[0]: not a point",
            ),
            (json!({ "workspace": "w", "points": [{ "voxel": [0, 0, 0] }] }), "needs at least 2 items"),
            (json!({ "workspace": "w", "point": [] , "points": [] }), "params.point is not a parameter"),
            (json!({ "workspace": 3, "points": [] }), "params.workspace: expected string"),
            (
                json!({ "workspace": "w", "points": [{ "render": "x", "pixel": [1, 2] }, { "voxel": [0, 0, 0] }] }),
                "not a point",
            ),
        ];
        for (v, expected) in cases {
            let e = validate(&s, &v, "params").unwrap_err();
            assert!(e.contains(expected), "{e} does not contain {expected}");
        }
        let (_, slice) = command_schema("view slice").unwrap();
        let v = |extra: Value| {
            let mut p = json!({ "workspace": "w", "plane": "axial", "slice_number": 1 });
            p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            validate(&slice, &p, "params")
        };
        assert!(v(json!({ "window": "lung" })).is_ok());
        assert!(v(json!({ "window": { "center": -600, "width": 1500 } })).is_ok());
        assert!(v(json!({ "window": "neon" })).is_err());
        assert!(v(json!({ "slice_number": 0 })).unwrap_err().contains("below the minimum"));
        assert!(v(json!({ "plane": "oblique" })).unwrap_err().contains("is not one of"));
        assert!(v(json!({ "size": 1.5 })).unwrap_err().contains("expected integer"));
        assert!(v(json!({ "overlays": ["labels"] })).is_err());
        assert!(v(json!({ "at": null })).is_ok(), "null means absent");
        assert!(validate(&json!({ "type": "boolean" }), &json!(1), "x").is_err());
        assert!(validate(&json!({ "type": "array", "maxItems": 1 }), &json!([1, 2]), "x").is_err());
        assert!(validate(&json!({ "oneOf": [{ "type": "number" }, { "type": "integer" }] }), &json!(1), "x")
            .unwrap_err()
            .contains("several"));
        assert!(validate(&json!({ "oneOf": [{ "type": "string" }] }), &json!(1), "x")
            .unwrap_err()
            .contains("any allowed form"));
    }
}
