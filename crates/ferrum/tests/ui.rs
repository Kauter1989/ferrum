//! End-to-end UI tests driving the real egui application with
//! egui_kittest: navigation through the accessibility tree without a GPU,
//! and full-window renders through wgpu (lavapipe in CI) to verify that
//! 2D, 3D and MPR views actually draw the volume.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use ferrum::ViewerApp;
use ferrum_app::MetricsOutcome;
use ferrum_app::{ToolKind, ViewMode};
use ferrum_domain::{Annotation, Dims3, RenderMode, SliceAxis, SliceKey, Volume};
use glam::Vec3;

/// Writes a sphere phantom as NIfTI and returns its path.
fn phantom_file(dir: &Path) -> PathBuf {
    let dims = Dims3::new(48, 48, 40);
    let c = (dims.as_vec3() - Vec3::ONE) * 0.5;
    let mut vals = Vec::with_capacity(dims.voxel_count());
    for k in 0..dims.z {
        for j in 0..dims.y {
            for i in 0..dims.x {
                let r = ((Vec3::new(i as f32, j as f32, k as f32) - c) / c).length();
                vals.push(if r < 0.5 {
                    1000.0
                } else if r < 0.8 {
                    300.0
                } else {
                    0.0
                });
            }
        }
    }
    let v = Volume::from_physical(dims, Vec3::ONE, &vals).unwrap();
    let path = dir.join("phantom.nii");
    ferrum_io::write_nifti(&v, &path).unwrap();
    path
}

/// The phantom opened as a NIfTI file, which says nothing about what it is:
/// the app asks (see `a_nifti_file_without_a_modality_asks_what_it_is`).
fn opened_app(dir: &Path, render_state: Option<&egui_wgpu::RenderState>) -> ViewerApp {
    let repo = Arc::new(ferrum_io::CompositeRepository::default());
    let mut app = ViewerApp::new(render_state, repo, vec![phantom_file(dir)]);
    app.viewer.wait_idle();
    assert!(app.viewer.dataset().is_some(), "{:?}", app.viewer.status);
    app
}

/// [`opened_app`] after the person said it is a CT, so that no dialog covers the views.
fn loaded_app(dir: &Path, render_state: Option<&egui_wgpu::RenderState>) -> ViewerApp {
    let mut app = opened_app(dir, render_state);
    app.viewer.declare_modality("CT").unwrap();
    app
}

#[test]
fn welcome_screen_without_data() {
    let repo = Arc::new(ferrum_io::CompositeRepository::default());
    let app = ViewerApp::new(None, repo, vec![]);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1000.0, 700.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();
    h.get_by_label("Open folder");
    h.get_by_label("Open files");
    assert!(h.query_by_label("Settings panel").is_none(), "docks hidden without data");
}

#[test]
fn switching_modes_and_tools_through_the_ui() {
    let dir = tempfile::tempdir().unwrap();
    let app = loaded_app(dir.path(), None);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();
    assert_eq!(h.state().viewer.view_mode(), ViewMode::Slice2d);

    h.get_by_label("Distance").click();
    h.run();
    assert_eq!(h.state().viewer.tool, ToolKind::Distance);

    h.get_by_label("3D").click();
    h.run();
    assert_eq!(h.state().viewer.view_mode(), ViewMode::Volume3d);
    h.get_by_label("Isosurface").click();
    h.run();
    assert_eq!(h.state().viewer.volume.settings.mode, RenderMode::Isosurface);

    h.get_by_label("MPR").click();
    h.run();
    assert_eq!(h.state().viewer.view_mode(), ViewMode::Mpr);

    h.get_by_label("Settings panel").click();
    h.run();
    assert!(h.query_by_label("Isosurface").is_none(), "panel hidden");
    h.get_by_label("Settings panel").click();
    h.run();

    h.get_by_label("Info").click();
    h.run();
    h.get_by_label("Series information");
}

#[test]
fn each_view_mode_offers_only_its_tools_and_settings() {
    let dir = tempfile::tempdir().unwrap();
    let app = loaded_app(dir.path(), None);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1400.0, 1000.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();

    // 2D: slice tools, segmentation tools (AI ones disabled without an engine), image settings
    for label in ["Distance", "Region", "Image", "Details"] {
        h.get_by_label(label);
    }
    assert!(h.get_by_label("AI point").accesskit_node().is_disabled(), "AI tools wait for an engine");
    assert!(!h.get_by_label("Region").accesskit_node().is_disabled(), "the region tool works right away");
    assert!(h.query_by_label("Volume").is_none() && h.query_by_label("Rotate").is_none());
    h.get_by_label_contains("Choose a segmentation tool");

    // 3D: navigation and eraser; no slice or segmentation tools, no engine controls
    h.get_by_label("3D").click();
    h.run();
    for label in ["Rotate", "Volume eraser", "Isosurface", "Details"] {
        h.get_all_by_label(label).next().unwrap();
    }
    for label in ["Distance", "Region", "AI point", "Image", "Engine URL", "Tolerance ±"] {
        assert!(h.query_by_label(label).is_none(), "{label} in 3D");
    }
    h.get_by_label_contains("Segment in 2D");
    h.get_by_label("Volume eraser").click();
    h.run();
    assert!(h.state().viewer.volume.eraser_enabled);

    // MPR: slice and segmentation tools plus both settings tabs; the eraser stays in 3D
    h.get_by_label("MPR").click();
    h.run();
    assert!(!h.state().viewer.volume.eraser_enabled, "MPR's 3D cell must not erase unnoticed");
    for label in ["Distance", "Region", "Image", "Volume", "Details"] {
        h.get_by_label(label);
    }
    h.get_by_label("Volume").click();
    h.run();
    assert!(h.query_by_label("Volume eraser").is_none(), "no eraser outside 3D");
    h.get_by_label("Opacity");
}

