//! Command-line grammar: one sub-command per agent command; each builds
//! the JSON parameters the agent takes.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use serde_json::{json, Value};

use crate::object;

/// FERRUM agent skill: medical image commands with JSON output.
#[derive(Debug, Parser)]
#[command(name = "ferrum-cli", version, about, long_about = None)]
pub struct Cli {
    /// Operator configuration (default: $FERRUM_AGENT_CONFIG).
    #[arg(long, global = true)]
    pub config: Option<PathBuf>,
    /// The command.
    #[command(subcommand)]
    pub command: Command,
}

/// Workspace argument shared by most commands.
#[derive(Debug, Args)]
pub struct Ws {
    /// Workspace directory (relative paths go below data.workspace_root).
    #[arg(long, short)]
    pub workspace: String,
}

/// How segments are drawn with `--overlay segments`.
#[derive(Debug, Args)]
pub struct SegmentDisplay {
    /// outline (default), fill or fill_outline.
    #[arg(long)]
    pub segment_style: Option<String>,
    /// Fill opacity for every segment, 0–1 (default: each segment's own).
    #[arg(long)]
    pub segment_opacity: Option<f64>,
}

impl SegmentDisplay {
    fn fields(&self) -> [(&'static str, Option<Value>); 2] {
        [("segment_style", some(self.segment_style.clone())), ("segment_opacity", some(self.segment_opacity))]
    }
}

/// Agent id recorded in the provenance of created items.
#[derive(Debug, Args)]
pub struct AgentId {
    /// Id of the agent or harness session, recorded in the provenance.
    #[arg(long)]
    pub agent: Option<String>,
}

/// Top-level commands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Studies: scan, open, info.
    #[command(subcommand)]
    Study(Study),
    /// Renders.
    #[command(subcommand)]
    View(View),
    /// Value of the voxel nearest to a point.
    Probe {
        #[command(flatten)]
        ws: Ws,
        /// The point.
        point: String,
    },
    /// Statistics of a region (give exactly one region).
    Stats {
        #[command(flatten)]
        ws: Ws,
        /// Box between two corner points (inclusive).
        #[arg(long = "box", num_args = 2, value_names = ["MIN", "MAX"])]
        bx: Option<Vec<String>>,
        /// Sphere centre (with --radius-mm).
        #[arg(long, requires = "radius_mm")]
        sphere: Option<String>,
        /// Sphere radius in mm.
        #[arg(long)]
        radius_mm: Option<f64>,
        /// Segment label.
        #[arg(long)]
        segment: Option<u64>,
        /// Area or rectangle annotation id.
        #[arg(long)]
        annotation: Option<u64>,
    },
    /// Segmentation engines.
    #[command(subcommand)]
    Engine(EngineCmd),
    /// Values along a line.
    Profile {
        #[command(flatten)]
        ws: Ws,
        /// Start point.
        from: String,
        /// End point.
        to: String,
        /// Number of samples.
        #[arg(long)]
        samples: Option<u64>,
    },
    /// Measurements between points.
    #[command(subcommand)]
    Measure(Measure),
    /// Report, annotations and segments for hand-off.
    #[command(subcommand)]
    Export(Export),
    /// PACS query/retrieve/verify (read-only; send-off is host-only).
    #[command(subcommand)]
    Pacs(Pacs),
    /// Named annotations.
    #[command(subcommand)]
    Annotate(Annotate),
    /// Segments.
    #[command(subcommand)]
    Segment(Segment),
    /// Metrics table: every segment × feature in one table (Stage 39).
    #[command(subcommand)]
    Metrics(MetricsCmd),
    /// Proposed items and review decisions.
    #[command(subcommand)]
    Review(Review),
    /// Demo session commentary (Stage 36).
    #[command(subcommand)]
    Demo(Demo),
    /// Runs any command with JSON parameters (as the MCP server will).
    Run {
        /// Command name, e.g. "view slice".
        command: String,
        /// Parameters as a JSON object.
        #[arg(long, default_value = "{}")]
        params: String,
    },
    /// Lists the command names.
    Commands,
    /// Prints the JSON Schema of one command's parameters (or of all).
    Schema {
        /// Command name, e.g. "view slice".
        command: Option<String>,
    },
    /// Skill evaluations: tasks, phantoms and grading.
    #[command(subcommand)]
    Eval(Eval),
    /// Serves every command as an MCP tool over stdio.
    Mcp {
        /// Workspace root, if the operator configuration sets none.
        #[arg(long)]
        workspace_root: Option<PathBuf>,
    },
    /// Shared GPU groups (operator tool; not an agent command).
    #[command(subcommand)]
    Gpu(Gpu),
}

/// `gpu …`.
#[derive(Debug, Subcommand)]
pub enum Gpu {
    /// Holds a lease of a GPU group while a command (e.g. a model server) runs.
    Hold {
        /// The GPU group (network.gpu_groups).
        #[arg(long)]
        group: String,
        /// The lease in MiB (default: the whole group).
        #[arg(long)]
        lease_mib: Option<u64>,
        /// Holder name in the lock record (default: the program's name).
        #[arg(long)]
        name: Option<String>,
        /// Seconds to wait for room (default: limits.engine_job_timeout_s).
        #[arg(long)]
        timeout_s: Option<u64>,
        /// The command and its arguments, after `--`.
        #[arg(last = true, required = true)]
        command: Vec<std::ffi::OsString>,
    },
}

/// `study …`.
#[derive(Debug, Subcommand)]
pub enum Study {
    /// Lists the series in files and folders.
    Scan {
        /// Files or folders.
        #[arg(required = true)]
        paths: Vec<String>,
    },
    /// Opens a series into a workspace.
    Open {
        #[command(flatten)]
        ws: Ws,
        /// DICOM folder or NIfTI file.
        path: String,
        /// Series (from study scan) when the source holds several.
        #[arg(long)]
        series: Option<String>,
        /// Modality of a source that carries none (NIfTI), e.g. CT.
        #[arg(long)]
        modality: Option<String>,
    },
    /// Describes the open study.
    Info {
        #[command(flatten)]
        ws: Ws,
    },
}

/// `view …`.
#[derive(Debug, Subcommand)]
pub enum View {
    /// Serve the workspace as a local view host for a harness (not an agent
    /// command): prints one JSON line and serves until Ctrl-C.
    Serve {
        #[command(flatten)]
        ws: Ws,
        /// Port on 127.0.0.1; 0 lets the system choose one.
        #[arg(long, default_value_t = 0)]
        port: u16,
        /// Draw frames with the CPU reference renderer instead of the GPU.
        #[arg(long)]
        cpu: bool,
    },
    /// Several slices of one plane as a labelled grid.
    Montage {
        #[command(flatten)]
        ws: Ws,
        /// axial, coronal or sagittal.
        #[arg(long)]
        plane: String,
        /// First slice number.
        #[arg(long)]
        from: Option<u64>,
        /// Last slice number.
        #[arg(long)]
        to: Option<u64>,
        /// Every n-th slice.
        #[arg(long)]
        step: Option<u64>,
        /// Tiles per row.
        #[arg(long)]
        columns: Option<u64>,
        /// Window preset (lung, bone, …) or CENTER,WIDTH.
        #[arg(long, allow_hyphen_values = true)]
        window: Option<String>,
        /// Largest side in pixels.
        #[arg(long)]
        size: Option<u64>,
        /// Overlays (segments).
        #[arg(long = "overlay")]
        overlays: Vec<String>,
        #[command(flatten)]
        display: SegmentDisplay,
    },
    /// 3D render on the CPU from a standard viewpoint.
    Volume {
        #[command(flatten)]
        ws: Ws,
        /// mip (default), isosurface or transfer_function.
        #[arg(long)]
        mode: Option<String>,
        /// Isosurface value (e.g. 300 HU for bone).
        #[arg(long, allow_hyphen_values = true)]
        threshold: Option<f64>,
        /// soft_tissue_bone, lung_vessels or bone.
        #[arg(long)]
        preset: Option<String>,
        /// anterior, posterior, left, right, superior or inferior.
        #[arg(long)]
        view: Option<String>,
        /// Image side in pixels.
        #[arg(long)]
        size: Option<u64>,
        /// Overlays (segments).
        #[arg(long = "overlay")]
        overlays: Vec<String>,
    },
    /// Axial, coronal and sagittal slices through a point.
    Mpr {
        #[command(flatten)]
        ws: Ws,
        /// The point.
        at: String,
        /// Window preset (lung, bone, …) or CENTER,WIDTH.
        #[arg(long, allow_hyphen_values = true)]
        window: Option<String>,
        /// Largest side in pixels.
        #[arg(long)]
        size: Option<u64>,
        /// Overlays (segments).
        #[arg(long = "overlay")]
        overlays: Vec<String>,
        #[command(flatten)]
        display: SegmentDisplay,
    },
    /// Renders one slice to PNG + sidecar JSON.
    Slice {
        #[command(flatten)]
        ws: Ws,
        /// axial, coronal or sagittal.
        #[arg(long)]
        plane: String,
        /// 1-based slice number.
        #[arg(long, conflicts_with = "at")]
        slice_number: Option<u64>,
        /// The slice through this point.
        #[arg(long)]
        at: Option<String>,
        /// Window preset (lung, bone, …) or CENTER,WIDTH.
        #[arg(long, allow_hyphen_values = true)]
        window: Option<String>,
        /// Largest side in pixels.
        #[arg(long)]
        size: Option<u64>,
        /// Overlays (segments).
        #[arg(long = "overlay")]
        overlays: Vec<String>,
        /// Mask burned-in regions before drawing (Clean Pixel Data).
        #[arg(long)]
        masked: bool,
        /// Mask region: two corner points (as --box); repeatable; implies --masked.
        #[arg(long = "mask", num_args = 2, value_names = ["MIN", "MAX"])]
        masks: Vec<String>,
        /// Run the optional OCR bridge check on the render (Clean Pixel Data).
        #[arg(long)]
        ocr: bool,
        #[command(flatten)]
        display: SegmentDisplay,
    },
}

