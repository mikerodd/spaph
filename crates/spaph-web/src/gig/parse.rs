//! Sheet-JSON parsing: chord-line scanning into measures.

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum BarKind {
    Single,
    Double,
    Final,
    End,
    StartRepeat,
    EndStartRepeat,
}

impl BarKind {
    pub(super) fn from_symbol(symbol: &str) -> Option<Self> {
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
    pub(super) fn css(self) -> &'static str {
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
    pub(super) fn left_css(self) -> &'static str {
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
    pub(super) fn start_css(self) -> &'static str {
        match self {
            Self::Single => "start-single",
            Self::Double => "start-double",
            Self::Final => "start-final",
            Self::End => "start-end",
            Self::StartRepeat => "start-start-repeat",
            Self::EndStartRepeat => "start-end-start-repeat",
        }
    }

    pub(super) fn has_repeat_dots(self) -> bool {
        matches!(self, Self::End | Self::EndStartRepeat)
    }

    /// Repeat dots just inside the barline, on the start side (`|:`).
    pub(super) fn has_start_dots(self) -> bool {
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
pub(super) struct Measure {
    pub(super) beats: Vec<String>,
    pub(super) end_bar: BarKind,
    /// Volta / time-signature labels displayed above this measure (`_` = none).
    pub(super) volta: String,
    pub(super) beat_label: String,
}

#[derive(Clone, Debug)]
pub(super) struct SheetLine {
    pub(super) label: String,
    pub(super) start_bar: BarKind,
    pub(super) measures: Vec<Measure>,
}

pub(super) fn clean_label(raw: &str) -> String {
    raw.chars()
        .filter(|c| !matches!(c, '<' | '>' | '$'))
        .collect::<String>()
        .trim()
        .to_string()
}

pub(super) fn annotation_list(text: &str) -> Vec<String> {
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

pub(super) fn parse_line(line: &Value) -> SheetLine {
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
