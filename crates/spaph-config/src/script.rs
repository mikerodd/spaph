//! Startup-script parsing: reading lines, `# spaph:` metadata, and parameter binding.

mod meta;
mod params;

pub use meta::{ParamDecl, ParamValues, ScriptKind, ScriptMeta, parse_script_meta};
pub use params::{bind_params, bind_script, parse_param_args, substitute_params};

#[cfg(test)]
mod tests;

/// One command read from a script, with its 1-based line number.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptLine {
    pub line: usize,
    pub command: String,
}

/// Split a script into commands. Blank lines and lines starting with `#` are skipped.
pub fn parse_script(text: &str) -> Vec<ScriptLine> {
    text.lines()
        .enumerate()
        .filter_map(|(i, raw)| {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                None
            } else {
                Some(ScriptLine {
                    line: i + 1,
                    command: trimmed.to_string(),
                })
            }
        })
        .collect()
}

pub fn split_args(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    // Quotes may be " or '; a quote is closed only by the same character that opened it,
    // so the other kind can appear inside (e.g. "it's here").
    let mut quote: Option<char> = None;
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c.is_whitespace() => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            None => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}