/// `demo …`.
#[derive(Debug, Subcommand)]
pub enum Demo {
    /// Appends one narration step for the panel feed (ferrum-narration/1).
    Narrate {
        #[command(flatten)]
        ws: Ws,
        /// The commentary: facts and reasoning, no patient identifiers.
        text: String,
        /// Demo phase (select/detect/refine/measure/report; default: step).
        #[arg(long)]
        phase: Option<String>,
        /// What the step refers to in the view, as a JSON object.
        #[arg(long)]
        view_target: Option<String>,
        /// Segment label the step refers to.
        #[arg(long)]
        segment: Option<u64>,
    },
}

/// `engine …`.
#[derive(Debug, Subcommand)]
pub enum EngineCmd {
    /// Capabilities, labels and licence of an engine.
    Info {
        /// Engine URL (default: the first allowed one).
        #[arg(long)]
        engine: Option<String>,
    },
    /// Every allowed engine: reachable, name, modes, licence, GPU group, GPU memory.
    List,
    /// Ask idle engines to unload their model and free their GPU memory.
    Unload {
        /// Engine URL (default: the first allowed one).
        #[arg(long)]
        engine: Option<String>,
        /// Every engine of this GPU group.
        #[arg(long)]
        group: Option<String>,
    },
    /// Rank the allowed engines for a task, with a reason per criterion (needs the operator catalog).
    Recommend(EngineChoice),
    /// Recommend and pick the best engine for a task; pass the choice as --engine to segment commands.
    Select(EngineChoice),
}

/// Task and constraints of `engine recommend` / `engine select` (Stage 35).
#[derive(Debug, Args)]
pub struct EngineChoice {
    /// Task tag to cover, e.g. lung_nodules (see the catalog / engine list).
    task: String,
    /// Modality the engine must support, e.g. CT.
    #[arg(long)]
    modality: Option<String>,
    /// GPU memory budget of one call in MiB.
    #[arg(long)]
    gpu_budget_mib: Option<u64>,
    /// Include research-only engines (the operator must also allow them).
    #[arg(long)]
    allow_research_only: bool,
    /// Engine URL or name to prefer when it passes the gates.
    #[arg(long)]
    prefer: Option<String>,
}

impl EngineChoice {
    fn fields(&self) -> Vec<(&'static str, Option<Value>)> {
        vec![
            ("task", Some(json!(self.task))),
            ("modality", some(self.modality.clone())),
            ("gpu_budget_mib", self.gpu_budget_mib.map(|b| json!(b))),
            ("allow_research_only", flag(self.allow_research_only)),
            ("prefer", some(self.prefer.clone())),
        ]
    }
}

/// `eval …`.
#[derive(Debug, Subcommand)]
pub enum Eval {
    /// Lists the evaluation tasks.
    Tasks,
    /// Writes the phantoms the tasks run on.
    Phantoms {
        /// Output folder.
        dir: PathBuf,
    },
    /// Serves FERRUM's mock segmentation engine for the tasks that need one (until stopped).
    Engine {
        /// Address to listen on.
        #[arg(default_value = "127.0.0.1:8765")]
        addr: String,
    },
    /// Grades a transcript ({"calls": [...], "answer": "..."}) of one task.
    Grade {
        /// Task id.
        #[arg(long)]
        task: String,
        /// Transcript JSON file.
        transcript: PathBuf,
    },
}

/// `export …`.
#[derive(Debug, Subcommand)]
pub enum Export {
    /// Writes export/ in the workspace with hashes.
    Bundle {
        #[command(flatten)]
        ws: Ws,
        /// Formats besides report.json: `ferrum` (JSON + NIfTI, default),
        /// `dicom` (SEG + SR); repeat for several.
        #[arg(long = "format", value_parser = ["ferrum", "dicom"])]
        formats: Vec<String>,
        /// De-identify the DICOM objects (SEG/SR) under the PS3.15 Basic
        /// Application Level Confidentiality Profile (Stage 31). The profile
        /// is the sole privacy gate for the DICOM objects.
        #[arg(long = "deidentify", value_parser = ["basic"])]
        deidentify: Option<String>,
        /// A Basic Profile option (repeatable): `retain_uids`,
        /// `retain_dates_modified`, `clean_descriptors`,
        /// `retain_device_identity`, `retain_institution_identity`,
        /// `retain_patient_characteristics`. Requires `--deidentify`.
        #[arg(long = "deid-option", requires = "deidentify")]
        deid_options: Vec<String>,
        /// Also copy lineage.jsonl (the content history of annotations and
        /// segment metadata, Stage 33) into the bundle.
        #[arg(long)]
        lineage: bool,
    },
    /// Human-readable physician report of the metrics table (Stage 39):
    /// export/report/ with a de-identified header, the table, a facts-only
    /// narrative, key images and a disclaimer; no category, stage or diagnosis.
    Report {
        #[command(flatten)]
        ws: Ws,
        /// Output formats: html, md, json (repeatable; default html+json).
        #[arg(long = "format", value_parser = ["html", "md", "json"])]
        formats: Vec<String>,
        /// Segment labels (repeatable; default: every segment).
        #[arg(long = "segment")]
        segments: Vec<u64>,
        /// Which features: quick or clinical (default clinical).
        #[arg(long)]
        profile: Option<String>,
        /// Report title (default "FERRUM metrics report").
        #[arg(long)]
        title: Option<String>,
        /// Also report the solid share at or above this value (e.g. HU); a measurement.
        #[arg(long, allow_hyphen_values = true)]
        solid_min: Option<f64>,
        /// Lung/pleura segment label: the distance to its surface is reported.
        #[arg(long)]
        to: Option<u64>,
    },
}

/// `metrics …` — the aggregate table (Stage 39).
#[derive(Debug, Subcommand)]
pub enum MetricsCmd {
    /// Every selected segment × the profile's features in one table (JSON or CSV).
    Table {
        #[command(flatten)]
        ws: Ws,
        /// Segment labels (repeatable; default: every segment).
        #[arg(long = "segment")]
        segments: Vec<u64>,
        /// Which features: quick or clinical (default clinical).
        #[arg(long)]
        profile: Option<String>,
        /// Output serialization: json (default) or csv.
        #[arg(long, value_parser = ["json", "csv"])]
        format: Option<String>,
    },
}

/// `pacs …` — read-only query/retrieve/verify (Stage 32, PR 3). Send-off
/// (STOW/C-MOVE/C-STORE) is host-only and has no command (ADR 0021 §5).
#[derive(Debug, Subcommand)]
pub enum Pacs {
    /// Queries a PACS for series (QIDO-RS or C-FIND); pseudonymised output.
    Query {
        /// PACS query URL: dicomweb://host[:port]/root?Keyword=value,
        /// dicomwebs:// (HTTPS) or dicom://host[:port]/CALLED-AE?Keyword=value.
        url: String,
    },
    /// Retrieves a series from a DICOMweb PACS (WADO-RS) into a workspace.
    Retrieve {
        #[command(flatten)]
        ws: Ws,
        /// DICOMweb query URL (dicomweb:// or dicomwebs://).
        url: String,
        /// Series id (from pacs query) when the query returns several.
        #[arg(long)]
        series: Option<String>,
    },
    /// Verifies a classic PACS node with C-ECHO (dicom://host[:port]/AE).
    Echo {
        /// DIMSE node URL (dicom://host[:port]/CALLED-AE).
        url: String,
    },
}

/// `measure …`.
#[derive(Debug, Subcommand)]
pub enum Measure {
    /// Distance between two points (mm).
    Distance(MeasureArgs),
    /// Angle at the second of three points (degrees).
    Angle(MeasureArgs),
    /// Area of a planar polygon (mm²).
    Area(MeasureArgs),
}

/// Points of a measurement.
#[derive(Debug, Args)]
pub struct MeasureArgs {
    #[command(flatten)]
    ws: Ws,
    /// The points.
    #[arg(required = true)]
    points: Vec<String>,
}

