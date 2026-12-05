//! `export report`: a human-readable physician report of the metrics table
//! (Stage 39, criterion 39.2-a) — a de-identified header, the table from
//! `metrics table`, a per-segment narrative built from facts only, a key
//! image (a CPU-rendered axial slice at the segment's largest slice), the
//! review status of every item and a disclaimer. Written into
//! `export/report/` with SHA-256 of every file, as JSON (structured facts),
//! Markdown and self-contained HTML (inline CSS and images, no external
//! resources). The narrative carries no diagnosis, category, stage or
//! treatment wording: clinical interpretation is a separate harness skill
//! (Stage 39.3, variant A) outside FERRUM.
//!
//! The [`Exporter`] trait formalises the report-writer notion minimally, in
//! `ferrum-agent` (consistent with the layering: no new dependency, no I/O
//! port added to `ferrum-domain` here).

use std::path::Path;

use base64::Engine as _;
use ferrum_domain::{SegmentStyle, SliceAxis, Timestamp};
use serde_json::{json, Map, Value};

use super::export::{file_entry, DISCLAIMER, EXPORT_DIR};
use super::masks::{region, segment_label, solid_json, surface_distance};
use super::table::{build, column_header};
use super::view::{mask_plan, render_pixels, window, Layout, SegmentOverlay, MASK_FILL};
use super::Ctx;
use crate::config::AgentConfig;
use crate::envelope::{AgentError, Output};
use crate::params::Params;
use crate::study::{generator, Study};

/// Folder of the report inside `export/`.
const REPORT_DIR: &str = "report";
/// Largest side of a key image in pixels (capped by the operator too).
const KEY_IMAGE_PX: u32 = 512;
/// Default report title.
const DEFAULT_TITLE: &str = "FERRUM metrics report";
/// Research-use clause appended to the disclaimer.
const RESEARCH: &str = " Outputs of engines or items flagged research_only are for research use only.";
/// Formats of `export report`.
const FORMATS: [&str; 3] = ["html", "md", "json"];

/// The disclaimer written into every report: not a medical device, proposals
/// until a qualified person confirms, research use only where flagged.
fn disclaimer() -> String {
    format!("{DISCLAIMER}{RESEARCH}")
}

/// The requested formats (default `["html", "json"]`); unknown ones refused.
fn report_formats(p: &Params) -> Result<Vec<String>, AgentError> {
    let Some(list) = p.list("formats")?.filter(|l| !l.is_empty()) else {
        return Ok(vec!["html".to_owned(), "json".to_owned()]);
    };
    let mut out: Vec<String> = Vec::new();
    for v in list {
        let f = v
            .as_str()
            .filter(|f| FORMATS.contains(f))
            .ok_or_else(|| AgentError::bad_request(format!("formats: one of {FORMATS:?}")))?;
        if !out.iter().any(|x| x == f) {
            out.push(f.to_owned());
        }
    }
    Ok(out)
}

/// The report title (default [`DEFAULT_TITLE`], at most 4096 characters).
fn title_param(p: &Params) -> Result<String, AgentError> {
    let title = p.str("title")?.filter(|t| !t.trim().is_empty()).unwrap_or(DEFAULT_TITLE).trim().to_owned();
    if title.chars().count() > 4096 {
        return Err(AgentError::bad_request("title must be at most 4096 characters"));
    }
    Ok(title)
}

/// The optional `to` label (the lung/pleura segment), which must name a segment.
fn optional_to(study: &Study, p: &Params) -> Result<Option<u8>, AgentError> {
    if p.get("to").is_some() {
        Ok(Some(segment_label(study, p, "to")?))
    } else {
        Ok(None)
    }
}

/// Round to `digits` decimals (presentation only; the numbers come from voxels).
fn round(x: f64, digits: i32) -> f64 {
    let f = 10f64.powi(digits);
    (x * f).round() / f
}

/// The modality as a DICOM code, never a crafted free-text value: the header
/// must not carry identifiers smuggled into the Modality tag (S1). A value
/// that is not a code becomes empty rather than being echoed verbatim.
fn safe_modality(raw: &str) -> String {
    ferrum_domain::parse_modality(raw).unwrap_or_default()
}

