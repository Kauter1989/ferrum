//! Workspaces (`ferrum-workspace` v1): a directory holding the results of
//! working on one series, next to (never inside) the source data.
//!
//! ```text
//! ws/ct1/
//! ├── workspace.json    # format, version, source paths with size and SHA-256, series id
//! ├── annotations.json  # ferrum-annotations v2
//! ├── segments.nii.gz   # label map on the volume grid
//! ├── segments.json     # ferrum-segments v1: names, colours, provenance
//! ├── engine_inputs.json  # ferrum-engine-inputs v1: prompts behind engine segments
//! ├── renders/          # images written by the agent interface
//! └── audit.jsonl       # one JSON object per line
//! ```
//!
//! Source data is referenced and hashed, never copied or modified;
//! [`Workspace::verify_sources`] fails with [`IoError::SourceChanged`] when
//! a file differs from its recorded hash. Files are replaced atomically
//! (written next to the target, then renamed). See `docs/agent-skill.md` §6.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use ferrum_domain::{
    AnnotationReport, AnnotationSet, ResultStore, ReviewDecision, ReviewItem, ReviewStatus, SegmentationSet,
    SeriesDescriptor, Timestamp, Volume,
};
use rayon::prelude::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::annotations::{read_annotations, write_annotation_report};
use crate::engine_inputs::{read_engine_inputs, write_engine_inputs, EngineInput};
use crate::error::IoError;
use crate::lineage::{compact_entries, entry_from_json, entry_to_json};
use crate::nifti::{read_label_nifti, write_label_nifti};
use crate::segments::{read_segments, write_segments};
use ferrum_domain::lineage::LineageEntry;

pub mod changes;

/// Value of the `format` field of `workspace.json`.
pub const WORKSPACE_FORMAT: &str = "ferrum-workspace";
/// Version of the workspace layout: 1; 2 when the manifest names the open
/// volume of a multi-volume series (`source.volume`, ADR 0013); 3 adds the
/// optional content-lineage file `lineage.jsonl` (`ferrum-lineage/1`, Stage
/// 33). A manifest without a volume is written as version 1, so older FERRUM
/// versions keep opening it; readers accept every version up to this one.
pub const WORKSPACE_VERSION: u32 = 3;

/// File names inside a workspace.
pub mod files {
    /// Manifest.
    pub const MANIFEST: &str = "workspace.json";
    /// Annotations (`ferrum-annotations` v2).
    pub const ANNOTATIONS: &str = "annotations.json";
    /// Label map.
    pub const SEGMENTS_NIFTI: &str = "segments.nii.gz";
    /// Segment metadata (`ferrum-segments` v1).
    pub const SEGMENTS_JSON: &str = "segments.json";
    /// View state (`ferrum-view/1`, Stage 28).
    pub const VIEW_STATE: &str = "view.json";
    /// View event log (`ferrum-view/1`, Stage 28).
    pub const VIEW_EVENTS: &str = "view-events.json";
    /// Prompts behind interactive engine segments (`ferrum-engine-inputs` v1).
    pub const ENGINE_INPUTS: &str = "engine_inputs.json";
    /// Directory of rendered images.
    pub const RENDERS: &str = "renders";
    /// Audit log (JSON lines).
    pub const AUDIT: &str = "audit.jsonl";
    /// Content lineage of annotations and segment metadata (JSON lines,
    /// `ferrum-lineage/1`, Stage 33).
    pub const LINEAGE: &str = "lineage.jsonl";
    /// Demo narration steps (JSON lines, `ferrum-narration/1`, Stage 36).
    pub const NARRATION: &str = "narration.jsonl";
}

/// One source file with the size and hash recorded at creation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    /// Path relative to [`WorkspaceSource::path`] when the file lies below
    /// it, absolute otherwise.
    pub path: PathBuf,
    /// Size in bytes.
    pub size: u64,
    /// SHA-256, lower-case hex.
    pub sha256: String,
}

/// The series a workspace works on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceSource {
    /// Folder (DICOM) or file (NIfTI) that was opened.
    pub path: PathBuf,
    /// Series id within the source (see [`SeriesDescriptor::id`]).
    pub series_id: String,
    /// Format of the series (`DICOM`, `NIfTI`).
    pub format: String,
    /// Files that make up the series.
    pub files: Vec<SourceFile>,
    /// Id of the open volume of a multi-volume series (see
    /// `SeriesDescriptor::volume`); `None` for a single-volume series, or
    /// a workspace made before volumes (volume 1 is shown).
    pub volume: Option<String>,
}

impl WorkspaceSource {
    /// Absolute paths of the source files.
    pub fn file_paths(&self) -> Vec<PathBuf> {
        self.files.iter().map(|f| if f.path.is_absolute() { f.path.clone() } else { self.path.join(&f.path) }).collect()
    }
}

/// Contents of `workspace.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceManifest {
    /// Application that created the workspace, e.g. `FERRUM 0.2.0`.
    pub generator: String,
    /// Creation time.
    pub created: Timestamp,
    /// The series.
    pub source: WorkspaceSource,
    /// Modality declared for a source that carries none (NIfTI), e.g. `CT`;
    /// `None` when the source's own modality applies.
    pub modality: Option<String>,
}

impl WorkspaceManifest {
    fn to_json(&self) -> Value {
        let s = &self.source;
        let mut v = json!({
            "format": WORKSPACE_FORMAT,
            "version": if s.volume.is_some() { WORKSPACE_VERSION } else { 1 },
            "generator": self.generator,
            "created": self.created.to_rfc3339(),
            "source": {
                "path": s.path.to_string_lossy(),
                "series_id": s.series_id,
                "format": s.format,
                "files": s.files.iter().map(|f| json!({
                    "path": f.path.to_string_lossy(), "size": f.size, "sha256": f.sha256,
                })).collect::<Vec<_>>(),
            },
        });
        if let Some(m) = &self.modality {
            v["modality"] = json!(m);
        }
        if let Some(vol) = &s.volume {
            v["source"]["volume"] = json!(vol);
        }
        v
    }

    fn from_json(v: &Value) -> Result<Self, String> {
        if v["format"] != WORKSPACE_FORMAT {
            return Err(format!("not a {WORKSPACE_FORMAT} manifest"));
        }
        if !matches!(v["version"].as_u64(), Some(n) if (1..=u64::from(WORKSPACE_VERSION)).contains(&n)) {
            return Err(format!("unsupported {WORKSPACE_FORMAT} version {}", v["version"]));
        }
        let text = |v: &Value, key: &str| v[key].as_str().map(str::to_owned).ok_or(format!("{key} is missing"));
        let s = &v["source"];
        let files = s["files"]
            .as_array()
            .ok_or("source.files is missing")?
            .iter()
            .map(|f| {
                let sha256 = text(f, "sha256")?;
                if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(format!("bad sha256 {sha256:?}"));
                }
                Ok(SourceFile {
                    path: text(f, "path")?.into(),
                    size: f["size"].as_u64().ok_or("size is missing")?,
                    sha256,
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Self {
            generator: text(v, "generator").unwrap_or_default(),
            created: Timestamp::parse_rfc3339(&text(v, "created")?).ok_or("created: expected an RFC 3339 time")?,
            source: WorkspaceSource {
                path: text(s, "path")?.into(),
                series_id: text(s, "series_id")?,
                format: text(s, "format").unwrap_or_default(),
                files,
                volume: s["volume"].as_str().map(str::to_owned),
            },
            modality: v["modality"].as_str().map(str::to_owned),
        })
    }
}

/// An open workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    root: PathBuf,
    manifest: WorkspaceManifest,
}

/// SHA-256 of a file (lower-case hex) and its size.
pub fn sha256_file(path: &Path) -> Result<(String, u64), IoError> {
    let mut f = std::fs::File::open(path).map_err(|e| IoError::os(path, e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut size = 0u64;
    loop {
        let n = f.read(&mut buf).map_err(|e| IoError::os(path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        size += n as u64;
    }
    let hex = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok((hex, size))
}

/// Writes `bytes` to `path` atomically.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), IoError> {
    let tmp = partial_path(path);
    std::fs::write(&tmp, bytes).map_err(|e| IoError::os(&tmp, e))?;
    std::fs::rename(&tmp, path).map_err(|e| IoError::os(path, e))
}

/// `dir/name.ext` → `dir/.partial-name.ext` (keeps the extension, so
/// writers that look at it behave the same).
fn partial_path(path: &Path) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    path.with_file_name(format!(".partial-{name}"))
}

/// Removes `path` if it exists.
fn remove_if_exists(path: &Path) -> Result<(), IoError> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(IoError::os(path, e)),
        _ => Ok(()),
    }
}

/// Refuses a symlink or other non-regular file, as the change watcher does:
/// a planted link must not drive a read of a target outside the workspace.
fn refuse_non_regular(path: &Path) -> Result<(), IoError> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| IoError::os(path, e))?;
    if !meta.file_type().is_file() {
        return Err(IoError::invalid(path, "not a regular file"));
    }
    Ok(())
}

