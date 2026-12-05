//! `export bundle`: everything a harness hands on, in standard formats,
//! with hashes. Unconfirmed items are marked as such in every file.

use std::path::Path;

use ferrum_domain::{AnnotationReport, ReviewStatus};
use ferrum_io::provenance::provenance_json;
use serde_json::{json, Value};

use super::study::describe;
use super::Ctx;
use crate::envelope::{AgentError, Output};
use crate::params::Params;
use crate::study::{generator, Study};

/// Folder of the bundle inside the workspace.
pub const EXPORT_DIR: &str = "export";

/// Disclaimer written into every report.
pub const DISCLAIMER: &str = "Produced with FERRUM, research and engineering software that is not a medical device. \
Measurements and segmentations are proposals until a qualified person confirms them; items with status \
'proposed' are unconfirmed.";

pub(super) fn file_entry(path: &Path) -> Result<Value, AgentError> {
    let (sha256, bytes) = ferrum_io::sha256_file(path)?;
    Ok(json!({ "path": path.to_string_lossy(), "bytes": bytes, "sha256": sha256 }))
}

fn write_json(path: &Path, v: &Value) -> Result<(), AgentError> {
    let text = serde_json::to_string_pretty(v).map_err(|e| AgentError::internal(e.to_string()))?;
    std::fs::write(path, text).map_err(|e| AgentError::internal(format!("{}: {e}", path.display())))
}

fn report(study: &Study, config: &crate::config::AgentConfig) -> (Value, usize) {
    let records =
        AnnotationReport::build(std::path::PathBuf::new(), Default::default(), &study.volume, &study.annotations);
    let measurements: Vec<Value> = records
        .annotations
        .iter()
        .map(|a| {
            json!({
                "id": a.id, "name": a.name, "type": a.kind, "value": a.value, "unit": a.unit, "text": a.text,
                "plane": a.plane.label().to_lowercase(), "slice_number": a.slice_index + 1,
                "confirmed": a.provenance.status == ReviewStatus::Confirmed,
                "provenance": provenance_json(&a.provenance),
            })
        })
        .collect();
    let set = &study.segments;
    let segments: Vec<Value> = set
        .segments()
        .iter()
        .map(|s| {
            json!({
                "label": s.label, "name": s.name, "voxels": set.voxel_count(s.label),
                "volume_ml": (set.volume_ml(s.label, study.volume.spacing()) * 1000.0).round() / 1000.0,
                "confirmed": s.provenance.status == ReviewStatus::Confirmed,
                "provenance": provenance_json(&s.provenance),
            })
        })
        .collect();
    let unconfirmed = measurements.iter().chain(&segments).filter(|i| i["confirmed"] == false).count();
    let doc = json!({
        "format": "ferrum-report",
        "version": 1,
        "generator": generator(),
        "created": ferrum_domain::Timestamp::now().to_rfc3339(),
        "disclaimer": DISCLAIMER,
        "study": describe(config, study).data,
        "measurements": measurements,
        "segments": segments,
        "unconfirmed_items": unconfirmed,
    });
    (doc, unconfirmed)
}

/// Formats of `export bundle` (`report.json` is always written).
pub const FORMATS: [&str; 2] = ["ferrum", "dicom"];

/// The requested formats; default `["ferrum"]`.
fn formats<'a>(p: &Params<'a>) -> Result<Vec<&'a str>, AgentError> {
    let Some(list) = p.list("formats")? else {
        return Ok(vec!["ferrum"]);
    };
    list.iter()
        .map(|v| {
            v.as_str()
                .filter(|f| FORMATS.contains(f))
                .ok_or_else(|| AgentError::bad_request(format!("formats: one of {FORMATS:?}")))
        })
        .collect()
}

/// The de-identification profile for `export bundle --deidentify basic`
/// (Stage 31, criterion 31.5-a): `None` when not requested. `deid_options`
/// selects the Basic Profile options; an unknown profile or option is refused.
/// The profile applies to the DICOM objects (SEG/SR); the native ferrum files
/// are pseudonymised by the export's own flags.
fn deid_profile(p: &Params, salt: &str) -> Result<Option<ferrum_io::dicom::deid::ProfileOptions>, AgentError> {
    let Some(profile) = p.str("deidentify")? else { return Ok(None) };
    if profile != "basic" {
        return Err(AgentError::bad_request(format!(
            "deidentify: only the \"basic\" profile is supported, got {profile:?}"
        )));
    }
    let mut options = ferrum_io::dicom::deid::ProfileOptions { uid_salt: salt.to_owned(), ..Default::default() };
    if let Some(list) = p.list("deid_options")? {
        for v in list {
            let name = v.as_str().ok_or_else(|| AgentError::bad_request("deid_options: a list of option names"))?;
            options.enable(name).map_err(|e| AgentError::bad_request(e.to_string()))?;
        }
    }
    Ok(Some(options))
}