/// The de-identified study header: geometry and units only — no patient name,
/// id, birth date, accession, UID, date or description.
fn study_header(study: &Study) -> Value {
    let v = &study.volume;
    let (d, s) = (v.dims(), v.spacing());
    let slices: Map<String, Value> =
        SliceAxis::ALL.iter().map(|a| (a.label().to_lowercase(), json!(a.slice_count(v)))).collect();
    json!({
        "modality": safe_modality(&study.metadata.modality),
        "dims": [d.x, d.y, d.z],
        "spacing_mm": [s.x, s.y, s.z],
        "value_unit": study.value_unit(),
        "slice_counts": slices,
        "frame": "LPS: +x left, +y posterior, +z superior",
    })
}

/// The distance from a segment to the pleura/lung surface (a measurement).
fn pleura_json(study: &Study, label: u8, to: u8) -> Result<Value, AgentError> {
    let (near, inside) = surface_distance(study, label, to)?;
    let uncertainty = round(f64::from(study.volume.spacing().max_element()), 3);
    Ok(json!({ "to_segment": to, "mm": round(near.mm, 2), "inside": inside, "uncertainty_mm": uncertainty }))
}

/// The number of a feature, if it has one.
fn num(row: &Value, id: &str) -> Option<f64> {
    row["features"][id]["value"].as_f64()
}

/// The per-segment narrative: facts only (size, density, shape, location,
/// optional solid share and pleura distance, review status, warnings). No
/// diagnosis, likelihood, category, stage or treatment wording.
fn narrative(row: &Value, unit: &str, solid: Option<&Value>, pleura: Option<&Value>) -> String {
    let label = row["segment"].as_u64().unwrap_or(0);
    let name = row["name"].as_str().unwrap_or("");
    let mut s = format!("Segment {label} ({name}):");
    match (num(row, "size.long_axis_mm"), num(row, "size.short_axis_mm")) {
        (Some(l), Some(sh)) => {
            s += &format!(" long axis {:.1} mm, short axis {:.1} mm, mean diameter {:.1} mm;", l, sh, (l + sh) / 2.0);
        }
        _ => s += " no measurable axial axes;",
    }
    if let Some(v) = num(row, "size.volume_ml") {
        s += &format!(" volume {:.3} mL;", v);
    }
    if let Some(m) = num(row, "intensity.mean") {
        if unit.is_empty() {
            s += &format!(" mean value {:.1};", m);
        } else {
            s += &format!(" mean density {:.1} {unit};", m);
        }
    }
    if let (Some(sp), Some(so)) = (num(row, "shape.sphericity"), num(row, "shape.solidity")) {
        s += &format!(" sphericity {:.3}, solidity {:.3};", sp, so);
    }
    if let (Some(x), Some(y), Some(z)) =
        (num(row, "size.centroid_x_mm"), num(row, "size.centroid_y_mm"), num(row, "size.centroid_z_mm"))
    {
        s += &format!(" centroid ({:.1}, {:.1}, {:.1}) mm LPS;", x, y, z);
    }
    if let Some(sl) = num(row, "size.largest_slice_axial") {
        s += &format!(" largest axial slice {:.0};", sl);
    }
    if let Some(sol) = solid {
        let share = sol["share"].as_f64().unwrap_or(0.0) * 100.0;
        let t = sol["min_value"].as_f64().unwrap_or(0.0);
        let thr = if unit.is_empty() { format!("{t:.0}") } else { format!("{t:.0} {unit}") };
        s += &format!(" solid share {:.0} % (values >= {thr});", share);
    }
    if let Some(pl) = pleura {
        let to = pl["to_segment"].as_u64().unwrap_or(0);
        s += &format!(" distance to segment {to} surface {:.1} mm;", pl["mm"].as_f64().unwrap_or(0.0));
    }
    s += &format!(" review status: {}.", row["provenance"]["status"].as_str().unwrap_or("proposed"));
    if let Some(w) = row["warnings"].as_array().filter(|w| !w.is_empty()) {
        let texts: Vec<&str> = w.iter().filter_map(Value::as_str).collect();
        s += &format!(" Warnings: {}.", texts.join("; "));
    }
    s
}

/// A key image: a CPU-rendered axial slice at a segment's largest slice.
struct KeyImage {
    label: u8,
    file: String,
    slice_number: u32,
    width: u32,
    height: u32,
    sha256: String,
    bytes: u64,
    base64: String,
    /// Clean Pixel Data: a mask was applied to the rendered pixels.
    masked: bool,
    /// Where the mask came from (`burned_in`, `regions` or `none`).
    mask_source: &'static str,
}

impl KeyImage {
    /// The reference written into the report (no inline base64 in the facts).
    fn json(&self) -> Value {
        json!({
            "file": self.file, "slice_number": self.slice_number,
            "width": self.width, "height": self.height, "sha256": self.sha256, "bytes": self.bytes,
            "mask": { "applied": self.masked, "source": self.mask_source, "fill": MASK_FILL },
        })
    }
}

