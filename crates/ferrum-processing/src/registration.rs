//! Native rigid registration in the canonical LPS frame (Stage 34, #77 PR 1).
//!
//! Aligns a moving volume to a fixed one by maximising **Mattes mutual
//! information** over a multi-resolution pyramid, then resamples the moving
//! volume onto the fixed grid. Everything is in patient millimetres (LPS), so
//! anisotropic spacing is handled by the geometry, never by voxel counts
//! (L18). The transform maps fixed-frame points to moving-frame points (the
//! ITK convention): resampling `moving(T(p))` reproduces `fixed(p)`.
//!
//! This is a deterministic CPU algorithm — no inference, no engine, no GPU.
//! Sample pairs are collected in a fixed order and the histogram is built
//! serially, so the result does not depend on the rayon thread count.

use ferrum_domain::{Volume, VolumeError};
use glam::{Mat3, Quat, UVec3, Vec3};
use rayon::prelude::*;

use crate::{filters, resample};

/// Why a registration or resampling could not be produced.
#[derive(Debug, PartialEq)]
pub enum RegistrationError {
    /// A volume has too few voxels to estimate a histogram.
    Degenerate,
    /// The parameters are out of range (bins, levels or iterations).
    InvalidParams,
    /// The transformed moving volume overlaps the fixed one too little.
    InsufficientOverlap {
        /// Paired samples that fell inside both grids.
        overlap: usize,
        /// The minimum the parameters require.
        required: usize,
    },
    /// A volume could not be constructed while building the pyramid.
    Volume(VolumeError),
}

impl std::fmt::Display for RegistrationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Degenerate => write!(f, "volume has too few voxels to register"),
            Self::InvalidParams => write!(f, "registration parameters are out of range"),
            Self::InsufficientOverlap { overlap, required } => {
                write!(f, "insufficient overlap: {overlap} samples, need {required}")
            }
            Self::Volume(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for RegistrationError {}

/// Tuning of [`register_rigid`]. The defaults suit a study of a few hundred
/// voxels per side; every value is a starting point, not a measured optimum.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegistrationParams {
    /// Pyramid levels, finest to coarsest (≥ 1).
    pub levels: usize,
    /// Joint-histogram bins per axis (≥ 2).
    pub bins: usize,
    /// Optimiser iterations per level (≥ 1).
    pub max_iterations: usize,
    /// Minimum fraction of fixed voxels that must overlap (0..1).
    pub min_overlap_fraction: f32,
}

impl Default for RegistrationParams {
    fn default() -> Self {
        Self { levels: 3, bins: 32, max_iterations: 60, min_overlap_fraction: 0.1 }
    }
}

/// A rigid transform in the LPS patient frame: rotation about `centre` plus a
/// translation, mapping a **fixed-frame** point to a **moving-frame** point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RigidTransform {
    /// Rotation (orthonormal, determinant +1).
    pub rotation: Mat3,
    /// Translation in LPS millimetres.
    pub translation: Vec3,
    /// Centre of rotation in LPS millimetres.
    pub centre: Vec3,
}

impl RigidTransform {
    /// The identity about `centre`.
    pub fn identity(centre: Vec3) -> Self {
        Self { rotation: Mat3::IDENTITY, translation: Vec3::ZERO, centre }
    }

    /// Maps a fixed-frame LPS point to the moving-frame LPS point.
    pub fn apply(&self, p: Vec3) -> Vec3 {
        self.rotation * (p - self.centre) + self.centre + self.translation
    }

    /// The inverse transform (moving-frame → fixed-frame).
    pub fn inverse(&self) -> Self {
        let rt = self.rotation.transpose();
        Self { rotation: rt, translation: -(rt * self.translation), centre: self.centre }
    }

    /// The rotation as an axis·angle vector (radians).
    pub fn rotation_vector(&self) -> Vec3 {
        rotation_to_vector(self.rotation)
    }

