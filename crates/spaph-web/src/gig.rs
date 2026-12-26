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

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

fn base64_encode(data: &[u8]) -> String {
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
fn resolve_inside(dir: &Path, rel: &str) -> Option<PathBuf> {
    if rel.contains('\0') || Path::new(rel).is_absolute() || rel.contains("://") {
        return None;
    }
    let canon_dir = std::fs::canonicalize(dir).ok()?;
    let candidate = std::fs::canonicalize(canon_dir.join(rel)).ok()?;
    candidate.starts_with(&canon_dir).then_some(candidate)
}

/// Load a sheet JSON object, applying its optional single-level `inherit`
/// (shallow, top-level key replacement, as in zynthian-live's track_loader).
fn load_sheet_object(path: &Path, warnings: &mut Vec<String>) -> Result<Value, String> {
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

// ---- leadsheet -------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
enum BarKind {
    Single,
    Double,
    Final,
    End,
    StartRepeat,
    EndStartRepeat,
}

impl BarKind {
    fn from_symbol(symbol: &str) -> Option<Self> {
        Some(match symbol {
            "|" => Self::Single,
            "||" => Self::Double,
            "|||" => Self::Final,
            ">|" | "}" => Self::End,
            "|<" => Self::StartRepeat,
            ">|<" => Self::EndStartRepeat,
            _ => return None,
        })
    }

    /// Class for the barline at the END of a measure (its right border).
    fn css(self) -> &'static str {
        match self {
            Self::Single | Self::StartRepeat => "bar-single",
            Self::Double => "bar-double",
            Self::Final => "bar-final",
            Self::End => "bar-end",
            Self::EndStartRepeat => "bar-end-start-repeat",
        }
    }

    /// Class for a barline drawn as the LEFT border of the following
    /// measure: the previous measure's end bar, relocated so a time
    /// signature can sit before it (`… 2/4 | A …`).
    fn left_css(self) -> &'static str {
        match self {
            Self::Single | Self::StartRepeat => "start-single",
            Self::Double => "start-double",
            Self::Final => "start-final",
            Self::End => "start-end",
            Self::EndStartRepeat => "start-end-start-repeat",
        }
    }

    /// Class for the barline at the START of a line (first measure's left
    /// border). Every line gets one, including a plain single bar.
    fn start_css(self) -> &'static str {
        match self {
            Self::Single => "start-single",
            Self::Double => "start-double",
            Self::Final => "start-final",
            Self::End => "start-end",
            Self::StartRepeat => "start-start-repeat",
            Self::EndStartRepeat => "start-end-start-repeat",
        }
    }

    fn has_repeat_dots(self) -> bool {
        matches!(self, Self::End | Self::EndStartRepeat)
    }

    /// Repeat dots just inside the barline, on the start side (`|:`).
    fn has_start_dots(self) -> bool {
        matches!(self, Self::StartRepeat | Self::EndStartRepeat)
    }
}

#[derive(Clone, Debug)]
enum Token {
    Bar(BarKind),
    Beat(String),
}

/// Scan a chord line into bar/beat tokens. Longest bar symbols win; a beat
/// runs until whitespace, `|` or `}`. Unlike a split-and-filter parse, empty
/// measures (two bars in a row) are preserved.
fn scan_chords(chords: &str) -> Vec<Token> {
    const SYMBOLS: [&str; 7] = [">|<", "|||", "||", "|<", ">|", "|", "}"];
    let mut tokens = Vec::new();
    let mut rest = chords;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        if let Some(symbol) = SYMBOLS.iter().find(|s| rest.starts_with(**s)) {
            tokens.push(Token::Bar(BarKind::from_symbol(symbol).unwrap()));
            rest = &rest[symbol.len()..];
            continue;
        }
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '|' || c == '}')
            .unwrap_or(rest.len());
        tokens.push(Token::Beat(rest[..end].to_string()));
        rest = &rest[end..];
    }
    tokens
}

#[derive(Clone, Debug)]
struct Measure {
    beats: Vec<String>,
    end_bar: BarKind,
    /// Volta / time-signature labels displayed above this measure (`_` = none).
    volta: String,
    beat_label: String,
}