/// The PNG bytes of an RGB render.
fn png_bytes(width: u32, height: u32, rgb: &[u8]) -> Result<Vec<u8>, AgentError> {
    let img =
        image::RgbImage::from_raw(width, height, rgb.to_vec()).ok_or_else(|| AgentError::internal("image size"))?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).map_err(|e| AgentError::internal(e.to_string()))?;
    Ok(out.into_inner())
}

/// Renders and writes `key-<label>.png` at the segment's largest axial slice
/// (the same CPU path as `view slice`), with the visible segments outlined.
/// Clean Pixel Data (B1): a flagged source (`BurnedInAnnotation`) is masked
/// before drawing — the conservative whole-volume mask the view path uses —
/// so burned-in identifiers never leave FERRUM in a key image. `None` when the
/// slice is unknown or out of range.
fn render_key_image(
    study: &Study,
    config: &AgentConfig,
    row: &Value,
    label: u8,
    dir: &Path,
) -> Result<Option<KeyImage>, AgentError> {
    let Some(sl) = num(row, "size.largest_slice_axial") else { return Ok(None) };
    let index = (sl as u32).saturating_sub(1);
    if index >= SliceAxis::Axial.slice_count(&study.volume) {
        return Ok(None);
    }
    let size = config.max_render_px.min(KEY_IMAGE_PX);
    let layout = Layout::new(&study.volume, SliceAxis::Axial, index, size);
    let w = window(study, &Params::new(&json!({}))?)?;
    let overlay = SegmentOverlay { style: SegmentStyle::Outline, opacity: None };
    // the same mask the view path resolves for a flagged source (Clean Pixel Data)
    let mask = mask_plan(study, &Params::new(&json!({ "masked": true }))?)?;
    let masked = (!mask.boxes.is_empty()).then(|| study.volume.masked_copy(&mask.boxes, MASK_FILL));
    let volume = masked.as_ref().unwrap_or_else(|| study.volume.as_ref());
    let rgb = render_pixels(study, volume, &layout, w, Some(overlay));
    let png = png_bytes(layout.width, layout.height, &rgb)?;
    let file = format!("key-{label}.png");
    let path = dir.join(&file);
    std::fs::write(&path, &png).map_err(|e| AgentError::internal(format!("{}: {e}", path.display())))?;
    let (sha256, bytes) = ferrum_io::sha256_file(&path)?;
    Ok(Some(KeyImage {
        label,
        file,
        slice_number: index + 1,
        width: layout.width,
        height: layout.height,
        sha256,
        bytes,
        base64: base64::engine::general_purpose::STANDARD.encode(&png),
        masked: !mask.boxes.is_empty(),
        mask_source: mask.source,
    }))
}

/// Augments every table row with its narrative, optional solid share and
/// pleura distance, and key image; returns the rows and the images written.
fn augment_rows(
    study: &Study,
    config: &AgentConfig,
    table: &Value,
    solid_min: Option<f64>,
    to: Option<u8>,
    dir: &Path,
) -> Result<(Vec<Value>, Vec<KeyImage>), AgentError> {
    let unit = study.value_unit();
    let mut rows = Vec::new();
    let mut images = Vec::new();
    for row in table["rows"].as_array().cloned().unwrap_or_default() {
        let label = u8::try_from(row["segment"].as_u64().unwrap_or(0)).unwrap_or(0);
        let r = region(&study.segments, label);
        let solid = match (solid_min, &r) {
            (Some(t), Some(r)) => Some(solid_json(study, r, t)),
            _ => None,
        };
        let pleura = match to {
            Some(b) if b != label && r.is_some() => Some(pleura_json(study, label, b)?),
            _ => None,
        };
        let text = narrative(&row, unit, solid.as_ref(), pleura.as_ref());
        let key = render_key_image(study, config, &row, label, dir)?;
        let mut augmented = row;
        augmented["narrative"] = json!(text);
        if let Some(s) = solid {
            augmented["solid"] = s;
        }
        if let Some(pl) = pleura {
            augmented["pleura"] = pl;
        }
        if let Some(k) = key {
            augmented["key_image"] = k.json();
            images.push(k);
        }
        rows.push(augmented);
    }
    Ok((rows, images))
}