    /// Builds the transform from 6 parameters: rotation vector (rad) then
    /// translation (mm), about `centre`.
    fn from_params(p: [f32; 6], centre: Vec3) -> Self {
        Self {
            rotation: rotation_from_vector(Vec3::new(p[0], p[1], p[2])),
            translation: Vec3::new(p[3], p[4], p[5]),
            centre,
        }
    }

    /// The 6 parameters of this transform (rotation vector rad, translation mm).
    #[cfg(test)]
    fn to_params(self) -> [f32; 6] {
        let r = self.rotation_vector();
        [r.x, r.y, r.z, self.translation.x, self.translation.y, self.translation.z]
    }
}

/// Rodrigues' formula: a rotation vector (axis·angle) to a rotation matrix.
fn rotation_from_vector(r: Vec3) -> Mat3 {
    let angle = r.length();
    if angle < 1e-8 {
        return Mat3::IDENTITY;
    }
    let a = r / angle;
    let (s, c) = angle.sin_cos();
    let k = Mat3::from_cols(Vec3::new(0.0, a.z, -a.y), Vec3::new(-a.z, 0.0, a.x), Vec3::new(a.y, -a.x, 0.0));
    Mat3::IDENTITY + k * s + (k * k) * (1.0 - c)
}

/// The rotation vector (axis·angle, radians) of a rotation matrix — the log
/// map. Uses glam's quaternion conversion, which is robust over the whole
/// domain including θ ≈ 180° (a hand-rolled skew-part log map silently returns
/// zero there, where sin θ → 0).
fn rotation_to_vector(m: Mat3) -> Vec3 {
    let (axis, angle) = Quat::from_mat3(&m).to_axis_angle();
    axis * angle
}

/// Trilinear sample of `volume` at an LPS patient point; `None` outside the
/// grid (the continuous voxel index beyond `[-0.5, dims-0.5]`).
fn sample_patient(volume: &Volume, p: Vec3) -> Option<f32> {
    let g = volume.geometry();
    let v = g.direction.transpose() * (p - g.origin) / volume.spacing();
    let dims = volume.dims().as_vec3();
    let inside = v.cmpge(Vec3::splat(-0.5)).all() && v.cmplt(dims - Vec3::splat(0.5)).all();
    inside.then(|| volume.sample((v + Vec3::splat(0.5)) / dims))
}

/// Collects paired normalised intensities `(fixed, moving∘T)` over the fixed
/// voxels whose transformed centre lies inside the moving grid. Order is
/// preserved (rayon `collect`), so the histogram is deterministic.
fn collect_pairs(fixed: &Volume, moving: &Volume, t: &RigidTransform) -> (Vec<f32>, Vec<f32>) {
    let dims = fixed.dims();
    let data = fixed.data();
    let pairs: Vec<(f32, f32)> = (0..dims.voxel_count())
        .into_par_iter()
        .filter_map(|idx| {
            let i = (idx % dims.x as usize) as u32;
            let j = ((idx / dims.x as usize) % dims.y as usize) as u32;
            let k = (idx / dims.slice_len()) as u32;
            let pf = fixed.voxel_to_patient(Vec3::new(i as f32, j as f32, k as f32));
            let m = sample_patient(moving, t.apply(pf))?;
            Some((f32::from(data[idx]) / f32::from(u16::MAX), m))
        })
        .collect();
    pairs.into_iter().unzip()
}

/// Shannon entropy of a histogram (normalised internally; `0·ln0 = 0`).
fn entropy(counts: &[f64]) -> f64 {
    let total: f64 = counts.iter().sum();
    if total <= 0.0 {
        return 0.0;
    }
    let mut h = 0.0;
    for &c in counts {
        if c > 0.0 {
            let p = c / total;
            h -= p * p.ln();
        }
    }
    h
}

