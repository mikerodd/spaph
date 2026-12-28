use spaph_midi_router::is_virtual_midi_device;
#[test]
fn virtual_midi_device_names_within_count() {
    assert!(is_virtual_midi_device("midi1", 3));
    assert!(is_virtual_midi_device("midi2", 3));
    assert!(is_virtual_midi_device("midi3", 3));
    assert!(is_virtual_midi_device("midi1", 1));
}
#[test]
fn virtual_midi_device_names_outside_count() {
    assert!(!is_virtual_midi_device("midi4", 3));
    assert!(!is_virtual_midi_device("midi2", 1));
    assert!(!is_virtual_midi_device("midi1", 0));
}
#[test]
fn virtual_midi_device_names_are_strict() {
    assert!(!is_virtual_midi_device("midi0", 3));
    assert!(!is_virtual_midi_device("midi01", 3));
    assert!(!is_virtual_midi_device("MIDI1", 3));
    assert!(!is_virtual_midi_device("midi", 3));
    assert!(!is_virtual_midi_device("midi1x", 3));
    assert!(!is_virtual_midi_device("1", 3));
    assert!(!is_virtual_midi_device("", 3));
}
