//! # Splits and layers: more than one patch at once
//!
//! A **zone** is a patch assigned to a range of keys. Stage keyboards use
//! zones two ways:
//!
//! - a **split** divides the keyboard: your left hand plays one patch (say
//!   a bass) and your right hand another (a lead or pad). The key where it
//!   divides, the **split point**, belongs to the upper zone, as on most
//!   synths: split at C4 and C4 is the lowest note of the upper patch.
//! - a **layer** stacks patches on the same keys, so every note plays both
//!   (a pad doubling a piano, a sub under a lead).
//!
//! Both fall out of the same rule: each note goes to every zone whose range
//! contains it. Ranges that meet make a split; ranges that overlap make a
//! layer.
//!
//! Each zone has its own [`Engine`], so each keeps its own voices, mono or
//! poly mode and glide: a mono gliding lead over a poly bass just works.
//! A zone can also shift its notes by octaves, since a split leaves each
//! hand only part of the keyboard: with the lower zone shifted down an
//! octave, the bass sits where a bass belongs while your hand plays in the
//! middle of the keys.

use std::ops::RangeInclusive;

use crate::engine::{Engine, PreparedPatch};
use crate::event::NoteEvent;
use crate::output::soft_clip;

/// One patch, the keys that play it, and how many octaves to shift them.
pub struct Zone {
    keys: RangeInclusive<u8>,
    octave: i8,
    engine: Engine,
}

impl Zone {
    pub fn new(engine: Engine, keys: RangeInclusive<u8>, octave: i8) -> Self {
        Self { keys, octave, engine }
    }

    /// The key this zone's engine should play for `key`, if the key is in
    /// its range and the shift doesn't push it off the end of MIDI's 0–127.
    fn map(&self, key: u8) -> Option<u8> {
        if !self.keys.contains(&key) {
            return None;
        }
        u8::try_from(key as i16 + 12 * self.octave as i16).ok().filter(|&k| k <= 127)
    }
}

/// Several zones playing together. See the module docs.
pub struct Zones {
    zones: Vec<Zone>,
}

impl Zones {
    pub fn new(zones: Vec<Zone>) -> Self {
        Self { zones }
    }

    /// A split at `split_key`: `lower` below it, `upper` from it upward,
    /// each shifted by its own number of octaves.
    pub fn split(
        lower: PreparedPatch,
        upper: PreparedPatch,
        split_key: u8,
        lower_octave: i8,
        upper_octave: i8,
        sample_rate: f32,
    ) -> Self {
        // Key 0 (C−1) is below any real keyboard; splitting there would leave
        // the lower zone no keys at all.
        let split_key = split_key.max(1);
        Self::new(vec![
            Zone::new(Engine::new(lower, sample_rate), 0..=split_key - 1, lower_octave),
            Zone::new(Engine::new(upper, sample_rate), split_key..=127, upper_octave),
        ])
    }

    /// Send a note to every zone it belongs to. A note-off finds the same
    /// zones and shifted key as its note-on did, since ranges and shifts
    /// never change while playing.
    pub fn handle(&mut self, ev: NoteEvent) {
        for zone in &mut self.zones {
            match ev {
                NoteEvent::On { key, velocity } => {
                    if let Some(key) = zone.map(key) {
                        zone.engine.handle(NoteEvent::On { key, velocity });
                    }
                }
                NoteEvent::Off { key } => {
                    if let Some(key) = zone.map(key) {
                        zone.engine.handle(NoteEvent::Off { key });
                    }
                }
                NoteEvent::AllOff => zone.engine.handle(NoteEvent::AllOff),
            }
        }
    }

    /// Every zone's output, summed. Each engine already soft-clips its own
    /// output, so two loud zones could add up to ±2; one more soft clip
    /// brings the sum back within ±1.
    pub fn next_sample(&mut self) -> f32 {
        soft_clip(self.zones.iter_mut().map(|z| z.engine.next_sample()).sum())
    }

    /// Set the tempo in every zone.
    pub fn set_tempo(&mut self, bpm: f32) {
        for zone in &mut self.zones {
            zone.engine.set_tempo(bpm);
        }
    }