/// `annotate …`.
#[derive(Debug, Subcommand)]
pub enum Annotate {
    /// Adds an annotation on one slice.
    Add {
        #[command(flatten)]
        ws: Ws,
        #[command(flatten)]
        agent: AgentId,
        /// distance, angle, area, rectangle or text.
        #[arg(long)]
        kind: String,
        /// axial, coronal or sagittal.
        #[arg(long)]
        plane: String,
        /// Name shown in the viewer.
        #[arg(long)]
        name: Option<String>,
        /// Text of a text annotation.
        #[arg(long)]
        text: Option<String>,
        /// The points (on one slice).
        #[arg(required = true)]
        points: Vec<String>,
    },
    /// Marks a segment as a nodule: axis lines, optional pleura distance and a text label (Stage 38).
    Nodule {
        #[command(flatten)]
        ws: Ws,
        #[command(flatten)]
        agent: AgentId,
        /// Segment label of the nodule.
        segment: u64,
        /// Lung/pleura segment label for the distance line.
        #[arg(long)]
        to: Option<u64>,
        /// Also measure the voxels at or above this value (e.g. HU of the solid part).
        #[arg(long, allow_hyphen_values = true)]
        solid_min: Option<f64>,
        /// Base name of the annotations (default: the segment name).
        #[arg(long)]
        name: Option<String>,
        /// Which annotations: long_axis, short_axis, pleura, summary (default: all that apply).
        #[arg(long = "kind", value_parser = ["long_axis", "short_axis", "pleura", "summary"])]
        kinds: Vec<String>,
    },
    /// Moves an annotation's geometry to new points on its own slice.
    Move {
        #[command(flatten)]
        ws: Ws,
        /// Annotation id.
        id: u64,
        /// The new control points (on the annotation's slice).
        #[arg(required = true)]
        points: Vec<String>,
    },
    /// Lists annotations with provenance.
    List {
        #[command(flatten)]
        ws: Ws,
    },
    /// Renames an annotation the agent created.
    Rename {
        #[command(flatten)]
        ws: Ws,
        /// Annotation id.
        id: u64,
        /// New name.
        name: String,
    },
    /// Deletes an annotation the agent created.
    Delete {
        #[command(flatten)]
        ws: Ws,
        /// Annotation id.
        id: u64,
    },
    /// Content history of annotations (all, or one id); read-only (Stage 33).
    History {
        #[command(flatten)]
        ws: Ws,
        /// Annotation id (all when omitted).
        #[arg(long)]
        id: Option<u64>,
    },
    /// Re-applies a past revision of an annotation as a new mutation (Stage 33).
    Restore {
        #[command(flatten)]
        ws: Ws,
        #[command(flatten)]
        agent: AgentId,
        /// Annotation id.
        id: u64,
        /// Revision to restore.
        #[arg(long)]
        rev: u64,
    },
}

/// `segment …`.
#[derive(Debug, Subcommand)]
pub enum Segment {
    /// Lists segments with volumes and provenance.
    List {
        #[command(flatten)]
        ws: Ws,
    },
    /// Region growing from a seed within a value range.
    Threshold {
        #[command(flatten)]
        ws: Ws,
        #[command(flatten)]
        agent: AgentId,
        /// Seed point.
        #[arg(long)]
        seed: String,
        /// Lowest value (e.g. HU).
        #[arg(long, allow_hyphen_values = true)]
        min: f64,
        /// Highest value.
        #[arg(long, allow_hyphen_values = true)]
        max: f64,
        /// Refuse regions larger than this (ml).
        #[arg(long)]
        max_ml: Option<f64>,
        /// Segment name.
        #[arg(long)]
        name: Option<String>,
    },
    /// Prompts an interactive engine (points `+P`/`-P`, boxes `box:A:B`, `lasso:P1;P2;P3`, `scribble:P1;P2`).
    Interactive {
        #[command(flatten)]
        ws: Ws,
        #[command(flatten)]
        agent: AgentId,
        /// Engine URL (default: the first allowed one).
        #[arg(long)]
        engine: Option<String>,
        /// Segment name.
        #[arg(long)]
        name: Option<String>,
        /// Refine this segment (made by segment interactive).
        #[arg(long)]
        segment: Option<u64>,
        /// With --segment: add the prompts to the stored ones.
        #[arg(long)]
        append: bool,
        /// With --segment: drop the last stored prompt.
        #[arg(long)]
        undo: bool,
        /// Redo this segment of yours with the engine, seeded from its mask.
        #[arg(long)]
        from_segment: Option<u64>,
        /// Region sent to the engine, between two corner points.
        #[arg(long, num_args = 2, value_names = ["MIN", "MAX"])]
        roi: Option<Vec<String>>,
        /// Send the whole volume.
        #[arg(long)]
        whole_volume: bool,
        /// Smallest plausible volume (ml).
        #[arg(long)]
        min_ml: Option<f64>,
        /// Largest plausible volume (ml).
        #[arg(long)]
        max_ml: Option<f64>,
        /// Modality sent to the engine (NIfTI has none).
        #[arg(long)]
        modality: Option<String>,
        /// Prompts in order: +POINT, -POINT, ±box:POINT:POINT, ±lasso:P1;P2;P3, ±scribble:P1;P2.
        #[arg(allow_hyphen_values = true)]
        prompts: Vec<String>,
    },
    /// Runs an automatic engine.
    Auto {
        #[command(flatten)]
        ws: Ws,
        #[command(flatten)]
        agent: AgentId,
        /// Engine URL (default: the first allowed one).
        #[arg(long)]
        engine: Option<String>,
        /// Structures (default: all).
        #[arg(long = "label")]
        labels: Vec<String>,
        /// Put before every segment name.
        #[arg(long)]
        name_prefix: Option<String>,
        /// Modality sent to the engine (NIfTI has none).
        #[arg(long)]
        modality: Option<String>,
    },
    /// Shape of a segment: volume, extent, slices, axes, border, components, laterality.
    Shape {
        #[command(flatten)]
        ws: Ws,
        /// Segment label.
        segment: u64,
        /// Also measure the voxels at or above this value (e.g. HU of the solid part of a lesion).
        #[arg(long, allow_hyphen_values = true)]
        solid_min: Option<f64>,
    },
    /// Shortest distance from a segment to the surface of another, with the closest points.
    Distance {
        #[command(flatten)]
        ws: Ws,
        /// Segment label.
        segment: u64,
        /// Label of the segment whose surface is measured to.
        #[arg(long)]
        to: u64,
    },
    /// Quantitative profile of a segment: size and first-order HU statistics.
    Metrics {
        #[command(flatten)]
        ws: Ws,
        /// Segment label.
        segment: u64,
        /// Which features to compute: quick (size, statistics) or clinical (adds shape, connectivity, distribution).
        #[arg(long, default_value = "quick")]
        profile: String,
        /// Histogram bin width in HU for entropy and uniformity (default 25).
        #[arg(long)]
        bin_width: Option<f64>,
        /// A HU range MIN,MAX (half-open, repeat for several, not overlapping) to report the share of voxels in.
        #[arg(long = "hu-range", value_parser = parse_hu_range, allow_hyphen_values = true)]
        hu_range: Vec<[f64; 2]>,
        /// Add the definition text of every feature.
        #[arg(long)]
        describe: bool,
    },
    /// Connected components of a segment; --split makes segments of them.
    Components {
        #[command(flatten)]
        ws: Ws,
        /// Segment label.
        segment: u64,
        /// Smallest component to split off (ml).
        #[arg(long)]
        min_ml: Option<f64>,
        /// Make a segment of every further component.
        #[arg(long)]
        split: bool,
    },
    /// Agreement of two segments (Dice, Hausdorff, volumes).
    Compare {
        #[command(flatten)]
        ws: Ws,
        /// First segment label.
        a: u64,
        /// Second segment label.
        b: u64,
        /// Workspace of the second segment (same series).
        #[arg(long)]
        b_workspace: Option<String>,
    },
    /// Clean-up of a segment: keep_largest, fill_holes, restrict_to_box, remove_small.
    Edit {
        #[command(flatten)]
        ws: Ws,
        /// Segment label.
        segment: u64,
        /// The edit.
        #[arg(long)]
        op: String,
        /// Box for restrict_to_box, between two corner points.
        #[arg(long = "box", num_args = 2, value_names = ["MIN", "MAX"])]
        bx: Option<Vec<String>>,
        /// Smallest component to keep (remove_small, ml).
        #[arg(long)]
        min_ml: Option<f64>,
    },
    /// Renames a segment the agent created.
    Rename {
        #[command(flatten)]
        ws: Ws,
        /// Segment label.
        label: u64,
        /// New name.
        name: String,
    },
    /// Deletes a segment the agent created.
    Delete {
        #[command(flatten)]
        ws: Ws,
        /// Segment label.
        label: u64,
    },
    /// Metadata history of segments (all, or one label); read-only (Stage 33).
    History {
        #[command(flatten)]
        ws: Ws,
        /// Segment label (all when omitted).
        #[arg(long)]
        label: Option<u64>,
    },
    /// Re-applies a past metadata revision of a segment as a new mutation (Stage 33).
    Restore {
        #[command(flatten)]
        ws: Ws,
        #[command(flatten)]
        agent: AgentId,
        /// Segment label.
        label: u64,
        /// Revision to restore.
        #[arg(long)]
        rev: u64,
    },
}

/// `review …`.
#[derive(Debug, Subcommand)]
pub enum Review {
    /// Lists proposed annotations and segments.
    List {
        #[command(flatten)]
        ws: Ws,
    },
    /// Confirms an item (only if the operator allows it).
    Confirm(Decision),
    /// Rejects an item (only if the operator allows it).
    Reject(Decision),
}

/// A review decision.
#[derive(Debug, Args)]
pub struct Decision {
    #[command(flatten)]
    ws: Ws,
    /// Annotation id.
    #[arg(long, conflicts_with = "segment")]
    annotation: Option<u64>,
    /// Segment label.
    #[arg(long)]
    segment: Option<u64>,
    /// The person who decided.
    #[arg(long)]
    by: String,
}