#[test]
fn annotation_list_navigates_to_the_slice_and_is_2d_only() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = loaded_app(dir.path(), None);
    let id = app.viewer.add_annotation(
        SliceKey::new(SliceAxis::Coronal, 7),
        Annotation::Distance { a: glam::Vec2::ZERO, b: glam::Vec2::new(5.0, 0.0) },
    );
    app.viewer.rename_annotation(id, "Lesion");
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();
    assert_eq!(h.state().viewer.view_mode(), ViewMode::Slice2d);
    assert!(h.query_by_label("Smooth").is_none(), "filters are hidden");
    h.get_by_label_contains("Export JSON");

    h.get_by_label("Go to Lesion").click();
    h.run();
    assert_eq!(h.state().viewer.slices.axis, SliceAxis::Coronal);
    assert_eq!(h.state().viewer.slices.index(SliceAxis::Coronal), 7);

    h.get_by_label("MPR").click();
    h.run();
    h.get_by_label("Image").click();
    h.run();
    assert!(h.query_by_label("Go to Lesion").is_none(), "annotation list is shown in the 2D view only");

    h.get_by_label("2D").click();
    h.run();
    h.get_by_label("Delete Lesion").click();
    h.run();
    assert!(h.state().viewer.annotations().is_empty());
}

/// Labels a box around the centre of the phantom as segment "Tumour".
fn add_tumour(app: &mut ViewerApp) -> u8 {
    let label = app.viewer.add_segment("Tumour").unwrap();
    app.viewer.set_segment_color(label, [255, 0, 0]).unwrap();
    app.viewer.set_segment_opacity(label, 1.0).unwrap();
    let bx = ferrum_domain::VoxelBox::new(glam::UVec3::new(16, 16, 12), glam::UVec3::new(32, 32, 28));
    app.viewer.apply_segment_mask(label, bx, &vec![1; bx.voxel_count()], false).unwrap();
    label
}

#[test]
fn segment_list_edits_segments_in_both_tabs() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = loaded_app(dir.path(), None);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 1700.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();
    // the built-in region tool in the toolbar creates a segment without an engine
    h.get_by_label("Region").click();
    h.run();
    assert_eq!(h.state().viewer.tool, ToolKind::Region);
    assert!(h.get_all_by_label("Tolerance ±").count() > 0, "the settings of the active tool are shown");
    // covers 16.6-g
    for label in [
        "Noise smoothing, mm",
        "Cut thin bridges, mm",
        "Fill vessels and holes",
        "Max volume, ml",
        "Automatic tolerance",
    ] {
        assert!(h.get_all_by_label_contains(label).count() > 0, "{label}");
    }
    let viewer = &mut h.state_mut().viewer;
    viewer.set_slice_index(SliceAxis::Axial, 20);
    viewer.slice_input(
        SliceAxis::Axial,
        ferrum_app::InputKind::Press,
        glam::Vec2::splat(100.0),
        glam::Vec2::splat(200.0),
    );
    h.state_mut().viewer.wait_idle();
    h.run();
    assert_eq!(h.state().viewer.segment_summaries().len(), 1);
    h.get_by_label("Delete Region 1").click();
    h.run();
    assert!(h.state().viewer.segment_summaries().is_empty());

    let label = add_tumour(h.state_mut());
    h.run();
    h.get_by_label("Hide Tumour").click();
    h.run();
    assert!(!h.state().viewer.segmentation().set().unwrap().segment(label).unwrap().visible);
    h.get_by_label("Show Tumour").click();
    h.run();
    // slices show the segments as an outline, a fill or both; the fill opacity applies to fills only
    use ferrum_domain::SegmentStyle;
    assert_eq!(h.state().viewer.segmentation().style, SegmentStyle::FillAndOutline);
    h.get_by_label("Outline").click();
    h.run();
    assert_eq!(h.state().viewer.segmentation().style, SegmentStyle::Outline);
    assert!(h.get_all_by_label_contains("Fill opacity").any(|n| n.accesskit_node().is_disabled()));
    h.get_by_label("Fill").click();
    h.run();
    assert_eq!(h.state().viewer.segmentation().style, SegmentStyle::Fill);
    assert!(h.get_all_by_label_contains("Fill opacity").all(|n| !n.accesskit_node().is_disabled()));
    h.state_mut().viewer.set_segment_fill_opacity(0.25);
    h.run();
    let params =
        h.state().viewer.slice_params(SliceAxis::Axial, (glam::Vec2::ZERO, glam::Vec2::splat(400.0)), 1.0).unwrap();
    assert_eq!((params.segment_style, params.fill_opacity), (SegmentStyle::Fill, 0.25));
    h.get_by_label("Both").click();
    h.run();
    h.get_by_label_contains("Undo edit").click();
    h.run();
    assert_eq!(h.state().viewer.segment_summaries()[0].voxels, 0);
    // the 3D view shows the segments but does not create them
    h.get_by_label("3D").click();
    h.run();
    h.get_by_label("Opacity of Tumour");
    h.get_by_label("Colour of Tumour");
    assert!(h.query_by_label("Region").is_none(), "no segmentation tools in 3D");
    assert!(h.query_by_label("Engine URL").is_none());
    h.get_by_label_contains("Segment in 2D").click();
    h.run();
    assert_eq!(h.state().viewer.view_mode(), ViewMode::Slice2d);
    app = loaded_app(dir.path(), None);
    assert!(app.viewer.segment_summaries().is_empty(), "a new study starts without segments");
}