#[derive(Clone, Debug)]
struct SheetLine {
    label: String,
    start_bar: BarKind,
    measures: Vec<Measure>,
}

fn clean_label(raw: &str) -> String {
    raw.chars()
        .filter(|c| !matches!(c, '<' | '>' | '$'))
        .collect::<String>()
        .trim()
        .to_string()
}

fn annotation_list(text: &str) -> Vec<String> {
    // Comma-separated annotations; `_` means "none". Index i annotates
    // measure i (index 0 annotates the start bar / first measure).
    text.split(',')
        .map(|part| {
            let part = part.trim();
            if part == "_" {
                String::new()
            } else {
                part.to_string()
            }
        })
        .collect()
}

fn parse_line(line: &Value) -> SheetLine {
    let chords = line.get("chords").and_then(|v| v.as_str()).unwrap_or("");
    let voltas = annotation_list(line.get("voltas").and_then(|v| v.as_str()).unwrap_or(""));
    let beats = annotation_list(line.get("beat").and_then(|v| v.as_str()).unwrap_or(""));

    let mut start_bar = BarKind::Single;
    let mut measures: Vec<Measure> = Vec::new();
    let mut pending: Vec<String> = Vec::new();
    for token in scan_chords(chords) {
        match token {
            Token::Beat(beat) => pending.push(if beat == "_" { String::new() } else { beat }),
            Token::Bar(kind) => {
                if measures.is_empty() && pending.is_empty() {
                    start_bar = kind;
                } else {
                    measures.push(Measure {
                        beats: std::mem::take(&mut pending),
                        end_bar: kind,
                        volta: String::new(),
                        beat_label: String::new(),
                    });
                }
            }
        }
    }
    // A trailing run of beats with no closing bar still forms a measure.
    if !pending.is_empty() {
        measures.push(Measure {
            beats: pending,
            end_bar: BarKind::Single,
            volta: String::new(),
            beat_label: String::new(),
        });
    }
    for (i, measure) in measures.iter_mut().enumerate() {
        measure.volta = voltas.get(i).cloned().unwrap_or_default();
        measure.beat_label = beats.get(i).cloned().unwrap_or_default();
    }
    SheetLine {
        label: clean_label(line.get("label").and_then(|v| v.as_str()).unwrap_or("")),
        start_bar,
        measures,
    }
}

fn format_note_root(note: &str) -> String {
    // `Db` -> `D<sup>b</sup>`, `F#` -> `F<sup>#</sup>`, plain otherwise.
    let mut chars = note.chars();
    let Some(root) = chars.next().filter(|c| ('A'..='G').contains(c)) else {
        return escape(note);
    };
    let rest: String = chars.collect();
    let (accidental, ext) = match rest.strip_prefix('#') {
        Some(tail) => ("#", tail),
        None => match rest.strip_prefix('b') {
            Some(tail) => ("b", tail),
            None => ("", rest.as_str()),
        },
    };
    if accidental.is_empty() && ext.is_empty() {
        escape(&root.to_string())
    } else {
        format!(
            "{}<sup>{}{}</sup>",
            escape(&root.to_string()),
            escape(accidental),
            escape(ext)
        )
    }
}

fn format_chord(chord: &str) -> String {
    let (main, bass) = match chord.split_once('/') {
        Some((main, bass)) => (main, Some(bass)),
        None => (chord, None),
    };
    let formatted = format_note_root(main);
    match bass {
        Some(bass) => format!("{}/{}", formatted, format_note_root(bass)),
        None => formatted,
    }
}

fn beat_html(beat: &str) -> String {
    if beat.is_empty() {
        "<span class=\"ls-beat ls-empty\">&nbsp;</span>".to_string()
    } else if beat == "/" {
        "<span class=\"ls-beat ls-slash\">/</span>".to_string()
    } else {
        format!("<span class=\"ls-beat\">{}</span>", format_chord(beat))
    }
}

fn time_fraction_html(label: &str) -> String {
    match label.split_once('/') {
        Some((num, den)) if !num.is_empty() && !den.is_empty() => format!(
            "<span class=\"ls-time\"><span class=\"ls-time-num\">{}</span><span class=\"ls-time-bar\"></span><span class=\"ls-time-num\">{}</span></span>",
            escape(num.trim()),
            escape(den.trim())
        ),
        _ => format!("<span class=\"ls-time\">{}</span>", escape(label)),
    }
}

