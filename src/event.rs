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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_to_freq_a4_c4() {
        assert_eq!(key_to_freq(69), 440.0);
        assert!((key_to_freq(60) - 261.63).abs() < 0.01, "{}", key_to_freq(60));
    }
}
