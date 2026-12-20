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

/// Parse a MIDI channel number (1..=16).
pub fn parse_midi_channel(s: &str) -> std::result::Result<u8, String> {
    match s.parse::<u8>() {
        Ok(c) if (1..=16).contains(&c) => Ok(c),
        _ => Err(format!("midi channel must be 1..=16, got '{}'", s)),
    }
}

/// Render a MIDI note number as a note name (C4 = 60).
pub fn note_name(n: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let octave = (n as i32) / 12 - 1;
    let pc = (n % 12) as usize;
    format!("{}{}", NAMES[pc], octave)
}

/// Parse a note name (e.g. "C4", "G#3", "Bb2", "C-1") into a MIDI note number (C4 = 60).
pub fn parse_note(s: &str) -> Option<u8> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let mut chars = s.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    let pitch_class = match letter {
        'C' => 0i32,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest: String = chars.collect();
    let (acc, oct_str) = if rest.starts_with('#') || rest.starts_with('b') {
        (&rest[..1], &rest[1..])
    } else {
        ("", rest.as_str())
    };
    let acc_offset: i32 = match acc {
        "#" => 1,
        "b" => -1,
        _ => 0,
    };
    let octave: i32 = oct_str.parse().ok()?;
    let note = (octave + 1) * 12 + pitch_class + acc_offset;
    if !(0..=127).contains(&note) {
        return None;
    }
    Some(note as u8)
}

/// Parse a note range "Lo-Hi" (inclusive) into (min, max). A single note "C4" becomes (n, n).
pub fn parse_note_range(s: &str) -> Option<(u8, u8)> {
    let s = s.trim();
    // find separator '-' followed by a letter (handles negative octaves like C-1)
    let bytes = s.as_bytes();
    let mut sep = None;
    for i in 0..bytes.len() {
        if bytes[i] == b'-' && i + 1 < bytes.len() && (bytes[i + 1] as char).is_ascii_alphabetic() {
            sep = Some(i);
            break;
        }
    }
    if let Some(i) = sep {
        let lo = parse_note(&s[..i])?;
        let hi = parse_note(&s[i + 1..])?;
        if lo > hi {
            return None;
        }
        Some((lo, hi))
    } else {
        let n = parse_note(s)?;
        Some((n, n))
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

    #[test]
    fn note_parsing_roundtrip() {
        assert_eq!(parse_note("C4"), Some(60));
        assert_eq!(parse_note("G3"), Some(55));
        assert_eq!(parse_note("G#3"), Some(56));
        assert_eq!(parse_note("G4"), Some(67));
        assert_eq!(parse_note("G#4"), Some(68));
        assert_eq!(parse_note_range("G3-G4"), Some((55, 67)));
        assert_eq!(parse_note_range("G3"), Some((55, 55)));
    }

    #[test]
    fn parse_midi_channel_valid() {
        for c in 1u8..=16 {
            assert_eq!(parse_midi_channel(&c.to_string()).unwrap(), c);
        }
    }

    #[test]
    fn parse_midi_channel_invalid() {
        assert!(parse_midi_channel("0").is_err());
        assert!(parse_midi_channel("17").is_err());
        assert!(parse_midi_channel("abc").is_err());
        assert!(parse_midi_channel("").is_err());
    }

}