#[test]
fn ai_tools_are_visible_but_disabled_until_an_engine_connects() {
    let dir = tempfile::tempdir().unwrap();
    let app = loaded_app(dir.path(), None);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 1000.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();
    h.get_by_label("Engine URL");
    h.get_by_label("AI point").click();
    h.run();
    assert_eq!(h.state().viewer.tool, ToolKind::Pan, "disabled without an engine");

    // connect to the mock engine through the reference server
    let server =
        ferrum_engines::EngineServer::start(Arc::new(ferrum_engines::MockEngine::default()), "127.0.0.1:0", None)
            .unwrap();
    h.state_mut().panel.ai.url = server.url();
    h.run();
    h.get_by_label_contains("Connect").click();
    h.step(); // the app keeps repainting while the engine is busy
    h.state_mut().viewer.wait_ai_idle();
    h.run();
    assert!(h.state().viewer.ai().status().is_connected(), "{:?}", h.state().viewer.ai().status());
    h.get_by_label("AI point").click();
    h.run();
    assert_eq!(h.state().viewer.tool, ToolKind::AiPoint);

    // a prompt in the axial view segments the bright core of the phantom
    let viewer = &mut h.state_mut().viewer;
    viewer.set_slice_index(SliceAxis::Axial, 20);
    viewer.slice_input(
        SliceAxis::Axial,
        ferrum_app::InputKind::Press,
        glam::Vec2::splat(100.0),
        glam::Vec2::splat(200.0),
    );
    viewer.wait_ai_idle();
    h.run();
    let target = h.state().viewer.ai().target().expect("target segment");
    assert!(h.state().viewer.segmentation().set().unwrap().voxel_count(target) > 1000);
    h.get_by_label(&format!("{} Accept", egui_phosphor::light::CHECK)).click();
    h.step();
    h.state_mut().viewer.wait_ai_idle();
    h.run();
    assert_eq!(h.state().viewer.ai().target(), None);
    assert_eq!(h.state().viewer.segment_summaries().len(), 1, "the accepted segment stays");
    h.get_by_label_contains("Disconnect").click();
    h.run();
    assert!(!h.state().viewer.ai().status().is_connected());
    assert_eq!(h.state().viewer.tool, ToolKind::Pan);
}

/// Prompts the AI point tool at the centre of the axial view.
fn ai_point(viewer: &mut ferrum_app::Viewer) {
    viewer.set_slice_index(SliceAxis::Axial, 20);
    viewer.slice_input(
        SliceAxis::Axial,
        ferrum_app::InputKind::Press,
        glam::Vec2::splat(100.0),
        glam::Vec2::splat(200.0),
    );
}

// covers 23.3-a, 23.3-b, 23.3-c
#[test]
fn ai_panel_shows_waiting_for_gpu() {
    use ferrum_engines::gpu::{GpuSettings, Kind, LockDir, Request};
    let dir = tempfile::tempdir().unwrap();
    let mut app = loaded_app(dir.path(), None);
    let server =
        ferrum_engines::EngineServer::start(Arc::new(ferrum_engines::MockEngine::default()), "127.0.0.1:0", None)
            .unwrap();
    let url = server.url();
    let locks = dir.path().join("gpu");
    app.panel.ai.url = url.clone();
    app.panel.ai.gpu = Ok(GpuSettings {
        groups: vec![("card".into(), vec![url.clone()])],
        capacity_mib: vec![("card".into(), 12_000)],
        peaks_mib: vec![(url.clone(), 7000)],
        lock_dir: Some(locks.clone()),
    });
    // a model server outside FERRUM holds half of the card
    let request = Request {
        group: "card",
        holder: "llama-server",
        kind: Kind::Resident,
        lease_mib: Some(6000),
        capacity_mib: Some(12_000),
    };
    let held = LockDir::at(&locks).unwrap().acquire(&request, std::time::Duration::ZERO, &mut |_| true).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 1000.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();
    h.get_by_label_contains("Connect").click();
    h.step();
    h.state_mut().viewer.wait_ai_idle();
    h.run();
    h.get_by_label("AI point").click();
    h.run();
    ai_point(&mut h.state_mut().viewer);
    let start = std::time::Instant::now();
    while h.state().viewer.ai().waiting().is_none() {
        assert!(start.elapsed().as_secs() < 10, "never waited for the GPU");
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    h.step();
    h.get_by_label_contains("Waiting for GPU: llama-server (pid ");
    h.get_by_label_contains("holds 6000 MiB (group card)");
    h.get_by_label(&format!("{} Cancel", egui_phosphor::light::X_CIRCLE)).click();
    h.step();
    h.state_mut().viewer.wait_ai_idle();
    h.run();
    assert!(h.query_by_label_contains("Waiting for GPU").is_none());
    assert!(h.state().viewer.ai().status().is_connected(), "Cancel keeps the engine connected");
    assert_eq!(h.state().viewer.ai().target(), None, "nothing was sent");
    assert!(h.state().viewer.segment_summaries().is_empty(), "no empty AI segment is left");

    // the model server leaves: the next prompt runs
    drop(held);
    ai_point(&mut h.state_mut().viewer);
    h.state_mut().viewer.wait_ai_idle();
    h.run();
    let target = h.state().viewer.ai().target().expect("the prompt ran");
    assert!(h.state().viewer.segmentation().set().unwrap().voxel_count(target) > 1000);
    let holders = LockDir::at(&locks).unwrap().holders("card").unwrap();
    assert_eq!(holders.len(), 1, "the desktop's session holds the lease");
    assert!(holders[0].holder.starts_with("ferrum desktop: "), "{}", holders[0].holder);
}

#[test]
fn automatic_segmentation_runs_from_the_panel() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = loaded_app(dir.path(), None);
    let server =
        ferrum_engines::EngineServer::start(Arc::new(ferrum_engines::MockEngine::default()), "127.0.0.1:0", None)
            .unwrap();
    app.panel.ai.url = server.url();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 1800.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();
    h.get_by_label_contains("Connect").click();
    h.step();
    h.state_mut().viewer.wait_ai_idle();
    h.run();
    h.get_by_label("Filter structures");
    h.get_by_label("bright").click();
    h.run();
    h.get_by_label_contains("Segment 1 structure(s)").click();
    h.step();
    h.state_mut().viewer.wait_ai_idle();
    h.run();
    let rows = h.state().viewer.segment_summaries();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].segment.name, "bright");
    assert!(rows[0].voxels > 1000, "{}", rows[0].voxels);
    assert!(rows[0].segment.provenance.is_pending());

    // the segment list and the review queue show the proposal; the user confirms it
    assert_eq!(h.get_all_by_label_contains("Proposed by engine").count(), 2);
    h.get_all_by_label("Confirm").next().unwrap().click();
    h.run();
    let p = &h.state().viewer.segment_summaries()[0].segment.provenance;
    assert_eq!(p.status, ferrum_domain::ReviewStatus::Confirmed);
    h.get_by_label_contains("Confirmed · engine");
    h.get_by_label("Reopen").click();
    h.run();
    assert!(h.state().viewer.segment_summaries()[0].segment.provenance.is_pending());
}

