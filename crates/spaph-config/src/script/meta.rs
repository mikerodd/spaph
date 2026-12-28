//! `# spaph:` metadata declarations of a script.

use std::collections::BTreeMap;

/// A parameter declared by a script with a `# spaph: param` header.
#[derive(Debug, Clone, PartialEq)]
pub struct ParamDecl {
    pub name: String,
    /// `None` for a required parameter; `Some(value)` for an optional one (empty when `name=`).
    pub default: Option<String>,
}

/// How a script is meant to be used. The set is open: unknown kinds are kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptKind {
    Rig,
    Session,
    Startup,
    Other(String),
}

impl ScriptKind {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "rig" => Self::Rig,
            "session" => Self::Session,
            "startup" => Self::Startup,
            other => Self::Other(other.to_string()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Rig => "rig",
            Self::Session => "session",
            Self::Startup => "startup",
            Self::Other(name) => name,
        }
    }
}

/// Metadata declared by a script with `# spaph:` headers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScriptMeta {
    pub kind: Option<ScriptKind>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub params: Vec<ParamDecl>,
}

/// Parameter values, by name. Used both for the values a caller passes and the bound values.
pub type ParamValues = BTreeMap<String, String>;

pub(super) fn is_param_name(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Read the `# spaph:` metadata of a script.
///
/// Parameters use `# spaph: param name` (required), `# spaph: param name=`
/// (optional, empty when not given) or `# spaph: param name=value` (optional,
/// `value` when not given). `kind`, `name` and `description` are single-valued.
pub fn parse_script_meta(text: &str) -> Result<ScriptMeta, String> {
    let mut meta = ScriptMeta::default();
    for (i, raw) in text.lines().enumerate() {
        let Some(rest) = raw.trim().strip_prefix('#') else {
            continue;
        };
        let Some(spec) = rest.trim_start().strip_prefix("spaph:") else {
            continue;
        };
        let spec = spec.trim();
        let err = |msg: String| format!("line {}: {}", i + 1, msg);
        if spec.is_empty() {
            return Err(err("'# spaph:' needs a key".into()));
        }
        // The key ends at the first `=` or whitespace; the rest is the value.
        let (key, value) = match spec.find(|c: char| c == '=' || c.is_whitespace()) {
            Some(i) => {
                let key = spec[..i].trim();
                let rest = spec[i..].trim_start();
                let rest = rest.strip_prefix('=').map(str::trim_start).unwrap_or(rest);
                (key, (!rest.is_empty()).then_some(rest))
            }
            None => (spec, None),
        };
        match key {
            "kind" => {
                let value = value.ok_or_else(|| err("'# spaph: kind' needs a value".into()))?;
                if value.is_empty() {
                    return Err(err("'# spaph: kind' needs a value".into()));
                }
                if meta.kind.is_some() {
                    return Err(err("script kind declared twice".into()));
                }
                meta.kind = Some(ScriptKind::parse(value));
            }
            "name" => {
                let value = value.ok_or_else(|| err("'# spaph: name' needs a value".into()))?;
                if meta.name.replace(value.to_string()).is_some() {
                    return Err(err("script name declared twice".into()));
                }
            }
            "description" => {
                let value =
                    value.ok_or_else(|| err("'# spaph: description' needs a value".into()))?;
                if meta.description.replace(value.to_string()).is_some() {
                    return Err(err("script description declared twice".into()));
                }
            }
            "param" => {
                let spec = value.ok_or_else(|| err("'# spaph: param' needs a name".into()))?;
                let (name, default) = match spec.split_once('=') {
                    Some((name, default)) => (name.trim(), Some(default.trim().to_string())),
                    None => (spec, None),
                };
                if !is_param_name(name) {
                    return Err(err(format!("invalid parameter name '{}'", name)));
                }
                if meta.params.iter().any(|d| d.name == name) {
                    return Err(err(format!("parameter '{}' declared twice", name)));
                }
                meta.params.push(ParamDecl {
                    name: name.to_string(),
                    default,
                });
            }
            other => return Err(err(format!("unknown script metadata '{}'", other))),
        }
    }
    Ok(meta)
}
