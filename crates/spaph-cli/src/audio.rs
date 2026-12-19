//! Audio device selection, plugin graph links, and `audio` commands.

use crate::*;

/// Pick a device from `names`: a numeric token is an index from `audio list`; any other token
/// must be part of exactly one device name (case-insensitive).
pub(crate) fn match_device(token: &str, names: &[String]) -> std::result::Result<usize, String> {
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

pub(crate) fn resolve_device_arg(token: &str) -> std::result::Result<usize, String> {
    if let Ok(i) = token.parse::<usize>() {
        return Ok(i);
    }
    let names = spaph_audio::list_devices().map_err(|e| e.to_string())?;
    match_device(token, &names)
}

/// Add plugin `id` to the audio graph without mixing it to the output (it only feeds others).
pub(crate) fn attach_to_graph(id: u32) {
    let handles = {
        let mgr = manager().lock().unwrap();
        (
            mgr.get_instance(id),
            mgr.get_gain_handle(id),
            mgr.get_midi_queue(id),
        )
    };
    if let (Some(inst), Some(gain), Some(queue)) = handles {
        let _ = spaph_audio::attach(id, inst, gain, queue, false);
    }
}

/// `plugin connect <src> <dst>`: validate in the manager, then add both ends to the graph.
pub(crate) fn connect_plugins(src: u32, dst: u32) -> std::result::Result<(), String> {
    manager()
        .lock()
        .unwrap()
        .connect(src, dst)
        .map_err(|e| e.to_string())?;
    attach_to_graph(src);
    attach_to_graph(dst);
    Ok(())
}

/// `plugin disconnect <dst>`: remove the input link of `dst`.
pub(crate) fn disconnect_plugin(dst: u32) -> std::result::Result<(), String> {
    manager()
        .lock()
        .unwrap()
        .disconnect(dst)
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn disconnect_all_audio() {
    // Stop mixing to the device; plugins that are part of a link keep processing.
    spaph_audio::unmix_all();
}

pub(crate) fn disconnect_audio(plugin_id: Option<u32>) -> std::result::Result<(), String> {
    let armed = spaph_audio::active_ids();
    match plugin_id {
        Some(id) => {
            if !armed.contains(&id) {
                return Err(format!("plugin {} is not connected to audio", id));
            }
            let _ = spaph_audio::disarm(id);
            Ok(())
        }
        None => {
            disconnect_all_audio();
            Ok(())
        }
    }
}

/// `audio <list|connect|device|master|disconnect> ...`
pub(crate) fn run_audio(parts: &[String]) -> CommandResult {
    if parts.len() < 2 {
        return Err(CommandError::failed(
            "usage: audio <list|connect|disconnect|device> ...".to_string(),
        ));
    }
    match parts[1].as_str() {
        "list" => match spaph_audio::list_devices() {
            Ok(devs) => {
                let mut out = Vec::new();
                if devs.is_empty() {
                    out.push("(no audio output devices)".to_string());
                }
                out.extend(
                    devs.iter()
                        .enumerate()
                        .map(|(i, d)| format!("  [{}] {}", i, d)),
                );
                Ok(out.to_output())
            }
            Err(e) => Err(CommandError::failed(format!("error: {}", e))),
        },
        "connect" => {
            if parts.len() != 3 {
                return Err(CommandError::failed(
                    "usage: audio connect <plugin_id>".to_string(),
                ));
            }
            let Some(pid) = resolve_plugin_arg(&parts[2]) else {
                return Err(CommandError::failed("invalid plugin id or alias".to_string()));
            };
            let mgr = manager().lock().unwrap();
            let inst = mgr.get_instance(pid);
            let q = mgr.get_midi_queue(pid);
            let gain = mgr.get_gain_handle(pid);
            drop(mgr);
            let dev_idx = spaph_audio::get_device_index();
            let (Some(inst), Some(q), Some(gain)) = (inst, q, gain) else {
                return Err(CommandError::failed(format!("plugin {} not found", pid)));
            };
            spaph_audio::set_output_device(dev_idx)
                .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
            spaph_audio::arm(pid, inst, gain, q)
                .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
            let dev_name = match dev_idx {
                Some(i) => spaph_audio::device_name(Some(i))
                    .unwrap_or_else(|| format!("device {}", i)),
                None => "default".to_string(),
            };
            // Armed state is tracked by spaph_audio (active_ids); no manager update needed.
            Ok(vec![format!(
                "audio connected for plugin {} on '{}'",
                pid, dev_name
            )].to_output())
        }
        "device" => {
            if parts.len() < 3 {
                return Err(CommandError::failed(
                    "usage: audio device <name|index>".to_string(),
                ));
            }
            let token = parts[2..].join(" ");
            let idx = resolve_device_arg(&token).map_err(CommandError::failed)?;
            spaph_audio::set_output_device(Some(idx))
                .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
            let name = spaph_audio::device_name(Some(idx))
                .unwrap_or_else(|| format!("device {}", idx));
            Ok(vec![format!("audio output device set to '{}'", name)].to_output())
        }
        "master" => {
            if parts.len() == 3 {
                if let Ok(level) = parts[2].parse::<f32>() {
                    spaph_audio::set_master_gain(level);
                    return Ok(vec![format!("master volume set to {}", level)].to_output());
                }
            }
            Err(CommandError::failed(
                "usage: audio master <level>".to_string(),
            ))
        }
        "disconnect" => {
            if parts.len() > 3 {
                return Err(CommandError::failed(
                    "usage: audio disconnect [plugin_id]".to_string(),
                ));
            }
            let pid = if parts.len() >= 3 {
                Some(
                    resolve_plugin_arg(&parts[2])
                        .ok_or_else(|| CommandError::failed("invalid plugin id or alias".to_string()))?,
                )
            } else {
                None
            };
            disconnect_audio(pid).map_err(|e| CommandError::failed(format!("error: {}", e)))?;
            Ok(vec!["audio disconnected".to_string()].to_output())
        }
        other => Err(CommandError::failed(format!("unknown audio action: {}", other))),
    }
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