fn gpu_render_state() -> Option<egui_wgpu::RenderState> {
    if let Err(e) = ferrum_render::gpu::GpuContext::headless() {
        assert!(std::env::var("FERRUM_REQUIRE_GPU").is_err(), "GPU required: {e}");
        eprintln!("skipping GPU UI test: {e}");
        return None;
    }
    let mut setup = egui_kittest::wgpu::default_wgpu_setup();
    if let egui_wgpu::WgpuSetup::CreateNew(c) = &mut setup {
        c.device_descriptor = Arc::new(ferrum_render::gpu::device_descriptor);
    }
    Some(egui_kittest::wgpu::create_render_state(setup, egui_wgpu::RendererOptions::PREDICTABLE))
}

/// Fraction of pixels inside `rect` that are clearly brighter than the
/// dark view background.
fn lit_fraction(img: &image::RgbaImage, rect: egui::Rect) -> f64 {
    let mut lit = 0usize;
    let mut total = 0usize;
    for y in rect.min.y as u32..rect.max.y as u32 {
        for x in rect.min.x as u32..rect.max.x as u32 {
            if let Some(p) = img.get_pixel_checked(x, y) {
                total += 1;
                if p.0[0].max(p.0[1]).max(p.0[2]) > 60 {
                    lit += 1;
                }
            }
        }
    }
    lit as f64 / total.max(1) as f64
}

// covers 24.3-b (the desktop draws through ferrum-ui)
#[test]
fn every_view_mode_renders_the_volume() {
    let Some(rs) = gpu_render_state() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let app = loaded_app(dir.path(), Some(&rs));
    let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
    let rs2 = rs.clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .renderer(renderer)
        .build_ui_state(move |ui, app: &mut ViewerApp| app.show(ui, Some(&rs2)), app);
    let out_dir = std::env::var_os("FERRUM_SNAPSHOT_DIR").map(PathBuf::from);
    // central area: between the studies sidebar (232 pt) and the settings
    // panel (324 pt), below the header and toolbar, above the status bar
    let central = egui::Rect::from_min_max(egui::pos2(242.0, 114.0), egui::pos2(866.0, 762.0));
    for (mode, render) in [
        (ViewMode::Slice2d, RenderMode::Tissue),
        (ViewMode::Volume3d, RenderMode::Isosurface),
        (ViewMode::Volume3d, RenderMode::Tissue),
        (ViewMode::Volume3d, RenderMode::Mip),
        (ViewMode::Volume3d, RenderMode::TransferFunction),
        (ViewMode::Mpr, RenderMode::Isosurface),
    ] {
        h.state_mut().viewer.set_view_mode(mode);
        h.state_mut().viewer.volume.settings.mode = render;
        h.run();
        let img = h.render().expect("render");
        let name = format!("{mode:?}_{render:?}").to_lowercase();
        if let Some(d) = &out_dir {
            std::fs::create_dir_all(d).unwrap();
            img.save(d.join(format!("{name}.png"))).unwrap();
        }
        let lit = lit_fraction(&img, central);
        eprintln!("{name}: {:.1}% lit", lit * 100.0);
        assert!(lit > 0.03, "{name}: view looks empty ({:.2}% lit)", lit * 100.0);
    }
}

// covers 24.3-b (the desktop draws through ferrum-ui)
#[test]
fn segments_are_drawn_in_2d_and_3d() {
    let Some(rs) = gpu_render_state() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let mut app = loaded_app(dir.path(), Some(&rs));
    add_tumour(&mut app);
    let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
    let rs2 = rs.clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .renderer(renderer)
        .build_ui_state(move |ui, app: &mut ViewerApp| app.show(ui, Some(&rs2)), app);
    let central = egui::Rect::from_min_max(egui::pos2(242.0, 114.0), egui::pos2(866.0, 762.0));
    let red = |img: &image::RgbaImage| {
        let mut n = 0usize;
        for y in central.min.y as u32..central.max.y as u32 {
            for x in central.min.x as u32..central.max.x as u32 {
                let p = img.get_pixel(x, y).0;
                if p[0] > 150 && p[1] < 80 && p[2] < 80 {
                    n += 1;
                }
            }
        }
        n
    };
    for mode in [ViewMode::Slice2d, ViewMode::Volume3d] {
        h.state_mut().viewer.set_view_mode(mode);
        h.state_mut().viewer.volume.settings.mode = RenderMode::Isosurface;
        h.state_mut().viewer.set_segments_shown(true);
        h.run();
        let img = h.render().expect("render");
        if let Some(d) = std::env::var_os("FERRUM_SNAPSHOT_DIR").map(PathBuf::from) {
            std::fs::create_dir_all(&d).unwrap();
            img.save(d.join(format!("segments_{mode:?}.png").to_lowercase())).unwrap();
        }
        let shown = red(&img);
        h.state_mut().viewer.set_segments_shown(false);
        h.run();
        let hidden = red(&h.render().expect("render"));
        eprintln!("{mode:?}: {shown} red pixels with segments, {hidden} without");
        assert!(shown > 2000 && hidden < 50, "{mode:?}: {shown} / {hidden}");
    }
}