/// Escapes text for HTML (the report is self-contained; names are caller data).
fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Escapes a Markdown table cell: neutralized text (S2) with pipes escaped.
fn md_cell(s: &str) -> String {
    md_text(s).replace('|', "\\|")
}

/// Neutralizes text for Markdown (table cells, title, headings, narrative):
/// control characters become spaces and HTML-significant characters are
/// escaped, so a caller-supplied name or title cannot inject markup or break
/// the document (S2). The same trust model as the bundle: caller text is
/// echoed, neutralized; the no-diagnosis guarantee covers FERRUM-authored text.
fn md_text(s: &str) -> String {
    let cleaned: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    cleaned.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The study header as a Markdown bullet list.
fn md_study(doc: &Value) -> String {
    let s = &doc["study"];
    let arr = |v: &Value| v.as_array().map(|a| a.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" × "));
    let mut out = String::new();
    out += &format!("- Modality: {}\n", s["modality"].as_str().unwrap_or(""));
    out += &format!("- Dimensions: {} voxels\n", arr(&s["dims"]).unwrap_or_default());
    out += &format!("- Spacing: {} mm\n", arr(&s["spacing_mm"]).unwrap_or_default());
    out += &format!("- Value unit: {}\n", s["value_unit"].as_str().unwrap_or(""));
    out += &format!("- Frame: {}\n", s["frame"].as_str().unwrap_or(""));
    out
}

/// The metrics table as Markdown (units in the header, one row per segment).
fn md_table(doc: &Value) -> String {
    let rows = doc["rows"].as_array().cloned().unwrap_or_default();
    let cols = doc["columns"].as_array().cloned().unwrap_or_default();
    let mut header = vec!["Segment".to_owned(), "Name".to_owned(), "Status".to_owned()];
    for id in &cols {
        header.push(column_header(id.as_str().unwrap_or(""), &rows));
    }
    let mut out = format!("| {} |\n", header.iter().map(|h| md_cell(h)).collect::<Vec<_>>().join(" | "));
    out += &format!("|{}\n", header.iter().map(|_| "---").collect::<Vec<_>>().join("|"));
    for r in &rows {
        let mut cells = vec![
            r["segment"].to_string(),
            md_cell(r["name"].as_str().unwrap_or("")),
            md_cell(r["provenance"]["status"].as_str().unwrap_or("")),
        ];
        for id in &cols {
            let v = &r["features"][id.as_str().unwrap_or("")]["value"];
            cells.push(if v.is_null() { "—".to_owned() } else { v.to_string() });
        }
        out += &format!("| {} |\n", cells.join(" | "));
    }
    out
}

/// The full Markdown report.
fn markdown(doc: &Value, images: &[KeyImage]) -> String {
    let mut out = format!(
        "# {}\n\n> {}\n\n",
        md_text(doc["title"].as_str().unwrap_or("")),
        md_text(doc["disclaimer"].as_str().unwrap_or("")),
    );
    out += "## Study\n\n";
    out += &md_study(doc);
    out += "\n## Metrics table\n\n";
    out += &md_table(doc);
    out += "\n## Segment descriptions\n\n";
    for r in doc["rows"].as_array().cloned().unwrap_or_default() {
        let label = r["segment"].as_u64().unwrap_or(0);
        out += &format!("### Segment {label} — {}\n\n", md_text(r["name"].as_str().unwrap_or("")));
        out += &format!("{}\n\n", md_text(r["narrative"].as_str().unwrap_or("")));
        if let Some(k) = images.iter().find(|k| u64::from(k.label) == label) {
            out += &format!("![axial slice {} of segment {label}]({})\n\n", k.slice_number, k.file);
        }
    }
    out += &format!("---\n\n{}\n", md_text(doc["disclaimer"].as_str().unwrap_or("")));
    out
}

/// The study header as an HTML bullet list.
fn html_study(doc: &Value) -> String {
    let s = &doc["study"];
    let arr = |v: &Value| {
        v.as_array().map(|a| a.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" × ")).unwrap_or_default()
    };
    format!(
        "<ul><li>Modality: {}</li><li>Dimensions: {} voxels</li><li>Spacing: {} mm</li>\
         <li>Value unit: {}</li><li>Frame: {}</li></ul>\n",
        html_escape(s["modality"].as_str().unwrap_or("")),
        html_escape(&arr(&s["dims"])),
        html_escape(&arr(&s["spacing_mm"])),
        html_escape(s["value_unit"].as_str().unwrap_or("")),
        html_escape(s["frame"].as_str().unwrap_or("")),
    )
}

