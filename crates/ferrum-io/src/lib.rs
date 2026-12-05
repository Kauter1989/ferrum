//! # ferrum-io
//!
//! Data layer of the viewer. Implements the domain port
//! [`ferrum_domain::VolumeRepository`] for DICOM (via `dicom-rs`, all common
//! transfer syntaxes including JPEG, JPEG 2000 and RLE), NIfTI-1,
//! DICOMweb (QIDO-RS/WADO-RS via `dicom-web`, [design](../../docs/dicomweb.md))
//! and classic DIMSE (C-FIND/C-MOVE/C-ECHO via `dicom-ul`,
//! [design](../../docs/dicomdimse.md)).
//!
//! Loading is parallel end to end: headers are parsed concurrently (stopping
//! before pixel data), slices are grouped into series and ordered by their
//! position along the plane normal, then pixel data of all slices is decoded
//! concurrently and normalised into the volume's `u16` storage.

pub mod annotations;
pub mod dicom;
pub mod engine_inputs;
pub mod error;
pub mod files;
pub mod identifiers;
pub mod lineage;
pub mod narration;
pub mod nifti;
pub mod provenance;
pub mod segments;
pub mod view_state;
pub mod workspace;

use std::path::PathBuf;

use ferrum_domain::{LoadedSeries, ProgressSink, RepositoryError, SeriesDescriptor, VolumeRepository};

pub use annotations::{annotation_report_json, annotations_from_json, read_annotations, write_annotation_report};
pub use dicom::dimse::{DicomDimseRepository, ScpHandle, StoreScp};
pub use dicom::stow::{DicomWebStow, StowInstance, StowReport, StowStatus};
pub use dicom::web::DicomWebRepository;
pub use dicom::DicomRepository;
pub use engine_inputs::EngineInput;
pub use error::IoError;
pub use identifiers::{read_patient_identifiers, read_patient_identifiers_of_files};
pub use narration::{step_from_json, step_to_json, NarrationStep, NARRATION_FORMAT};
pub use nifti::{read_label_nifti, read_nifti, write_label_nifti, write_nifti, NiftiRepository};
pub use segments::{read_segments, segments_from_json, segments_json, write_segments};
pub use view_state::{
    event_from_json, event_to_json, state_from_json, state_to_json, SavedViewEvents, SavedViewState, VIEW_STATE_FORMAT,
};
pub use workspace::{sha256_file, SourceFile, Workspace, WorkspaceManifest, WorkspaceSource, WorkspaceStore};

/// Repository that dispatches to every supported format.
pub struct CompositeRepository {
    repositories: Vec<Box<dyn VolumeRepository>>,
}

impl Default for CompositeRepository {
    fn default() -> Self {
        Self {
            repositories: vec![
                Box::new(DicomRepository),
                Box::new(NiftiRepository),
                Box::new(DicomWebRepository::new()),
                Box::new(DicomDimseRepository::new()),
            ],
        }
    }
}

impl CompositeRepository {
    /// Creates a composite of the given repositories (Open/Closed: new
    /// formats are added without modifying existing code).
    pub fn new(repositories: Vec<Box<dyn VolumeRepository>>) -> Self {
        Self { repositories }
    }
}

impl VolumeRepository for CompositeRepository {
    fn name(&self) -> &str {
        "All formats"
    }

    fn scan(&self, paths: &[PathBuf], progress: &dyn ProgressSink) -> Result<Vec<SeriesDescriptor>, RepositoryError> {
        let mut out = Vec::new();
        for r in &self.repositories {
            match r.scan(paths, progress) {
                Ok(mut s) => out.append(&mut s),
                Err(RepositoryError::NothingFound) => {}
                Err(e) => return Err(e),
            }
        }
        if out.is_empty() {
            Err(RepositoryError::NothingFound)
        } else {
            Ok(out)
        }
    }

    fn load(&self, series: &SeriesDescriptor, progress: &dyn ProgressSink) -> Result<LoadedSeries, RepositoryError> {
        self.reader(series)?.load(series, progress)
    }

    fn volumes(
        &self,
        series: &SeriesDescriptor,
        progress: &dyn ProgressSink,
    ) -> Result<Vec<SeriesDescriptor>, RepositoryError> {
        self.reader(series)?.volumes(series, progress)
    }
}

impl CompositeRepository {
    /// The repository that reads the format of `series`.
    fn reader(&self, series: &SeriesDescriptor) -> Result<&dyn VolumeRepository, RepositoryError> {
        self.repositories
            .iter()
            .find(|r| r.name() == series.format)
            .map(|r| r.as_ref())
            .ok_or_else(|| RepositoryError::Unsupported(format!("format {}", series.format)))
    }
}
