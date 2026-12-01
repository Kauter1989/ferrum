//! History card: the content lineage of one segment or annotation (Stage 33,
//! T3). Shows the recorded revisions newest first — event, revision, time and
//! the snapshot's name/status — with the review-revision hash that links the
//! audit decision. Read-only: the lineage is never edited here.

use egui::RichText;
use ferrum_app::Viewer;
use ferrum_domain::lineage::{ItemKind, LineageState};

use super::theme::{ACCENT, TEXT_DIM};

/// Draws the history of item `id` of kind `item` (named `name`) below its row.
pub fn card(ui: &mut egui::Ui, viewer: &Viewer, item: ItemKind, id: u64, name: &str) {
    let entries: Vec<_> = viewer.lineage().into_iter().filter(|e| e.item == item && e.id == id).collect();
    ui.label(RichText::new(format!("History · {name}")).size(13.0).strong());
    if entries.is_empty() {
        ui.label(RichText::new("No recorded history yet.").size(12.0).color(TEXT_DIM));
        return;
    }
    for e in entries.iter().rev() {
        let detail = match &e.state {
            Some(LineageState::Annotation(a)) => format!("{} · {}", a.name, a.status.as_str()),
            Some(LineageState::Segment(s)) => format!("{} · {}", s.name, s.status.as_str()),
            None => "compaction marker".to_owned(),
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("rev {}", e.rev)).size(12.0).color(ACCENT));
            ui.label(RichText::new(e.event.as_str()).size(12.0).strong());
            ui.label(RichText::new(detail).size(12.0));
        });
        ui.label(
            RichText::new(format!("{} · hash {}", e.time.to_rfc3339(), short_hash(&e.hash))).size(11.0).color(TEXT_DIM),
        );
    }
}

/// The first 12 hex digits of a hash, for display.
fn short_hash(hash: &str) -> String {
    if hash.is_empty() {
        "—".to_owned()
    } else {
        hash.chars().take(12).collect()
    }
}