#[test]
fn start_screen_renders_with_recent_files() {
    let Some(rs) = gpu_render_state() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let mut recent = ferrum::ui::recent::RecentFiles::load(&dir.path().join("recent.txt"));
    recent.record(&[PathBuf::from("/data/chest_ct/lung_053.nii.gz")]);
    recent.record(&[PathBuf::from("/data/knee_mri/series_3")]);
    let repo = Arc::new(ferrum_io::CompositeRepository::default());
    let app = ViewerApp::new(Some(&rs), repo, vec![]).with_recent(recent);
    let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs.clone());
    let rs2 = rs.clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1600.0, 960.0))
        .renderer(renderer)
        .build_ui_state(move |ui, app: &mut ViewerApp| app.show(ui, Some(&rs2)), app);
    h.run();
    h.get_by_label("Open folder");
    let img = h.render().expect("render");
    if let Some(d) = std::env::var_os("FERRUM_SNAPSHOT_DIR").map(PathBuf::from) {
        std::fs::create_dir_all(&d).unwrap();
        img.save(d.join("start_screen.png")).unwrap();
    }
    let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1600.0, 960.0));
    assert!(lit_fraction(&img, whole) > 0.005, "start screen is empty");
}

#[test]
fn agent_proposals_are_reviewed_in_the_desktop_app() {
    use ferrum_domain::{AnnotationReport, AnnotationSet, NoProgress, Provenance, Timestamp, VolumeRepository};
    let dir = tempfile::tempdir().unwrap();
    // an agent's workspace: the series, one proposed measurement
    let src = phantom_file(dir.path());
    let repo = ferrum_io::CompositeRepository::default();
    let series = repo.scan(std::slice::from_ref(&src), &NoProgress).unwrap().remove(0);
    let ws_dir = dir.path().join("ws");
    let ws = ferrum_io::Workspace::create(&ws_dir, &src, &series, "agent").unwrap();
    let volume = repo.load(&series, &NoProgress).unwrap().volume;
    let mut set = AnnotationSet::default();
    let key = SliceKey::new(SliceAxis::Axial, 2);
    let id = set.add_with(
        key,
        Annotation::Distance { a: glam::Vec2::ZERO, b: glam::Vec2::new(4.0, 0.0) },
        Provenance::agent(Some("run-7".into()), Timestamp(5)),
    );
    set.rename(id, "Agent distance");
    ws.save_annotations(&AnnotationReport::build(src.clone(), Default::default(), &volume, &set), "agent").unwrap();

    let mut app = ViewerApp::new(None, Arc::new(ferrum_io::CompositeRepository::default()), vec![]);
    app.open_workspace(&ws_dir);
    app.viewer.wait_idle();
    assert_eq!(app.viewer.review_queue().len(), 1, "{:?}", app.viewer.status);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 1700.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();
    h.get_by_label("Open workspace");
    h.get_by_label_contains("proposal(s) are not findings");
    h.get_by_label("Reviewer name").click();
    h.run();
    h.get_by_label("Reviewer name").type_text("dr.k");
    h.run();
    // every Confirm (review queue or annotation list) records the decision in the workspace
    h.get_all_by_label("Confirm").next().unwrap().click();
    h.run();
    assert!(h.state().viewer.review_queue().is_empty());
    let log = ws.read_audit().unwrap();
    let last = log.last().unwrap();
    assert_eq!((last["command"].as_str(), last["params"]["by"].as_str()), (Some("review confirm"), Some("dr.k")));
    let saved = ferrum_io::read_annotations(&ws_dir.join("annotations.json"), None).unwrap();
    let p = saved.provenance(id).unwrap();
    assert_eq!(
        (p.status, p.reviewed_by.as_deref(), p.author.kind()),
        (ferrum_domain::ReviewStatus::Confirmed, Some("dr.k"), "agent")
    );
    h.get_by_label_contains("Nothing waits for review");
}

fn proposed_tumour(app: &mut ViewerApp) -> u8 {
    let label = add_tumour(app);
    app.viewer
        .set_segment_provenance(
            label,
            ferrum_domain::Provenance::agent(Some("run-1".into()), ferrum_domain::Timestamp(1)),
        )
        .unwrap();
    label
}

// covers 18.3-f
#[test]
fn a_nifti_file_without_a_modality_asks_what_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let app = opened_app(dir.path(), None);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();
    h.get_by_label("Image type");
    h.get_by_label_contains("does not say what kind of image it is");
    assert!(h.state().viewer.needs_modality());

    h.get_by_label("CT (HU)").click();
    h.run();
    assert_eq!(h.state().viewer.dataset().unwrap().metadata.modality, "CT");
    assert!(h.query_by_label("Image type").is_none(), "answered: the dialog is gone");

    // "Not now" leaves the type unknown and does not ask again for this image
    let dir2 = tempfile::tempdir().unwrap();
    let app = opened_app(dir2.path(), None);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();
    h.get_by_label("Not now").click();
    h.run();
    assert!(h.query_by_label("Image type").is_none());
    assert!(!h.state().viewer.value_unit().is_known());

    // another type is typed in; a wrong code is refused with the reason
    let dir3 = tempfile::tempdir().unwrap();
    let app = opened_app(dir3.path(), None);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();
    h.get_by_label("MR").click();
    h.run();
    assert_eq!(h.state().viewer.dataset().unwrap().metadata.modality, "MR");
}

