//! "Segments" section of the settings panel: the segment list with colour,
//! visibility, opacity, volume and name, plus label-map import/export.
//! Segments are created with the segmentation tools of the toolbar (or
//! imported); there is no empty "new segment", which nothing could fill.

use std::collections::HashMap;

use egui::{RichText, Slider};
use egui_phosphor::light as icon;
use ferrum_app::{SegmentSummary, Viewer};
use ferrum_domain::{Author, Provenance, ReviewStatus};

use super::theme::{DANGER, SURFACE, TEXT_DIM, WARN};
use super::widgets::{segmented, tool_button};

/// UI-only state of the section.
#[derive(Debug, Clone, Default)]
pub struct SegmentsPanelState {
    /// Names being edited (kept while the field has focus).
    name_edits: HashMap<u8, String>,
    /// Set when the user asks to import a label map; the application shows
    /// the file dialog and resets the flag.
    pub import_labels: bool,
    /// Set when the user asks to export the label map.
    pub export_labels: bool,
    /// The segment whose metrics card is open.
    metrics_for: Option<u8>,
    /// The segment whose history card is open (Stage 33).
    history_for: Option<u8>,
}

/// What the user did on one row.
enum RowAction {
    None,
    Rename(String),
    Color([u8; 3]),
    Visible(bool),
    Opacity(f32),
    Review(ReviewStatus),
    Metrics,
    History,
    Delete,
}

/// Draws the section body.
/// Review decisions are recorded in the name of `reviewer` (and, with a
/// workspace open, saved and logged there).
pub fn show(ui: &mut egui::Ui, viewer: &mut Viewer, state: &mut SegmentsPanelState, reviewer: Option<&str>) {
    let rows = viewer.segment_summaries();
    ui.horizontal_wrapped(|ui| {
        if ui.button(format!("{} Import", icon::UPLOAD_SIMPLE)).clicked() {
            state.import_labels = true;
        }
        if ui.add_enabled(!rows.is_empty(), egui::Button::new(format!("{} Export", icon::DOWNLOAD_SIMPLE))).clicked() {
            state.export_labels = true;
        }
        if ui
            .add_enabled(
                viewer.can_undo_segmentation(),
                egui::Button::new(format!("{} Undo edit", icon::ARROW_U_UP_LEFT)),
            )
            .clicked()
        {
            viewer.undo_segmentation();
        }
    });
    if rows.is_empty() {
        let text = if viewer.can_segment().is_ok() {
            "No segments yet. Choose Region or an AI tool in the toolbar and click on a slice, or import a label \
             map (NIfTI)."
        } else {
            "No segments yet. Create them in the 2D or MPR view, or import a label map (NIfTI)."
        };
        ui.label(RichText::new(text).size(12.0).color(TEXT_DIM));
        return;
    }
    let mut show = viewer.segmentation().show;
    if ui.checkbox(&mut show, "Show segments").changed() {
        viewer.set_segments_shown(show);
    }
    display_controls(ui, viewer);
    for row in rows {
        let label = row.segment.label;
        let result = match segment_row(ui, &row, state) {
            RowAction::None => Ok(()),
            RowAction::Rename(name) => {
                viewer.rename_segment(label, &name);
                Ok(())
            }
            RowAction::Color(c) => viewer.set_segment_color(label, c),
            RowAction::Visible(v) => viewer.set_segment_visible(label, v),
            RowAction::Opacity(o) => viewer.set_segment_opacity(label, o),
            RowAction::Review(status) => {
                if let Err(e) = viewer.decide(ferrum_domain::ReviewItem::Segment(label), status, reviewer) {
                    viewer.status.errors.push(e);
                }
                Ok(())
            }
            RowAction::Metrics => {
                toggle_metrics(viewer, state, label);
                Ok(())
            }
            RowAction::History => {
                state.history_for = if state.history_for == Some(label) { None } else { Some(label) };
                Ok(())
            }
            RowAction::Delete => {
                state.name_edits.remove(&label);
                if state.metrics_for == Some(label) {
                    state.metrics_for = None;
                }
                if state.history_for == Some(label) {
                    state.history_for = None;
                }
                viewer.remove_segment(label)
            }
        };
        if let Err(e) = result {
            viewer.status.errors.push(e.to_string());
        }
        if state.metrics_for == Some(label) {
            super::metrics_card::card(ui, viewer, label, &row.segment.name, row.segment.provenance.status);
        }
        if state.history_for == Some(label) {
            super::history_card::card(
                ui,
                viewer,
                ferrum_domain::lineage::ItemKind::Segment,
                u64::from(label),
                &row.segment.name,
            );
        }
    }
    if state.metrics_for.is_none() {
        ui.label(
            RichText::new("Press the ruler on a segment to measure it: size and HU statistics.")
                .size(12.0)
                .color(TEXT_DIM),
        );
    }
}

/// Opens or closes the metrics card of segment `label`; opening measures.
fn toggle_metrics(viewer: &mut Viewer, state: &mut SegmentsPanelState, label: u8) {
    if state.metrics_for == Some(label) {
        state.metrics_for = None;
        return;
    }
    state.metrics_for = Some(label);
    super::metrics_card::measure(viewer, label);
}

