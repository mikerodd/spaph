//! Applying rig scripts with a snapshot of the rig-level state.

use crate::midi::{MidiSnapshot, restore_bindings, snapshot_bindings};
use crate::midi_router;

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