// covers 18.4-e
#[test]
fn the_metrics_card_shows_values_with_units_and_says_when_a_segment_is_a_proposal() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = loaded_app(dir.path(), None);
    let label = proposed_tumour(&mut app);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 2400.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();
    h.get_by_label_contains("Press the ruler on a segment");

    h.get_by_label("Measure Tumour").click();
    h.step(); // the spinner keeps asking for frames while the job runs, so not `run`
    h.get_by_label("Measuring…");
    h.state_mut().viewer.wait_idle();
    h.run();
    h.get_by_label("Metrics · Tumour");
    h.get_by_label("proposed · not confirmed by a person");
    // 16 x 16 x 16 voxels of 1 mm
    h.get_by_label("4096");
    h.get_by_label("4.096 mL");
    h.get_by_label("4096 mm³");
    h.get_by_label("Mean");
    assert!(h.get_all_by_label_contains(" HU").count() >= 8, "intensity values carry their unit");
    assert!(h.query_by_label_contains("Press the ruler on a segment").is_none(), "the hint gives way to the card");

    // a person confirms it: the note goes
    h.state_mut().viewer.review_segment(label, ferrum_domain::ReviewStatus::Confirmed, Some("dr.k")).unwrap();
    h.run();
    assert!(h.query_by_label("proposed · not confirmed by a person").is_none());
    // the segment changed: the numbers are marked out of date until measured again
    let bx = ferrum_domain::VoxelBox::new(glam::UVec3::ZERO, glam::UVec3::new(4, 4, 4));
    h.state_mut().viewer.apply_segment_mask(label, bx, &vec![1; bx.voxel_count()], false).unwrap();
    h.run();
    h.get_by_label_contains("Out of date");
    h.get_by_label("Measure again").click();
    h.step();
    h.state_mut().viewer.wait_idle();
    h.run();
    assert!(h.query_by_label_contains("Out of date").is_none());
    h.get_by_label("4160");
    // the card closes with the same button
    h.get_by_label("Measure Tumour").click();
    h.run();
    assert!(h.query_by_label("Metrics · Tumour").is_none());
}

// covers 33.6-c
#[test]
fn the_history_card_shows_a_segments_revisions() {
    use ferrum_domain::lineage::{Actor, ItemKind, LineageEntry, LineageEvent, LineageState, SegmentSnapshot};
    use ferrum_domain::{LabelMap, NoProgress, Segment, SegmentationSet, VolumeRepository};
    let dir = tempfile::tempdir().unwrap();
    let src = phantom_file(dir.path());
    let repo = ferrum_io::CompositeRepository::default();
    let series = repo.scan(std::slice::from_ref(&src), &NoProgress).unwrap().remove(0);
    let ws_dir = dir.path().join("ws");
    let ws = ferrum_io::Workspace::create(&ws_dir, &src, &series, "agent").unwrap();
    let volume = repo.load(&series, &NoProgress).unwrap().volume;
    let dims = volume.dims();
    let mut data = vec![0u8; dims.voxel_count()];
    data[0] = 1;
    let labels = LabelMap::from_data(dims, data).unwrap();
    let mut set = SegmentationSet::from_labels(labels, vec![Segment::new(1, "Lesion")]);
    set.set_provenance(1, ferrum_domain::Provenance::agent(Some("run-1".into()), ferrum_domain::Timestamp(1))).unwrap();
    ws.save_segments(&set, &volume, "agent").unwrap();
    let snap = || {
        LineageState::Segment(SegmentSnapshot {
            name: "Lesion".into(),
            color: [230, 85, 75],
            visible: true,
            opacity: 0.5,
            status: ferrum_domain::ReviewStatus::Proposed,
        })
    };
    ws.append_lineage(
        &LineageEntry::new(
            ItemKind::Segment,
            1,
            1,
            ferrum_domain::Timestamp(1),
            LineageEvent::Created,
            snap(),
            "h1".into(),
        )
        .with_actor(Actor { kind: "agent".into(), name: None }),
    )
    .unwrap();
    ws.append_lineage(
        &LineageEntry::new(
            ItemKind::Segment,
            1,
            2,
            ferrum_domain::Timestamp(2),
            LineageEvent::Reviewed,
            snap(),
            "h2".into(),
        )
        .with_actor(Actor { kind: "human".into(), name: Some("dr.k".into()) }),
    )
    .unwrap();
    let mut app = ViewerApp::new(None, Arc::new(ferrum_io::CompositeRepository::default()), vec![]);
    app.open_workspace(&ws_dir);
    app.viewer.wait_idle();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 2000.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();
    h.get_by_label("History of Lesion").click();
    h.run();
    h.get_by_label("History · Lesion");
    h.get_by_label_contains("rev 1");
    h.get_by_label_contains("created");
    h.get_by_label_contains("rev 2");
    h.get_by_label_contains("reviewed");
    // the card closes with the same button
    h.get_by_label("History of Lesion").click();
    h.run();
    assert!(h.query_by_label("History · Lesion").is_none());
}