/// DICOM SEG and SR (TID 1500) of the study, with what the operator allows
/// to leave FERRUM; returns the files written and warnings.
fn dicom(
    study: &Study,
    config: &crate::config::AgentConfig,
    dir: &Path,
    deid: Option<ferrum_io::dicom::deid::ProfileOptions>,
) -> Result<(Vec<Value>, Vec<String>), AgentError> {
    use ferrum_io::dicom::export::{read_source, DicomExportOptions, DicomExporter};
    let manifest = study.workspace.manifest();
    let source = if manifest.source.format == "DICOM" { read_source(&manifest.source.file_paths()) } else { None };
    let mut warnings = Vec::new();
    if source.is_none() {
        warnings.push(
            "the source is not DICOM: the DICOM objects get a new study and frame of reference and no patient data"
                .to_owned(),
        );
    }
    if deid.is_some() && source.is_none() {
        warnings.push(
            "deidentify: the source is not DICOM, so the objects carry no source identifiers to remove; \
             the profile still pseudonymises the new UIDs and marks the objects de-identified"
                .to_owned(),
        );
    }
    let opts = DicomExportOptions {
        copy_identifiers: config.expose_identifiers,
        copy_dates: config.expose_dates,
        keep_uids: !config.pseudonymise_uids,
        uid_salt: config.salt.clone(),
        software_version: env!("CARGO_PKG_VERSION").to_owned(),
        series_id: manifest.source.series_id.clone(),
        deid,
    };
    let exporter = DicomExporter::new(source.as_ref(), &opts);
    let report =
        AnnotationReport::build(std::path::PathBuf::new(), Default::default(), &study.volume, &study.annotations);
    let (seg, sr) = (dir.join("segmentation.dcm"), dir.join("measurements.dcm"));
    let result = exporter.export(&study.volume, &study.segments, &report, &seg, &sr)?;
    let mut files = Vec::new();
    for path in [&seg, &sr] {
        if path.exists() {
            files.push(file_entry(path)?);
        }
    }
    if files.is_empty() {
        warnings
            .push("dicom: nothing to export (no segments with voxels, no distance or area measurements)".to_owned());
    }
    warnings.extend(result.skipped.iter().map(|s| format!("dicom: left out {s}")));
    Ok((files, warnings))
}

/// `export bundle`: report, annotations and segments in `export/`.
pub fn bundle(ctx: &mut Ctx, p: &Params) -> Result<Output, AgentError> {
    let config = ctx.config;
    let formats = formats(p)?;
    let study = ctx.study(p)?;
    let dir = study.workspace.path(EXPORT_DIR);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| AgentError::internal(e.to_string()))?;
    }
    std::fs::create_dir_all(&dir).map_err(|e| AgentError::internal(e.to_string()))?;
    let (doc, unconfirmed) = report(study, config);
    let mut files = Vec::new();
    let report_path = dir.join("report.json");
    write_json(&report_path, &doc)?;
    files.push(file_entry(&report_path)?);
    let native = formats.contains(&"ferrum");
    if native && !study.annotations.is_empty() {
        let path = dir.join("annotations.json");
        let records = study.annotation_report(config);
        ferrum_io::write_annotation_report(&records, &generator(), &path)?;
        files.push(file_entry(&path)?);
    }
    if native && !study.segments.segments().is_empty() {
        let (nifti, meta) = (dir.join("segments.nii.gz"), dir.join("segments.json"));
        ferrum_io::write_label_nifti(study.segments.labels(), &study.volume, &nifti)?;
        ferrum_io::write_segments(&study.segments, study.volume.spacing(), &generator(), &meta)?;
        files.push(file_entry(&nifti)?);
        files.push(file_entry(&meta)?);
    }
    let mut dicom_warnings = Vec::new();
    if formats.contains(&"dicom") {
        let deid = deid_profile(p, &config.salt)?;
        let (written, warnings) = dicom(study, config, &dir, deid)?;
        files.extend(written);
        dicom_warnings = warnings;
    }
    // Stage 33: opt-in content lineage. The file is copied verbatim; it carries
    // operator/host actor names and the review-revision hashes, no voxels.
    if p.bool("lineage")?.unwrap_or(false) {
        let src = study.workspace.path(ferrum_io::workspace::files::LINEAGE);
        if src.exists() {
            let dst = dir.join("lineage.jsonl");
            std::fs::copy(&src, &dst).map_err(|e| AgentError::internal(e.to_string()))?;
            files.push(file_entry(&dst)?);
        }
    }
    let mut out =
        Output::new(json!({ "directory": dir.to_string_lossy(), "files": files, "unconfirmed_items": unconfirmed }));
    for w in dicom_warnings {
        out = out.warn(w);
    }
    if unconfirmed > 0 {
        out = out.warn(format!("{unconfirmed} item(s) are unconfirmed proposals; every file marks them as such"));
    }
    Ok(out)
}
