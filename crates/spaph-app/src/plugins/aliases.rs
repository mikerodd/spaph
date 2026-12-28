//! Plugin alias validation and name mangling.

use spaph_types::{Result, SpaphError};

/// Check that `alias` can be used as a plugin name: a plain word (ASCII letters, digits,
/// `_` or `-`), not starting with a digit (so it cannot be mistaken for an id), and not the
/// keyword `all`. Matching is case-sensitive.
pub fn validate_alias(alias: &str) -> Result<()> {
    let first_ok = alias
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    let rest_ok = alias
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !first_ok || !rest_ok {
        return Err(SpaphError::Plugin(format!(
            "invalid alias '{}': use letters, digits, '_' or '-', starting with a letter or '_'",
            alias
        )));
    }
    if alias == "all" {
        return Err(SpaphError::Plugin("alias 'all' is reserved".into()));
    }
    Ok(())
}

/// Turn a plugin name into a valid alias base: ASCII letters, digits, `_` and
/// `-`, starting with a letter or `_`, and never the reserved word `all`.
pub(super) fn alias_base(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let mut out = out.trim_matches('-').to_string();
    if out.is_empty() {
        out = "plugin".to_string();
    }
    if out.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        out.insert_str(0, "p-");
    }
    if out == "all" {
        out.push_str("-plugin");
    }
    out
}

/// The positional fallback names written by older session saves: `p1`, `p2`, … .
pub(super) fn is_legacy_auto_alias(alias: &str) -> bool {
    alias
        .strip_prefix('p')
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}
