//! # ferrum-domain
//!
//! Pure domain model of FERRUM. This crate owns the *vocabulary* of the
//! application and the invariants that go with it. It performs no I/O, knows
//! nothing about GPUs, DICOM parsing or user interfaces, and therefore can be
//! tested exhaustively and reused by any front end.
//!
//! ## Coordinate conventions
//!
//! * **Voxel index** `(i, j, k)`: `i` runs along image columns (x), `j` along
//!   image rows (y), `k` along slices (z). Linear index is
//!   `i + j * nx + k * nx * ny`.
//! * **Texture space** `u ∈ [0, 1]³`: voxel centres sit at `(i + 0.5) / nx`.
//!   This matches GPU texture sampling with `ClampToEdge` + linear filtering.
//! * **Model space** `p`: the volume box centred at the origin, scaled so that
//!   its longest *physical* side has length 1 (`p = (u - 0.5) * extent`).
//!   See [`volume::Volume::model_extent`].

pub mod analysis;
pub mod annotation;
pub mod camera;
pub mod clip;
pub mod color;
pub mod engine;
pub mod geometry;
pub mod lineage;
pub mod mask;
pub mod provenance;
pub mod region;
pub mod render_settings;
pub mod report;
pub mod repository;
pub mod review;
pub mod segmentation;
pub mod slice;
pub mod transfer;
pub mod view_state;
pub mod volume;
pub mod window;

pub use analysis::{Agreement, Component, Diameter, LargestSlice, MaskRegion, Shape};
pub use annotation::{Annotation, AnnotationId, AnnotationSet, SliceKey};
pub use camera::{OrbitCamera, ViewPreset};
pub use clip::{ClipBox, ClipPlane, ClipSettings};
pub use color::{Rgb, Rgba8};
pub use engine::{
    EngineCapabilities, EngineError, EngineInfo, EngineLabel, EngineObserver, InteractiveSession, JobState, JobStatus,
    Prompt, PromptKind, PromptResult, SegmentationEngine, ENGINE_PROTOCOL,
};
pub use geometry::{Aabb, Dims3, Ray};
pub use mask::{EraseStroke, EraserBrush, MaskHistory, VoxelMask};
pub use provenance::{Author, Provenance, ReviewStatus, Timestamp};
pub use region::{grow_region_robust, RegionError, RegionParams};
pub use render_settings::{RenderMode, RenderSettings, TissueThresholds};
pub use report::{AnnotationRecord, AnnotationReport};
pub use repository::{
    parse_modality, CancelFlag, LoadedSeries, NoProgress, PatientIdentifiers, ProgressSink, RepositoryError,
    SeriesDescriptor, SeriesMetadata, StudyInfo, VolumeInfo, VolumeRepository,
};
pub use review::{ResultStore, ReviewDecision, ReviewItem};
pub use segmentation::{
    grow_region, LabelEdit, LabelMap, Segment, SegmentStyle, SegmentationError, SegmentationSet, VoxelBox,
};
pub use slice::{SliceAxis, SliceImage, SliceView};
pub use transfer::{ControlPoint, CtPreset, TransferFunction, TransferFunctionError};
pub use view_state::{Overlays, RoiItem, ViewComponent, ViewEvent, ViewProbe, ViewState, ViewTool};
pub use volume::{Geometry, IntensityRange, Volume, VolumeError, MASK_FILL};
pub use window::{
    histogram_percentile, storage_bin, storage_histogram, WindowLevel, WindowPreset, AUTO_WINDOW_BINS,
    AUTO_WINDOW_HIGH, AUTO_WINDOW_LOW,
};