/// `v:i,j,k`, `mm:x,y,z` or `r-0001:x,y` → JSON point.
/// `MIN,MAX` of two numbers: a HU range.
fn parse_hu_range(s: &str) -> Result<[f64; 2], String> {
    let bad = || format!("HU range {s:?}: expected MIN,MAX, e.g. -100,0");
    let (lo, hi) = s.split_once(',').ok_or_else(bad)?;
    let num = |x: &str| x.trim().parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(bad);
    Ok([num(lo)?, num(hi)?])
}

pub fn parse_point(s: &str) -> Result<Value, String> {
    let (kind, rest) =
        s.split_once(':').ok_or_else(|| format!("point {s:?}: expected v:i,j,k, mm:x,y,z or r-0001:x,y"))?;
    let nums: Vec<f64> = rest
        .split(',')
        .map(|x| x.trim().parse::<f64>().map_err(|_| format!("point {s:?}: {x:?} is not a number")))
        .collect::<Result<_, _>>()?;
    match (kind, nums.len()) {
        ("v" | "voxel", 3) => Ok(json!({ "voxel": nums })),
        ("mm" | "patient_mm", 3) => Ok(json!({ "patient_mm": nums })),
        (r, 2) if r.starts_with("r-") => Ok(json!({ "render": r, "pixel": nums })),
        _ => Err(format!("point {s:?}: expected v:i,j,k, mm:x,y,z or r-0001:x,y")),
    }
}

/// `+POINT` / `-POINT` (include / exclude) or `±box:POINT:POINT`.
pub fn parse_prompt(s: &str) -> Result<Value, String> {
    let (positive, rest) = match s.split_at_checked(1) {
        Some(("+", r)) => (true, r),
        Some(("-", r)) => (false, r),
        _ => (true, s),
    };
    for kind in ["lasso", "scribble"] {
        if let Some(list) = rest.strip_prefix(kind).and_then(|r| r.strip_prefix(':')) {
            let points: Vec<Value> = list.split(';').map(parse_point).collect::<Result<_, _>>()?;
            return Ok(json!({ "type": kind, "positive": positive, "points": points }));
        }
    }
    if let Some(b) = rest.strip_prefix("box:") {
        let (a, z) = split_box(b).ok_or_else(|| format!("prompt {s:?}: expected box:POINT:POINT"))?;
        return Ok(json!({ "type": "box", "positive": positive, "min": parse_point(a)?, "max": parse_point(z)? }));
    }
    Ok(json!({ "type": "point", "positive": positive, "point": parse_point(rest)? }))
}

/// Splits `v:1,2,3:v:4,5,6` into its two points.
fn split_box(b: &str) -> Option<(&str, &str)> {
    let rest = b.get(1..)?;
    let second =
        [":v:", ":mm:", ":voxel:", ":patient_mm:", ":r-"].iter().filter_map(|k| rest.find(k).map(|i| i + 2)).min()?;
    Some((b[..second].trim_end_matches(':'), &b[second..]))
}

/// Preset name or `CENTER,WIDTH`.
pub fn parse_window(s: &str) -> Result<Value, String> {
    match s.split_once(',') {
        Some((c, w)) => {
            let n = |x: &str| x.trim().parse::<f64>().map_err(|_| format!("window {s:?}: expected CENTER,WIDTH"));
            Ok(json!({ "center": n(c)?, "width": n(w)? }))
        }
        None => Ok(json!(s)),
    }
}

fn points(list: &[String]) -> Result<Value, String> {
    list.iter().map(|p| parse_point(p)).collect::<Result<Vec<_>, _>>().map(Value::Array)
}

fn ws(w: &Ws) -> (&'static str, Option<Value>) {
    ("workspace", Some(json!(w.workspace)))
}

fn some<T: Into<Value>>(v: Option<T>) -> Option<Value> {
    v.map(Into::into)
}

impl Command {
    /// Command name and JSON parameters.
    pub fn to_call(&self) -> Result<(String, Value), String> {
        let call = |name: &str, fields: Vec<(&str, Option<Value>)>| (name.to_owned(), object(fields));
        Ok(match self {
            Command::Study(s) => match s {
                Study::Scan { paths } => call("study scan", vec![("paths", Some(json!(paths)))]),
                Study::Open { ws: w, path, series, modality } => call(
                    "study open",
                    vec![
                        ws(w),
                        ("path", Some(json!(path))),
                        ("series", some(series.clone())),
                        ("modality", some(modality.clone())),
                    ],
                ),
                Study::Info { ws: w } => call("study info", vec![ws(w)]),
            },
            Command::View(v) => view_call(v)?,
            Command::Profile { ws: w, from, to, samples } => call(
                "profile",
                vec![
                    ws(w),
                    ("from", Some(parse_point(from)?)),
                    ("to", Some(parse_point(to)?)),
                    ("samples", some(*samples)),
                ],
            ),
            Command::Export(e) => export_call(e),
            Command::Metrics(m) => metrics_call(m),
            Command::Pacs(p) => match p {
                Pacs::Query { url } => call("pacs query", vec![("url", Some(json!(url)))]),
                Pacs::Retrieve { ws: w, url, series } => {
                    call("pacs retrieve", vec![ws(w), ("url", Some(json!(url))), ("series", some(series.clone()))])
                }
                Pacs::Echo { url } => call("pacs echo", vec![("url", Some(json!(url)))]),
            },
            Command::Engine(EngineCmd::Info { engine }) => call("engine info", vec![("engine", some(engine.clone()))]),
            Command::Engine(EngineCmd::List) => call("engine list", vec![]),
            Command::Engine(EngineCmd::Unload { engine, group }) => {
                call("engine unload", vec![("engine", some(engine.clone())), ("group", some(group.clone()))])
            }
            Command::Engine(EngineCmd::Recommend(c)) => call("engine recommend", c.fields()),
            Command::Engine(EngineCmd::Select(c)) => call("engine select", c.fields()),
            Command::Probe { ws: w, point } => call("probe", vec![ws(w), ("point", Some(parse_point(point)?))]),
            Command::Stats { ws: w, bx, sphere, radius_mm, segment, annotation } => {
                let bx = bx.as_ref().map(|b| -> Result<Value, String> {
                    Ok(json!({ "min": parse_point(&b[0])?, "max": parse_point(&b[1])? }))
                });
                let sphere = sphere.as_deref().map(|c| -> Result<Value, String> {
                    Ok(json!({ "center": parse_point(c)?, "radius_mm": radius_mm }))
                });
                call(
                    "stats",
                    vec![
                        ws(w),
                        ("box", bx.transpose()?),
                        ("sphere", sphere.transpose()?),
                        ("segment", some(*segment)),
                        ("annotation", some(*annotation)),
                    ],
                )
            }
            Command::Measure(m) => {
                let (name, a) = match m {
                    Measure::Distance(a) => ("measure distance", a),
                    Measure::Angle(a) => ("measure angle", a),
                    Measure::Area(a) => ("measure area", a),
                };
                call(name, vec![ws(&a.ws), ("points", Some(points(&a.points)?))])
            }
            Command::Annotate(a) => annotate_call(a)?,
            Command::Segment(s) => segment_call(s)?,
            Command::Review(r) => match r {
                Review::List { ws: w } => call("review list", vec![ws(w)]),
                Review::Confirm(d) | Review::Reject(d) => {
                    let name = if matches!(r, Review::Confirm(_)) { "review confirm" } else { "review reject" };
                    call(
                        name,
                        vec![
                            ws(&d.ws),
                            ("annotation", some(d.annotation)),
                            ("segment", some(d.segment)),
                            ("by", Some(json!(d.by))),
                        ],
                    )
                }
            },
            Command::Demo(d) => demo_call(d)?,
            Command::Run { command, params } => {
                let p: Value = serde_json::from_str(params).map_err(|e| format!("--params: {e}"))?;
                (command.clone(), p)
            }
            Command::Commands => ("commands".to_owned(), json!({})),
            Command::Schema { command } => ("schema".to_owned(), json!({ "command": command })),
            Command::Eval(e) => match e {
                Eval::Tasks => ("eval tasks".to_owned(), json!({})),
                Eval::Phantoms { dir } => ("eval phantoms".to_owned(), json!({ "dir": dir })),
                Eval::Engine { addr } => ("eval engine".to_owned(), json!({ "addr": addr })),
                Eval::Grade { task, transcript } => {
                    ("eval grade".to_owned(), json!({ "task": task, "transcript": transcript }))
                }
            },
            Command::Mcp { workspace_root } => ("mcp".to_owned(), json!({ "workspace_root": workspace_root })),
            Command::Gpu(_) => return Err("gpu commands are run by main, not the agent".into()),
        })
    }
}

/// `export …` becomes the command name and JSON parameters.
fn export_call(e: &Export) -> (String, Value) {
    match e {
        Export::Bundle { ws: w, formats, deidentify, deid_options, lineage } => (
            "export bundle".into(),
            object(vec![
                ws(w),
                ("formats", (!formats.is_empty()).then(|| json!(formats))),
                ("deidentify", deidentify.as_ref().map(|d| json!(d))),
                ("deid_options", (!deid_options.is_empty()).then(|| json!(deid_options))),
                ("lineage", flag(*lineage)),
            ]),
        ),
        Export::Report { ws: w, formats, segments, profile, title, solid_min, to } => (
            "export report".into(),
            object(vec![
                ws(w),
                ("formats", (!formats.is_empty()).then(|| json!(formats))),
                ("segments", (!segments.is_empty()).then(|| json!(segments))),
                ("profile", some(profile.clone())),
                ("title", some(title.clone())),
                ("solid_min", some(*solid_min)),
                ("to", some(*to)),
            ]),
        ),
    }
}