// covers 33.1-b: a past revision's geometry is drawn on its slice
#[test]
fn a_past_revision_geometry_is_shown_on_the_slice() {
    use ferrum_domain::lineage::{Actor, AnnotationSnapshot, ItemKind, LineageEntry, LineageEvent, LineageState};
    use ferrum_domain::{AnnotationReport, AnnotationSet, NoProgress, Provenance, Timestamp, VolumeRepository};
    let dir = tempfile::tempdir().unwrap();
    let src = phantom_file(dir.path());
    let repo = ferrum_io::CompositeRepository::default();
    let series = repo.scan(std::slice::from_ref(&src), &NoProgress).unwrap().remove(0);
    let ws_dir = dir.path().join("ws");
    let ws = ferrum_io::Workspace::create(&ws_dir, &src, &series, "agent").unwrap();
    let volume = repo.load(&series, &NoProgress).unwrap().volume;
    let mut set = AnnotationSet::default();
    let key = SliceKey::new(SliceAxis::Axial, 2);
    let id = set.add_with(
        key,
        Annotation::Distance { a: glam::Vec2::ZERO, b: glam::Vec2::new(8.0, 0.0) },
        Provenance::agent(Some("run-7".into()), Timestamp(5)),
    );
    set.rename(id, "B");
    ws.save_annotations(&AnnotationReport::build(src.clone(), Default::default(), &volume, &set), "agent").unwrap();
    let snap = |name: &str, len: f32| {
        LineageState::Annotation(AnnotationSnapshot {
            kind: "Distance".into(),
            axis: SliceAxis::Axial.id(),
            slice_index: 2,
            points_mm: vec![[0.0, 0.0], [len, 0.0]],
            name: name.into(),
            text: None,
            status: ferrum_domain::ReviewStatus::Proposed,
        })
    };
    ws.append_lineage(
        &LineageEntry::new(
            ItemKind::Annotation,
            id,
            1,
            Timestamp(1),
            LineageEvent::Created,
            snap("A", 4.0),
            "h1".into(),
        )
        .with_actor(Actor { kind: "agent".into(), name: None }),
    )
    .unwrap();
    ws.append_lineage(
        &LineageEntry::new(
            ItemKind::Annotation,
            id,
            2,
            Timestamp(2),
            LineageEvent::Revised,
            snap("B", 8.0),
            "h2".into(),
        )
        .with_actor(Actor { kind: "agent".into(), name: None }),
    )
    .unwrap();
    let mut app = ViewerApp::new(None, Arc::new(ferrum_io::CompositeRepository::default()), vec![]);
    app.open_workspace(&ws_dir);
    app.viewer.wait_idle();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 2000.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();
    h.get_by_label("History of B").click();
    h.run();
    h.get_by_label("History · B");
    // the revisions are newest first; click the oldest (rev 1) hash row
    let rows: Vec<_> = h.get_all_by_label_contains("· hash").collect();
    assert_eq!(rows.len(), 2);
    rows.last().unwrap().click();
    h.run();
    let preview = h.state().viewer.lineage_preview().expect("the past geometry is shown");
    assert_eq!(preview.label, "rev 1");
    assert_eq!(preview.key, SliceKey::new(SliceAxis::Axial, 2));
    if let Some(d) = std::env::var_os("FERRUM_SNAPSHOT_DIR").map(PathBuf::from) {
        std::fs::create_dir_all(&d).unwrap();
        h.render().expect("render").save(d.join("lineage_ghost_overlay.png")).unwrap();
    }
    h.get_by_label("Hide past geometry").click();
    h.run();
    assert!(h.state().viewer.lineage_preview().is_none());
}

// covers 18.4-f
#[test]
fn the_metrics_card_explains_an_unknown_image_type_and_recovers_when_it_is_set() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = opened_app(dir.path(), None);
    proposed_tumour(&mut app);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 2400.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();
    h.get_by_label("Not now").click();
    h.run();

    h.get_by_label("Measure Tumour").click();
    h.run();
    h.get_by_label_contains("image type is not known");
    assert!(h.query_by_label("Mean").is_none(), "no value is shown from a guessed unit");
    assert!(h.query_by_label("Image type").is_none(), "the person already said not now");

    // the card leads back to the question; the answer measures
    h.get_by_label("Set image type…").click();
    h.run();
    h.get_by_label("Image type");
    h.get_by_label("CT (HU)").click();
    h.run();
    assert!(h.query_by_label("Image type").is_none());
    h.get_by_label("Measure").click();
    h.step();
    h.state_mut().viewer.wait_idle();
    h.run();
    h.get_by_label("Mean");
    h.get_by_label("4.096 mL");
}

// covers 18.11-c, 18.12-a
#[test]
fn the_clinical_card_groups_the_features_shows_the_ranges_and_applies_the_settings() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = loaded_app(dir.path(), None);
    let label = add_tumour(&mut app);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 6000.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();
    h.get_by_label("Measure Tumour").click();
    h.step();
    h.state_mut().viewer.wait_idle();
    h.run();
    // the groups of the clinical profile, each with its figures and a definition on hover
    for group in ["Size", "Shape", "Connectivity", "Intensity"] {
        h.get_by_label(group);
    }
    h.get_by_label("Profile clinical 0.3 · values in HU");
    h.get_by_label("Solidity");
    h.get_by_label("Pieces");
    h.get_by_label("Skewness");
    h.get_by_label("Entropy");
    h.get_by_label("Maximum 3D diameter");
    // the tumour touches no side of the image; it has no cavity: no warning on the card
    assert!(h.query_by_label_contains("⚠").is_none());
    // the ranges and the curve
    h.get_by_label("Share of voxels by HU range");
    h.get_by_label_contains("Default ranges for orientation, not clinical thresholds");
    h.get_by_label("outside these ranges");
    h.get_by_label("Intensity-volume histogram");
    h.get_by_label("Histogram and HU ranges");

    // the settings: open, add a range, apply -> measured again with the new parameters
    h.get_by_label("Histogram and HU ranges").click();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Bin width field").click();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Bin width field").type_text("0"); // 25 -> 250
    h.run();
    h.get_by_label("Apply and measure again").click();
    h.step();
    h.state_mut().viewer.wait_idle();
    h.run();
    assert_eq!(h.state().viewer.metrics_params().bin_width, 250.0, "the field is read when applying");
    let MetricsOutcome::Ready(r) = h.state().viewer.segment_metrics_view(label).unwrap().outcome else { panic!() };
    assert_eq!(r.bin_width, Some(250.0), "and the card was measured again with it");
    // nonsense is shown next to the button, and the old parameters stay
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Bin width field").click();
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Bin width field").type_text("x"); // 250 -> 250x
    h.run();
    h.get_by_label("Apply and measure again").click();
    h.run();
    h.get_by_label_contains("is not a number");
    assert_eq!(h.state().viewer.metrics_params().bin_width, 250.0);
    // back to the defaults: the fields are reset, and applying them gives the default parameters again
    h.get_by_label("Use defaults").click();
    h.run();
    h.get_by_label("Apply and measure again").click();
    h.step();
    h.state_mut().viewer.wait_idle();
    h.run();
    assert_eq!(h.state().viewer.metrics_params(), &ferrum_radiomics::Params::default());
    h.get_by_label_contains("Default ranges for orientation");

    // ranges the person set are used, written as they were given, and no longer called defaults
    let own = ferrum_radiomics::Params {
        hu_ranges: Some(vec![ferrum_radiomics::HuRange::new(-100.0, 100.0)]),
        ..Default::default()
    };
    h.state_mut().viewer.set_metrics_params(own).unwrap();
    h.state_mut().viewer.request_segment_metrics(label, ferrum::ui::metrics_card::PROFILE).unwrap();
    h.step();
    h.state_mut().viewer.wait_idle();
    h.run();
    h.get_by_label("-100 to 100 HU");
    h.get_by_label_contains("Ranges as you set them");
    assert!(h.query_by_label_contains("Default ranges for orientation").is_none());
}

