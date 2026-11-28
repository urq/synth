//! # Note events
//!
//! Whatever plays the synth (the computer keyboard, a MIDI file, eventually
//! a MIDI keyboard) gets turned into these few events. Notes are identified
//! by **MIDI key numbers**: 0 to 127, one per piano key, with middle C = 60
//! and the A above it = 69. Using the MIDI numbering from the start means the
//! keyboard and MIDI files speak the same language.

/// Something that happened to a note.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NoteEvent {
    /// A key went down. `velocity` is how hard, from 0.0 to 1.0.
    On { key: u8, velocity: f32 },
    /// A key came up.
    Off { key: u8 },
    /// Release everything (e.g. the window lost focus).
    AllOff,
}

/// The frequency of a MIDI key in Hz, in standard tuning (A4 = 440 Hz).
///
/// Each key is one **semitone**, and 12 semitones make an octave, which
/// doubles the frequency. So each semitone multiplies the frequency by the
/// 12th root of 2 (≈ 1.0595), and we count semitones away from A4 = key 69.
pub fn key_to_freq(key: u8) -> f32 {
    440.0 * 2f32.powf((key as f32 - 69.0) / 12.0)
}

/// Parse a note name like `"A4"`, `"C#3"` or `"Eb2"` into a MIDI key.
///
/// Octave numbers follow the usual convention where middle C is C4 (key 60)
/// and each octave starts at C. Returns `None` for anything unrecognized or
/// outside the MIDI range 0–127.
pub fn key_from_name(name: &str) -> Option<u8> {
    let mut chars = name.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    let base = match letter {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest = chars.as_str();
    let (accidental, octave) = match rest.chars().next()? {
        '#' => (1, &rest[1..]),
        'b' => (-1, &rest[1..]),
        _ => (0, rest),
    };
    let octave: i32 = octave.parse().ok()?;
    let key = 12 * (octave + 1) + base + accidental;
    u8::try_from(key).ok().filter(|&k| k <= 127)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_name_parsing() {
        assert_eq!(key_from_name("A4"), Some(69));
        assert_eq!(key_from_name("C3"), Some(48));
        assert_eq!(key_from_name("Eb3"), Some(51));
        assert_eq!(key_from_name("C#3"), Some(49));
        assert_eq!(key_from_name("c-1"), Some(0));
        assert_eq!(key_from_name("H2"), None);
        assert_eq!(key_from_name("C"), None);
    }

    #[test]
    fn key_to_freq_a4_c4() {
        assert_eq!(key_to_freq(69), 440.0);
        assert!((key_to_freq(60) - 261.63).abs() < 0.01, "{}", key_to_freq(60));
    }
}
