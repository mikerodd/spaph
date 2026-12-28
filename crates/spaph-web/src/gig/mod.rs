//! Track-sheet rendering for the Gig view.
//!
//! A sheet is a standalone JSON file (as produced for zynthian-live) with a
//! `display` list naming blocks to render in order: `leadsheet`, `structure`,
//! `images`, `html`. The `split` block is not supported (spaph has no Zynthian
//! snapshots to derive it from) and renders as a warning.
//!
//! Sheets are trusted local files on the paired host, like session scripts,
//! so the `html` block is passed through raw; everything else is escaped.

use serde_json::Value;
use std::path::{Path, PathBuf};

/// Rendered sheet HTML plus non-fatal problems (skipped blocks/images,
/// ignored inheritance, …) in encounter order.
pub struct RenderedSheet {
    pub html: String,
    pub warnings: Vec<String>,
}

mod format;
mod parse;
mod render;

use render::{render_images, render_leadsheet, render_structure};

#[cfg(test)]
mod tests;

pub(super) fn base64_encode(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// Resolve `rel` inside `dir`, refusing absolute paths, URLs, null bytes and
/// anything that escapes the directory after canonicalization.
pub(super) fn resolve_inside(dir: &Path, rel: &str) -> Option<PathBuf> {
    if rel.contains('\0') || Path::new(rel).is_absolute() || rel.contains("://") {
        return None;
    }
    let canon_dir = std::fs::canonicalize(dir).ok()?;
    let candidate = std::fs::canonicalize(canon_dir.join(rel)).ok()?;
    candidate.starts_with(&canon_dir).then_some(candidate)
}

/// Load a sheet JSON object, applying its optional single-level `inherit`
/// (shallow, top-level key replacement, as in zynthian-live's track_loader).
pub(super) fn load_sheet_object(path: &Path, warnings: &mut Vec<String>) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read sheet: {e}"))?;
    let mut child: Value =
        serde_json::from_str(&text).map_err(|e| format!("invalid sheet JSON: {e}"))?;
    let Some(obj) = child.as_object_mut() else {
        return Err("sheet must be a JSON object".to_string());
    };
    let Some(inherit) = obj.get("inherit").cloned() else {
        return Ok(child);
    };
    obj.remove("inherit");
    let Some(parent_name) = inherit.as_str().filter(|s| !s.is_empty()) else {
        warnings.push("ignoring invalid 'inherit': expected a file name".to_string());
        return Ok(child);
    };
    let dir = path.parent().unwrap_or(Path::new("."));
    let Some(parent_path) = resolve_inside(dir, parent_name) else {
        warnings.push(format!(
            "ignoring 'inherit' {parent_name:?}: must stay inside the sheet directory"
        ));
        return Ok(child);
    };
    let parent_text = match std::fs::read_to_string(&parent_path) {
        Ok(t) => t,
        Err(e) => {
            warnings.push(format!("ignoring 'inherit' {parent_name:?}: {e}"));
            return Ok(child);
        }
    };
    let parent: Value = match serde_json::from_str::<Value>(&parent_text) {
        Ok(v) if v.is_object() => v,
        _ => {
            warnings.push(format!(
                "ignoring 'inherit' {parent_name:?}: parent is not a JSON object"
            ));
            return Ok(child);
        }
    };
    let mut merged = parent.as_object().unwrap().clone();
    merged.extend(child.as_object().unwrap().clone());
    Ok(Value::Object(merged))
}

pub fn render_sheet(path: &Path) -> Result<RenderedSheet, String> {
    let mut warnings: Vec<String> = Vec::new();
    let sheet = load_sheet_object(path, &mut warnings)?;
    let display: Vec<String> = match sheet.get("display") {
        None => ["leadsheet", "split", "structure"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        Some(_) => {
            warnings.push("'display' is not a list; using leadsheet/split/structure".into());
            ["leadsheet", "split", "structure"]
                .iter()
                .map(|s| s.to_string())
                .collect()
        }
    };

    let mut blocks: Vec<String> = Vec::new();
    for name in &display {
        let html = match name.as_str() {
            "leadsheet" => sheet
                .get("leadsheet")
                .map(|d| render_leadsheet(d, &mut warnings))
                .unwrap_or_default(),
            "split" => {
                warnings.push("split block is not supported in the Gig view yet".to_string());
                String::new()
            }
            "structure" => sheet
                .get("structure")
                .map(render_structure)
                .unwrap_or_default(),
            "images" => sheet
                .get("images")
                .map(|d| render_images(d, path, &mut warnings))
                .unwrap_or_default(),
            "html" => match sheet.get("html") {
                Some(Value::Object(obj)) => obj
                    .get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                Some(Value::String(text)) => text.clone(),
                _ => String::new(),
            },
            _ => String::new(),
        };
        if !html.is_empty() {
            blocks.push(html);
        }
    }
    Ok(RenderedSheet {
        html: blocks.join("\n"),
        warnings,
    })
}