    /// Give zone `zone` a new patch, returning whichever patch is no longer
    /// needed (the old one, or the new one if there's no such zone) so it
    /// can be dropped off the audio thread.
    pub fn swap_patch(&mut self, zone: usize, patch: PreparedPatch) -> Option<PreparedPatch> {
        match self.zones.get_mut(zone) {
            Some(z) => Some(z.engine.swap_patch(patch)),
            None => Some(patch),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::NoteEvent::{AllOff, Off, On};
    use crate::patch::{EnvParams, OscParams, Patch, WaveKind};

    const RATE: f32 = 48_000.0;

    fn sine() -> PreparedPatch {
        PreparedPatch::new(&Patch {
            oscs: vec![OscParams { wave: WaveKind::Sine, ..OscParams::default() }],
            amp_env: EnvParams { attack_s: 0.005, decay_s: 0.0, sustain: 1.0, release_s: 0.05 },
            ..Patch::default()
        })
    }

    /// Split at middle C (key 60), with optional octave shifts.
    fn split(lower_octave: i8, upper_octave: i8) -> Zones {
        Zones::split(sine(), sine(), 60, lower_octave, upper_octave, RATE)
    }

    fn on(key: u8) -> NoteEvent {
        On { key, velocity: 1.0 }
    }

    #[test]
    fn notes_go_to_their_zone() {
        let mut z = split(0, 0);
        z.handle(on(48));
        z.handle(on(59));
        assert_eq!(z.zones[0].engine.held_keys(), vec![48, 59], "below the split: lower zone");
        z.handle(on(60));
        z.handle(on(72));
        assert_eq!(z.zones[1].engine.held_keys(), vec![60, 72], "the split key itself starts the upper zone");
        assert_eq!(z.zones[0].engine.held_keys(), vec![48, 59], "and the lower zone is untouched");
    }

    #[test]
    fn octave_shift_moves_notes_and_still_releases_them() {
        let mut z = split(-1, 1);
        z.handle(on(48));
        z.handle(on(64));
        assert_eq!(z.zones[0].engine.held_keys(), vec![36], "lower zone plays an octave down");
        assert_eq!(z.zones[1].engine.held_keys(), vec![76], "upper zone plays an octave up");
        z.handle(Off { key: 48 });
        z.handle(Off { key: 64 });
        assert!(z.zones.iter().all(|zone| zone.engine.held_keys().is_empty()), "offs are shifted the same way");
    }

    #[test]
    fn notes_shifted_off_the_keyboard_are_dropped() {
        let mut z = split(0, 1);
        z.handle(on(120)); // + an octave = 132, past MIDI's top key, 127
        z.handle(Off { key: 120 });
        assert_eq!(z.zones[1].engine.active_voices(), 0);
    }

    #[test]
    fn overlapping_zones_layer() {
        let mut z = Zones::new(vec![
            Zone::new(Engine::new(sine(), RATE), 0..=127, 0),
            Zone::new(Engine::new(sine(), RATE), 48..=127, 0),
        ]);
        z.handle(on(60));
        assert_eq!((z.zones[0].engine.held_keys(), z.zones[1].engine.held_keys()), (vec![60], vec![60]), "both play");
        z.handle(on(40));
        assert_eq!(z.zones[1].engine.held_keys(), vec![60], "below 48 only the first zone plays");
    }

    #[test]
    fn all_off_reaches_every_zone() {
        let mut z = split(0, 0);
        z.handle(on(40));
        z.handle(on(70));
        z.handle(AllOff);
        assert!(z.zones.iter().all(|zone| zone.engine.held_keys().is_empty()));
    }

    #[test]
    fn output_stays_bounded() {
        let mut z = split(0, 0);
        for key in [36, 40, 43, 48, 52, 55, 60, 64, 67, 72, 76, 79] {
            z.handle(on(key));
        }
        let out: Vec<f32> = (0..24_000).map(|_| z.next_sample()).collect();
        assert!(out.iter().all(|x| x.abs() <= 1.0), "two full zones still fit in ±1");
        assert!(out.iter().any(|x| x.abs() > 0.1), "and make sound");
    }

    #[test]
    fn tempo_reaches_every_zone() {
        let mut z = split(0, 0);
        z.set_tempo(100.0);
        assert!(z.zones.iter().all(|zone| zone.engine.tempo() == 100.0));
    }

    #[test]
    fn swap_patch_targets_one_zone() {
        let mut z = split(0, 0);
        assert!(z.swap_patch(1, sine()).is_some(), "the replaced patch comes back to be dropped");
        assert!(z.swap_patch(5, sine()).is_some(), "no such zone: the new patch comes back unused");
    }
}