/// The metrics table as HTML (units in the header, one row per segment).
fn html_table(doc: &Value) -> String {
    let rows = doc["rows"].as_array().cloned().unwrap_or_default();
    let cols = doc["columns"].as_array().cloned().unwrap_or_default();
    let mut header = vec!["Segment".to_owned(), "Name".to_owned(), "Status".to_owned()];
    for id in &cols {
        header.push(column_header(id.as_str().unwrap_or(""), &rows));
    }
    let mut out = String::from("<table><thead><tr>");
    for h in &header {
        out += &format!("<th>{}</th>", html_escape(h));
    }
    out += "</tr></thead><tbody>\n";
    for r in &rows {
        out += "<tr>";
        out += &format!(
            "<td>{}</td><td>{}</td><td>{}</td>",
            r["segment"],
            html_escape(r["name"].as_str().unwrap_or("")),
            html_escape(r["provenance"]["status"].as_str().unwrap_or("")),
        );
        for id in &cols {
            let v = &r["features"][id.as_str().unwrap_or("")]["value"];
            let cell = if v.is_null() { "—".to_owned() } else { v.to_string() };
            out += &format!("<td>{}</td>", html_escape(&cell));
        }
        out += "</tr>\n";
    }
    out += "</tbody></table>\n";
    out
}

/// The full self-contained HTML report (inline CSS, base64 key images).
fn html(doc: &Value, images: &[KeyImage]) -> String {
    let title = html_escape(doc["title"].as_str().unwrap_or("Report"));
    let disc = html_escape(doc["disclaimer"].as_str().unwrap_or(""));
    let css = "body{font-family:system-ui,sans-serif;margin:2rem;color:#111;line-height:1.5}\
               h1{font-size:1.5rem}h2{font-size:1.2rem;margin-top:1.5rem}h3{font-size:1rem}\
               table{border-collapse:collapse;font-size:.8rem;margin:.5rem 0}\
               th,td{border:1px solid #ccc;padding:2px 6px;text-align:right}\
               th:nth-child(-n+3),td:nth-child(-n+3){text-align:left}\
               .disclaimer{background:#f6f6f6;border-left:3px solid #999;padding:.5rem .75rem;font-size:.85rem}\
               img{max-width:100%;height:auto;border:1px solid #ccc;margin:.5rem 0}";
    let mut body = format!("<h1>{title}</h1>\n<p class=\"disclaimer\">{disc}</p>\n");
    body += "<h2>Study</h2>\n";
    body += &html_study(doc);
    body += "<h2>Metrics table</h2>\n";
    body += &html_table(doc);
    body += "<h2>Segment descriptions</h2>\n";
    for r in doc["rows"].as_array().cloned().unwrap_or_default() {
        let label = r["segment"].as_u64().unwrap_or(0);
        body += &format!(
            "<h3>Segment {label} — {}</h3>\n<p>{}</p>\n",
            html_escape(r["name"].as_str().unwrap_or("")),
            html_escape(r["narrative"].as_str().unwrap_or("")),
        );
        if let Some(k) = images.iter().find(|k| u64::from(k.label) == label) {
            body += &format!(
                "<img alt=\"axial slice {} of segment {label}\" src=\"data:image/png;base64,{}\">\n",
                k.slice_number, k.base64,
            );
        }
    }
    body += &format!("<p class=\"disclaimer\">{disc}</p>\n");
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{title}</title><style>{css}</style></head><body>\n{body}</body></html>\n"
    )
}

/// A report writer: one output format of the facts document. This formalises
/// the `Exporter` notion minimally (Stage 39.2-a) without a new dependency or
/// a `ferrum-domain` I/O port; the full port is a later step.
trait Exporter {
    /// File extension of the format.
    fn extension(&self) -> &'static str;
    /// Renders the facts document (and key images) to the file's text.
    fn render(&self, doc: &Value, images: &[KeyImage]) -> Result<String, AgentError>;
}

/// Structured facts as pretty JSON.
struct JsonExporter;
/// Human-readable Markdown.
struct MarkdownExporter;
/// Self-contained HTML (inline CSS and base64 images).
struct HtmlExporter;

impl Exporter for JsonExporter {
    fn extension(&self) -> &'static str {
        "json"
    }
    fn render(&self, doc: &Value, _images: &[KeyImage]) -> Result<String, AgentError> {
        serde_json::to_string_pretty(doc).map_err(|e| AgentError::internal(e.to_string()))
    }
}

