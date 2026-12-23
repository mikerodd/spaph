//! Audio device selection helpers and plugin audio connections.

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

/// Mix a plugin to the current output device (`audio connect <id>`).
/// Returns the device name shown to the user.
pub fn connect_plugin_to_audio(id: u32) -> spaph_types::Result<String> {
    let handles = {
        let mgr = crate::manager().lock().unwrap();
        (
            mgr.get_instance(id),
            mgr.get_midi_queue(id),
            mgr.get_gain_handle(id),
        )
    };
    let dev_idx = spaph_audio::get_device_index();
    let (Some(inst), Some(queue), Some(gain)) = handles else {
        return Err(spaph_types::SpaphError::NotFound(format!(
            "plugin {} not found",
            id
        )));
    };
    spaph_audio::set_output_device(dev_idx)?;
    spaph_audio::arm(id, inst, gain, queue)?;
    Ok(match dev_idx {
        Some(i) => spaph_audio::device_name(Some(i)).unwrap_or_else(|| format!("device {}", i)),
        None => "default".to_string(),
    })
}

/// Name of the current audio output, as shown to the user.
pub fn audio_output_name() -> String {
    match spaph_audio::get_device_index() {
        Some(i) => spaph_audio::device_name(Some(i)).unwrap_or_else(|| format!("device {}", i)),
        None => "default".to_string(),
    }
}

/// Stop mixing a plugin to the audio output (`audio disconnect <id>`).
pub fn disconnect_plugin_from_audio(id: u32) -> spaph_types::Result<()> {
    if !spaph_audio::active_ids().contains(&id) {
        return Err(spaph_types::SpaphError::NotFound(format!(
            "plugin {} is not connected to audio",
            id
        )));
    }
    spaph_audio::disarm(id)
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
