//! Audio device selection helpers.

/// Pick a device from `names`: a numeric token is an index from `audio list`; any other token
/// must be part of exactly one device name (case-insensitive).
pub fn match_device(token: &str, names: &[String]) -> std::result::Result<usize, String> {
    if let Ok(i) = token.parse::<usize>() {
        return Ok(i);
    }
    let needle = token.to_lowercase();
    let hits: Vec<usize> = names
        .iter()
        .enumerate()
        .filter(|(_, n)| n.to_lowercase().contains(&needle))
        .map(|(i, _)| i)
        .collect();
    match hits.as_slice() {
        [i] => Ok(*i),
        [] => Err(format!("no audio device matches '{}'", token)),
        _ => {
            let list: Vec<String> = hits
                .iter()
                .map(|&i| format!("[{}] {}", i, names[i]))
                .collect();
            Err(format!(
                "audio device '{}' matches more than one device: {}",
                token,
                list.join(", ")
            ))
        }
    }
}

pub fn resolve_device_arg(token: &str) -> std::result::Result<usize, String> {
    if let Ok(i) = token.parse::<usize>() {
        return Ok(i);
    }
    let names = spaph_audio::list_devices().map_err(|e| e.to_string())?;
    match_device(token, &names)
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn match_device_by_index_needs_no_name() {
        assert_eq!(match_device("1", &[]).unwrap(), 1);
    }
    #[test]
    fn match_device_by_partial_name_ignores_case() {
        let names = vec![
            "Speakers (Realtek)".to_string(),
            "Haut-parleurs (Scarlett Solo USB)".to_string(),
        ];
        assert_eq!(match_device("scarlett solo", &names).unwrap(), 1);
    }
    #[test]
    fn match_device_unknown_name_is_an_error() {
        let names = vec!["Speakers (Realtek)".to_string()];
        assert!(
            match_device("Scarlett", &names)
                .unwrap_err()
                .contains("no audio device matches")
        );
    }
    #[test]
    fn match_device_ambiguous_name_lists_candidates() {
        let names = vec!["USB Audio A".to_string(), "USB Audio B".to_string()];
        let err = match_device("usb", &names).unwrap_err();
        assert!(err.contains("more than one device"), "{err}");
        assert!(
            err.contains("[0] USB Audio A") && err.contains("[1] USB Audio B"),
            "{err}"
        );
    }
}
