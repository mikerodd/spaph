//! Binding declared script parameters to caller values.

use super::ScriptLine;
use super::meta::{ParamDecl, ParamValues, is_param_name, parse_script_meta};
use super::parse_script;

/// Read the `name=value` arguments of a `load` call (already split into tokens).
pub fn parse_param_args(tokens: &[String]) -> Result<ParamValues, String> {
    let mut out = ParamValues::new();
    for token in tokens {
        let (name, value) = token
            .split_once('=')
            .ok_or_else(|| format!("expected name=value, got '{}'", token))?;
        if !is_param_name(name) {
            return Err(format!("invalid parameter name '{}'", name));
        }
        if out.insert(name.to_string(), value.to_string()).is_some() {
            return Err(format!("parameter '{}' given twice", name));
        }
    }
    Ok(out)
}

/// Check the caller's values against the declarations and fill in defaults.
pub fn bind_params(decls: &[ParamDecl], given: &ParamValues) -> Result<ParamValues, String> {
    if decls.is_empty() && !given.is_empty() {
        return Err("this script takes no parameters".into());
    }
    if let Some(name) = given.keys().find(|k| !decls.iter().any(|d| &d.name == *k)) {
        return Err(format!("unknown parameter '{}'", name));
    }
    let mut bound = ParamValues::new();
    for decl in decls {
        let value = match (given.get(&decl.name), &decl.default) {
            (Some(v), _) => v.clone(),
            (None, Some(default)) => default.clone(),
            (None, None) => return Err(format!("missing required parameter '{}'", decl.name)),
        };
        bound.insert(decl.name.clone(), value);
    }
    Ok(bound)
}

/// Quote a value so it stays one argument after `split_args`. Values without spaces or
/// quotes are left bare; an empty value becomes nothing at all.
fn quote_value(value: &str) -> Result<String, String> {
    if !value
        .chars()
        .any(|c| c.is_whitespace() || c == '\'' || c == '"')
    {
        Ok(value.to_string())
    } else if !value.contains('\'') {
        Ok(format!("'{}'", value))
    } else if !value.contains('"') {
        Ok(format!("\"{}\"", value))
    } else {
        Err(format!("value '{}' contains both ' and \" quotes", value))
    }
}

/// Replace each `$name` in a script line with its bound value. A name ends at the first
/// character that is not a letter, digit or `_`. A `$name` that is not declared is an error.
pub fn substitute_params(line: &str, values: &ParamValues) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = line;
    while let Some(pos) = rest.find('$') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let len = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(after.len());
        let name = &after[..len];
        if !is_param_name(name) {
            out.push('$');
            rest = after;
            continue;
        }
        let value = values
            .get(name)
            .ok_or_else(|| format!("unknown parameter '${}'", name))?;
        out.push_str(&quote_value(value)?);
        rest = &after[len..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Commands of a script with its parameters bound. A script without `# spaph: param` headers is
/// returned unchanged, and takes no parameters. All `$name` references are checked before
/// any command is returned, so a bad call fails before the script runs.
pub fn bind_script(text: &str, given: &ParamValues) -> Result<Vec<ScriptLine>, String> {
    let decls = parse_script_meta(text)?.params;
    let mut lines = parse_script(text);
    if decls.is_empty() {
        bind_params(&decls, given)?;
        return Ok(lines);
    }
    let values = bind_params(&decls, given)?;
    for line in lines.iter_mut() {
        line.command = substitute_params(&line.command, &values)
            .map_err(|e| format!("line {}: {}", line.line, e))?;
    }
    Ok(lines)
}