/// `metrics …` becomes the command name and JSON parameters.
fn metrics_call(m: &MetricsCmd) -> (String, Value) {
    match m {
        MetricsCmd::Table { ws: w, segments, profile, format } => (
            "metrics table".into(),
            object(vec![
                ws(w),
                ("segments", (!segments.is_empty()).then(|| json!(segments))),
                ("profile", some(profile.clone())),
                ("format", some(format.clone())),
            ]),
        ),
    }
}

fn view_call(v: &View) -> Result<(String, Value), String> {
    let call = |name: &str, fields: Vec<(&str, Option<Value>)>| (name.to_owned(), object(fields));
    Ok(match v {
        View::Serve { .. } => return Err("view serve is run by main, not by the agent".into()),
        View::Slice { ws: w, plane, slice_number, at, window, size, overlays, display, masked, masks, ocr } => {
            // num_args = 2: every --mask occurrence contributes one pair.
            let boxes = masks
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| -> Result<Value, String> {
                    Ok(json!({ "min": parse_point(&pair[0])?, "max": parse_point(&pair[1])? }))
                })
                .collect::<Result<Vec<_>, _>>()?;
            call(
                "view slice",
                [
                    ws(w),
                    ("plane", Some(json!(plane))),
                    ("slice_number", some(*slice_number)),
                    ("at", at.as_deref().map(parse_point).transpose()?),
                    ("window", window.as_deref().map(parse_window).transpose()?),
                    ("size", some(*size)),
                    ("overlays", (!overlays.is_empty()).then(|| json!(overlays))),
                    ("masked", (*masked || !boxes.is_empty()).then(|| json!(true))),
                    ("masks", (!boxes.is_empty()).then(|| json!(boxes))),
                    ("ocr", ocr.then(|| json!(true))),
                ]
                .into_iter()
                .chain(display.fields())
                .collect(),
            )
        }
        View::Montage { ws: w, plane, from, to, step, columns, window, size, overlays, display } => call(
            "view montage",
            [
                ws(w),
                ("plane", Some(json!(plane))),
                ("from", some(*from)),
                ("to", some(*to)),
                ("step", some(*step)),
                ("columns", some(*columns)),
                ("window", window.as_deref().map(parse_window).transpose()?),
                ("size", some(*size)),
                ("overlays", (!overlays.is_empty()).then(|| json!(overlays))),
            ]
            .into_iter()
            .chain(display.fields())
            .collect(),
        ),
        View::Mpr { ws: w, at, window, size, overlays, display } => call(
            "view mpr",
            [
                ws(w),
                ("at", Some(parse_point(at)?)),
                ("window", window.as_deref().map(parse_window).transpose()?),
                ("size", some(*size)),
                ("overlays", (!overlays.is_empty()).then(|| json!(overlays))),
            ]
            .into_iter()
            .chain(display.fields())
            .collect(),
        ),
        View::Volume { ws: w, mode, threshold, preset, view, size, overlays } => call(
            "view volume",
            vec![
                ws(w),
                ("mode", some(mode.clone())),
                ("threshold", some(*threshold)),
                ("preset", some(preset.clone())),
                ("view", some(view.clone())),
                ("size", some(*size)),
                ("overlays", (!overlays.is_empty()).then(|| json!(overlays))),
            ],
        ),
    })
}

fn annotate_call(a: &Annotate) -> Result<(String, Value), String> {
    Ok(match a {
        Annotate::Add { ws: w, agent, kind, plane, name, text, points: pts } => (
            "annotate add".into(),
            object(vec![
                ws(w),
                ("agent", some(agent.agent.clone())),
                ("kind", Some(json!(kind))),
                ("plane", Some(json!(plane))),
                ("name", some(name.clone())),
                ("text", some(text.clone())),
                ("points", Some(points(pts)?)),
            ]),
        ),
        Annotate::Nodule { ws: w, agent, segment, to, solid_min, name, kinds } => (
            "annotate nodule".into(),
            object(vec![
                ws(w),
                ("agent", some(agent.agent.clone())),
                ("segment", Some(json!(segment))),
                ("to", some(*to)),
                ("solid_min", some(*solid_min)),
                ("name", some(name.clone())),
                ("kinds", (!kinds.is_empty()).then(|| json!(kinds))),
            ]),
        ),
        Annotate::Move { ws: w, id, points: pts } => {
            ("annotate move".into(), object(vec![ws(w), ("id", Some(json!(id))), ("points", Some(points(pts)?))]))
        }
        Annotate::List { ws: w } => ("annotate list".into(), object(vec![ws(w)])),
        Annotate::Rename { ws: w, id, name } => {
            ("annotate rename".into(), object(vec![ws(w), ("id", Some(json!(id))), ("name", Some(json!(name)))]))
        }
        Annotate::Delete { ws: w, id } => ("annotate delete".into(), object(vec![ws(w), ("id", Some(json!(id)))])),
        Annotate::History { ws: w, id } => {
            ("annotation history".into(), object(vec![ws(w), ("id", (*id).map(|i| json!(i)))]))
        }
        Annotate::Restore { ws: w, agent, id, rev } => (
            "annotate restore".into(),
            object(vec![
                ws(w),
                ("agent", some(agent.agent.clone())),
                ("id", Some(json!(id))),
                ("rev", Some(json!(rev))),
            ]),
        ),
    })
}

fn demo_call(d: &Demo) -> Result<(String, Value), String> {
    let Demo::Narrate { ws: w, text, phase, view_target, segment } = d;
    let target = match view_target {
        Some(s) => {
            let v: Value = serde_json::from_str(s).map_err(|e| format!("--view-target: {e}"))?;
            if !v.is_object() {
                return Err("--view-target must be a JSON object".into());
            }
            Some(v)
        }
        None => None,
    };
    Ok((
        "demo narrate".into(),
        object(vec![
            ws(w),
            ("text", Some(json!(text))),
            ("phase", some(phase.clone())),
            ("view_target", target),
            ("segment", some(*segment)),
        ]),
    ))
}

fn flag(on: bool) -> Option<Value> {
    on.then(|| json!(true))
}

fn corners(b: Option<&[String]>) -> Result<Option<Value>, String> {
    b.map(|b| Ok(json!({ "min": parse_point(&b[0])?, "max": parse_point(&b[1])? }))).transpose()
}

fn interactive_call(s: &Segment) -> Result<(String, Value), String> {
    let Segment::Interactive {
        ws: w,
        agent,
        engine,
        name,
        segment,
        append,
        undo,
        from_segment,
        roi,
        whole_volume,
        min_ml,
        max_ml,
        modality,
        prompts,
    } = s
    else {
        return Err("not segment interactive".into());
    };
    let prompts: Vec<Value> = prompts.iter().map(String::as_str).map(parse_prompt).collect::<Result<_, _>>()?;
    Ok((
        "segment interactive".into(),
        object(vec![
            ws(w),
            ("agent", some(agent.agent.clone())),
            ("engine", some(engine.clone())),
            ("name", some(name.clone())),
            ("prompts", (!prompts.is_empty()).then(|| Value::Array(prompts))),
            ("segment", some(*segment)),
            ("append", flag(*append)),
            ("undo", flag(*undo)),
            ("from_segment", some(*from_segment)),
            ("roi", corners(roi.as_deref())?),
            ("whole_volume", flag(*whole_volume)),
            ("min_ml", some(*min_ml)),
            ("max_ml", some(*max_ml)),
            ("modality", some(modality.clone())),
        ]),
    ))
}

