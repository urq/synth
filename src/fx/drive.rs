//! # Bus drive: distorting everything at once
//!
//! A patch's `[drive]` distorts each voice on its own, before the voices
//! are mixed. **Bus drive** distorts the mix: every note, together, through
//! one shaper. (A *bus* is a mixing desk's term for a path that several
//! sounds are summed into.) French electro, Justice above all, runs whole
//! chords, basses and even full tracks through distortion like this.
//!
//! It sounds different because distortion isn't linear (see
//! [`crate::distort`]). Bend one note and you get its harmonics. Bend two
//! notes *together* and you also get new tones at the sums and differences
//! of their frequencies, and of their harmonics: **intermodulation**.
//!
//! - A **fifth** (frequencies in a 3:2 ratio, say 200 and 300 Hz) makes new
//!   tones at 100, 400, 500 Hz...: all whole multiples of 100 Hz, the note an
//!   octave below the root. They line up with the chord, so it gets thicker
//!   and heavier but stays clean. That's why rock guitarists play
//!   **power chords** (root and fifth) through distortion.
//! - A **major third** (5:4, say 200 and 250 Hz) makes tones at multiples of
//!   50 Hz, two octaves below the root: far more of them, packed close
//!   together, many out of key. And a synth's notes are tuned in equal
//!   temperament, a little away from the pure 5:4, so those tones also beat
//!   against each other. Full chords through bus drive go gritty and
//!   grinding: the Justice sound.
//!
//! Distortion also makes things louder, and louder fools the ear into
//! hearing "better". Hold 9 in the play window to hear the sound without
//! the bus drive, and judge the character rather than the volume.

use crate::distort::{fold, hard_clip};
use crate::output::soft_clip;
use crate::patch::DriveShape;

/// Which shaper the mix goes through, and how hard it's pushed.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct DriveSettings {
    pub shape: DriveShape,
    /// Gain into the shaper: 1 barely touches it, 4 is gritty, 20 wrecked.
    pub amount: f32,
}

impl Default for DriveSettings {
    /// Off; switching a shape on without an amount gives a gritty 4.
    fn default() -> Self {
        Self { shape: DriveShape::Off, amount: 4.0 }
    }
}

impl DriveSettings {
    pub const OFF: Self = Self { shape: DriveShape::Off, amount: 4.0 };

    /// One sample through the shaper.
    pub fn process(&self, x: f32) -> f32 {
        let a = self.amount;
        match self.shape {
            DriveShape::Off => x,
            DriveShape::Soft => soft_clip(x * a),
            DriveShape::Hard => hard_clip(x * a),
            DriveShape::Fold => fold(x * a),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plot::spectrum_db;

    const RATE: f32 = 48_000.0;

    /// A second of two sines at `a` and `b` Hz, through `drive` together or
    /// one at a time (summed after).
    fn two_notes(a: f32, b: f32, drive: DriveSettings, together: bool) -> Vec<f32> {
        let sine = |hz: f32, i: usize| 0.25 * (std::f32::consts::TAU * hz * i as f32 / RATE).sin();
        (0..48_000)
            .map(|i| {
                if together {
                    drive.process(sine(a, i) + sine(b, i))
                } else {
                    drive.process(sine(a, i)) + drive.process(sine(b, i))
                }
            })
            .collect()
    }

    /// The level at `hz` in a spectrum, in dB.
    fn level_at(s: &[f32], hz: f32) -> f32 {
        spectrum_db(s, RATE).into_iter().filter(|(f, _)| (f - hz).abs() < 1.5).map(|(_, db)| db).fold(-200.0, f32::max)
    }

    #[test]
    fn off_changes_nothing() {
        assert_eq!(DriveSettings::OFF.process(0.3), 0.3);
        assert_eq!(DriveSettings::default().process(-0.7), -0.7);
    }

    #[test]
    fn driving_notes_together_adds_tones_neither_has_alone() {
        // 200 and 300 Hz. Each sine through a soft clipper alone gains only
        // odd harmonics of itself (600, 1000, 900, 1500 Hz...). Together,
        // the clipper makes intermodulation tones such as 2×300 − 200 = 400 Hz.
        let drive = DriveSettings { shape: DriveShape::Soft, amount: 4.0 };
        let apart = level_at(&two_notes(200.0, 300.0, drive, false), 400.0);
        let together = level_at(&two_notes(200.0, 300.0, drive, true), 400.0);
        assert!(together > apart + 40.0, "400 Hz: apart {apart:.0} dB, together {together:.0} dB");
    }

    #[test]
    fn output_stays_in_range() {
        for shape in [DriveShape::Soft, DriveShape::Hard, DriveShape::Fold] {
            let d = DriveSettings { shape, amount: 20.0 };
            assert!((-100..=100).map(|i| d.process(i as f32 / 50.0)).all(|y| y.abs() <= 1.0), "{shape:?}");
        }
    }
}