fn segment_row(ui: &mut egui::Ui, row: &SegmentSummary, state: &mut SegmentsPanelState) -> RowAction {
    let mut action = RowAction::None;
    let s = &row.segment;
    let frame = egui::Frame::new().fill(SURFACE).corner_radius(8).inner_margin(egui::Margin::symmetric(8, 6));
    let inner_width = (ui.available_width() - 16.0).max(140.0);
    frame.show(ui, |ui| {
        ui.set_width(inner_width);
        ui.horizontal(|ui| {
            let mut color = s.color;
            let swatch = ui.color_edit_button_srgb(&mut color);
            swatch.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::ColorButton, true, format!("Colour of {}", s.name))
            });
            if swatch.changed() {
                action = RowAction::Color(color);
            }
            let buf = state.name_edits.entry(s.label).or_insert_with(|| s.name.clone());
            let used = ui.min_rect().width() + 4.0 * super::widgets::TOOL + 5.0 * ui.spacing().item_spacing.x;
            let edit = ui.add(egui::TextEdit::singleline(buf).desired_width((inner_width - used).max(60.0)));
            edit.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, "Segment name"));
            if edit.changed() && !buf.trim().is_empty() {
                action = RowAction::Rename(buf.clone());
            }
            if !edit.has_focus() && !edit.changed() {
                state.name_edits.remove(&s.label);
            }
            let (eye, verb) = if s.visible { (icon::EYE, "Hide") } else { (icon::EYE_SLASH, "Show") };
            if tool_button(ui, eye, &format!("{verb} {}", s.name), false).clicked() {
                action = RowAction::Visible(!s.visible);
            }
            let open = state.metrics_for == Some(s.label);
            if tool_button(ui, icon::RULER, &format!("Measure {}", s.name), open).clicked() {
                action = RowAction::Metrics;
            }
            let hist_open = state.history_for == Some(s.label);
            if tool_button(ui, icon::CLOCK_COUNTER_CLOCKWISE, &format!("History of {}", s.name), hist_open).clicked() {
                action = RowAction::History;
            }
            if tool_button(ui, icon::TRASH, &format!("Delete {}", s.name), false).clicked() {
                action = RowAction::Delete;
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{:.2} ml · {} vox", row.volume_ml, row.voxels)).size(12.0).color(TEXT_DIM));
            ui.scope(|ui| {
                ui.spacing_mut().slider_width = (inner_width - 170.0).max(50.0);
                let mut opacity = s.opacity;
                let slider = ui.add(Slider::new(&mut opacity, 0.0..=1.0).show_value(false));
                slider.widget_info(|| {
                    egui::WidgetInfo::slider(true, f64::from(opacity), format!("Opacity of {}", s.name))
                });
                if slider.changed() {
                    action = RowAction::Opacity(opacity);
                }
            });
        });
        if let Some(review) = provenance_line(ui, &s.provenance, &s.name) {
            action = RowAction::Review(review);
        }
    });
    action
}

/// Who proposed an item and its review state, with Confirm / Reject for
/// proposals. Nothing is shown for items drawn and confirmed by a person.
/// Returns the decision the user took.
pub fn provenance_line(ui: &mut egui::Ui, p: &Provenance, name: &str) -> Option<ReviewStatus> {
    if p.author == Author::Human && p.status == ReviewStatus::Confirmed {
        return None;
    }
    let mut decision = None;
    ui.horizontal_wrapped(|ui| {
        let (text, color) = match p.status {
            ReviewStatus::Proposed => (format!("{} Proposed by {}", icon::HOURGLASS_MEDIUM, p.author.describe()), WARN),
            ReviewStatus::Confirmed => {
                (format!("{} Confirmed · {}", icon::CHECK_CIRCLE, p.author.describe()), TEXT_DIM)
            }
            ReviewStatus::Rejected => (format!("{} Rejected · {}", icon::X_CIRCLE, p.author.describe()), DANGER),
        };
        let mut hover = String::new();
        if let Some(t) = p.created {
            hover.push_str(&format!("Created {t}"));
        }
        if let (Some(t), by) = (p.reviewed, &p.reviewed_by) {
            hover.push_str(&format!("\nReviewed {t}{}", by.as_deref().map(|b| format!(" by {b}")).unwrap_or_default()));
        }
        if matches!(p.author, Author::Engine { research_only: true, .. }) {
            hover.push_str("\nResearch use only");
        }
        let label = ui.label(RichText::new(text).size(12.0).color(color));
        if !hover.is_empty() {
            label.on_hover_text(hover.trim_start());
        }
        if p.status == ReviewStatus::Proposed {
            if ui.small_button("Confirm").on_hover_text(format!("Confirm {name}")).clicked() {
                decision = Some(ReviewStatus::Confirmed);
            }
            if ui.small_button("Reject").on_hover_text(format!("Reject {name}")).clicked() {
                decision = Some(ReviewStatus::Rejected);
            }
        } else if ui.small_button("Reopen").on_hover_text(format!("Mark {name} as proposed again")).clicked() {
            decision = Some(ReviewStatus::Proposed);
        }
    });
    decision
}

/// How segments are drawn on slices: outline, fill or both, and the fill
/// opacity (applied on top of each segment's own opacity).
fn display_controls(ui: &mut egui::Ui, viewer: &mut Viewer) {
    use ferrum_domain::SegmentStyle;
    let state = viewer.segmentation();
    let (style, mut opacity) = (state.style, state.fill_opacity);
    ui.horizontal(|ui| {
        ui.label(RichText::new("On slices").size(12.0).color(TEXT_DIM));
        let labels = SegmentStyle::ALL.map(SegmentStyle::label);
        let current = SegmentStyle::ALL.iter().position(|s| *s == style);
        if let Some(i) = segmented(ui, &labels, current) {
            viewer.set_segment_style(SegmentStyle::ALL[i]);
        }
    });
    let slider = Slider::new(&mut opacity, 0.0..=1.0)
        .custom_formatter(|v, _| format!("{:.0} %", v * 100.0))
        .text("Fill opacity");
    if ui.add_enabled(style.fills(), slider).on_hover_text("Multiplies each segment's opacity on slices").changed() {
        viewer.set_segment_fill_opacity(opacity);
    }
}
