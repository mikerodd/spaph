//! Sheet HTML rendering: leadsheet, structure, and images blocks.

use super::format::{beat_html, escape, time_fraction_html};
use super::parse::parse_line;
use super::{base64_encode, resolve_inside};
use serde_json::Value;
use std::path::Path;

pub(super) fn render_leadsheet(data: &Value, warnings: &mut Vec<String>) -> String {
    let Some(lines) = data.as_array() else {
        warnings.push("leadsheet block is not a list; skipped".to_string());
        return String::new();
    };
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        let parsed = parse_line(line);
        if parsed.measures.is_empty() {
            continue;
        }
        out.push_str("<div class=\"ls-line\">");
        if !parsed.label.is_empty() {
            out.push_str(&format!(
                "<div class=\"ls-label\">{}</div>",
                escape(&parsed.label)
            ));
        }
        out.push_str("<div class=\"ls-measures\">");
        for (i, measure) in parsed.measures.iter().enumerate() {
            // Barlines are left borders: each body opens with the barline
            // that precedes it (the start bar, or the previous measure's
            // end bar), so the time signature sits before that barline.
            // Only the last measure draws its end bar as a right border.
            let mut classes = String::from("ls-body");
            if i == 0 {
                classes.push_str(&format!(" {}", parsed.start_bar.start_css()));
            } else {
                classes.push_str(&format!(" {}", parsed.measures[i - 1].end_bar.left_css()));
            }
            if i + 1 == parsed.measures.len() {
                classes.push_str(&format!(" {}", measure.end_bar.css()));
            }
            // Beat columns are proportional: a measure grows with its beat
            // count and each beat gets an equal share, so beat index aligns
            // across the whole line.
            let grow = measure.beats.len().max(1);
            out.push_str(&format!(
                "<div class=\"ls-measure\" style=\"flex-grow:{grow}\">"
            ));
            // The time signature belongs on the LEFT of the barline
            // (`4/4 |:`), vertically centered against the measure: it sits
            // outside the bordered body, before it.
            if !measure.beat_label.is_empty() {
                out.push_str(&time_fraction_html(&measure.beat_label));
            }
            out.push_str(&format!(
                "<div class=\"{classes}\"><div class=\"ls-annot\">"
            ));
            if !measure.volta.is_empty() {
                out.push_str(&format!(
                    "<span class=\"ls-volta\">{}</span>",
                    escape(&measure.volta)
                ));
            }
            out.push_str("</div><div class=\"ls-beats\">");
            if measure.beats.is_empty() {
                out.push_str("<span class=\"ls-beat ls-empty\">&nbsp;</span>");
            } else {
                for beat in &measure.beats {
                    out.push_str(&beat_html(beat));
                }
            }
            out.push_str("</div>");
            // Bottom spacer mirroring the volta row's height, so the chord
            // row stays vertically centered inside the barlines.
            out.push_str("<div class=\"ls-annot ls-annot-bottom\" aria-hidden=\"true\"></div>");
            if i == 0 && parsed.start_bar.has_start_dots() {
                out.push_str("<span class=\"ls-dots ls-dots-start\" aria-hidden=\"true\"></span>");
            }
            if measure.end_bar.has_repeat_dots() {
                out.push_str("<span class=\"ls-dots\" aria-hidden=\"true\"></span>");
            }
            out.push_str("</div></div>");
            let _ = index;
        }
        out.push_str("</div></div>");
    }
    out
}

// ---- structure table -------------------------------------------------------

const ZONE_COLORS: [&str; 6] = [
    "#ff0000", "#00ff00", "#0000ff", "#ff00ff", "#ff9900", "#00ffff",
];

pub(super) fn render_structure(data: &Value) -> String {
    let headers: Vec<String> = data
        .get("headers")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(|h| h.as_str().unwrap_or("").to_string())
                .collect()
        })
        .unwrap_or_default();
    let rows = data
        .get("rows")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if headers.is_empty() || rows.is_empty() {
        return String::new();
    }
    let mut out = String::from("<table class=\"track-table\">");
    out.push_str("<tr>");
    for header in &headers {
        out.push_str(&format!("<th>{}</th>", escape(header)));
    }
    out.push_str("</tr>");
    for (row_idx, row) in rows.iter().enumerate() {
        let color = ZONE_COLORS[row_idx % ZONE_COLORS.len()];
        out.push_str("<tr>");
        let cells = row
            .get("cells")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        for cell in &cells {
            if cell.as_i64() == Some(1) {
                out.push_str(&format!("<td style=\"background:{color}\">&nbsp;</td>"));
            } else if cell.as_i64() == Some(0) {
                out.push_str("<td>&nbsp;</td>");
            } else {
                out.push_str(&format!(
                    "<td><span class=\"cell-text\">{}</span></td>",
                    escape(cell.to_string().trim_matches('"'))
                ));
            }
        }
        out.push_str("</tr>");
    }
    out.push_str("</table>");
    out
}

// ---- images ----------------------------------------------------------------

const IMAGE_MIME_TYPES: [(&str, &str); 6] = [
    (".gif", "image/gif"),
    (".jpeg", "image/jpeg"),
    (".jpg", "image/jpeg"),
    (".png", "image/png"),
    (".svg", "image/svg+xml"),
    (".webp", "image/webp"),
];

pub(super) fn render_images(data: &Value, sheet_path: &Path, warnings: &mut Vec<String>) -> String {
    let Some(images) = data.as_array() else {
        warnings.push("images block is not a list; skipped".to_string());
        return String::new();
    };
    let sheet_dir = sheet_path.parent().unwrap_or(Path::new("."));
    let mut parts: Vec<String> = Vec::new();
    for image in images {
        let (source, caption) = match image.as_object() {
            Some(obj) => (
                obj.get("source").and_then(|v| v.as_str()).unwrap_or(""),
                obj.get("caption")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string(),
            ),
            None => (image.as_str().unwrap_or(""), String::new()),
        };
        let source = source.trim();
        let ext = Path::new(source)
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()));
        let mime = ext.as_deref().and_then(|e| {
            IMAGE_MIME_TYPES
                .iter()
                .find(|(pat, _)| *pat == e)
                .map(|(_, m)| *m)
        });
        let resolved = if source.is_empty() || source.split(['/', '\\']).any(|part| part == "..") {
            None
        } else {
            resolve_inside(sheet_dir, source)
        };
        let (Some(mime), Some(path)) = (mime, resolved) else {
            warnings.push(format!("skipping image {source:?}"));
            continue;
        };
        let Ok(bytes) = std::fs::read(&path) else {
            warnings.push(format!("skipping image {source:?}: cannot read"));
            continue;
        };
        let alt = if caption.is_empty() {
            Path::new(source)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            caption.clone()
        };
        let caption_html = if caption.is_empty() {
            String::new()
        } else {
            format!(
                "<div class=\"track-image-caption\">{}</div>",
                escape(&caption)
            )
        };
        parts.push(format!(
            "<div class=\"track-image\">{caption_html}<img src=\"data:{mime};base64,{}\" alt=\"{}\"></div>",
            base64_encode(&bytes),
            escape(&alt)
        ));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("<div class=\"track-images\">\n{}\n</div>", parts.join("\n"))
    }
}
