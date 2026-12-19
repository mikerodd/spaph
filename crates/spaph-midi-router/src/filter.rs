//! Message-level helpers for routes: channel, note range, event type, transpose.

use spaph_types::MidiEventFilter;

/// MIDI channel (1..=16) of a channel message, or `None` for system messages.
pub fn midi_channel_of(msg: &[u8]) -> Option<u8> {
    if msg.is_empty() {
        return None;
    }
    let status = msg[0];
    if (0x80..=0xEF).contains(&status) {
        Some((status & 0x0F) + 1)
    } else {
        None
    }
}

/// Channel filter: channel messages must match `filter`; system messages always pass.
pub fn midi_matches(msg: &[u8], filter: Option<u8>) -> bool {
    match (filter, midi_channel_of(msg)) {
        (Some(f), Some(ch)) => f == ch,
        _ => true,
    }
}

/// Whether a MIDI event passes the route's note-range and event-type filter.
pub fn midi_event_passes(
    data: &[u8],
    note_range: Option<(u8, u8)>,
    filter: MidiEventFilter,
) -> bool {
    if data.is_empty() {
        return true;
    }
    let status = data[0] & 0xF0;
    let is_note = status == 0x80 || status == 0x90;
    let is_cc = status == 0xB0;
    match filter {
        MidiEventFilter::NotesOnly => {
            if !is_note {
                return false;
            }
        }
        MidiEventFilter::CcOnly => {
            if !is_cc {
                return false;
            }
        }
        MidiEventFilter::All => {}
    }
    if is_note
        && let Some((lo, hi)) = note_range
        && let Some(&note) = data.get(1)
        && (note < lo || note > hi)
    {
        return false;
    }
    true
}

/// Transpose the note number of note-related MIDI messages by `offset` semitones.
/// Status bytes 0x80/0x90/0xA0 carry a note number in data[1]; other messages
/// are returned unchanged. Out-of-range notes are clamped to 0..=127.
pub fn transpose_midi_event(data: &[u8], offset: i8) -> Vec<u8> {
    if data.is_empty() || offset == 0 {
        return data.to_vec();
    }
    let status = data[0] & 0xF0;
    if (status == 0x80 || status == 0x90 || status == 0xA0) && data.len() >= 2 {
        let mut out = data.to_vec();
        let note = out[1] as i16 + offset as i16;
        out[1] = note.clamp(0, 127) as u8;
        out
    } else {
        data.to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midi_channel_of_note_on() {
        assert_eq!(midi_channel_of(&[0x90, 60, 100]), Some(1));
        assert_eq!(midi_channel_of(&[0x9F, 60, 100]), Some(16));
    }

    #[test]
    fn midi_channel_of_cc() {
        assert_eq!(midi_channel_of(&[0xB3, 7, 100]), Some(4));
    }

    #[test]
    fn midi_channel_of_system_is_none() {
        assert_eq!(midi_channel_of(&[0xF8]), None);
        assert_eq!(midi_channel_of(&[0xF0, 0x7E, 0x7F, 0x09, 0x01, 0xF7]), None);
        assert_eq!(midi_channel_of(&[]), None);
    }

    #[test]
    fn midi_event_passes_range() {
        let range = Some((55u8, 67u8));
        assert!(midi_event_passes(
            &[0x90, 55, 100],
            range,
            MidiEventFilter::All
        ));
        assert!(!midi_event_passes(
            &[0x90, 68, 100],
            range,
            MidiEventFilter::All
        ));
        assert!(midi_event_passes(
            &[0x90, 67, 100],
            range,
            MidiEventFilter::All
        ));
    }

    #[test]
    fn midi_event_passes_type_filter() {
        assert!(!midi_event_passes(
            &[0xB0, 7, 100],
            None,
            MidiEventFilter::NotesOnly
        ));
        assert!(midi_event_passes(
            &[0x90, 60, 100],
            None,
            MidiEventFilter::NotesOnly
        ));
        assert!(!midi_event_passes(
            &[0x90, 60, 100],
            None,
            MidiEventFilter::CcOnly
        ));
        assert!(midi_event_passes(
            &[0xB0, 7, 100],
            None,
            MidiEventFilter::CcOnly
        ));
    }

    #[test]
    fn midi_matches_no_filter_matches_all() {
        assert!(midi_matches(&[0x90, 60, 100], None));
        assert!(midi_matches(&[0x80, 60, 0], None));
        assert!(midi_matches(&[0xF8], None));
    }

    #[test]
    fn midi_matches_filter_accepts_matching_channel() {
        assert!(midi_matches(&[0x90, 60, 100], Some(1)));
        assert!(midi_matches(&[0xB0, 7, 100], Some(1)));
    }

    #[test]
    fn midi_matches_filter_rejects_other_channel() {
        assert!(!midi_matches(&[0x91, 60, 100], Some(1)));
        assert!(!midi_matches(&[0x9F, 60, 100], Some(1)));
    }

    #[test]
    fn midi_matches_filter_passes_system_messages() {
        assert!(midi_matches(&[0xF8], Some(1)));
        assert!(midi_matches(&[0xF0, 0x00], Some(1)));
    }

    #[test]
    fn transpose_midi_event_transposes_notes() {
        assert_eq!(
            transpose_midi_event(&[0x90, 60, 100], 2),
            vec![0x90, 62, 100]
        );
        assert_eq!(transpose_midi_event(&[0x80, 60, 0], -2), vec![0x80, 58, 0]);
        assert_eq!(
            transpose_midi_event(&[0xA0, 60, 50], 12),
            vec![0xA0, 72, 50]
        );
        assert_eq!(transpose_midi_event(&[0xB0, 7, 100], 5), vec![0xB0, 7, 100]);
        assert_eq!(
            transpose_midi_event(&[0x90, 127, 100], 2),
            vec![0x90, 127, 100]
        );
        assert_eq!(
            transpose_midi_event(&[0x90, 0, 100], -2),
            vec![0x90, 0, 100]
        );
        assert_eq!(transpose_midi_event(&[], 3), Vec::<u8>::new());
    }
}