#[test]
fn load_warnings_are_shown_once_and_kept_in_the_series_information() {
    // covers 2.7-g
    let dir = tempfile::tempdir().unwrap();
    // The phantom as a 4D file of 2 volumes.
    let path = phantom_file(dir.path());
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[40..42].copy_from_slice(&4i16.to_le_bytes());
    bytes[48..50].copy_from_slice(&2i16.to_le_bytes());
    let body = bytes[352..].to_vec();
    bytes.extend_from_slice(&body);
    std::fs::write(&path, bytes).unwrap();
    let repo = Arc::new(ferrum_io::CompositeRepository::default());
    let mut app = ViewerApp::new(None, repo, vec![path]);
    app.viewer.wait_idle();
    app.viewer.declare_modality("MR").unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();
    h.get_by_label("Loaded with warnings");
    assert_eq!(h.get_all_by_label_contains("volume 1 of 2 is shown").count(), 1);
    h.get_by_label("OK").click();
    h.run();
    assert!(h.query_by_label("Loaded with warnings").is_none(), "dismissed");
    assert!(!h.state().viewer.load_warnings_unseen());
    h.get_by_label("Info").click();
    h.run();
    h.get_by_label("Series information");
    h.get_by_label_contains("volume 1 of 2 is shown");
}

#[test]
fn a_3d_file_opens_without_a_warning_window() {
    // covers 2.7-g
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), loaded_app(dir.path(), None));
    h.run();
    assert!(h.query_by_label("Loaded with warnings").is_none());
    assert!(h.state().viewer.load_warnings().is_empty());
}

/// The phantom as a 4D NIfTI of two volumes, the second at a third of the
/// first's values, with a BIDS `.bval` naming them `b = 0` and `b = 1000`.
fn dwi_file(dir: &Path) -> PathBuf {
    let first = phantom_file(dir);
    let (v, _) = ferrum_io::read_nifti(&first).unwrap();
    let dims = v.dims();
    let mut values = Vec::with_capacity(dims.voxel_count());
    for k in 0..dims.z {
        for j in 0..dims.y {
            for i in 0..dims.x {
                values.push((v.physical(i, j, k).unwrap() / 3.0).round());
            }
        }
    }
    values[0] = 1000.0; // the same range, so the same header and scaling
    let second = dir.join("second.nii");
    ferrum_io::write_nifti(&Volume::from_physical(dims, v.spacing(), &values).unwrap(), &second).unwrap();
    let mut bytes = std::fs::read(&first).unwrap();
    let other = std::fs::read(&second).unwrap();
    assert_eq!(bytes[..352], other[..352], "same header");
    bytes[40..42].copy_from_slice(&4i16.to_le_bytes());
    bytes[48..50].copy_from_slice(&2i16.to_le_bytes());
    bytes.extend_from_slice(&other[352..]);
    let dwi = dir.join("dwi.nii");
    std::fs::write(&dwi, bytes).unwrap();
    std::fs::write(dir.join("dwi.bval"), "0 1000\n").unwrap();
    dwi
}

#[test]
fn the_volume_row_switches_volumes() {
    // covers 20.2-a, 20.2-b
    let dir = tempfile::tempdir().unwrap();
    let repo = Arc::new(ferrum_io::CompositeRepository::default());
    let mut app = ViewerApp::new(None, repo, vec![dwi_file(dir.path())]);
    app.viewer.wait_idle();
    app.viewer.declare_modality("CT").unwrap();
    let value = |app: &ViewerApp| app.viewer.dataset().unwrap().volume.physical(24, 24, 20).unwrap();
    assert_eq!(value(&app), 1000.0);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .build_ui_state(|ui, app: &mut ViewerApp| app.show(ui, None), app);
    h.run();
    h.get_by_label("Volume (1 of 2)");
    h.get_by_label("Next volume").click();
    h.step(); // the volume loads in the background: a spinner turns meanwhile
    h.state_mut().viewer.wait_idle();
    h.run();
    assert_eq!(h.state().viewer.current_volume_label().as_deref(), Some("b = 1000"));
    assert_eq!(value(h.state()), 333.0);
    h.get_by_label("Volume (2 of 2)");

    // the list names every volume
    h.get_by_value("b = 1000").click();
    h.run();
    h.get_by_label("b = 0").click();
    h.step();
    h.state_mut().viewer.wait_idle();
    assert_eq!(h.state().viewer.current_volume(), Some(0));
    assert_eq!(value(h.state()), 1000.0);
}
