//! # Computer keyboard → notes
//!
//! The home row is the white keys and the row above is the black keys, laid
//! out like a piano (the usual layout in trackers and DAWs):
//!
//! ```text
//!   W E   T Y U
//!  A S D F G H J K
//!  C D E F G A B C
//! ```
//!
//! `Z` and `X` shift down and up an octave. `Space` releases every note, a
//! "panic button" for a note left stuck on. The window tells us which keys
//! are down *right now*, once per frame; comparing with the previous frame
//! gives presses and releases, and holding a key (which would otherwise
//! auto-repeat) produces nothing new.

use std::collections::{BTreeMap, HashSet};

use minifb::Key;

use crate::event::NoteEvent;

/// A computer keyboard can't sense how hard a key was hit, so every note
/// gets the same velocity.
pub const VELOCITY: f32 = 0.8;

const DEFAULT_OCTAVE: i32 = 4;
const OCTAVES: std::ops::RangeInclusive<i32> = 0..=8;

/// Semitones above the octave's C for each playing key.
pub fn key_to_semitone(key: Key) -> Option<i32> {
    Some(match key {
        Key::A => 0,
        Key::W => 1,
        Key::S => 2,
        Key::E => 3,
        Key::D => 4,
        Key::F => 5,
        Key::T => 6,
        Key::G => 7,
        Key::Y => 8,
        Key::H => 9,
        Key::U => 10,
        Key::J => 11,
        Key::K => 12,
        _ => return None,
    })
}

/// Turns "which keys are down this frame" into note on/off events.
pub struct KeyTracker {
    octave: i32,
    /// Every key that was down last frame, for spotting new presses.
    down: HashSet<Key>,
    /// Playing keys that are sounding, and the MIDI note each one started.
    /// Remembering the note means an octave shift while holding a key still
    /// releases the note that key actually played.
    sounding: BTreeMap<u8, Key>,
}

impl Default for KeyTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyTracker {
    /// Starts at octave 4, so `A` plays middle C (key 60).
    pub fn new() -> Self {
        Self { octave: DEFAULT_OCTAVE, down: HashSet::new(), sounding: BTreeMap::new() }
    }

    pub fn octave(&self) -> i32 {
        self.octave
    }

    /// Compare this frame's held keys with last frame's and emit what changed.
    pub fn update(&mut self, now_down: &[Key]) -> Vec<NoteEvent> {
        let mut events = Vec::new();
        let now: HashSet<Key> = now_down.iter().copied().collect();

        // Releases first, so releasing one key and pressing another in the
        // same frame ends the old note before starting the new one.
        let released: Vec<u8> = self.sounding.iter().filter(|(_, k)| !now.contains(k)).map(|(&n, _)| n).collect();
        for note in released {
            self.sounding.remove(&note);
            events.push(NoteEvent::Off { key: note });
        }

        for &key in now_down.iter().filter(|k| !self.down.contains(k)) {
            match key {
                Key::Space => {
                    let silenced = std::mem::take(&mut self.sounding);
                    events.extend(silenced.into_keys().map(|key| NoteEvent::Off { key }));
                }
                Key::Z => self.octave = (self.octave - 1).max(*OCTAVES.start()),
                Key::X => self.octave = (self.octave + 1).min(*OCTAVES.end()),
                _ => {
                    if let Some(semi) = key_to_semitone(key) {
                        let note = (12 * (self.octave + 1) + semi).clamp(0, 127) as u8;
                        if self.sounding.insert(note, key).is_none() {
                            events.push(NoteEvent::On { key: note, velocity: VELOCITY });
                        }
                    }
                }
            }
        }
        self.down = now;
        events
    }

    /// Release every sounding note, e.g. when the window loses focus and
    /// would otherwise never hear the key-ups.
    pub fn release_all(&mut self) -> Vec<NoteEvent> {
        self.down.clear();
        std::mem::take(&mut self.sounding).into_keys().map(|key| NoteEvent::Off { key }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use minifb::Key;

    fn on(key: u8) -> NoteEvent {
        NoteEvent::On { key, velocity: VELOCITY }
    }

    #[test]
    fn press_and_release_emit_events() {
        let mut t = KeyTracker::new();
        assert_eq!(t.update(&[Key::A]), vec![on(60)]);
        assert_eq!(t.update(&[]), vec![NoteEvent::Off { key: 60 }]);
    }

    #[test]
    fn holding_does_not_repeat() {
        let mut t = KeyTracker::new();
        assert_eq!(t.update(&[Key::A]), vec![on(60)]);
        assert_eq!(t.update(&[Key::A]), vec![]);
    }

    #[test]
    fn octave_shift() {
        let mut t = KeyTracker::new();
        t.update(&[Key::X]);
        t.update(&[]);
        assert_eq!(t.update(&[Key::A]), vec![on(72)]);
    }

    #[test]
    fn octave_shift_while_holding_releases_the_original_note() {
        let mut t = KeyTracker::new();
        t.update(&[Key::A]);
        t.update(&[Key::A, Key::X]);
        assert_eq!(t.update(&[]), vec![NoteEvent::Off { key: 60 }]);
    }

    #[test]
    fn chord_three_keys() {
        let mut t = KeyTracker::new();
        assert_eq!(t.update(&[Key::A, Key::D, Key::G]), vec![on(60), on(64), on(67)]);
    }

    #[test]
    fn focus_loss_releases_all() {
        let mut t = KeyTracker::new();
        t.update(&[Key::A, Key::D]);
        assert_eq!(t.release_all(), vec![NoteEvent::Off { key: 60 }, NoteEvent::Off { key: 64 }]);
        assert_eq!(t.release_all(), vec![]);
    }

    #[test]
    fn space_releases_everything() {
        let mut t = KeyTracker::new();
        t.update(&[Key::A, Key::D]);
        assert_eq!(
            t.update(&[Key::A, Key::D, Key::Space]),
            vec![NoteEvent::Off { key: 60 }, NoteEvent::Off { key: 64 }]
        );
        // Still-held keys don't restart until pressed again.
        assert_eq!(t.update(&[Key::A, Key::D]), vec![]);
        assert_eq!(t.update(&[]), vec![]);
        assert_eq!(t.update(&[Key::A]), vec![on(60)]);
    }

    #[test]
    fn black_keys_map_to_sharps() {
        let mut t = KeyTracker::new();
        assert_eq!(t.update(&[Key::W]), vec![on(61)]);
    }
}