/// Refuses a planted link at `path`; a missing entry is fine (a create makes
/// a regular file). Looks at the link's OWN entry, so a **dangling** symlink
/// is refused instead of read as absent — `exists()` follows links, and a
/// create+append would then write the target outside the workspace.
fn refuse_planted_link(path: &Path) -> Result<(), IoError> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => refuse_non_regular(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(IoError::os(path, e)),
    }
}

impl Workspace {
    /// Creates a workspace in `root` (created if needed) for `series`,
    /// opened from `source`. Hashes every file of the series. Fails if
    /// `root` already holds a workspace or lies inside the source folder.
    pub fn create(root: &Path, source: &Path, series: &SeriesDescriptor, generator: &str) -> Result<Self, IoError> {
        let manifest_path = root.join(files::MANIFEST);
        if manifest_path.exists() {
            return Err(IoError::invalid(root, "already a workspace; open it instead"));
        }
        let source_abs = std::path::absolute(source).map_err(|e| IoError::os(source, e))?;
        let root_abs = std::path::absolute(root).map_err(|e| IoError::os(root, e))?;
        if source_abs.is_dir() && root_abs.starts_with(&source_abs) {
            return Err(IoError::invalid(root, "a workspace must not lie inside the source data"));
        }
        let files = series
            .sources
            .par_iter()
            .map(|f| {
                let abs = std::path::absolute(f).map_err(|e| IoError::os(f, e))?;
                let (sha256, size) = sha256_file(&abs)?;
                let path = abs.strip_prefix(&source_abs).ok().filter(|p| !p.as_os_str().is_empty());
                Ok(SourceFile { path: path.map_or(abs.clone(), Path::to_path_buf), size, sha256 })
            })
            .collect::<Result<Vec<_>, IoError>>()?;
        std::fs::create_dir_all(root_abs.join(files::RENDERS)).map_err(|e| IoError::os(root, e))?;
        let manifest = WorkspaceManifest {
            generator: generator.to_owned(),
            created: Timestamp::now(),
            source: WorkspaceSource {
                path: source_abs,
                series_id: series.id.clone(),
                format: series.format.clone(),
                files,
                volume: None,
            },
            modality: None,
        };
        let text =
            serde_json::to_string_pretty(&manifest.to_json()).map_err(|e| IoError::invalid(root, e.to_string()))?;
        write_atomic(&manifest_path, text.as_bytes())?;
        Ok(Self { root: root_abs, manifest })
    }

    /// Creates a workspace in `root` for a series retrieved from a PACS URL
    /// (DICOMweb or DIMSE). The source is the URL itself: no local files are
    /// hashed or written, because retrieved pixel data stays in memory
    /// (ADR 0021 §2). Each load re-retrieves the series from the archive, so
    /// the workspace records no content hash — the URL identifies the source.
    /// Fails if `root` already holds a workspace.
    pub fn create_remote(
        root: &Path,
        source: &Path,
        series: &SeriesDescriptor,
        generator: &str,
    ) -> Result<Self, IoError> {
        let manifest_path = root.join(files::MANIFEST);
        if manifest_path.exists() {
            return Err(IoError::invalid(root, "already a workspace; open it instead"));
        }
        let root_abs = std::path::absolute(root).map_err(|e| IoError::os(root, e))?;
        std::fs::create_dir_all(root_abs.join(files::RENDERS)).map_err(|e| IoError::os(root, e))?;
        let manifest = WorkspaceManifest {
            generator: generator.to_owned(),
            created: Timestamp::now(),
            source: WorkspaceSource {
                path: source.to_path_buf(),
                series_id: series.id.clone(),
                format: series.format.clone(),
                files: Vec::new(),
                volume: None,
            },
            modality: None,
        };
        let text =
            serde_json::to_string_pretty(&manifest.to_json()).map_err(|e| IoError::invalid(root, e.to_string()))?;
        write_atomic(&manifest_path, text.as_bytes())?;
        Ok(Self { root: root_abs, manifest })
    }

    /// Declares the modality of a source that carries none (e.g. `CT` for a
    /// NIfTI file), or clears it with `None`; saved in the manifest.
    pub fn set_modality(&mut self, modality: Option<&str>) -> Result<(), IoError> {
        self.manifest.modality = modality.map(str::to_owned);
        let path = self.root.join(files::MANIFEST);
        let text = serde_json::to_string_pretty(&self.manifest.to_json())
            .map_err(|e| IoError::invalid(&path, e.to_string()))?;
        write_atomic(&path, text.as_bytes())
    }

    /// Records the open volume of a multi-volume series (its id), or
    /// clears it with `None`; saved in the manifest.
    pub fn set_volume(&mut self, volume: Option<&str>) -> Result<(), IoError> {
        self.manifest.source.volume = volume.map(str::to_owned);
        let path = self.root.join(files::MANIFEST);
        let text = serde_json::to_string_pretty(&self.manifest.to_json())
            .map_err(|e| IoError::invalid(&path, e.to_string()))?;
        write_atomic(&path, text.as_bytes())?;
        changes::publish(&self.root, changes::Touched::Manifest);
        Ok(())
    }

    /// Opens the workspace in `root`.
    pub fn open(root: &Path) -> Result<Self, IoError> {
        let path = root.join(files::MANIFEST);
        let text = std::fs::read_to_string(&path).map_err(|e| IoError::os(&path, e))?;
        let v: Value = serde_json::from_str(&text).map_err(|e| IoError::parse(&path, e))?;
        let manifest = WorkspaceManifest::from_json(&v).map_err(|m| IoError::invalid(&path, m))?;
        let root = std::path::absolute(root).map_err(|e| IoError::os(root, e))?;
        Ok(Self { root, manifest })
    }

    /// Workspace directory (absolute).
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The manifest.
    pub fn manifest(&self) -> &WorkspaceManifest {
        &self.manifest
    }

    /// Path of `name` inside the workspace (see [`files`]).
    pub fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// Checks that every source file still exists with the recorded size
    /// and SHA-256.
    pub fn verify_sources(&self) -> Result<(), IoError> {
        let s = &self.manifest.source;
        s.files.par_iter().zip(s.file_paths()).try_for_each(|(f, path)| {
            let changed = |reason: String| IoError::SourceChanged { path: path.clone(), reason };
            let meta = std::fs::metadata(&path).map_err(|e| changed(e.to_string()))?;
            if meta.len() != f.size {
                return Err(changed(format!("size {} instead of {}", meta.len(), f.size)));
            }
            let (sha, _) = sha256_file(&path)?;
            if sha != f.sha256 {
                return Err(changed("content differs from the recorded SHA-256".into()));
            }
            Ok(())
        })
    }

