//! # What changed? (A/B)
//!
//! Two versions of one sound, with a single setting turned. You say which
//! setting, and which way. It's the skill behind every patch tweak: hearing
//! "that's too dark" rather than "something's off".
//!
//! Each [`AbSet`] is one base sound plus five versions of it, each with one
//! [`Param`] turned up. Any pair (base, turned-up) is a question, played in
//! either order: up-then-base asks "B has less of it". The other pairs from
//! the same set are what a wrong answer would have sounded like, so the page
//! can play you your guess next to the real answer.

use crate::patch::{DriveShape, WaveKind};
use crate::quiz::{Register, Rng, Sketch};

/// The settings this game turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Param {
    Cutoff,
    Resonance,
    Attack,
    Detune,
    Drive,
}

/// How many difficulty levels there are: 1 has big differences, 3 small.
pub const LEVELS: u8 = 3;

impl Param {
    pub const ALL: [Param; 5] = [Param::Cutoff, Param::Resonance, Param::Attack, Param::Detune, Param::Drive];

    /// A short id for the page.
    pub fn id(self) -> &'static str {
        match self {
            Param::Cutoff => "cutoff",
            Param::Resonance => "resonance",
            Param::Attack => "attack",
            Param::Detune => "detune",
            Param::Drive => "drive",
        }
    }

    /// The setting's name in a patch file.
    pub fn setting(self) -> &'static str {
        match self {
            Param::Cutoff => "[filter] cutoff_hz",
            Param::Resonance => "[filter] resonance",
            Param::Attack => "[amp_env] attack_s",
            Param::Detune => "[[oscs]] detune_cents",
            Param::Drive => "[drive] amount",
        }
    }

    /// How B sounds when it has more of this than A.
    pub fn more(self) -> &'static str {
        match self {
            Param::Cutoff => "brighter",
            Param::Resonance => "more resonant",
            Param::Attack => "slower attack",
            Param::Detune => "more detuned",
            Param::Drive => "more driven",
        }
    }

    /// How B sounds when it has less.
    pub fn less(self) -> &'static str {
        match self {
            Param::Cutoff => "darker",
            Param::Resonance => "less resonant",
            Param::Attack => "faster attack",
            Param::Detune => "less detuned",
            Param::Drive => "cleaner",
        }
    }

    /// What to listen for.
    pub fn listen(self) -> &'static str {
        match self {
            Param::Cutoff => {
                "The filter cutoff sets how much top end gets through. Listen to the fizz and edge: \
                 the brighter one sounds closer and buzzier, the darker one muffled, as if behind a wall."
            }
            Param::Resonance => {
                "Resonance boosts a narrow band right at the cutoff. Listen for a whistling, nasal \
                 or vocal peak riding on the sound, like someone singing 'eeow' inside it."
            }
            Param::Attack => {
                "Attack is how long each note takes to reach full volume. Listen to the very start \
                 of each note: a fast attack hits at once, a slower one fades or bows in."
            }
            Param::Detune => {
                "Two oscillators slightly out of tune with each other beat against each other. Listen \
                 for a slow churning or chorus-like shimmer, and a wider, thicker sound."
            }
            Param::Drive => {
                "Drive pushes the sound into a distortion stage, adding harmonics. Listen for grit, \
                 fuzz and a denser, more compressed sound, especially in the upper mids."
            }
        }
    }

    /// The glossary term that demonstrates it (its anchor on glossary.html).
    pub fn glossary(self) -> &'static str {
        match self {
            Param::Cutoff => "bright_vs_dark",
            Param::Resonance => "resonant_vs_flat",
            Param::Attack => "punchy_vs_soft",
            Param::Detune => "detuned",
            Param::Drive => "saturated___driven",
        }
    }

    /// Turn this setting up by the step for `level` (1–3).
    fn raise(self, s: &mut Sketch, level: u8) {
        let i = (level.clamp(1, LEVELS) - 1) as usize;
        match self {
            Param::Cutoff => s.cutoff_hz *= [4.0, 2.0, 1.41][i],
            Param::Resonance => s.resonance += [0.55, 0.32, 0.18][i],
            Param::Attack => s.attack_s = [0.3, 0.12, 0.05][i],
            Param::Detune => s.detune = Some(s.detune.unwrap_or(0.0) + [25.0, 12.0, 6.0][i]),
            Param::Drive => s.drive_amount = [8.0, 4.0, 2.5][i],
        }
    }
}

/// One base sound and a version of it with each [`Param`] turned up.
pub struct AbSet {
    pub level: u8,
    pub base: Sketch,
    /// In [`Param::ALL`] order.
    pub raised: Vec<(Param, Sketch)>,
}

/// A random base sound, set up so that every [`Param`] is audible when
/// turned: two oscillators (so detune has something to beat against), a
/// filter partly closed (so there's room to open it and something for
/// resonance to ring on), a fast attack, and a light soft drive.
fn base(rng: &mut Rng) -> Sketch {
    Sketch {
        register: rng.pick(&[Register::Low, Register::Mid]),
        wave: rng.pick(&[WaveKind::Saw, WaveKind::Square]),
        detune: Some(rng.range(0.0, 3.0).round()),
        cutoff_hz: rng.log_range(450.0, 1800.0).round(),
        resonance: (rng.range(0.05, 0.3) * 100.0).round() / 100.0,
        attack_s: 0.005,
        decay_s: 0.3,
        sustain: 0.8,
        release_s: 0.15,
        drive: DriveShape::Soft,
        drive_amount: 1.0,
        ..Sketch::default()
    }
}

pub fn set(rng: &mut Rng, level: u8) -> AbSet {
    let base = base(rng);
    let raised = Param::ALL
        .iter()
        .map(|&p| {
            let mut s = base.clone();
            p.raise(&mut s, level);
            (p, s)
        })
        .collect();
    AbSet { level, base, raised }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quiz::toml_diff;

    #[test]
    fn each_version_changes_exactly_one_setting() {
        let mut rng = Rng::new(3);
        for level in 1..=LEVELS {
            let s = set(&mut rng, level);
            for (param, sketch) in &s.raised {
                let diff = toml_diff(&s.base.toml(), &sketch.toml());
                assert_eq!(diff.len(), 1, "{param:?} at level {level}: {diff:?}");
            }
        }
    }

    #[test]
    fn higher_levels_make_smaller_changes() {
        let cutoff = |level| {
            let s = set(&mut Rng::new(9), level);
            s.raised[0].1.cutoff_hz / s.base.cutoff_hz
        };
        assert!(cutoff(1) > cutoff(2) && cutoff(2) > cutoff(3));
    }

    #[test]
    fn a_brighter_version_measures_brighter() {
        // Spectral centroid: the "center of mass" of the spectrum.
        fn centroid(s: &[f32]) -> f32 {
            let spec = crate::plot::spectrum_db(s, crate::quiz::RATE);
            let (num, den) = spec.iter().fold((0.0, 0.0), |(n, d), &(f, db)| {
                let p = 10f32.powf(db / 10.0);
                (n + f * p, d + p)
            });
            num / den
        }
        let s = set(&mut Rng::new(5), 2);
        assert!(centroid(&s.raised[0].1.render()) > centroid(&s.base.render()) * 1.1);
    }
}
