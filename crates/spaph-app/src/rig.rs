//! Applying rig scripts with a snapshot of the rig-level state.

use crate::midi::{MidiSnapshot, midi_bindings, restore_bindings, snapshot_bindings};
use crate::midi_router;
use crate::scripts::{ScriptInfo, script_catalog};
use std::path::PathBuf;

/// Every rig script found in the configured script directories.
pub fn rig_catalog() -> Vec<ScriptInfo> {
    script_catalog()
        .into_iter()
        .filter(|s| s.kind.as_str() == "rig")
        .collect()
}

/// Write a rig script capturing the current MIDI bus bindings into the first
/// configured `script_dirs` entry. Returns the created path.
pub fn save_rig(name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("rig name is required".to_string());
    }
    if rig_catalog()
        .iter()
        .any(|r| r.name.eq_ignore_ascii_case(name))
    {
        return Err(format!("a rig named '{}' already exists", name));
    }
    let dir = crate::config()
        .read()
        .ok()
        .and_then(|cfg| cfg.script_dirs.first().cloned())
        .ok_or_else(|| "no script directory configured".to_string())?;
    let dir = spaph_config::expand_home(&dir);
    // Relative script_dirs are anchored to the working directory, never the
    // process CWD (a plugin may have changed it).
    let dir = if dir.is_absolute() {
        dir
    } else {
        crate::working_dir().map(|w| w.join(&dir)).unwrap_or(dir)
    };
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {}", dir.display(), e))?;

    let mut slug: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    while slug.contains("--") {
        slug = slug.replace("--", "-");
    }
    let slug = slug.trim_matches('-').to_string();
    let slug = if slug.is_empty() {
        "rig".to_string()
    } else {
        slug
    };
    let mut path = dir.join(format!("{}.spaph", slug));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{}-{}.spaph", slug, n));
        n += 1;
    }

    let mut text = format!("# spaph: kind=rig\n# spaph: name={}\n\n", name);
    if spaph_audio::get_device_index().is_some() {
        text.push_str(&format!(
            "audio device \"{}\"\n",
            crate::audio_output_name().replace('"', "\\\"")
        ));
    }
    for binding in midi_bindings() {
        if let Some(device) = binding.device {
            text.push_str(&format!(
                "midi device {} \"{}\"\n",
                binding.bus,
                device.replace('"', "\\\"")
            ));
        }
    }
    std::fs::write(&path, text).map_err(|e| format!("{}: {}", path.display(), e))?;
    Ok(path)
}

/// The rig state a failed rig script should restore: MIDI bindings, audio
/// output, master gain and global transpose.
#[derive(Clone, Debug)]
pub struct RigSnapshot {
    midi: MidiSnapshot,
    audio_device: Option<usize>,
    master_gain: f32,
    transpose: i8,
}

/// Capture the current rig state.
pub fn snapshot() -> RigSnapshot {
    RigSnapshot {
        midi: snapshot_bindings(),
        audio_device: spaph_audio::get_device_index(),
        master_gain: spaph_audio::get_master_gain(),
        transpose: midi_router().global_transpose(),
    }
}

/// Restore a rig snapshot. Returns one message per item that could not be restored.
pub fn restore(snapshot: &RigSnapshot) -> Vec<String> {
    let mut errors = restore_bindings(&snapshot.midi);
    if let Err(e) = spaph_audio::set_output_device(snapshot.audio_device) {
        errors.push(format!("audio output: {}", e));
    }
    spaph_audio::set_master_gain(snapshot.master_gain);
    midi_router().set_global_transpose(snapshot.transpose);
    errors
}