    /// Saves the annotations (an empty report removes the file).
    pub fn save_annotations(&self, report: &AnnotationReport, generator: &str) -> Result<(), IoError> {
        let path = self.path(files::ANNOTATIONS);
        if report.annotations.is_empty() {
            remove_if_exists(&path)?;
            changes::publish(&self.root, changes::Touched::Annotations);
            return Ok(());
        }
        let tmp = partial_path(&path);
        write_annotation_report(report, generator, &tmp)?;
        std::fs::rename(&tmp, &path).map_err(|e| IoError::os(&path, e))?;
        changes::publish(&self.root, changes::Touched::Annotations);
        Ok(())
    }

    /// Loads the annotations of a volume of `dims`, or `None` if there are
    /// none.
    pub fn load_annotations(&self, dims: [u32; 3]) -> Result<Option<AnnotationSet>, IoError> {
        let path = self.path(files::ANNOTATIONS);
        if !path.exists() {
            return Ok(None);
        }
        read_annotations(&path, Some(dims)).map(Some)
    }

    /// Saves the label map and segment metadata of `set` (on the grid of
    /// `volume`). A set without segments removes both files.
    pub fn save_segments(&self, set: &SegmentationSet, volume: &Volume, generator: &str) -> Result<(), IoError> {
        let (nifti, meta) = (self.path(files::SEGMENTS_NIFTI), self.path(files::SEGMENTS_JSON));
        if set.segments().is_empty() {
            remove_if_exists(&nifti)?;
            remove_if_exists(&meta)?;
            changes::publish(&self.root, changes::Touched::Segments);
            return Ok(());
        }
        let (tmp_nifti, tmp_meta) = (partial_path(&nifti), partial_path(&meta));
        write_label_nifti(set.labels(), volume, &tmp_nifti)?;
        write_segments(set, volume.spacing(), generator, &tmp_meta)?;
        std::fs::rename(&tmp_nifti, &nifti).map_err(|e| IoError::os(&nifti, e))?;
        std::fs::rename(&tmp_meta, &meta).map_err(|e| IoError::os(&meta, e))?;
        changes::publish(&self.root, changes::Touched::Segments);
        Ok(())
    }

    /// Loads the segments on the grid of `volume`, or `None` if there are
    /// none. Labels without metadata get default segments.
    pub fn load_segments(&self, volume: &Volume) -> Result<Option<SegmentationSet>, IoError> {
        let (nifti, meta) = (self.path(files::SEGMENTS_NIFTI), self.path(files::SEGMENTS_JSON));
        if !nifti.exists() {
            return Ok(None);
        }
        let labels = read_label_nifti(&nifti, volume)?;
        let segments = if meta.exists() { read_segments(&meta)? } else { Vec::new() };
        Ok(Some(SegmentationSet::from_labels(labels, segments)))
    }

    /// Saves the prompts behind interactive engine segments; an empty list
    /// removes the file.
    pub fn save_engine_inputs(&self, inputs: &[EngineInput], generator: &str) -> Result<(), IoError> {
        let path = self.path(files::ENGINE_INPUTS);
        if inputs.is_empty() {
            return remove_if_exists(&path);
        }
        let tmp = partial_path(&path);
        write_engine_inputs(inputs, generator, &tmp)?;
        std::fs::rename(&tmp, &path).map_err(|e| IoError::os(&path, e))
    }

    /// Loads the prompts behind interactive engine segments (empty if none
    /// were saved).
    pub fn load_engine_inputs(&self) -> Result<Vec<EngineInput>, IoError> {
        let path = self.path(files::ENGINE_INPUTS);
        if !path.exists() {
            return Ok(Vec::new());
        }
        read_engine_inputs(&path)
    }