fn segment_call(s: &Segment) -> Result<(String, Value), String> {
    Ok(match s {
        Segment::List { ws: w } => ("segment list".into(), object(vec![ws(w)])),
        Segment::Threshold { ws: w, agent, seed, min, max, max_ml, name } => (
            "segment threshold".into(),
            object(vec![
                ws(w),
                ("agent", some(agent.agent.clone())),
                ("seed", Some(parse_point(seed)?)),
                ("min", Some(json!(min))),
                ("max", Some(json!(max))),
                ("max_ml", some(*max_ml)),
                ("name", some(name.clone())),
            ]),
        ),
        Segment::Interactive { .. } => interactive_call(s)?,
        Segment::Auto { ws: w, agent, engine, labels, name_prefix, modality } => (
            "segment auto".into(),
            object(vec![
                ws(w),
                ("agent", some(agent.agent.clone())),
                ("engine", some(engine.clone())),
                ("labels", (!labels.is_empty()).then(|| json!(labels))),
                ("name_prefix", some(name_prefix.clone())),
                ("modality", some(modality.clone())),
            ]),
        ),
        Segment::Shape { ws: w, segment, solid_min } => (
            "segment shape".into(),
            object(vec![ws(w), ("segment", Some(json!(segment))), ("solid_min", some(*solid_min))]),
        ),
        Segment::Distance { ws: w, segment, to } => {
            ("segment distance".into(), object(vec![ws(w), ("segment", Some(json!(segment))), ("to", Some(json!(to)))]))
        }
        Segment::Metrics { ws: w, segment, profile, bin_width, hu_range, describe } => (
            "segment metrics".into(),
            object(vec![
                ws(w),
                ("segment", Some(json!(segment))),
                ("profile", Some(json!(profile))),
                ("bin_width", some(*bin_width)),
                ("hu_ranges", (!hu_range.is_empty()).then(|| json!(hu_range))),
                ("describe", flag(*describe)),
            ]),
        ),
        Segment::Components { ws: w, segment, min_ml, split } => (
            "segment components".into(),
            object(vec![ws(w), ("segment", Some(json!(segment))), ("min_ml", some(*min_ml)), ("split", flag(*split))]),
        ),
        Segment::Compare { ws: w, a, b, b_workspace } => (
            "segment compare".into(),
            object(vec![
                ws(w),
                ("a", Some(json!(a))),
                ("b", Some(json!(b))),
                ("b_workspace", some(b_workspace.clone())),
            ]),
        ),
        Segment::Edit { ws: w, segment, op, bx, min_ml } => (
            "segment edit".into(),
            object(vec![
                ws(w),
                ("segment", Some(json!(segment))),
                ("op", Some(json!(op))),
                ("box", corners(bx.as_deref())?),
                ("min_ml", some(*min_ml)),
            ]),
        ),
        Segment::Rename { ws: w, label, name } => {
            ("segment rename".into(), object(vec![ws(w), ("label", Some(json!(label))), ("name", Some(json!(name)))]))
        }
        Segment::Delete { ws: w, label } => {
            ("segment delete".into(), object(vec![ws(w), ("label", Some(json!(label)))]))
        }
        Segment::History { ws: w, label } => {
            ("segment history".into(), object(vec![ws(w), ("label", (*label).map(|l| json!(l)))]))
        }
        Segment::Restore { ws: w, agent, label, rev } => (
            "segment restore".into(),
            object(vec![
                ws(w),
                ("agent", some(agent.agent.clone())),
                ("label", Some(json!(label))),
                ("rev", Some(json!(rev))),
            ]),
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers 25.1-a, 25.1-d
    #[test]
    fn view_serve_is_a_cli_command_not_an_agent_call() {
        let cli = Cli::try_parse_from(["ferrum-cli", "view", "serve", "--workspace", "ws/ct1"]).unwrap();
        match cli.command {
            Command::View(View::Serve { ws, port, cpu }) => {
                assert_eq!((ws.workspace.as_str(), port, cpu), ("ws/ct1", 0, false));
            }
            other => panic!("expected view serve, got {other:?}"),
        }
        let cli =
            Cli::try_parse_from(["ferrum-cli", "view", "serve", "-w", "ws/ct1", "--port", "8765", "--cpu"]).unwrap();
        match cli.command {
            Command::View(View::Serve { port, cpu, .. }) => assert_eq!((port, cpu), (8765, true)),
            other => panic!("expected view serve, got {other:?}"),
        }
        let call = Cli::try_parse_from(["ferrum-cli", "view", "serve", "-w", "ws"]).unwrap().command.to_call();
        assert!(call.is_err(), "view serve is run by main, never by the agent");
    }

    #[test]
    fn points_and_windows() {
        assert_eq!(parse_point("v:1,2,3").unwrap(), json!({ "voxel": [1.0, 2.0, 3.0] }));
        assert_eq!(parse_point("mm:-42.1,10.5,-130").unwrap(), json!({ "patient_mm": [-42.1, 10.5, -130.0] }));
        assert_eq!(parse_point("r-0007:412,318").unwrap(), json!({ "render": "r-0007", "pixel": [412.0, 318.0] }));
        for bad in ["1,2,3", "v:1,2", "mm:a,b,c", "x:1,2,3"] {
            assert!(parse_point(bad).is_err(), "{bad}");
        }
        assert_eq!(
            parse_prompt("+v:1,2,3").unwrap(),
            json!({ "type": "point", "positive": true, "point": { "voxel": [1.0, 2.0, 3.0] } })
        );
        assert_eq!(parse_prompt("-mm:1,2,3").unwrap()["positive"], false);
        let b = parse_prompt("box:v:1,2,3:mm:-4,5,6").unwrap();
        assert_eq!((b["min"]["voxel"][2].as_f64(), b["max"]["patient_mm"][0].as_f64()), (Some(3.0), Some(-4.0)));
        assert_eq!(parse_prompt("-box:r-0001:1,2:r-0001:5,6").unwrap()["max"]["render"], "r-0001");
        assert!(parse_prompt("box:v:1,2,3").is_err() && parse_prompt("+x").is_err());
        let l = parse_prompt("-lasso:v:1,2,3;v:4,2,3;r-0002:5,6").unwrap();
        assert_eq!((l["type"].as_str(), l["positive"].as_bool()), (Some("lasso"), Some(false)));
        assert_eq!(l["points"][2]["render"], "r-0002");
        assert_eq!(parse_prompt("scribble:v:1,2,3;v:4,2,3").unwrap()["points"].as_array().unwrap().len(), 2);
        assert!(parse_prompt("lasso:v:1,2").is_err());
        assert_eq!(parse_window("lung").unwrap(), json!("lung"));
        assert_eq!(parse_window("-600,1500").unwrap(), json!({ "center": -600.0, "width": 1500.0 }));
        assert!(parse_window("a,b").is_err());
    }

    // covers 31.5-a — CLI = MCP: the deidentify flags become the same JSON params
    #[test]
    fn export_deidentify_flags_become_parameters() {
        let call = |args: &[&str]| Cli::try_parse_from(args).unwrap().command.to_call().unwrap();
        let (name, params) = call(&[
            "ferrum-cli",
            "export",
            "bundle",
            "-w",
            "ws",
            "--format",
            "dicom",
            "--deidentify",
            "basic",
            "--deid-option",
            "retain_uids",
            "--deid-option",
            "clean_descriptors",
        ]);
        assert_eq!(name, "export bundle");
        assert_eq!(params["deidentify"].as_str(), Some("basic"));
        assert_eq!(params["deid_options"], json!(["retain_uids", "clean_descriptors"]));
        let (_, plain) = call(&["ferrum-cli", "export", "bundle", "-w", "ws", "--format", "dicom"]);
        assert!(plain.get("deidentify").is_none(), "no deid unless asked");
        assert!(plain.get("deid_options").is_none());
        assert!(
            Cli::try_parse_from(["ferrum-cli", "export", "bundle", "-w", "ws", "--deidentify", "advanced"]).is_err(),
            "an unknown profile is refused"
        );
        assert!(
            Cli::try_parse_from(["ferrum-cli", "export", "bundle", "-w", "ws", "--deid-option", "retain_uids"])
                .is_err(),
            "--deid-option requires --deidentify"
        );
    }

    // covers 33.4-a, 33.2-b — CLI = MCP: the lineage subcommands become the
    // same JSON params the agent expects.
    #[test]
    fn lineage_subcommands_become_parameters() {
        let call = |args: &[&str]| Cli::try_parse_from(args).unwrap().command.to_call().unwrap();
        let (name, params) = call(&["ferrum-cli", "annotate", "history", "-w", "ws", "--id", "3"]);
        assert_eq!(name, "annotation history");
        assert_eq!(params["id"], json!(3));
        let (name, all) = call(&["ferrum-cli", "annotate", "history", "-w", "ws"]);
        assert_eq!(name, "annotation history");
        assert!(all.get("id").is_none(), "all annotations when no id");
        let (name, params) = call(&["ferrum-cli", "annotate", "restore", "-w", "ws", "3", "--rev", "1"]);
        assert_eq!(name, "annotate restore");
        assert_eq!((params["id"].as_u64(), params["rev"].as_u64()), (Some(3), Some(1)));
        let (name, params) = call(&["ferrum-cli", "segment", "history", "-w", "ws", "--label", "2"]);
        assert_eq!(name, "segment history");
        assert_eq!(params["label"], json!(2));
        let (name, params) = call(&["ferrum-cli", "segment", "restore", "-w", "ws", "2", "--rev", "1"]);
        assert_eq!(name, "segment restore");
        assert_eq!((params["label"].as_u64(), params["rev"].as_u64()), (Some(2), Some(1)));
        let (name, params) = call(&["ferrum-cli", "export", "bundle", "-w", "ws", "--lineage"]);
        assert_eq!(name, "export bundle");
        assert_eq!(params["lineage"], json!(true));
        let (_, plain) = call(&["ferrum-cli", "export", "bundle", "-w", "ws"]);
        assert!(plain.get("lineage").is_none(), "no lineage unless asked");
    }

    // covers 36.4-a — CLI = MCP: the demo subcommand becomes the same JSON params
    #[test]
    fn demo_narrate_becomes_parameters() {
        let call = |args: &[&str]| Cli::try_parse_from(args).unwrap().command.to_call().unwrap();
        let (name, p) = call(&[
            "ferrum-cli",
            "demo",
            "narrate",
            "-w",
            "ws",
            "a 4 mm focus in the right upper lobe",
            "--phase",
            "detect",
            "--view-target",
            r#"{"plane":"axial","slice_index":12}"#,
            "--segment",
            "3",
        ]);
        assert_eq!(name, "demo narrate");
        assert_eq!(p["text"], "a 4 mm focus in the right upper lobe");
        assert_eq!(p["phase"], "detect");
        assert_eq!(p["view_target"], json!({ "plane": "axial", "slice_index": 12 }));
        assert_eq!(p["segment"], json!(3));
        let (_, plain) = call(&["ferrum-cli", "demo", "narrate", "-w", "ws", "opening the study"]);
        assert!(
            plain.get("phase").is_none() && plain.get("view_target").is_none() && plain.get("segment").is_none(),
            "nothing is sent unasked"
        );
        assert!(Cli::try_parse_from(["ferrum-cli", "demo", "narrate", "-w", "ws"]).is_err(), "the text is required");
        let bad = Cli::try_parse_from(["ferrum-cli", "demo", "narrate", "-w", "ws", "x", "--view-target", "[1]"])
            .unwrap()
            .command
            .to_call();
        assert!(bad.is_err(), "a non-object view target is refused");
        let bad = Cli::try_parse_from(["ferrum-cli", "demo", "narrate", "-w", "ws", "x", "--view-target", "{"])
            .unwrap()
            .command
            .to_call();
        assert!(bad.is_err(), "malformed JSON is refused");
    }

    // covers 38.1-a, 38.5-a — CLI = MCP: the nodule and move subcommands
    // become the same JSON params the agent expects.
    #[test]
    fn nodule_and_move_become_parameters() {
        let call = |args: &[&str]| Cli::try_parse_from(args).unwrap().command.to_call().unwrap();
        let (name, p) = call(&[
            "ferrum-cli",
            "annotate",
            "nodule",
            "-w",
            "ws",
            "1",
            "--to",
            "2",
            "--solid-min",
            "-300",
            "--name",
            "RUL nodule",
            "--kind",
            "long_axis",
            "--kind",
            "summary",
            "--agent",
            "run-1",
        ]);
        assert_eq!(name, "annotate nodule");
        assert_eq!(p["segment"], json!(1));
        assert_eq!(p["to"], json!(2));
        assert_eq!(p["solid_min"], json!(-300.0));
        assert_eq!(p["name"], "RUL nodule");
        assert_eq!(p["kinds"], json!(["long_axis", "summary"]));
        assert_eq!(p["agent"], "run-1");
        let (_, plain) = call(&["ferrum-cli", "annotate", "nodule", "-w", "ws", "1"]);
        assert!(
            plain.get("to").is_none() && plain.get("solid_min").is_none() && plain.get("kinds").is_none(),
            "nothing is sent unasked"
        );
        assert!(Cli::try_parse_from(["ferrum-cli", "annotate", "nodule", "-w", "ws"]).is_err(), "segment required");
        assert!(
            Cli::try_parse_from(["ferrum-cli", "annotate", "nodule", "-w", "ws", "1", "--kind", "bogus"]).is_err(),
            "an unknown kind is refused"
        );
        let (name, p) = call(&["ferrum-cli", "annotate", "move", "-w", "ws", "3", "v:7,21,15", "mm:-13,1,130"]);
        assert_eq!(name, "annotate move");
        assert_eq!(p["id"], json!(3));
        assert_eq!(p["points"], json!([{ "voxel": [7.0, 21.0, 15.0] }, { "patient_mm": [-13.0, 1.0, 130.0] }]));
        assert!(Cli::try_parse_from(["ferrum-cli", "annotate", "move", "-w", "ws", "3"]).is_err(), "points required");
    }

    // covers 32.4-a — CLI = MCP: the pacs subcommands become the same JSON params
    #[test]
    fn pacs_subcommands_become_parameters() {
        let call = |args: &[&str]| Cli::try_parse_from(args).unwrap().command.to_call().unwrap();
        let (name, params) = call(&["ferrum-cli", "pacs", "query", "dicomweb://127.0.0.1:8042/dicom-web?PatientID=1"]);
        assert_eq!(name, "pacs query");
        assert_eq!(params["url"], "dicomweb://127.0.0.1:8042/dicom-web?PatientID=1");
        let (name, params) =
            call(&["ferrum-cli", "pacs", "retrieve", "-w", "ws", "dicomweb://h/r", "--series", "anon-1"]);
        assert_eq!(name, "pacs retrieve");
        assert_eq!((params["workspace"].as_str(), params["series"].as_str()), (Some("ws"), Some("anon-1")));
        let (_, plain) = call(&["ferrum-cli", "pacs", "retrieve", "-w", "ws", "dicomweb://h/r"]);
        assert!(plain.get("series").is_none(), "no series unless asked");
        let (name, params) = call(&["ferrum-cli", "pacs", "echo", "dicom://127.0.0.1:104/PACS"]);
        assert_eq!(name, "pacs echo");
        assert_eq!(params["url"], "dicom://127.0.0.1:104/PACS");
        assert!(Cli::try_parse_from(["ferrum-cli", "pacs", "query"]).is_err(), "the url is required");
        assert!(Cli::try_parse_from(["ferrum-cli", "pacs", "stow"]).is_err(), "send-off is not a command");
    }

    // covers 18.4-b, 18.12-b
    #[test]
    fn segment_metrics_flags_become_parameters() {
        let call = |args: &[&str]| Cli::try_parse_from(args).unwrap().command.to_call().unwrap();
        let (name, params) =
            call(&["ferrum-cli", "segment", "metrics", "-w", "ws", "3", "--profile", "quick", "--describe"]);
        assert_eq!(name, "segment metrics");
        assert_eq!(
            (params["segment"].as_u64(), params["profile"].as_str(), params["describe"].as_bool()),
            (Some(3), Some("quick"), Some(true))
        );
        let (_, plain) = call(&["ferrum-cli", "segment", "metrics", "-w", "ws", "3"]);
        assert_eq!(plain["profile"], "quick", "the default profile is sent");
        assert!(plain.get("describe").is_none(), "describe is off unless asked for");
        assert!(
            Cli::try_parse_from(["ferrum-cli", "segment", "metrics", "-w", "ws"]).is_err(),
            "the label is required"
        );
        let (_, clinical) = call(&["ferrum-cli", "segment", "metrics", "-w", "ws", "3", "--profile", "clinical"]);
        assert_eq!(clinical["profile"], "clinical");
        assert!(clinical.get("bin_width").is_none() && clinical.get("hu_ranges").is_none(), "nothing is sent unasked");
        let (_, tuned) = call(&[
            "ferrum-cli",
            "segment",
            "metrics",
            "-w",
            "ws",
            "3",
            "--profile",
            "clinical",
            "--bin-width",
            "10",
            "--hu-range",
            "-100,0",
            "--hu-range",
            "0,100.5",
        ]);
        assert_eq!(tuned["bin_width"], 10.0);
        assert_eq!(tuned["hu_ranges"], json!([[-100.0, 0.0], [0.0, 100.5]]));
        for bad in ["100", "a,b", "1,2,3", "nan,1"] {
            assert!(
                Cli::try_parse_from(["ferrum-cli", "segment", "metrics", "-w", "ws", "3", "--hu-range", bad]).is_err(),
                "{bad}"
            );
        }
    }

    // covers 39.1-a, 39.2-a — CLI = MCP: the table and report become the same JSON params
    #[test]
    fn metrics_table_and_export_report_flags_become_parameters() {
        let call = |args: &[&str]| Cli::try_parse_from(args).unwrap().command.to_call().unwrap();
        let (name, p) = call(&[
            "ferrum-cli",
            "metrics",
            "table",
            "-w",
            "ws",
            "--segment",
            "1",
            "--segment",
            "2",
            "--profile",
            "quick",
            "--format",
            "csv",
        ]);
        assert_eq!(name, "metrics table");
        assert_eq!(p["segments"], json!([1, 2]));
        assert_eq!((p["profile"].as_str(), p["format"].as_str()), (Some("quick"), Some("csv")));
        let (_, plain) = call(&["ferrum-cli", "metrics", "table", "-w", "ws"]);
        assert!(
            plain.get("segments").is_none() && plain.get("profile").is_none() && plain.get("format").is_none(),
            "nothing is sent unasked"
        );
        assert!(
            Cli::try_parse_from(["ferrum-cli", "metrics", "table", "-w", "ws", "--format", "xlsx"]).is_err(),
            "an unknown format is refused"
        );
        let (name, p) = call(&[
            "ferrum-cli",
            "export",
            "report",
            "-w",
            "ws",
            "--format",
            "md",
            "--format",
            "json",
            "--segment",
            "1",
            "--profile",
            "clinical",
            "--title",
            "T",
            "--solid-min",
            "350",
            "--to",
            "2",
        ]);
        assert_eq!(name, "export report");
        assert_eq!(p["formats"], json!(["md", "json"]));
        assert_eq!(p["segments"], json!([1]));
        assert_eq!((p["profile"].as_str(), p["title"].as_str()), (Some("clinical"), Some("T")));
        assert_eq!((p["solid_min"].as_f64(), p["to"].as_u64()), (Some(350.0), Some(2)));
        let (_, plain) = call(&["ferrum-cli", "export", "report", "-w", "ws"]);
        assert!(
            plain.get("formats").is_none() && plain.get("segments").is_none() && plain.get("to").is_none(),
            "nothing is sent unasked"
        );
        assert!(
            Cli::try_parse_from(["ferrum-cli", "export", "report", "-w", "ws", "--format", "pdf"]).is_err(),
            "an unknown format is refused"
        );
    }

    #[test]
    // covers 17.8-d
    fn segment_measurements_become_calls() {
        let call = |args: &[&str]| Cli::try_parse_from(args).unwrap().command.to_call().unwrap();
        let (_, p) = call(&["ferrum-cli", "segment", "shape", "-w", "ws", "1", "--solid-min", "-300"]);
        assert_eq!(p["solid_min"], -300.0);
        let (name, p) = call(&["ferrum-cli", "segment", "distance", "-w", "ws", "3", "--to", "5"]);
        assert_eq!((name.as_str(), p["segment"].as_u64(), p["to"].as_u64()), ("segment distance", Some(3), Some(5)));
    }

    #[test]
    // covers 31.3-c
    fn view_slice_masked_flags_become_calls() {
        let call = |args: &[&str]| Cli::try_parse_from(args).unwrap().command.to_call().unwrap();
        let base = ["ferrum-cli", "view", "slice", "-w", "ws", "--plane", "axial", "--slice-number", "3"];
        let (name, p) = call(&[base.as_slice(), &["--masked"]].concat());
        assert_eq!(name, "view slice");
        assert_eq!(p["masked"], json!(true));
        assert!(p.get("masks").is_none());
        // --mask implies --masked; the corners become the box JSON
        let (_, p) =
            call(&[base.as_slice(), &["--mask", "v:5,3,0", "v:16,8,0", "--mask", "mm:0,0,0", "mm:10,10,0"]].concat());
        assert_eq!(p["masked"], json!(true));
        assert_eq!(p["masks"][0], json!({ "min": { "voxel": [5.0, 3.0, 0.0] }, "max": { "voxel": [16.0, 8.0, 0.0] } }));
        assert_eq!(p["masks"][1]["min"], json!({ "patient_mm": [0.0, 0.0, 0.0] }));
        // no flags: neither parameter is present
        let (_, p) = call(&base);
        assert!(p.get("masked").is_none());
        assert!(p.get("masks").is_none());
        assert!(p.get("ocr").is_none());
        // --ocr is its own flag (does not imply masking)
        let (_, p) = call(&[base.as_slice(), &["--ocr"]].concat());
        assert_eq!(p["ocr"], json!(true));
        assert!(p.get("masked").is_none());
        // a malformed corner point is refused
        let bad = Cli::try_parse_from([base.as_slice(), &["--mask", "v:5,3", "v:16,8,0"]].concat()).unwrap();
        assert!(bad.command.to_call().is_err());
    }

    #[test]
    // covers 35.2-c — CLI = MCP: recommend/select flags become the same JSON params
    fn engine_choice_flags_become_parameters() {
        let call = |args: &[&str]| Cli::try_parse_from(args).unwrap().command.to_call().unwrap();
        let (name, p) = call(&[
            "ferrum-cli",
            "engine",
            "recommend",
            "lung_nodules",
            "--modality",
            "CT",
            "--gpu-budget-mib",
            "8000",
            "--allow-research-only",
            "--prefer",
            "http://127.0.0.1:8765",
        ]);
        assert_eq!(name, "engine recommend");
        assert_eq!(
            (p["task"].as_str(), p["modality"].as_str(), p["gpu_budget_mib"].as_u64()),
            (Some("lung_nodules"), Some("CT"), Some(8000))
        );
        assert_eq!(p["allow_research_only"], json!(true));
        assert_eq!(p["prefer"], "http://127.0.0.1:8765");
        let (name, plain) = call(&["ferrum-cli", "engine", "select", "organs"]);
        assert_eq!(name, "engine select");
        assert_eq!(plain["task"], "organs");
        assert!(
            plain.get("modality").is_none()
                && plain.get("gpu_budget_mib").is_none()
                && plain.get("allow_research_only").is_none()
                && plain.get("prefer").is_none(),
            "nothing is sent unasked"
        );
        assert!(Cli::try_parse_from(["ferrum-cli", "engine", "recommend"]).is_err(), "the task is required");
        assert!(Cli::try_parse_from(["ferrum-cli", "engine", "select"]).is_err(), "the task is required");
    }

    #[test]
    fn command_lines_become_calls() {
        let call = |args: &[&str]| Cli::try_parse_from(args).unwrap().command.to_call().unwrap();
        let (name, p) = call(&["ferrum-cli", "measure", "distance", "-w", "ws", "v:0,0,0", "mm:1,2,3"]);
        assert_eq!(name, "measure distance");
        assert_eq!(p["points"][1], json!({ "patient_mm": [1.0, 2.0, 3.0] }));
        let (name, p) = call(&[
            "ferrum-cli",
            "view",
            "slice",
            "-w",
            "ws",
            "--plane",
            "axial",
            "--slice-number",
            "3",
            "--window",
            "-600,1500",
            "--overlay",
            "segments",
            "--segment-style",
            "fill",
            "--segment-opacity",
            "0.3",
        ]);
        assert_eq!((p["segment_style"].as_str(), p["segment_opacity"].as_f64()), (Some("fill"), Some(0.3)));
        assert_eq!(
            (name.as_str(), &p["window"]["center"], &p["overlays"][0]),
            ("view slice", &json!(-600.0), &json!("segments"))
        );
        assert!(p.get("at").is_none(), "absent options are left out");
        let (_, p) = call(&["ferrum-cli", "stats", "-w", "ws", "--box", "v:0,0,0", "v:2,2,2"]);
        assert_eq!(p["box"]["max"], json!({ "voxel": [2.0, 2.0, 2.0] }));
        let (_, p) = call(&["ferrum-cli", "stats", "-w", "ws", "--sphere", "v:1,1,1", "--radius-mm", "2"]);
        assert_eq!(p["sphere"]["radius_mm"], json!(2.0));
        let (_, p) = call(&[
            "ferrum-cli",
            "segment",
            "threshold",
            "-w",
            "ws",
            "--seed",
            "v:1,1,1",
            "--min",
            "-100",
            "--max",
            "200",
        ]);
        assert_eq!((p["min"].as_f64(), p["max"].as_f64()), (Some(-100.0), Some(200.0)));
        let (name, p) = call(&[
            "ferrum-cli",
            "segment",
            "interactive",
            "-w",
            "ws",
            "--segment",
            "3",
            "--append",
            "--roi",
            "v:0,0,0",
            "v:9,9,9",
            "--agent",
            "a",
            "-v:1,2,3",
        ]);
        assert_eq!(name, "segment interactive");
        assert_eq!(
            (p["segment"].as_u64(), p["append"].as_bool(), p["agent"].as_str()),
            (Some(3), Some(true), Some("a"))
        );
        assert_eq!(p["roi"]["max"], json!({ "voxel": [9.0, 9.0, 9.0] }));
        assert!(p.get("undo").is_none() && p.get("whole_volume").is_none(), "flags only when set");
        let (_, p) = call(&["ferrum-cli", "segment", "interactive", "-w", "ws", "--segment", "3", "--undo"]);
        assert!(p.get("prompts").is_none());
        let (name, p) = call(&["ferrum-cli", "segment", "auto", "-w", "ws", "--name-prefix", "m/", "--modality", "CT"]);
        assert_eq!(
            (name.as_str(), p["name_prefix"].as_str(), p["modality"].as_str()),
            ("segment auto", Some("m/"), Some("CT"))
        );
        let (name, p) = call(&[
            "ferrum-cli",
            "segment",
            "edit",
            "-w",
            "ws",
            "4",
            "--op",
            "restrict_to_box",
            "--box",
            "v:0,0,0",
            "v:1,1,1",
        ]);
        assert_eq!(
            (name.as_str(), p["segment"].as_u64(), p["box"]["min"]["voxel"][0].as_f64()),
            ("segment edit", Some(4), Some(0.0))
        );
        let (name, p) = call(&["ferrum-cli", "segment", "compare", "-w", "ws", "1", "2", "--b-workspace", "ws2"]);
        assert_eq!(
            (name.as_str(), p["b"].as_u64(), p["b_workspace"].as_str()),
            ("segment compare", Some(2), Some("ws2"))
        );
        let (_, p) = call(&["ferrum-cli", "segment", "components", "-w", "ws", "1", "--split"]);
        assert_eq!(p["split"], true);
        assert_eq!(call(&["ferrum-cli", "segment", "shape", "-w", "ws", "1"]).0, "segment shape");
        assert_eq!(call(&["ferrum-cli", "engine", "list"]).0, "engine list");
        // covers 23.4-c
        let (name, p) = call(&["ferrum-cli", "engine", "unload", "--group", "card"]);
        assert_eq!((name.as_str(), p["group"].as_str(), p.get("engine")), ("engine unload", Some("card"), None));
        let (name, p) = call(&["ferrum-cli", "run", "probe", "--params", r#"{"workspace":"w"}"#]);
        assert_eq!((name.as_str(), p["workspace"].as_str()), ("probe", Some("w")));
        let (name, p) = call(&["ferrum-cli", "review", "reject", "-w", "ws", "--segment", "2", "--by", "dr.k"]);
        assert_eq!((name.as_str(), p["segment"].as_u64()), ("review reject", Some(2)));
        let bad = Cli::try_parse_from(["ferrum-cli", "probe", "-w", "ws", "1,2,3"]).unwrap().command.to_call();
        assert!(bad.is_err());
        assert!(
            Cli::try_parse_from(["ferrum-cli", "stats", "-w", "ws", "--sphere", "v:1,1,1"]).is_err(),
            "radius is required"
        );
    }
}