/// Mattes mutual information of paired normalised samples, with a `bins×bins`
/// joint histogram filled by bilinear splatting (linear Parzen windows).
/// Computed in `f64` so the optimum is clean (an `f32` noise floor would drive
/// spurious steps at the identity).
fn mutual_information(fixed: &[f32], moving: &[f32], bins: usize) -> f64 {
    let mut joint = vec![0f64; bins * bins];
    let scale = (bins - 1) as f64;
    for (&f, &m) in fixed.iter().zip(moving.iter()) {
        let fx = (f64::from(f) * scale).clamp(0.0, scale);
        let mx = (f64::from(m) * scale).clamp(0.0, scale);
        let (i0, j0) = (fx.floor() as usize, mx.floor() as usize);
        let (i1, j1) = ((i0 + 1).min(bins - 1), (j0 + 1).min(bins - 1));
        let (wi, wj) = (fx - i0 as f64, mx - j0 as f64);
        joint[i0 * bins + j0] += (1.0 - wi) * (1.0 - wj);
        joint[i1 * bins + j0] += wi * (1.0 - wj);
        joint[i0 * bins + j1] += (1.0 - wi) * wj;
        joint[i1 * bins + j1] += wi * wj;
    }
    let mut mf = vec![0f64; bins];
    let mut mm = vec![0f64; bins];
    for i in 0..bins {
        for j in 0..bins {
            let c = joint[i * bins + j];
            mf[i] += c;
            mm[j] += c;
        }
    }
    entropy(&mf) + entropy(&mm) - entropy(&joint)
}

/// The fixed/moving pair and metric settings at one pyramid level. Bundling
/// them keeps the optimiser helpers within the argument budget.
struct Level<'a> {
    fixed: &'a Volume,
    moving: &'a Volume,
    centre: Vec3,
    bins: usize,
    required: usize,
}

impl Level<'_> {
    /// The metric at a transform, or `None` when the overlap is below `required`.
    fn metric(&self, t: &RigidTransform) -> Option<f64> {
        let (f, m) = collect_pairs(self.fixed, self.moving, t);
        (f.len() >= self.required).then(|| mutual_information(&f, &m, self.bins))
    }

    /// Central-difference gradient of the metric over the 6 parameters.
    fn gradient(&self, p: [f32; 6]) -> [f64; 6] {
        let h = [1e-3f32, 1e-3, 1e-3, 0.05, 0.05, 0.05];
        let mut g = [0f64; 6];
        for i in 0..6 {
            let (mut plus, mut minus) = (p, p);
            plus[i] += h[i];
            minus[i] -= h[i];
            let mp = self.metric(&RigidTransform::from_params(plus, self.centre));
            let mm = self.metric(&RigidTransform::from_params(minus, self.centre));
            if let (Some(a), Some(b)) = (mp, mm) {
                g[i] = (a - b) / (2.0 * f64::from(h[i]));
            }
        }
        g
    }

    /// One backtracking line-search step along `dir`; `None` if no improvement.
    fn line_search(&self, p: [f32; 6], dir: [f32; 6], best: f64) -> Option<([f32; 6], f64)> {
        let mut alpha = 1.0f32;
        for _ in 0..16 {
            let trial = std::array::from_fn(|i| p[i] + alpha * dir[i]);
            let mi = self.metric(&RigidTransform::from_params(trial, self.centre)).unwrap_or(f64::NEG_INFINITY);
            if mi > best + 1e-12 {
                return Some((trial, mi));
            }
            alpha *= 0.5;
        }
        None
    }

    /// Normalised gradient ascent on MI; returns parameters, metric, iterations.
    fn optimize(&self, start: [f32; 6], scales: [f32; 6], max_iterations: usize) -> ([f32; 6], f64, usize) {
        let mut p = start;
        let mut best = self.metric(&RigidTransform::from_params(p, self.centre)).unwrap_or(f64::NEG_INFINITY);
        let mut iters = 0;
        for _ in 0..max_iterations {
            iters += 1;
            let g = self.gradient(p);
            let scaled: [f64; 6] = std::array::from_fn(|i| g[i] * f64::from(scales[i]));
            let norm = scaled.iter().fold(0f64, |a, &v| a.max(v.abs()));
            if norm < 1e-11 {
                break;
            }
            let dir: [f32; 6] = std::array::from_fn(|i| (scaled[i] / norm * f64::from(scales[i])) as f32);
            match self.line_search(p, dir, best) {
                Some((np, mi)) => {
                    let improvement = mi - best;
                    p = np;
                    best = mi;
                    if improvement < 1e-10 {
                        break;
                    }
                }
                None => break,
            }
        }
        (p, best, iters)
    }
}