    /// Saves the view state (`ferrum-view/1`, Stage 28) with its revision and
    /// the study's source hash, atomically, and notifies the change. The
    /// state holds numbers and labels only (28.5-a).
    pub fn save_view_state(
        &self,
        state: &ferrum_domain::ViewState,
        revision: u64,
        source_hash: &str,
    ) -> Result<(), IoError> {
        let path = self.path(files::VIEW_STATE);
        let doc = serde_json::json!({
            "format": crate::view_state::VIEW_STATE_FORMAT,
            "revision": revision,
            "source_hash": source_hash,
            "state": crate::view_state::state_to_json(state),
        });
        let tmp = partial_path(&path);
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| IoError::invalid(&path, e.to_string()))?;
        std::fs::write(&tmp, bytes).map_err(|e| IoError::os(&path, e))?;
        std::fs::rename(&tmp, &path).map_err(|e| IoError::os(&path, e))?;
        changes::publish(&self.root, changes::Touched::ViewState);
        Ok(())
    }

    /// Loads the view state, its revision and source hash, or `None` when no
    /// state was saved (the client then uses the volume's own default).
    pub fn load_view_state(&self) -> Result<Option<crate::view_state::SavedViewState>, IoError> {
        let path = self.path(files::VIEW_STATE);
        if !path.exists() {
            return Ok(None);
        }
        refuse_non_regular(&path)?;
        let bytes = std::fs::read(&path).map_err(|e| IoError::os(&path, e))?;
        let doc: Value = serde_json::from_slice(&bytes).map_err(|e| IoError::parse(&path, e))?;
        let revision = doc["revision"].as_u64().unwrap_or(0);
        let source_hash = doc["source_hash"].as_str().unwrap_or_default().to_string();
        let state = crate::view_state::state_from_json(&doc["state"]).map_err(|e| IoError::invalid(&path, e))?;
        Ok(Some((state, revision, source_hash)))
    }

    /// Saves the view event log (`ferrum-view/1`, Stage 28), atomically, and
    /// notifies the change. The log keeps the last 512 events; `next` is the
    /// last sequence number and `dropped` counts the evicted ones.
    pub fn save_view_events(
        &self,
        events: &[(u64, ferrum_domain::ViewEvent)],
        next: u64,
        dropped: u64,
    ) -> Result<(), IoError> {
        let path = self.path(files::VIEW_EVENTS);
        let list: Vec<Value> = events.iter().map(|(seq, e)| crate::view_state::event_to_json(*seq, e)).collect();
        let doc = serde_json::json!({
            "format": crate::view_state::VIEW_STATE_FORMAT,
            "next": next,
            "dropped": dropped,
            "events": list,
        });
        let tmp = partial_path(&path);
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| IoError::invalid(&path, e.to_string()))?;
        std::fs::write(&tmp, bytes).map_err(|e| IoError::os(&path, e))?;
        std::fs::rename(&tmp, &path).map_err(|e| IoError::os(&path, e))?;
        changes::publish(&self.root, changes::Touched::ViewEvents);
        Ok(())
    }

    /// Loads the view event log (empty when none was saved): the events with
    /// their sequence numbers, the last sequence number and the dropped count.
    pub fn load_view_events(&self) -> Result<crate::view_state::SavedViewEvents, IoError> {
        let path = self.path(files::VIEW_EVENTS);
        if !path.exists() {
            return Ok((Vec::new(), 0, 0));
        }
        refuse_non_regular(&path)?;
        let bytes = std::fs::read(&path).map_err(|e| IoError::os(&path, e))?;
        let doc: Value = serde_json::from_slice(&bytes).map_err(|e| IoError::parse(&path, e))?;
        let next = doc["next"].as_u64().unwrap_or(0);
        let dropped = doc["dropped"].as_u64().unwrap_or(0);
        let mut events = Vec::new();
        if let Some(list) = doc["events"].as_array() {
            for item in list {
                let parsed = crate::view_state::event_from_json(item).map_err(|e| IoError::invalid(&path, e))?;
                events.push(parsed);
            }
        }
        Ok((events, next, dropped))
    }

    /// Appends one entry to the audit log; a `time` field is added if
    /// missing. `entry` must be a JSON object.
    pub fn append_audit(&self, entry: Value) -> Result<(), IoError> {
        let path = self.path(files::AUDIT);
        let Value::Object(mut map) = entry else {
            return Err(IoError::invalid(&path, "audit entries must be JSON objects"));
        };
        if !map.contains_key("time") {
            let mut ordered = serde_json::Map::new();
            ordered.insert("time".into(), Value::String(Timestamp::now().to_rfc3339()));
            ordered.extend(map);
            map = ordered;
        }
        let mut line =
            serde_json::to_string(&Value::Object(map)).map_err(|e| IoError::invalid(&path, e.to_string()))?;
        line.push('\n');
        let mut f =
            std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|e| IoError::os(&path, e))?;
        f.write_all(line.as_bytes()).map_err(|e| IoError::os(&path, e))
    }

    /// All audit entries, oldest first.
    pub fn read_audit(&self) -> Result<Vec<Value>, IoError> {
        let path = self.path(files::AUDIT);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(IoError::os(&path, e)),
        };
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).map_err(|e| IoError::parse(&path, e)))
            .collect()
    }

    /// The SHA-256 digest identifying the workspace's source: the file hashes
    /// in manifest order, or the source path for a PACS source with no local
    /// files. One implementation for the agent and the desktop (33.2-a).
    pub fn source_sha256(&self) -> String {
        let mut h = Sha256::new();
        let source = &self.manifest().source;
        if source.files.is_empty() {
            h.update(source.path.to_string_lossy().as_bytes());
        } else {
            for f in &source.files {
                h.update(f.sha256.as_bytes());
            }
        }
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Appends one content-lineage entry (`ferrum-lineage/1`, Stage 33).
    pub fn append_lineage(&self, entry: &LineageEntry) -> Result<(), IoError> {
        let path = self.path(files::LINEAGE);
        let mut line =
            serde_json::to_string(&entry_to_json(entry)).map_err(|e| IoError::invalid(&path, e.to_string()))?;
        line.push('\n');
        let mut f =
            std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|e| IoError::os(&path, e))?;
        f.write_all(line.as_bytes()).map_err(|e| IoError::os(&path, e))
    }

    /// All lineage entries, oldest first; empty when the file is absent.
    pub fn read_lineage(&self) -> Result<Vec<LineageEntry>, IoError> {
        let path = self.path(files::LINEAGE);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(IoError::os(&path, e)),
        };
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                let v: Value = serde_json::from_str(l).map_err(|e| IoError::parse(&path, e))?;
                entry_from_json(&v).map_err(|e| IoError::invalid(&path, format!("lineage entry: {e}")))
            })
            .collect()
    }

    /// Appends one narration step (`ferrum-narration/1`, Stage 36, 36.4-a):
    /// assigns the next monotonic id and the current time, appends the line
    /// and keeps the last [`crate::narration::MAX_NARRATION_STEPS`] steps (an
    /// over-cap file is rewritten atomically, oldest evicted first; ids never
    /// repeat). The step's serialised line is bounded by
    /// [`crate::narration::MAX_STEP_BYTES`], and the caps are mutually
    /// consistent, so a bounded append can never grow the file past its own
    /// read cap. Returns the stored step and the number of steps kept. The
    /// caller serialises concurrent appends (the agent takes the workspace
    /// lock, as `view set` does).
    pub fn append_narration(
        &self,
        phase: &str,
        text: &str,
        actor: &str,
        view_target: Option<Value>,
        segment: Option<u8>,
    ) -> Result<(crate::narration::NarrationStep, usize), IoError> {
        use crate::narration::{
            step_to_json, validate_fields, NarrationStep, MAX_NARRATION_BYTES, MAX_NARRATION_STEPS, MAX_STEP_BYTES,
        };
        let path = self.path(files::NARRATION);
        validate_fields(phase, text, actor, view_target.as_ref(), segment).map_err(|e| IoError::invalid(&path, e))?;
        let mut steps = self.read_narration()?;
        let id = match steps.last() {
            Some(s) => s.id.checked_add(1).ok_or_else(|| IoError::invalid(&path, "narration ids exhausted"))?,
            None => 1,
        };
        let step = NarrationStep {
            id,
            phase: phase.to_owned(),
            text: text.to_owned(),
            ts: Timestamp::now(),
            actor: actor.to_owned(),
            view_target,
            segment,
        };
        let mut line =
            serde_json::to_string(&step_to_json(&step)).map_err(|e| IoError::invalid(&path, e.to_string()))?;
        if line.len() > MAX_STEP_BYTES {
            return Err(IoError::invalid(
                &path,
                format!("narration step larger than {MAX_STEP_BYTES} serialised bytes"),
            ));
        }
        line.push('\n');
        // Guard the open itself: a link planted since the read must not turn
        // the create+append into a write outside the workspace (a dangling
        // symlink reads as absent to exists(), so check the link's own entry).
        refuse_planted_link(&path)?;
        let mut f =
            std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|e| IoError::os(&path, e))?;
        f.write_all(line.as_bytes()).map_err(|e| IoError::os(&path, e))?;
        steps.push(step.clone());
        let size = std::fs::metadata(&path).map_err(|e| IoError::os(&path, e))?.len();
        if steps.len() > MAX_NARRATION_STEPS || size > MAX_NARRATION_BYTES {
            steps = self.evict_narration(&path, steps)?;
        }
        Ok((step, steps.len()))
    }

    /// The narration steps, oldest first; empty when the file is absent. At
    /// most the last [`crate::narration::MAX_NARRATION_STEPS`] steps are
    /// returned. Only a regular file of bounded size is read; a malformed
    /// line is an error naming the file. A dangling symlink is refused, not
    /// treated as absent: `exists()` follows links, and an append would then
    /// create the target outside the workspace.
    pub fn read_narration(&self) -> Result<Vec<crate::narration::NarrationStep>, IoError> {
        use crate::narration::{step_from_json, MAX_NARRATION_BYTES, MAX_NARRATION_STEPS};
        let path = self.path(files::NARRATION);
        refuse_planted_link(&path)?;
        let meta = match std::fs::metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(IoError::os(&path, e)),
        };
        if meta.len() > MAX_NARRATION_BYTES {
            return Err(IoError::invalid(&path, format!("narration.jsonl larger than {MAX_NARRATION_BYTES} bytes")));
        }
        let text = std::fs::read_to_string(&path).map_err(|e| IoError::os(&path, e))?;
        let mut steps: Vec<_> = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                let v: Value = serde_json::from_str(l).map_err(|e| IoError::parse(&path, e))?;
                step_from_json(&v).map_err(|e| IoError::invalid(&path, format!("narration step: {e}")))
            })
            .collect::<Result<_, _>>()?;
        if steps.len() > MAX_NARRATION_STEPS {
            steps = steps.split_off(steps.len() - MAX_NARRATION_STEPS);
        }
        Ok(steps)
    }

    /// Rewrites `narration.jsonl` to its bounded window: the last
    /// [`crate::narration::MAX_NARRATION_STEPS`] steps, and never more than
    /// [`crate::narration::MAX_NARRATION_BYTES`] serialised (evicting by bytes
    /// as well as count keeps the file readable even for a legacy file of
    /// oversized steps). Atomic; returns the kept steps.
    fn evict_narration(
        &self,
        path: &Path,
        steps: Vec<crate::narration::NarrationStep>,
    ) -> Result<Vec<crate::narration::NarrationStep>, IoError> {
        use crate::narration::{step_to_json, MAX_NARRATION_BYTES, MAX_NARRATION_STEPS};
        let start = steps.len().saturating_sub(MAX_NARRATION_STEPS);
        let kept = &steps[start..];
        let mut lines = Vec::with_capacity(kept.len());
        let mut total: u64 = 0;
        for s in kept {
            let line = serde_json::to_string(&step_to_json(s)).map_err(|e| IoError::invalid(path, e.to_string()))?;
            total += line.len() as u64 + 1;
            lines.push(line);
        }
        let mut drop = 0;
        while total > MAX_NARRATION_BYTES && lines.len() - drop > 1 {
            total -= lines[drop].len() as u64 + 1;
            drop += 1;
        }
        let mut text = String::new();
        for line in &lines[drop..] {
            text.push_str(line);
            text.push('\n');
        }
        write_atomic(path, text.as_bytes())?;
        Ok(steps[start + drop..].to_vec())
    }

    /// Compacts the lineage (33.5-b): keeps review boundaries and the last
    /// `keep_last` per item, rewrites the file atomically and appends a
    /// `compacted` marker listing what went. `None` keeps everything. Returns
    /// the `(id, rev)` pairs dropped.
    pub fn compact_lineage(&self, keep_last: Option<usize>) -> Result<Vec<(u64, u64)>, IoError> {
        let entries = self.read_lineage()?;
        let (kept, dropped) = compact_entries(&entries, keep_last);
        if dropped.is_empty() {
            return Ok(dropped);
        }
        let path = self.path(files::LINEAGE);
        let mut text = String::new();
        for e in &kept {
            text.push_str(
                &serde_json::to_string(&entry_to_json(e)).map_err(|e| IoError::invalid(&path, e.to_string()))?,
            );
            text.push('\n');
        }
        let marker = LineageEntry::compaction(Timestamp::now(), dropped.clone());
        text.push_str(
            &serde_json::to_string(&entry_to_json(&marker)).map_err(|e| IoError::invalid(&path, e.to_string()))?,
        );
        text.push('\n');
        let tmp = path.with_extension("jsonl.tmp");
        std::fs::write(&tmp, text.as_bytes()).map_err(|e| IoError::os(&tmp, e))?;
        std::fs::rename(&tmp, &path).map_err(|e| IoError::os(&path, e))?;
        Ok(dropped)
    }
}

