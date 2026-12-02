# Native rigid registration (Stage 34, #77 PR 1)

Status: feature, autonomous. Spec: `dev_plan.md` Stage 34. This is the first
PR of issue [#77](https://github.com/Kauter1989/ferrum/issues/77); the affine,
deformable (`register` engine kind), follow-up-delta and quality-check parts
are a gated programme that depends on `ferrum-engine/2` (#78).

## 1. Context

Follow-up comparison needs two studies in one frame. FERRUM has no
registration today. `ferrum-processing` already holds the CPU algorithms on
`ferrum_domain::Volume` (`crates/ferrum-processing/src/`): `resample.rs`
(box downsampling that preserves the physical extent and moves voxel centres),
`filters.rs` (separable Gaussian smoothing), `histogram.rs`, `bricks.rs`,
`ambient_occlusion.rs`. The domain `Volume`
(`crates/ferrum-domain/src/volume.rs`) stores normalised `u16`, physical
spacing, an `IntensityRange`, and a `Geometry` (origin + orthonormal direction
columns) placing the grid in **canonical LPS millimetres**; `voxel_to_patient`
and the trilinear `sample(texture_coord)` are the frame primitives.

This PR adds `registration.rs` beside them: a native **rigid** aligner and a
resampler, both in the LPS frame. No agent command, no engine, no shader — a
library use case.

## 2. Constitution check

| Point | Answer |
|---|---|
| Layering (`ferrum-processing` → `ferrum-domain`, no I/O/GPU/UI) | yes — depends only on `ferrum-domain`, `glam`, `rayon`, as the crate already does |
| Ports: files only in `ferrum-io`, engines only in `ferrum-engines` | yes — no file or engine access; pure voxel math |
| No inference in Rust; engines out of process | yes — this is deterministic optimisation, not a model; no weights |
| Agents/engines propose, people confirm; values from voxels | yes — a library transform; no decision is made, no command added |
| No identifiers leave FERRUM; no patient/volume data in repo | yes — numbers only; phantoms generated at run time in tests |
| Rendering rule (GPU ↔ CPU mirrored, parity) | not touched — no pixels are drawn; resampling is a data transform, not image formation |

No "no"; ADR-free (an algorithm inside the crate's existing role, like Stage 27).

## 3. Design

### Transform

`RigidTransform { rotation: Mat3, translation: Vec3, centre: Vec3 }` maps a
**fixed-frame** LPS point to the **moving-frame** LPS point:

```
T(p) = rotation · (p − centre) + centre + translation
```

`centre` is the fixed volume's physical centre
(`voxel_to_patient((dims − 1)/2)`), so rotation is about the volume, not the
origin. This is the ITK convention: resampling `moving(T(p))` reproduces
`fixed(p)`, and a phantom generated as `moving(q) = fixed(T_true⁻¹(q))` is
aligned by recovering `T_true`.

The optimiser works on 6 parameters: a rotation vector `r` (axis·angle, rad)
and a translation `t` (mm). `rotation_from_vector` builds `Mat3` by Rodrigues'
formula `I + sin θ·K + (1−cos θ)·K²` (identity for `|r| < 1e-8`);
`rotation_to_vector` recovers `r` via `Quat::from_mat3(...).to_axis_angle()`,
which is robust over the whole domain including θ ≈ 180° (a skew-part log map
would silently return zero there).

### Metric — Mattes mutual information

Intensities are the normalised storage in `[0, 1]`. A joint histogram of
`bins × bins` (default 32) is filled by **bilinear splatting** of each paired
sample `(f, m)` (the smooth, differentiable Mattes estimator with linear
Parzen windows). With marginals `p_f`, `p_m` and joint `p_fm`:

```
MI = H(p_f) + H(p_m) − H(p_fm),   H(p) = −Σ p·ln p   (0·ln0 = 0)
```

Only pairs whose moving sample lies **inside** the moving grid contribute;
the overlap count is returned. Below `min_overlap_fraction` of the fixed
voxels the metric is `None` (a trial step there is rejected; the final result
is `InsufficientOverlap`).

### Sampling and resampling

`sample_patient(volume, p_lps) -> Option<f32>` converts an LPS point to the
continuous voxel index `directionᵀ·(p − origin)/spacing`, returns `None`
outside the half-open `[−0.5, dims−0.5)`, else `volume.sample((v + 0.5)/dims)`.

`resample_to_fixed(moving, transform, fixed)` builds a volume on the fixed
grid: for each fixed voxel centre `p_f`, sample `moving` at `T(p_f)`;
out-of-bounds → background (moving range minimum, stored 0). The output keeps
the fixed dims/spacing/geometry and the **moving** intensity range.

### Multi-resolution optimiser

A pyramid of `levels` (default 3) volumes per image: Gaussian smooth
(`filters::gaussian_smooth`, σ ≈ 1 voxel) then `resample::downsample` by 2 per
level, coarsest first. Each pyramid truncates independently when a level would
fall below 64 voxels, so the optimiser iterates the **common depth**
`min(fp.len(), mp.len())` — a size-mismatched pair is a named result, never an
index panic (34.1-d). The transform centre is computed once from the finest
fixed volume and reused (the pyramid preserves the physical extent). The
metric is accumulated in `f64` so the optimum is clean (an `f32` noise floor
would drive spurious steps at the identity).

Per level, **normalised gradient ascent** on MI:
- central-difference gradient `g_i = (MI(p+h_i e_i) − MI(p−h_i e_i))/(2h_i)`,
  `h` = 1e-3 rad (rotation) / 0.05 mm (translation);
- per-parameter scales `s` (rotation rad, translation mm) shrink per level;
  direction `d_i = (g_i·s_i / max_j|g_j·s_j|)·s_i`, so the dominant parameter
  moves by its scale;
- backtracking line search halves the step until MI increases (a `None`
  metric is worse than any value);
- stop at `max_iterations`, when the scaled gradient norm < 1e-11, or when the
  accepted improvement < 1e-10.

The finest level's result is the answer. Determinism: sample pairs are
collected with `rayon` `par_iter().map().collect()` (order-preserving) and the
histogram is accumulated serially in index order; the optimiser is serial;
`downsample`/`gaussian_smooth` are deterministic. Thread count cannot change
the result.

### Public API

```rust
pub struct RegistrationParams { levels, bins, max_iterations, min_overlap_fraction, .. }
pub struct RigidTransform { rotation, translation, centre }
pub struct Registration { transform, metric, overlap, iterations }
pub enum RegistrationError { Degenerate, InsufficientOverlap { .. }, .. }
pub fn register_rigid(fixed, moving, &params) -> Result<Registration, RegistrationError>;
pub fn resample_to_fixed(moving, &transform, fixed) -> Result<Volume, RegistrationError>;
```

Every public item carries a doc comment; no `unwrap`/`expect` outside tests;
functions stay within the complexity budget (`clippy.toml`).

## 4. Contracts

None new. No agent command, schema, engine message, workspace file, shader or
UI change. The `ferrum-change` §2 matrix rows touched: **architecture/decision**
(this design doc, no ADR; the `ferrum-processing` capability row in
`docs/architecture.md`), **user-visible behaviour** (`CHANGELOG.md`
`[Unreleased]`, the crate row in `README.md`), **crate manifest**
(`ferrum-processing/Cargo.toml` description), **plan** (`dev_plan.md` Stage 34
→ dashboard regenerate after merge). Nothing else.

## 5. Risks and assumptions

- **Convergence** (L13): gradient ascent on MI can stall on a poor landscape.
  Mitigation: a smooth asymmetric phantom, multi-resolution, backtracking.
  Tolerances are exact expected values; if the optimiser misses them the test
  fails (it can fail, L5) and the step schedule is tuned, not the tolerance
  loosened silently.
- **Anisotropy** (L4, L18): all math is in mm via the LPS geometry, never in
  voxels; the anisotropic test pins this.
- **Runtime** is an estimate (≤ 2 s on 40³) until measured; recorded in the
  verification table.
- **No real-data field test** in this PR: phantom recovery is the acceptance
  evidence the issue states; real follow-up pairs join the gated programme.

## 6. Validation plan

| Criterion | Verified by | Level |
|---|---|---|
| [34.1-a] | `registration.rs::tests::a_known_rigid_transform_is_recovered` (planned) | test |
| [34.1-b] | `registration.rs::tests::recovery_holds_on_anisotropic_spacing` (planned) | test |
| [34.1-c] | `registration.rs::tests::identity_is_recovered`, `the_transform_maps_fixed_to_moving`, `registration_is_deterministic` (planned) | test |
| [34.1-d] | `registration.rs::tests::degenerate_and_low_overlap_are_named_errors` (planned) | test |
| [34.2-a] | `registration.rs::tests::resampling_matches_the_phantom_on_a_known_transform` (planned) | test |
| [34.2-b] | `registration.rs::tests::resample_background_and_identity` (planned) | test |

No visible criterion (nothing draws pixels), so no `visual` row; no field row
in this PR (named in §5).

## 7. Size and PR split

One PR, class **M** (`ferrum-size`): ~600 production + ~350 test + ~150 docs
lines, ~6 files, 0 contract surfaces. The gated remainder of #77 (affine,
deformable engine kind, follow-up use case, quality checks) and #78/#79 are
separate stages.

## 8. Tasks

| Task | Criteria | Tests first | Touches (matrix rows) | Depends on | PR |
|---|---|---|---|---|---|
| 34.T1 registration module | 34.1-a…d, 34.2-a…b | exact-geometry phantom tests | architecture/decision (design doc) | — | 1 |
| 34.T2 tests + docs + CHANGELOG | 34.1-a…d, 34.2-a…b | mutation-check one test red | user-visible behaviour (CHANGELOG), plan (dev_plan) | 34.T1 | 1 |