/// The minimum paired-sample count for a level's fixed volume.
fn overlap_required(fixed: &Volume, fraction: f32) -> usize {
    let n = fixed.dims().voxel_count() as f32 * fraction.clamp(0.0, 1.0);
    (n.ceil() as usize).max(1)
}

/// Per-parameter step scales at a level (coarser levels take larger steps).
fn level_scales(level: usize) -> [f32; 6] {
    let f = 2f32.powi(level as i32);
    [0.02 * f, 0.02 * f, 0.02 * f, 0.3 * f, 0.3 * f, 0.3 * f]
}

/// Gaussian-smoothed box-downsampling pyramid, index 0 finest. Stops before a
/// level would fall below 64 voxels.
fn build_pyramid(v: &Volume, levels: usize) -> Result<Vec<Volume>, RegistrationError> {
    let mut out = vec![v.clone()];
    let mut cur = v.clone();
    for _ in 1..levels.max(1) {
        if cur.dims().voxel_count() < 256 {
            break;
        }
        let smoothed = filters::gaussian_smooth(&cur, 1.0).map_err(RegistrationError::Volume)?;
        let coarse = resample::downsample(&smoothed, UVec3::splat(2)).map_err(RegistrationError::Volume)?;
        if coarse.dims().voxel_count() < 64 {
            break;
        }
        out.push(coarse.clone());
        cur = coarse;
    }
    Ok(out)
}

/// The result of a registration: the transform and how it was reached.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Registration {
    /// The rigid transform aligning moving to fixed (fixed→moving, LPS mm).
    pub transform: RigidTransform,
    /// The final mutual information (nats).
    pub metric: f32,
    /// Paired samples inside both grids at the finest level.
    pub overlap: usize,
    /// Total optimiser iterations across levels.
    pub iterations: usize,
}

/// Validates inputs before any work.
fn validate(fixed: &Volume, moving: &Volume, params: &RegistrationParams) -> Result<(), RegistrationError> {
    if params.bins < 2 || params.levels < 1 || params.max_iterations < 1 {
        return Err(RegistrationError::InvalidParams);
    }
    // a NaN fraction would silently disable the overlap gate (NaN.clamp → NaN
    // → 0 samples required); require a finite fraction in 0..=1
    if !params.min_overlap_fraction.is_finite() || !(0.0..=1.0).contains(&params.min_overlap_fraction) {
        return Err(RegistrationError::InvalidParams);
    }
    if fixed.dims().voxel_count() < 64 || moving.dims().voxel_count() < 64 {
        return Err(RegistrationError::Degenerate);
    }
    Ok(())
}

/// Registers `moving` to `fixed` by maximising Mattes mutual information over
/// a multi-resolution pyramid, in the LPS frame. The returned transform maps
/// fixed-frame points to moving-frame points; [`resample_to_fixed`] applies it.
///
/// # Errors
/// [`RegistrationError::Degenerate`] for a volume too small to estimate a
/// histogram, [`RegistrationError::InvalidParams`] for out-of-range tuning,
/// [`RegistrationError::InsufficientOverlap`] when the images barely overlap.
pub fn register_rigid(
    fixed: &Volume,
    moving: &Volume,
    params: &RegistrationParams,
) -> Result<Registration, RegistrationError> {
    validate(fixed, moving, params)?;
    let centre = fixed.voxel_to_patient((fixed.dims().as_vec3() - Vec3::ONE) * 0.5);
    let fp = build_pyramid(fixed, params.levels)?;
    let mp = build_pyramid(moving, params.levels)?;
    let mut p = [0f32; 6];
    let mut metric = 0f64;
    let mut iterations = 0;
    // The two pyramids truncate independently (build_pyramid stops on voxel
    // count), so iterate the common depth — indexing mp[level] past its end
    // would panic on a size-mismatched pair (criterion 34.1-d: never a panic).
    for level in (0..fp.len().min(mp.len())).rev() {
        let lvl = Level {
            fixed: &fp[level],
            moving: &mp[level],
            centre,
            bins: params.bins,
            required: overlap_required(&fp[level], params.min_overlap_fraction),
        };
        let (np, mi, it) = lvl.optimize(p, level_scales(level), params.max_iterations);
        p = np;
        metric = mi;
        iterations += it;
    }
    let transform = RigidTransform::from_params(p, centre);
    let required = overlap_required(&fp[0], params.min_overlap_fraction);
    let (f, _) = collect_pairs(&fp[0], &mp[0], &transform);
    if f.len() < required {
        return Err(RegistrationError::InsufficientOverlap { overlap: f.len(), required });
    }
    Ok(Registration { transform, metric: metric as f32, overlap: f.len(), iterations })
}