/// A workspace as the desktop app's [`ResultStore`]: review decisions are
/// written to the workspace and its audit log.
#[derive(Debug, Clone)]
pub struct WorkspaceStore {
    workspace: Workspace,
    generator: String,
}

impl WorkspaceStore {
    /// Opens the workspace in `root`; `generator` names the application in
    /// the files it writes.
    pub fn open(root: &Path, generator: &str) -> Result<Self, IoError> {
        Ok(Self { workspace: Workspace::open(root)?, generator: generator.to_owned() })
    }

    /// The workspace.
    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }
}

impl ResultStore for WorkspaceStore {
    fn describe(&self) -> String {
        self.workspace.root().display().to_string()
    }

    fn source_paths(&self) -> Vec<PathBuf> {
        vec![self.workspace.manifest().source.path.clone()]
    }

    fn series_id(&self) -> String {
        self.workspace.manifest().source.series_id.clone()
    }

    fn verify(&self) -> Result<(), String> {
        self.workspace.verify_sources().map_err(|e| e.to_string())
    }

    fn load(&self, volume: &Volume) -> Result<(Option<AnnotationSet>, Option<SegmentationSet>), String> {
        let d = volume.dims();
        let annotations = self.workspace.load_annotations([d.x, d.y, d.z]).map_err(|e| e.to_string())?;
        let segments = self.workspace.load_segments(volume).map_err(|e| e.to_string())?;
        Ok((annotations, segments))
    }

    fn save(&self, annotations: &AnnotationReport, segments: &SegmentationSet, volume: &Volume) -> Result<(), String> {
        self.workspace.save_annotations(annotations, &self.generator).map_err(|e| e.to_string())?;
        self.workspace.save_segments(segments, volume, &self.generator).map_err(|e| e.to_string())
    }

    fn modality(&self) -> Option<String> {
        // read from the manifest on disk, so a declaration made by the agent meanwhile counts
        Workspace::open(self.workspace.root()).ok().and_then(|w| w.manifest().modality.clone())
    }

    fn set_modality(&self, modality: &str) -> Result<(), String> {
        let m = ferrum_domain::parse_modality(modality)?;
        let mut w = Workspace::open(self.workspace.root()).map_err(|e| e.to_string())?;
        w.set_modality(Some(&m)).map_err(|e| e.to_string())
    }

    fn volume(&self) -> Option<String> {
        // read from the manifest on disk, so a switch made by the agent meanwhile counts
        Workspace::open(self.workspace.root()).ok().and_then(|w| w.manifest().source.volume.clone())
    }

    fn set_volume(&self, volume: &str) -> Result<(), String> {
        let mut w = Workspace::open(self.workspace.root()).map_err(|e| e.to_string())?;
        if w.manifest().source.volume.as_deref() == Some(volume) {
            return Ok(());
        }
        w.set_volume(Some(volume)).map_err(|e| e.to_string())?;
        let entry = json!({ "command": "volume", "source": "desktop", "params": { "volume": volume }, "ok": true });
        w.append_audit(entry).map_err(|e| e.to_string())
    }

    fn log(&self, d: &ReviewDecision) -> Result<(), String> {
        let (kind, id) = match d.item {
            ReviewItem::Annotation(id) => ("annotation", id),
            ReviewItem::Segment(label) => ("segment", u64::from(label)),
        };
        let command = match d.status {
            ReviewStatus::Confirmed => "review confirm",
            ReviewStatus::Rejected => "review reject",
            ReviewStatus::Proposed => "review reopen",
        };
        let entry = json!({
            "command": command,
            "source": "desktop",
            "params": { kind: id, "name": d.name, "by": d.by },
            "ok": true,
        });
        self.workspace.append_audit(entry).map_err(|e| e.to_string())
    }

    fn lineage(&self) -> Result<Vec<ferrum_domain::lineage::LineageEntry>, String> {
        self.workspace.read_lineage().map_err(|e| e.to_string())
    }