fn render_leadsheet(data: &Value, warnings: &mut Vec<String>) -> String {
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

fn render_structure(data: &Value) -> String {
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

fn render_images(data: &Value, sheet_path: &Path, warnings: &mut Vec<String>) -> String {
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

// ---- entry point -----------------------------------------------------------

/// Render the sheet at `path` to an HTML fragment.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("spaph_gig_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn base64_padding() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
    }

    #[test]
    fn scanner_preserves_empty_measures() {
        let line = parse_line(&serde_json::json!({
            "label": "Intro", "chords": "| A || || B |"
        }));
        assert_eq!(line.measures.len(), 3);
        assert_eq!(line.measures[0].beats, ["A"]);
        assert!(line.measures[1].beats.is_empty());
        assert_eq!(line.measures[2].beats, ["B"]);
        assert_eq!(line.measures[0].end_bar, BarKind::Double);
    }

    #[test]
    fn scanner_repeat_bars_and_annotations() {
        let line = parse_line(&serde_json::json!({
            "label": "<Verse$>", "chords": "|< NC >| A | % | G |",
            "voltas": "1.,_,2.,_", "beat": "4/4,_,2/4,_"
        }));
        assert_eq!(line.label, "Verse");
        assert_eq!(line.start_bar, BarKind::StartRepeat);
        assert_eq!(line.measures.len(), 4);
        assert_eq!(line.measures[0].end_bar, BarKind::End);
        assert_eq!(line.measures[0].beats, ["NC"]);
        assert_eq!(line.measures[0].volta, "1.");
        assert_eq!(line.measures[0].beat_label, "4/4");
        assert_eq!(line.measures[1].volta, "");
        assert_eq!(line.measures[2].volta, "2.");
        assert_eq!(line.measures[2].beat_label, "2/4");
    }

    #[test]
    fn chord_formatting() {
        assert_eq!(format_chord("A"), "A");
        assert_eq!(format_chord("F#-7"), "F<sup>#-7</sup>");
        assert_eq!(format_chord("Db/Eb"), "D<sup>b</sup>/E<sup>b</sup>");
        assert_eq!(format_chord("NC"), "NC");
    }

    #[test]
    fn render_follows_display_order_and_warns_on_split() {
        let dir = temp_dir("order");
        let sheet = dir.join("song.json");
        std::fs::write(
            &sheet,
            r#"{"display":["structure","split","leadsheet"],
                "structure":{"headers":["A"],"rows":[{"cells":[1]}]},
                "leadsheet":[{"label":"Intro","chords":"| A | B |"}]}"#,
        )
        .unwrap();
        let rendered = render_sheet(&sheet).unwrap();
        assert!(
            rendered.html.find("track-table").unwrap() < rendered.html.find("ls-line").unwrap(),
            "structure must come before leadsheet: {}",
            rendered.html
        );
        assert!(
            rendered
                .warnings
                .iter()
                .any(|w| w.contains("split block is not supported"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn render_beats_are_proportional_and_annotated() {
        let dir = temp_dir("beats");
        let sheet = dir.join("song.json");
        std::fs::write(
            &sheet,
            r#"{"display":["leadsheet"],"leadsheet":[
                {"label":"Verse","chords":"| A B C D | E |","voltas":"1.,_","beat":"4/4,_"}]}"#,
        )
        .unwrap();
        let html = render_sheet(&sheet).unwrap().html;
        assert!(html.contains("flex-grow:4"), "{html}");
        assert!(html.contains("flex-grow:1"), "{html}");
        assert!(html.contains("ls-volta"), "{html}");
        assert!(html.contains("ls-time-num"), "{html}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn render_start_bar_repeat_dots_and_time_position() {
        let dir = temp_dir("startbar");
        let sheet = dir.join("song.json");
        std::fs::write(
            &sheet,
            r#"{"display":["leadsheet"],"leadsheet":[
                {"label":"Intro","chords":"|< NC >| A |","voltas":"1.,_","beat":"4/4,_"},
                {"label":"Verse","chords":"| A | B |"}]}"#,
        )
        .unwrap();
        let html = render_sheet(&sheet).unwrap().html;
        // Repeat start is a single bar + start dots, not a double bar.
        assert!(html.contains("start-start-repeat"), "{html}");
        assert!(html.contains("ls-dots-start"), "{html}");
        assert!(!html.contains("bar-start-repeat"), "{html}");
        // Every line gets an opening bar, even a plain single one.
        assert!(html.contains("start-single"), "{html}");
        // The time signature sits left of the barline (`4/4 |:`), before
        // the bordered body; the volta row is inside the body, above the
        // beats, with a matching spacer row below them.
        let time_pos = html.find("ls-time\"").unwrap();
        let body_pos = html.find("ls-body").unwrap();
        let volta_pos = html.find("ls-volta").unwrap();
        assert!(time_pos < body_pos && body_pos < volta_pos, "{html}");
        assert!(html.contains("ls-annot-bottom"), "{html}");

        // Mid-line time change: `… A 2/4 | B …` — the time signature sits
        // after the previous beats but before the shared barline, which is
        // the following body's left border; only the last body draws a
        // right border.
        let sheet2 = dir.join("song2.json");
        std::fs::write(
            &sheet2,
            r#"{"display":["leadsheet"],"leadsheet":[
                {"label":"Solo","chords":"| NC | A |","beat":"2/4,4/4"}]}"#,
        )
        .unwrap();
        let html = render_sheet(&sheet2).unwrap().html;
        let first_beat = html.find("ls-beat").unwrap();
        let first_time = html.find("ls-time\"").unwrap();
        let second_time = html[first_time + 1..].find("ls-time\"").unwrap() + first_time + 1;
        let shared_bar = html[second_time..].find("start-single").unwrap() + second_time;
        assert!(
            first_beat < second_time && second_time < shared_bar,
            "{html}"
        );
        assert_eq!(html.matches("bar-single").count(), 1, "{html}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn inherit_merges_one_level_and_refuses_escape() {
        let dir = temp_dir("inherit");
        std::fs::write(
            dir.join("parent.json"),
            r#"{"display":["structure"],"structure":{"headers":["P"],"rows":[{"cells":["x"]}]}}"#,
        )
        .unwrap();
        let child = dir.join("child.json");
        std::fs::write(
            &child,
            r#"{"inherit":"parent.json","display":["leadsheet"],
                "leadsheet":[{"label":"L","chords":"| A |"}]}"#,
        )
        .unwrap();
        let rendered = render_sheet(&child).unwrap();
        assert!(rendered.html.contains("ls-line"));
        assert!(!rendered.html.contains("track-table"));

        let esc = dir.join("esc.json");
        std::fs::write(&esc, r#"{"inherit":"../secret.json","display":["leadsheet"],"leadsheet":[{"label":"L","chords":"| A |"}]}"#).unwrap();
        let rendered = render_sheet(&esc).unwrap();
        assert!(rendered.html.contains("ls-line"));
        assert!(rendered.warnings.iter().any(|w| w.contains("inherit")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn images_embedded_and_unsafe_skipped() {
        let dir = temp_dir("images");
        std::fs::create_dir_all(dir.join("imgs")).unwrap();
        std::fs::write(dir.join("imgs").join("riff.svg"), "<svg/>").unwrap();
        std::fs::write(dir.join("imgs").join("notes.txt"), "x").unwrap();
        let sheet = dir.join("song.json");
        std::fs::write(
            &sheet,
            r#"{"display":["images"],"images":[
                {"caption":"riff1","source":"imgs/riff.svg"},
                "../outside.svg","imgs/notes.txt"]}"#,
        )
        .unwrap();
        let rendered = render_sheet(&sheet).unwrap();
        assert!(rendered.html.contains("data:image/svg+xml;base64,"));
        assert!(rendered.html.contains("riff1"));
        assert_eq!(rendered.html.matches("track-image\"").count(), 1);
        assert_eq!(rendered.warnings.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_json_is_an_error_with_position() {
        let dir = temp_dir("broken");
        let sheet = dir.join("song.json");
        std::fs::write(&sheet, r#"{"display": ["#).unwrap();
        let err = render_sheet(&sheet).err().unwrap();
        assert!(err.contains("invalid sheet JSON"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