/// Resamples `moving` onto the grid of `fixed` under `transform` (trilinear,
/// LPS). Samples outside the moving grid become the background (the moving
/// range minimum); the output keeps the fixed geometry and the moving range.
///
/// # Errors
/// [`RegistrationError::Volume`] if the output volume cannot be constructed.
pub fn resample_to_fixed(
    moving: &Volume,
    transform: &RigidTransform,
    fixed: &Volume,
) -> Result<Volume, RegistrationError> {
    let dims = fixed.dims();
    let range = moving.range();
    let data: Vec<u16> = (0..dims.voxel_count())
        .into_par_iter()
        .map(|idx| {
            let i = (idx % dims.x as usize) as u32;
            let j = ((idx / dims.x as usize) % dims.y as usize) as u32;
            let k = (idx / dims.slice_len()) as u32;
            let pf = fixed.voxel_to_patient(Vec3::new(i as f32, j as f32, k as f32));
            match sample_patient(moving, transform.apply(pf)) {
                Some(n) => (n * f32::from(u16::MAX)).round().clamp(0.0, f32::from(u16::MAX)) as u16,
                None => 0,
            }
        })
        .collect();
    Volume::new(dims, fixed.spacing(), range, data)
        .map(|v| v.with_geometry(fixed.geometry()))
        .map_err(RegistrationError::Volume)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrum_domain::{Dims3, Geometry};

    /// A smooth, asymmetric intensity field in LPS mm about the volume centre.
    /// Asymmetric blobs make rotation observable (a sphere would not, L5).
    fn phantom(p: Vec3) -> f32 {
        let blob = |c: Vec3, s: f32, a: f32| a * (-((p - c).length_squared()) / (2.0 * s * s)).exp();
        0.08 + blob(Vec3::new(9.0, 6.0, 4.0), 8.0, 0.55)
            + blob(Vec3::new(-8.0, -5.0, 7.0), 7.0, 0.40)
            + blob(Vec3::new(3.0, -9.0, -6.0), 9.0, 0.33)
            + blob(Vec3::new(-4.0, 8.0, -8.0), 6.0, 0.28)
    }

    /// The geometry that places the volume centre at the LPS origin, so the
    /// phantom's blobs (±9 mm) sit inside the grid and rotation is about 0.
    fn centered(dims: Dims3, spacing: Vec3) -> Geometry {
        let half = Vec3::new(dims.x as f32 - 1.0, dims.y as f32 - 1.0, dims.z as f32 - 1.0) * spacing * 0.5;
        Geometry { origin: -half, direction: Mat3::IDENTITY }
    }

    /// Builds a volume by evaluating `f` at each voxel's LPS centre.
    fn field(dims: Dims3, spacing: Vec3, f: impl Fn(Vec3) -> f32) -> Volume {
        let geom = centered(dims, spacing);
        let probe = Volume::new(
            dims,
            spacing,
            ferrum_domain::IntensityRange::new(0.0, 1.0).unwrap(),
            vec![0; dims.voxel_count()],
        )
        .unwrap()
        .with_geometry(geom);
        let mut values = Vec::with_capacity(dims.voxel_count());
        for k in 0..dims.z {
            for j in 0..dims.y {
                for i in 0..dims.x {
                    values.push(f(probe.voxel_to_patient(Vec3::new(i as f32, j as f32, k as f32))));
                }
            }
        }
        Volume::from_physical(dims, spacing, &values).unwrap().with_geometry(geom)
    }

    /// A fixed/moving pair where `moving(q) = phantom(T_true⁻¹(q))`, so the
    /// registration must recover `T_true`. Returns (fixed, moving, T_true).
    fn pair(dims: Dims3, spacing: Vec3, r: Vec3, t: Vec3) -> (Volume, Volume, RigidTransform) {
        let rot = rotation_from_vector(r);
        let truth = RigidTransform { rotation: rot, translation: t, centre: Vec3::ZERO };
        let rt = rot.transpose();
        let fixed = field(dims, spacing, phantom);
        // moving(q) = phantom(T_true⁻¹(q)) = phantom(Rᵀ(q − t)), written out
        // independently of `apply`/`inverse` so a mutation in them is caught (L54)
        let moving = field(dims, spacing, |q| phantom(rt * (q - t)));
        (fixed, moving, truth)
    }

    fn angle_between(a: Mat3, b: Mat3) -> f32 {
        rotation_to_vector(a * b.transpose()).length()
    }

    fn mat_close(a: Mat3, b: Mat3, eps: f32) -> bool {
        a.to_cols_array().iter().zip(b.to_cols_array()).all(|(x, y)| (x - y).abs() < eps)
    }

    // covers 34.1-a
    #[test]
    fn a_known_rigid_transform_is_recovered() {
        let r = Vec3::new(0.05, -0.03, 0.04);
        let t = Vec3::new(3.0, -2.0, 1.5);
        let (fixed, moving, truth) = pair(Dims3::new(40, 40, 40), Vec3::ONE, r, t);
        let reg = register_rigid(&fixed, &moving, &RegistrationParams::default()).unwrap();
        let dt = reg.transform.translation - truth.translation;
        assert!(dt.x.abs() < 0.25 && dt.y.abs() < 0.25 && dt.z.abs() < 0.25, "translation error {dt:?} mm");
        let da = angle_between(reg.transform.rotation, truth.rotation);
        assert!(da < 0.25f32.to_radians(), "rotation error {} deg", da.to_degrees());
    }

    // covers 34.1-b
    #[test]
    fn recovery_holds_on_anisotropic_spacing() {
        let spacing = Vec3::new(0.7, 0.7, 5.0);
        let r = Vec3::new(0.02, 0.01, -0.02);
        let t = Vec3::new(2.0, -1.5, 3.0);
        let (fixed, moving, truth) = pair(Dims3::new(48, 48, 12), spacing, r, t);
        let reg = register_rigid(&fixed, &moving, &RegistrationParams::default()).unwrap();
        let dt = reg.transform.translation - truth.translation;
        // tolerance scales with spacing: the optimisation is in mm, not voxels
        assert!(dt.x.abs() < 0.25 * spacing.x && dt.y.abs() < 0.25 * spacing.y, "xy error {dt:?}");
        assert!(dt.z.abs() < 0.25 * spacing.z, "z error {} mm (spacing {})", dt.z, spacing.z);
        let da = angle_between(reg.transform.rotation, truth.rotation);
        assert!(da < 0.5f32.to_radians(), "rotation error {} deg", da.to_degrees());
    }

    // covers 34.1-c
    #[test]
    fn identity_is_recovered() {
        let fixed = field(Dims3::new(36, 36, 36), Vec3::ONE, phantom);
        let reg = register_rigid(&fixed, &fixed, &RegistrationParams::default()).unwrap();
        // 0.01 mm is the measured precision floor of 32-bin Mattes MI (binning
        // ripples ~4 µm); sub-micron identity is below the metric's resolution
        assert!(reg.transform.translation.length() < 0.01, "translation {:?}", reg.transform.translation);
        assert!(reg.transform.rotation_vector().length() < 1e-3, "rotation {:?}", reg.transform.rotation_vector());
    }

    // covers 34.1-c
    #[test]
    fn the_transform_maps_fixed_to_moving() {
        let centre = Vec3::new(10.0, 20.0, 30.0);
        let t = RigidTransform {
            rotation: rotation_from_vector(Vec3::new(0.1, 0.2, -0.1)),
            translation: Vec3::new(3.0, -2.0, 1.0),
            centre,
        };
        // rotation is about the centre: the centre only translates
        assert!((t.apply(centre) - (centre + t.translation)).length() < 1e-4);
        // inverse round-trips
        let p = Vec3::new(13.0, 17.0, 42.0);
        assert!((t.inverse().apply(t.apply(p)) - p).length() < 1e-3);
        // rotation is orthonormal with determinant +1
        let r = t.rotation;
        assert!(mat_close(r * r.transpose(), Mat3::IDENTITY, 1e-4));
        assert!((r.determinant() - 1.0).abs() < 1e-4);
        // params round-trip
        let p6 = t.to_params();
        let back = RigidTransform::from_params(p6, centre);
        assert!(mat_close(back.rotation, r, 1e-4));
        // the log map is robust at θ ≈ 180° (sin θ → 0): a half-turn about z
        // must report angle π, not silently zero
        let half = Mat3::from_cols(Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, -1.0, 0.0), Vec3::Z);
        let rv = rotation_to_vector(half);
        assert!((rv.length() - std::f32::consts::PI).abs() < 1e-3, "half-turn vector {rv:?}");
        assert!(rv.z.abs() > 0.99, "half-turn axis should be z: {rv:?}");
    }

    // covers 34.1-c
    #[test]
    fn registration_is_deterministic() {
        let (fixed, moving, _) =
            pair(Dims3::new(32, 32, 32), Vec3::ONE, Vec3::new(0.03, 0.02, -0.02), Vec3::new(2.0, 1.0, -1.0));
        let a = register_rigid(&fixed, &moving, &RegistrationParams::default()).unwrap();
        // a single-thread pool must give the identical result (order-preserving
        // collect + serial histogram)
        let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
        let b = pool.install(|| register_rigid(&fixed, &moving, &RegistrationParams::default())).unwrap();
        assert_eq!(a.transform, b.transform);
        assert_eq!(a.metric, b.metric);
        assert_eq!(a.overlap, b.overlap);
    }

    // covers 34.1-d
    #[test]
    fn degenerate_and_low_overlap_are_named_errors() {
        let small =
            Volume::new(Dims3::new(1, 1, 1), Vec3::ONE, ferrum_domain::IntensityRange::new(0.0, 1.0).unwrap(), vec![0])
                .unwrap();
        let fixed = field(Dims3::new(32, 32, 32), Vec3::ONE, phantom);
        assert_eq!(register_rigid(&small, &fixed, &RegistrationParams::default()), Err(RegistrationError::Degenerate));
        assert_eq!(register_rigid(&fixed, &small, &RegistrationParams::default()), Err(RegistrationError::Degenerate));
        // a moving volume whose GRID sits far away barely overlaps: displace the
        // geometry, not the content (a constant image would still overlap fully)
        let mut far = field(Dims3::new(32, 32, 32), Vec3::ONE, phantom);
        let g = far.geometry();
        far = far.with_geometry(Geometry { origin: g.origin + Vec3::new(1000.0, 0.0, 0.0), direction: g.direction });
        let err = register_rigid(&fixed, &far, &RegistrationParams::default()).unwrap_err();
        assert!(matches!(err, RegistrationError::InsufficientOverlap { .. }), "got {err:?}");
        // bad params
        let bad = RegistrationParams { bins: 1, ..Default::default() };
        assert_eq!(register_rigid(&fixed, &fixed, &bad), Err(RegistrationError::InvalidParams));
        // a NaN overlap fraction must not silently disable the gate
        let nan = RegistrationParams { min_overlap_fraction: f32::NAN, ..Default::default() };
        assert_eq!(register_rigid(&fixed, &fixed, &nan), Err(RegistrationError::InvalidParams));
        let out_of_range = RegistrationParams { min_overlap_fraction: 1.5, ..Default::default() };
        assert_eq!(register_rigid(&fixed, &fixed, &out_of_range), Err(RegistrationError::InvalidParams));
        // a size-mismatched pair (moving pyramid shorter than fixed) must be a
        // named result, never an index-out-of-bounds panic
        let tiny = field(Dims3::new(8, 8, 8), Vec3::ONE, phantom);
        let mismatched = register_rigid(&fixed, &tiny, &RegistrationParams::default());
        assert!(mismatched.is_err(), "a tiny moving volume barely overlaps the fixed one");
        assert!(matches!(mismatched, Err(RegistrationError::InsufficientOverlap { .. })), "got {mismatched:?}");
    }

    // covers 34.2-a
    #[test]
    fn resampling_matches_the_phantom_on_a_known_transform() {
        let r = Vec3::new(0.04, -0.02, 0.03);
        let t = Vec3::new(2.5, -1.5, 1.0);
        let (fixed, moving, truth) = pair(Dims3::new(40, 40, 40), Vec3::ONE, r, t);
        let out = resample_to_fixed(&moving, &truth, &fixed).unwrap();
        assert_eq!(out.dims(), fixed.dims());
        assert_eq!(out.geometry(), fixed.geometry());
        let span = fixed.range().span();
        let mg = moving.geometry();
        let md = moving.dims().as_vec3();
        let mut worst = 0f32;
        let mut checked = 0;
        for k in 0..fixed.dims().z {
            for j in 0..fixed.dims().y {
                for i in 0..fixed.dims().x {
                    let p = fixed.voxel_to_patient(Vec3::new(i as f32, j as f32, k as f32));
                    let pm = truth.apply(p);
                    let v = mg.direction.transpose() * (pm - mg.origin) / moving.spacing();
                    // interior only: at least one voxel from the moving edge, where
                    // trilinear interpolation is not distorted by clamp-to-edge
                    let interior = v.cmpge(Vec3::ONE).all() && v.cmplt(md - Vec3::splat(2.0)).all();
                    if interior {
                        let got = out.physical(i, j, k).unwrap();
                        let want = fixed.physical(i, j, k).unwrap();
                        worst = worst.max((got - want).abs());
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked > 1000, "too few samples checked: {checked}");
        assert!(worst < 0.02 * span, "worst resample error {worst} (span {span})");
    }

    // covers 34.2-b
    #[test]
    fn resample_background_and_identity() {
        let moving = field(Dims3::new(32, 32, 32), Vec3::ONE, phantom);
        let centre = moving.voxel_to_patient((moving.dims().as_vec3() - Vec3::ONE) * 0.5);
        // identity onto its own grid reproduces the volume within one step
        let id = RigidTransform::identity(centre);
        let out = resample_to_fixed(&moving, &id, &moving).unwrap();
        let step = moving.range().span() / f32::from(u16::MAX);
        for idx in 0..moving.dims().voxel_count() {
            let d = (f32::from(out.data()[idx]) - f32::from(moving.data()[idx])).abs() * step;
            assert!(d <= step * 1.5, "voxel {idx}: {d} > one step {step}");
        }
        // a transform that pushes every sample out of bounds → background
        let far = RigidTransform { rotation: Mat3::IDENTITY, translation: Vec3::new(5000.0, 0.0, 0.0), centre };
        let bg = resample_to_fixed(&moving, &far, &moving).unwrap();
        assert!(bg.data().iter().all(|&v| v == 0), "out-of-bounds samples must be the background");
        assert_eq!(bg.range(), moving.range());
        assert!((bg.range().from_storage(0) - moving.range().min).abs() < 1e-6);
    }
}