    fn append_lineage(&self, entries: &[ferrum_domain::lineage::LineageEntry]) -> Result<(), String> {
        for e in entries {
            self.workspace.append_lineage(e).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn source_sha256(&self) -> String {
        self.workspace.source_sha256()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrum_domain::{Annotation, Dims3, LabelMap, Provenance, ReviewStatus, SliceAxis, SliceKey, StudyInfo};
    use glam::{Vec2, Vec3};

    struct Fixture {
        _dir: tempfile::TempDir,
        source: PathBuf,
        root: PathBuf,
        series: SeriesDescriptor,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("series");
        std::fs::create_dir_all(source.join("sub")).unwrap();
        let a = source.join("a.dcm");
        let b = source.join("sub/b.dcm");
        std::fs::write(&a, b"abc").unwrap();
        std::fs::write(&b, vec![7u8; 100_000]).unwrap();
        let series = SeriesDescriptor {
            id: "1.2.3".into(),
            format: "DICOM".into(),
            description: String::new(),
            modality: "CT".into(),
            dims: Dims3::new(2, 2, 2),
            sources: vec![a, b],
            volume: None,
        };
        let root = dir.path().join("ws/ct1");
        Fixture { _dir: dir, source, root, series }
    }

    fn volume() -> Volume {
        let dims = Dims3::new(2, 2, 2);
        Volume::from_physical(dims, Vec3::ONE, &vec![0.0; dims.voxel_count()]).unwrap()
    }

    #[test]
    fn create_open_and_verify() {
        let f = fixture();
        let ws = Workspace::create(&f.root, &f.source, &f.series, "FERRUM test").unwrap();
        let files = &ws.manifest().source.files;
        assert_eq!(files[0].path, PathBuf::from("a.dcm"));
        assert_eq!(files[1].path, PathBuf::from("sub/b.dcm"));
        assert_eq!(files[0].sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(files[1].size, 100_000);
        assert!(ws.path(files::RENDERS).is_dir());
        let mut opened = Workspace::open(&f.root).unwrap();
        assert_eq!(opened, ws);
        assert_eq!(opened.manifest().modality, None);
        opened.set_modality(Some("CT")).unwrap();
        assert_eq!(Workspace::open(&f.root).unwrap().manifest().modality.as_deref(), Some("CT"));
        opened.set_modality(None).unwrap();
        assert_eq!(Workspace::open(&f.root).unwrap(), ws);
        assert_eq!(opened.manifest().source.file_paths()[1], f.source.join("sub/b.dcm"));
        opened.verify_sources().unwrap();
        assert!(matches!(Workspace::create(&f.root, &f.source, &f.series, "x"), Err(IoError::Invalid { .. })));
        assert!(matches!(
            Workspace::create(&f.source.join("ws"), &f.source, &f.series, "x"),
            Err(IoError::Invalid { .. })
        ));

        std::fs::write(&f.series.sources[0], b"abd").unwrap();
        let err = opened.verify_sources().unwrap_err();
        assert!(matches!(&err, IoError::SourceChanged { reason, .. } if reason.contains("SHA-256")), "{err}");
        std::fs::write(&f.series.sources[0], b"abcd").unwrap();
        assert!(
            matches!(opened.verify_sources(), Err(IoError::SourceChanged { reason, .. }) if reason.contains("size"))
        );
        std::fs::remove_file(&f.series.sources[0]).unwrap();
        assert!(matches!(opened.verify_sources(), Err(IoError::SourceChanged { .. })));
    }

    #[test]
    fn the_open_volume_is_kept_with_version_3_only_when_set() {
        // covers 20.3-f
        let f = fixture();
        let mut ws = Workspace::create(&f.root, &f.source, &f.series, "FERRUM test").unwrap();
        let version = || {
            let text = std::fs::read_to_string(f.root.join(files::MANIFEST)).unwrap();
            serde_json::from_str::<Value>(&text).unwrap()["version"].as_u64().unwrap()
        };
        assert_eq!((version(), ws.manifest().source.volume.clone()), (1, None), "single volume: version 1");
        ws.set_volume(Some("1.2.3#v=b1000")).unwrap();
        assert_eq!(version(), 3);
        let opened = Workspace::open(&f.root).unwrap();
        assert_eq!(opened.manifest().source.volume.as_deref(), Some("1.2.3#v=b1000"));
        assert_eq!(opened, ws);
        ws.set_volume(None).unwrap();
        assert_eq!((version(), Workspace::open(&f.root).unwrap().manifest().source.volume.clone()), (1, None));
        // a newer layout is refused, not misread
        let path = f.root.join(files::MANIFEST);
        let text = std::fs::read_to_string(&path).unwrap().replace("\"version\": 1", "\"version\": 4");
        std::fs::write(&path, text).unwrap();
        assert!(matches!(Workspace::open(&f.root), Err(IoError::Invalid { .. })));
    }

    #[test]
    fn lineage_append_read_and_tombstone() {
        // covers 33.1-a (k mutations -> k+1 states), 33.1-c (deleted tombstone)
        use ferrum_domain::lineage::{Actor, AnnotationSnapshot, ItemKind, LineageEvent, LineageState};
        let f = fixture();
        let ws = Workspace::create(&f.root, &f.source, &f.series, "FERRUM test").unwrap();
        assert!(ws.read_lineage().unwrap().is_empty());
        let snap = |name: &str| {
            LineageState::Annotation(AnnotationSnapshot {
                kind: "Distance".into(),
                axis: 2,
                slice_index: 1,
                points_mm: vec![[0.0, 0.0], [3.0, 4.0]],
                name: name.into(),
                text: None,
                status: ReviewStatus::Confirmed,
            })
        };
        let actor = Actor { kind: "human".into(), name: None };
        ws.append_lineage(
            &LineageEntry::new(ItemKind::Annotation, 3, 1, Timestamp(1), LineageEvent::Created, snap("A"), "h1".into())
                .with_actor(actor.clone()),
        )
        .unwrap();
        ws.append_lineage(
            &LineageEntry::new(ItemKind::Annotation, 3, 2, Timestamp(2), LineageEvent::Revised, snap("B"), "h2".into())
                .with_actor(actor.clone()),
        )
        .unwrap();
        ws.append_lineage(
            &LineageEntry::new(ItemKind::Annotation, 3, 3, Timestamp(3), LineageEvent::Deleted, snap("B"), "h3".into())
                .with_actor(actor),
        )
        .unwrap();
        let log = ws.read_lineage().unwrap();
        assert_eq!(log.len(), 3, "three mutations, three states");
        assert_eq!(log[2].event, LineageEvent::Deleted);
        assert!(log[2].state.is_some(), "a deleted item keeps its last state as a tombstone");
        assert_eq!(Workspace::open(&f.root).unwrap().read_lineage().unwrap(), log);
    }

    #[test]
    fn lineage_compact_rewrites_and_marks() {
        // covers 33.5-b: compaction keeps boundaries + last K and marks the drop
        use ferrum_domain::lineage::{Actor, AnnotationSnapshot, ItemKind, LineageEvent, LineageState};
        let f = fixture();
        let ws = Workspace::create(&f.root, &f.source, &f.series, "FERRUM test").unwrap();
        let actor = Actor { kind: "human".into(), name: None };
        for rev in 1..=6u64 {
            let event = match rev {
                1 => LineageEvent::Created,
                4 => LineageEvent::Reviewed,
                _ => LineageEvent::Revised,
            };
            let state = LineageState::Annotation(AnnotationSnapshot {
                kind: "Distance".into(),
                axis: 2,
                slice_index: 1,
                points_mm: vec![[0.0, 0.0], [1.0, 1.0]],
                name: "N".into(),
                text: None,
                status: ReviewStatus::Confirmed,
            });
            ws.append_lineage(
                &LineageEntry::new(
                    ItemKind::Annotation,
                    3,
                    rev,
                    Timestamp(rev as i64),
                    event,
                    state,
                    format!("h{rev}"),
                )
                .with_actor(actor.clone()),
            )
            .unwrap();
        }
        let dropped = ws.compact_lineage(Some(2)).unwrap();
        assert_eq!(dropped, vec![(3, 2), (3, 3)]);
        let log = ws.read_lineage().unwrap();
        let revs: Vec<u64> = log.iter().filter(|e| !e.is_compaction()).map(|e| e.rev).collect();
        assert_eq!(revs, vec![1, 4, 5, 6]);
        assert!(log.iter().any(|e| e.is_compaction()), "a compaction marker records the drop");
        assert_eq!(ws.compact_lineage(None).unwrap(), Vec::<(u64, u64)>::new(), "keep-all drops nothing");
    }

    #[test]
    fn narration_append_read_round_trip() {
        // covers 36.4-a: K appends read back as K steps with monotonic ids
        let f = fixture();
        let ws = Workspace::create(&f.root, &f.source, &f.series, "FERRUM test").unwrap();
        assert!(ws.read_narration().unwrap().is_empty());
        let k = 5;
        for i in 0..k {
            let (step, count) =
                ws.append_narration("detect", &format!("step {i} of the demo"), "agent", None, None).unwrap();
            assert_eq!(step.id, (i + 1) as u64, "ids are monotonic from 1");
            assert_eq!(count, i + 1);
        }
        let steps = ws.read_narration().unwrap();
        assert_eq!(steps.len(), k);
        let ids: Vec<u64> = steps.iter().map(|s| s.id).collect();
        assert_eq!(ids, vec![1, 2, 3, 4, 5]);
        assert_eq!(steps[2].text, "step 2 of the demo");
        assert_eq!(steps[2].phase, "detect");
        assert_eq!(steps[2].actor, "agent");
        // another process reads the same steps
        assert_eq!(Workspace::open(&f.root).unwrap().read_narration().unwrap(), steps);
        // the optional fields round-trip through the file
        let (step, _) = ws
            .append_narration("measure", "the focus measures 4 mm", "agent", Some(json!({ "plane": "axial" })), Some(2))
            .unwrap();
        assert_eq!(step.id, 6);
        let last = ws.read_narration().unwrap().pop().unwrap();
        assert_eq!(last.view_target, Some(json!({ "plane": "axial" })));
        assert_eq!(last.segment, Some(2));
        // empty text and a background label are refused; nothing is appended
        assert!(ws.append_narration("detect", "   ", "agent", None, None).is_err());
        assert!(ws.append_narration("detect", "x", "agent", None, Some(0)).is_err());
        assert_eq!(ws.read_narration().unwrap().len(), 6);
        // a malformed line is an error, not a silent skip
        let path = f.root.join(files::NARRATION);
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str("{not json}\n");
        std::fs::write(&path, text).unwrap();
        assert!(ws.read_narration().is_err());
    }

    #[test]
    fn narration_keeps_the_last_steps_and_ids_never_repeat() {
        // covers 36.4-a: the file is bounded; eviction keeps ids monotonic
        use crate::narration::{step_to_json, NarrationStep, MAX_NARRATION_STEPS};
        let f = fixture();
        let ws = Workspace::create(&f.root, &f.source, &f.series, "FERRUM test").unwrap();
        // a file already past the cap, as another writer left it
        let mut text = String::new();
        for i in 1..=(MAX_NARRATION_STEPS + 3) as u64 {
            let s = NarrationStep {
                id: i,
                phase: "step".into(),
                text: format!("n{i}"),
                ts: Timestamp(i as i64),
                actor: "agent".into(),
                view_target: None,
                segment: None,
            };
            text.push_str(&serde_json::to_string(&step_to_json(&s)).unwrap());
            text.push('\n');
        }
        std::fs::write(f.root.join(files::NARRATION), text).unwrap();
        let steps = ws.read_narration().unwrap();
        assert_eq!(steps.len(), MAX_NARRATION_STEPS, "the read is bounded to the last steps");
        assert_eq!(steps[0].id, 4, "the oldest three are out of the window");
        // the next append continues the sequence, never reusing an id, and
        // rewrites the over-cap file atomically
        let (step, count) = ws.append_narration("step", "after the cap", "agent", None, None).unwrap();
        assert_eq!(step.id, (MAX_NARRATION_STEPS + 4) as u64);
        assert_eq!(count, MAX_NARRATION_STEPS);
        let steps = ws.read_narration().unwrap();
        assert_eq!(steps.len(), MAX_NARRATION_STEPS);
        assert_eq!(steps[0].id, 5, "the oldest was evicted");
        assert_eq!(steps.last().unwrap().id, (MAX_NARRATION_STEPS + 4) as u64);
    }

    #[test]
    fn max_size_steps_past_the_cap_never_brick_the_feed() {
        // covers 36.4-a (review S2): worst-case steps (control characters
        // escape to 6 bytes each, max view_target) fill the file past the
        // step cap; eviction keeps it readable and ids monotonic — an append
        // can never grow the file past its own read cap.
        use crate::narration::{step_to_json, NarrationStep, MAX_NARRATION_BYTES, MAX_NARRATION_STEPS, MAX_STEP_BYTES};
        let f = fixture();
        let ws = Workspace::create(&f.root, &f.source, &f.series, "FERRUM test").unwrap();
        let worst = |id: u64| NarrationStep {
            id,
            phase: "\u{1}".repeat(64),
            text: "\u{1}".repeat(4096),
            ts: Timestamp(1_800_000_000),
            actor: "\u{1}".repeat(64),
            view_target: Some(json!({ "x": "y".repeat(4088) })),
            segment: Some(255),
        };
        let mut text = String::new();
        for id in 1..=(MAX_NARRATION_STEPS as u64) {
            let line = serde_json::to_string(&step_to_json(&worst(id))).unwrap();
            assert!(line.len() <= MAX_STEP_BYTES);
            text.push_str(&line);
            text.push('\n');
        }
        let path = f.root.join(files::NARRATION);
        std::fs::write(&path, &text).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() <= MAX_NARRATION_BYTES);
        // appends at the cap still read, evict and stay readable
        for n in 1..=2u64 {
            let (step, count) = ws
                .append_narration(
                    "measure",
                    &"\u{1}".repeat(4096),
                    "agent",
                    Some(json!({ "x": "y".repeat(4088) })),
                    Some(255),
                )
                .unwrap();
            assert_eq!(step.id, MAX_NARRATION_STEPS as u64 + n, "ids stay monotonic");
            assert_eq!(count, MAX_NARRATION_STEPS);
            let steps = ws.read_narration().unwrap();
            assert_eq!(steps.len(), MAX_NARRATION_STEPS, "the feed stays readable");
            assert_eq!(steps.last().unwrap().id, MAX_NARRATION_STEPS as u64 + n);
            let size = std::fs::metadata(&path).unwrap().len();
            assert!(size <= MAX_NARRATION_BYTES, "the file stays under the read cap: {size}");
        }
    }

    #[test]
    #[cfg(unix)]
    fn a_dangling_narration_symlink_is_refused_not_followed() {
        // covers 36.4-a (review S1): exists() follows links, so a dangling
        // symlink read as absent would let the create+append write outside
        // the workspace. Both the read and the append refuse it.
        let f = fixture();
        let ws = Workspace::create(&f.root, &f.source, &f.series, "FERRUM test").unwrap();
        let outside = f.root.parent().unwrap().join("outside.jsonl");
        std::os::unix::fs::symlink(&outside, f.root.join(files::NARRATION)).unwrap();
        assert!(ws.read_narration().is_err(), "a dangling link is not an absent file");
        assert!(ws.append_narration("step", "x", "agent", None, None).is_err());
        assert!(!outside.exists(), "no write outside the workspace");
    }

    #[test]
    fn workspace_store_keeps_the_volume_shown() {
        // covers 20.2-b
        let f = fixture();
        Workspace::create(&f.root, &f.source, &f.series, "t").unwrap();
        let store = WorkspaceStore::open(&f.root, "FERRUM test").unwrap();
        assert_eq!(store.volume(), None);
        store.set_volume("1.2.3#v=b1000").unwrap();
        store.set_volume("1.2.3#v=b1000").unwrap();
        assert_eq!(store.volume().as_deref(), Some("1.2.3#v=b1000"));
        assert_eq!(Workspace::open(&f.root).unwrap().manifest().source.volume.as_deref(), Some("1.2.3#v=b1000"));
        let audit = std::fs::read_to_string(f.root.join(files::AUDIT)).unwrap();
        assert_eq!(audit.lines().filter(|l| l.contains("\"command\":\"volume\"")).count(), 1, "one entry per switch");
    }

    #[test]
    fn engine_inputs_are_saved_and_removed() {
        use ferrum_domain::{Prompt, VoxelBox};
        let f = fixture();
        let ws = Workspace::create(&f.root, &f.source, &f.series, "FERRUM test").unwrap();
        assert!(ws.load_engine_inputs().unwrap().is_empty());
        let input = EngineInput {
            label: 2,
            created: Some(Timestamp(5)),
            engine: "http://127.0.0.1:8765".into(),
            engine_name: "mock".into(),
            engine_version: "1".into(),
            roi: VoxelBox::new(glam::UVec3::ZERO, glam::UVec3::splat(2)),
            revision: 1,
            seeds: 0,
            prompts: vec![Prompt::Point { positive: true, voxel: glam::UVec3::ONE }],
        };
        ws.save_engine_inputs(std::slice::from_ref(&input), "t").unwrap();
        assert_eq!(ws.load_engine_inputs().unwrap(), vec![input]);
        ws.save_engine_inputs(&[], "t").unwrap();
        assert!(!ws.path(files::ENGINE_INPUTS).exists());
    }

    #[test]
    fn files_outside_the_source_keep_absolute_paths() {
        let f = fixture();
        let elsewhere = f.root.parent().unwrap().join("other.nii");
        std::fs::create_dir_all(elsewhere.parent().unwrap()).unwrap();
        std::fs::write(&elsewhere, b"x").unwrap();
        let series = SeriesDescriptor { sources: vec![elsewhere.clone()], ..f.series.clone() };
        let ws = Workspace::create(&f.root, &elsewhere, &series, "t").unwrap();
        assert_eq!(ws.manifest().source.files[0].path, std::path::absolute(&elsewhere).unwrap());
        assert_eq!(ws.manifest().source.file_paths(), vec![std::path::absolute(&elsewhere).unwrap()]);
        ws.verify_sources().unwrap();
    }

    #[test]
    fn annotations_segments_and_audit() {
        let f = fixture();
        let ws = Workspace::create(&f.root, &f.source, &f.series, "FERRUM test").unwrap();
        let v = volume();
        assert_eq!(ws.load_annotations([2, 2, 2]).unwrap(), None);
        assert_eq!(ws.load_segments(&v).unwrap(), None);

        let mut set = AnnotationSet::default();
        let id = set.add_with(
            SliceKey::new(SliceAxis::Axial, 1),
            Annotation::Distance { a: Vec2::ZERO, b: Vec2::ONE },
            Provenance::agent(Some("run-1".into()), Timestamp(10)),
        );
        let report = |set: &AnnotationSet| AnnotationReport::build(f.source.clone(), StudyInfo::default(), &v, set);
        ws.save_annotations(&report(&set), "t").unwrap();
        assert_eq!(ws.load_annotations([2, 2, 2]).unwrap(), Some(set.clone()));
        assert!(ws.load_annotations([3, 2, 2]).is_err());
        set.review(id, ReviewStatus::Confirmed, Some("dr.k"), Timestamp(20));
        ws.save_annotations(&report(&set), "t").unwrap();
        assert_eq!(ws.load_annotations([2, 2, 2]).unwrap().unwrap().pending(), 0);
        ws.save_annotations(&report(&AnnotationSet::default()), "t").unwrap();
        assert_eq!(ws.load_annotations([2, 2, 2]).unwrap(), None);

        let mut seg = SegmentationSet::from_labels(
            LabelMap::from_data(Dims3::new(2, 2, 2), vec![0, 3, 3, 0, 0, 0, 0, 1]).unwrap(),
            vec![],
        );
        seg.rename(3, "Liver");
        seg.set_provenance(3, Provenance::engine("TotalSegmentator", "2.18", false, Timestamp(5))).unwrap();
        ws.save_segments(&seg, &v, "t").unwrap();
        let back = ws.load_segments(&v).unwrap().unwrap();
        assert_eq!((back.labels(), back.segments()), (seg.labels(), seg.segments()));
        std::fs::remove_file(ws.path(files::SEGMENTS_JSON)).unwrap();
        assert_eq!(ws.load_segments(&v).unwrap().unwrap().segment(3).unwrap().name, "Segment 3");
        ws.save_segments(&SegmentationSet::new(Dims3::new(2, 2, 2)), &v, "t").unwrap();
        assert_eq!(ws.load_segments(&v).unwrap(), None);
        let leftovers: Vec<_> = std::fs::read_dir(ws.root())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with(".partial"))
            .collect();
        assert!(leftovers.is_empty());

        assert_eq!(ws.read_audit().unwrap(), Vec::<Value>::new());
        ws.append_audit(json!({ "command": "study open", "ok": true })).unwrap();
        ws.append_audit(json!({ "time": "2026-10-01T00:00:00Z", "command": "probe" })).unwrap();
        assert!(ws.append_audit(json!([1])).is_err());
        let log = ws.read_audit().unwrap();
        assert_eq!(log.len(), 2);
        assert!(Timestamp::parse_rfc3339(log[0]["time"].as_str().unwrap()).is_some());
        assert_eq!(log[0].as_object().unwrap().keys().next().map(String::as_str), Some("time"));
        assert_eq!(log[1]["time"], "2026-10-01T00:00:00Z");
        std::fs::write(ws.path(files::AUDIT), "{\n").unwrap();
        assert!(ws.read_audit().is_err());
    }

    // covers 18.3-f
    #[test]
    fn workspace_store_keeps_the_declared_modality_in_the_manifest() {
        let f = fixture();
        Workspace::create(&f.root, &f.source, &f.series, "t").unwrap();
        let store = WorkspaceStore::open(&f.root, "FERRUM test").unwrap();
        assert_eq!(store.modality(), None, "nothing declared yet");
        store.set_modality(" ct ").unwrap();
        assert_eq!(store.modality().as_deref(), Some("CT"), "stored as the DICOM code");
        // the agent reads the same manifest
        assert_eq!(Workspace::open(&f.root).unwrap().manifest().modality.as_deref(), Some("CT"));
        // a declaration made by someone else meanwhile counts, through a store opened earlier
        Workspace::open(&f.root).unwrap().set_modality(Some("MR")).unwrap();
        assert_eq!(store.modality().as_deref(), Some("MR"));
        assert!(store.set_modality("not a code!").is_err());
        assert_eq!(store.modality().as_deref(), Some("MR"), "a refused declaration changes nothing");
    }

    #[test]
    fn workspace_store_reads_writes_and_logs() {
        let f = fixture();
        Workspace::create(&f.root, &f.source, &f.series, "t").unwrap();
        let store = WorkspaceStore::open(&f.root, "FERRUM test").unwrap();
        assert_eq!(store.describe(), store.workspace().root().display().to_string());
        assert_eq!(
            (store.series_id(), store.source_paths()),
            ("1.2.3".to_owned(), vec![std::path::absolute(&f.source).unwrap()])
        );
        store.verify().unwrap();
        let v = volume();
        assert_eq!(store.load(&v).unwrap(), (None, None));
        let mut set = AnnotationSet::default();
        set.add_with(
            SliceKey::new(SliceAxis::Axial, 0),
            Annotation::Text { pos: Vec2::ZERO, text: "x".into() },
            Provenance::agent(None, Timestamp(1)),
        );
        let mut seg = SegmentationSet::new(Dims3::new(2, 2, 2));
        seg.add_segment("S").unwrap();
        let report = AnnotationReport::build(f.source.clone(), StudyInfo::default(), &v, &set);
        store.save(&report, &seg, &v).unwrap();
        let (a, s) = store.load(&v).unwrap();
        assert_eq!((a.unwrap().pending(), s.unwrap().segments().len()), (1, 1));
        let d = ReviewDecision {
            item: ReviewItem::Segment(1),
            name: "S".into(),
            status: ReviewStatus::Rejected,
            by: Some("dr.k".into()),
        };
        store.log(&d).unwrap();
        store
            .log(&ReviewDecision { item: ReviewItem::Annotation(0), status: ReviewStatus::Proposed, by: None, ..d })
            .unwrap();
        let log = store.workspace().read_audit().unwrap();
        assert_eq!((log[0]["command"].as_str(), log[0]["source"].as_str()), (Some("review reject"), Some("desktop")));
        assert_eq!((log[0]["params"]["segment"].as_u64(), log[0]["params"]["by"].as_str()), (Some(1), Some("dr.k")));
        assert_eq!(log[1]["command"], "review reopen");
        std::fs::write(&f.series.sources[0], b"changed").unwrap();
        assert!(store.verify().unwrap_err().contains("source changed"));
        assert!(WorkspaceStore::open(&f.source, "t").is_err());
    }

    #[test]
    fn bad_manifests() {
        let f = fixture();
        let ws = Workspace::create(&f.root, &f.source, &f.series, "t").unwrap();
        let path = ws.path(files::MANIFEST);
        let good: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(matches!(Workspace::open(&f.source), Err(IoError::Os { .. })));
        std::fs::write(&path, "nope").unwrap();
        assert!(matches!(Workspace::open(&f.root), Err(IoError::Parse { .. })));
        let edits: [(&str, Value); 6] = [
            ("/format", json!("x")),
            ("/version", json!(4)),
            ("/version", json!(0)),
            ("/created", json!("today")),
            ("/source/files/0/sha256", json!("abc")),
            ("/source/series_id", Value::Null),
        ];
        for (pointer, value) in edits {
            let mut doc = good.clone();
            *doc.pointer_mut(pointer).unwrap() = value;
            std::fs::write(&path, doc.to_string()).unwrap();
            assert!(matches!(Workspace::open(&f.root), Err(IoError::Invalid { .. })), "{pointer}");
        }
    }
}
