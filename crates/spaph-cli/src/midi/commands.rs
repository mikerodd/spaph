//! `midi <list|listen|connect|disconnect|device|stats|transpose>` subcommand handlers.

use super::*;

pub(super) fn run_midi_list(_parts: &[String]) -> CommandResult {
    let mut out = virtual_midi_lines();
    out.push("midi input ports:".to_string());
    match spaph_midi::list_input_ports() {
        Ok(ports) => {
            if ports.is_empty() {
                out.push("(no midi input ports)".to_string());
            }
            out.extend(
                ports
                    .iter()
                    .enumerate()
                    .map(|(i, p)| format!("  [{}] {}", i, p)),
            );
            Ok(out.to_output())
        }
        Err(e) => Err(CommandError::failed(format!("error: {}", e)).with_output(out)),
    }
}

pub(super) fn run_midi_listen(parts: &[String]) -> CommandResult {
    if parts.len() < 3 {
        return Err(CommandError::failed(
            "usage: midi listen <virtual-device> [midi_channel]".to_string(),
        ));
    }
    let ch = if parts.len() >= 4 {
        Some(parse_midi_channel(&parts[3]).map_err(CommandError::failed)?)
    } else {
        None
    };
    if state::execution().in_script() || state::execution().in_osc() {
        return Err(CommandError::warning(
            "warning: 'midi listen' is interactive only; skipped in script or over OSC".to_string(),
        ));
    }
    let device = midi_router()
        .bound_device(&parts[2])
        .map_err(CommandError::failed)?;
    Ok(midi_listen(&device, ch))
}

pub(super) fn run_midi_stats(parts: &[String]) -> CommandResult {
    if parts.len() >= 3 && parts[2] == "reset" {
        spaph_types::midi_stats::reset();
        return Ok(vec!["midi stats reset".to_string()].to_output());
    }
    let s = spaph_types::midi_stats::snapshot();
    Ok(vec![
        "midi events (all connections, since start or last reset):".to_string(),
        format!("  received  {:>10}  from input ports", s.received),
        format!("  filtered  {:>10}  rejected by channel filter", s.filtered),
        format!("  queued    {:>10}  waiting for a plugin", s.queued),
        format!("  delivered {:>10}  handed to plugins", s.delivered),
        format!(
            "  deferred  {:>10}  audio blocks that waited for a busy plugin",
            s.deferred
        ),
        format!(
            "  pending   {:>10}  queued but not yet delivered",
            s.queued.saturating_sub(s.delivered)
        ),
        format!("  note-on   {:>10}  delivered", s.note_on),
        format!("  note-off  {:>10}  delivered", s.note_off),
        format!(
            "  held      {:>10}  note-on minus note-off (0 when all keys are released)",
            s.note_on as i64 - s.note_off as i64
        ),
    ]
    .to_output())
}

pub(super) fn run_midi_transpose(parts: &[String]) -> CommandResult {
    if parts.len() == 2 {
        Ok(vec![format!(
            "midi transpose: {}",
            midi_router().global_transpose()
        )]
        .to_output())
    } else if parts.len() == 3 {
        match parts[2].parse::<i8>() {
            Ok(offset) => {
                midi_router().set_global_transpose(offset);
                Ok(vec![format!("midi transpose set to {}", offset)].to_output())
            }
            Err(_) => Err(CommandError::failed(
                "usage: midi transpose <offset>".to_string(),
            )),
        }
    } else {
        Err(CommandError::failed(
            "usage: midi transpose [<offset>]".to_string(),
        ))
    }
}

pub(super) fn run_midi_device(parts: &[String]) -> CommandResult {
    if parts.len() == 2 {
        return Ok(virtual_midi_lines().to_output());
    }
    let bus = &parts[2];
    midi_router().check_bus(bus).map_err(CommandError::failed)?;
    if parts.len() == 3 {
        // midi device <bus> -> disconnect the bus from its device
        return Ok(CommandOutput::Lines(if midi_router().unbind(bus) {
            vec![format!("virtual midi device {} disconnected", bus)]
        } else {
            vec![format!(
                "virtual midi device {} is not connected to a device",
                bus
            )]
        }));
    }
    // midi device <bus> <device...> -> bind (rest of line, like `audio device`)
    let token = parts[3..].join(" ");
    let names = spaph_midi::list_input_ports()
        .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    let name = resolve_midi_device_token(&token, &names).map_err(CommandError::failed)?;
    bind_virtual_midi_device(bus, &name)
}

pub(super) fn run_midi_disconnect(parts: &[String]) -> CommandResult {
    if parts.len() == 2 {
        // midi disconnect (no args) -> disconnect all MIDI (bindings are kept)
        disconnect_all_midi();
        return Ok(vec!["midi disconnected".to_string()].to_output());
    }
    if parts.len() == 4 || parts.len() == 5 {
        // midi disconnect <virtual-device> <id> [channel]
        let port = &parts[2];
        midi_router()
            .check_bus(port)
            .map_err(CommandError::failed)?;
        let pid = resolve_plugin_arg(&parts[3])
            .ok_or_else(|| CommandError::failed("invalid plugin id or alias".to_string()))?;
        let channel = if parts.len() == 5 {
            Some(parse_midi_channel(&parts[4]).map_err(CommandError::failed)?)
        } else {
            None
        };
        return disconnect_midi_routes(RouteFilter {
            bus: Some(port.clone()),
            plugin_id: Some(pid),
            channel,
            ..Default::default()
        });
    }
    Err(CommandError::failed(
        "usage: midi disconnect [<virtual-device> <plugin_id> [channel]]".to_string(),
    ))
}