impl Exporter for MarkdownExporter {
    fn extension(&self) -> &'static str {
        "md"
    }
    fn render(&self, doc: &Value, images: &[KeyImage]) -> Result<String, AgentError> {
        Ok(markdown(doc, images))
    }
}

impl Exporter for HtmlExporter {
    fn extension(&self) -> &'static str {
        "html"
    }
    fn render(&self, doc: &Value, images: &[KeyImage]) -> Result<String, AgentError> {
        Ok(html(doc, images))
    }
}

/// The writer of a format name (validated by [`report_formats`]).
fn exporter(format: &str) -> Box<dyn Exporter> {
    match format {
        "md" => Box::new(MarkdownExporter),
        "html" => Box::new(HtmlExporter),
        _ => Box::new(JsonExporter),
    }
}

/// Re-creates `export/report/` (a stale report is replaced, as `export bundle`
/// replaces `export/`); the rest of `export/` is left untouched.
fn reset_dir(dir: &Path) -> Result<(), AgentError> {
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| AgentError::internal(e.to_string()))?;
    }
    std::fs::create_dir_all(dir).map_err(|e| AgentError::internal(e.to_string()))
}

/// `export report`: the metrics table and a facts-only narrative with key
/// images, written into `export/report/` (JSON, Markdown, self-contained HTML)
/// with SHA-256 of every file. CLI and MCP give identical JSON.
pub fn report(ctx: &mut Ctx, p: &Params) -> Result<Output, AgentError> {
    let config = ctx.config;
    let formats = report_formats(p)?;
    let title = title_param(p)?;
    let solid_min = p.f64("solid_min")?;
    let (table, table_warnings) = build(ctx, p)?;
    let study = ctx.study(p)?;
    let to = optional_to(study, p)?;
    let dir = study.workspace.path(EXPORT_DIR).join(REPORT_DIR);
    reset_dir(&dir)?;
    let (rows, images) = augment_rows(study, config, &table, solid_min, to, &dir)?;
    let unconfirmed = rows.iter().filter(|r| r["provenance"]["status"] != "confirmed").count();
    let doc = json!({
        "format": "ferrum-metrics-report",
        "version": 1,
        "generator": generator(),
        "created": Timestamp::now().to_rfc3339(),
        "title": title,
        "disclaimer": disclaimer(),
        "study": study_header(study),
        "profile": table["profile"],
        "params": table["params"],
        "unit": table["unit"],
        "columns": table["columns"],
        "rows": rows,
        "unconfirmed_items": unconfirmed,
    });
    let mut files = Vec::new();
    for format in &formats {
        let writer = exporter(format);
        let text = writer.render(&doc, &images)?;
        let path = dir.join(format!("report.{}", writer.extension()));
        std::fs::write(&path, text).map_err(|e| AgentError::internal(format!("{}: {e}", path.display())))?;
        files.push(file_entry(&path)?);
    }
    for k in &images {
        files.push(file_entry(&dir.join(&k.file))?);
    }
    let mut out = Output::new(json!({
        "directory": dir.to_string_lossy(),
        "formats": formats,
        "files": files,
        "segments": rows.len(),
        "unconfirmed_items": unconfirmed,
    }));
    if unconfirmed > 0 {
        out = out.warn(format!("{unconfirmed} item(s) are unconfirmed proposals; the report marks them as such"));
    }
    for w in table_warnings {
        out = out.warn(w);
    }
    if images.iter().any(|k| k.masked) {
        out = out.warn(
            "key images mask burned-in regions (Clean Pixel Data): a source is flagged BurnedInAnnotation, \
             so the affected pixels are replaced by a solid fill before drawing",
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers S1 — a crafted Modality tag never reaches the report header
    #[test]
    fn the_header_modality_is_a_code_never_crafted_text() {
        assert_eq!(safe_modality("CT"), "CT");
        assert_eq!(safe_modality("ct"), "CT");
        assert_eq!(safe_modality("DOE^JANE"), "", "a name smuggled into Modality is dropped");
        assert_eq!(safe_modality("MRN-4711"), "", "an id is not a modality code");
        assert_eq!(safe_modality(""), "");
    }

    // covers S2 — caller text is neutralized for Markdown prose
    #[test]
    fn markdown_text_neutralizes_control_chars_and_html() {
        let safe = md_text("Bad\nName <script>alert(1)</script>");
        assert!(!safe.contains("<script>"), "HTML is escaped: {safe}");
        assert!(safe.contains("&lt;script&gt;"), "{safe}");
        assert!(!safe.contains('\n'), "control chars become spaces: {safe}");
    }
}
