//! # Name it
//!
//! One sound, four words: which one fits? It's the vocabulary half of
//! the game, in the glossary's words.
//!
//! Each round starts from a plain sound that none of the words describe
//! (neutral: a saw, filter half open, no movement, no grit), then gives it
//! one quality, strongly. The other three choices are words that don't fit
//! the result: each [`Term`] knows how to check whether a sketch has its
//! quality ([`Term::present`]), so a wrong choice is never secretly right.
//! Afterwards you can play the sound with and without its quality.

use crate::lfo::LfoShape;
use crate::patch::{DriveShape, WaveKind};
use crate::quiz::{LfoSketch, LfoTo, Phrase, Register, Rng, Sketch};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Term {
    Bright,
    Dark,
    Hollow,
    Plucky,
    Swell,
    Resonant,
    Squelchy,
    Wobble,
    SampleHold,
    Vibrato,
    Detuned,
    Sub,
    Driven,
    Bitcrushed,
    Downsampled,
    Glide,
    Breathy,
}

impl Term {
    pub const ALL: [Term; 17] = [
        Term::Bright,
        Term::Dark,
        Term::Hollow,
        Term::Plucky,
        Term::Swell,
        Term::Resonant,
        Term::Squelchy,
        Term::Wobble,
        Term::SampleHold,
        Term::Vibrato,
        Term::Detuned,
        Term::Sub,
        Term::Driven,
        Term::Bitcrushed,
        Term::Downsampled,
        Term::Glide,
        Term::Breathy,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Term::Bright => "bright",
            Term::Dark => "dark",
            Term::Hollow => "hollow",
            Term::Plucky => "plucky",
            Term::Swell => "swell",
            Term::Resonant => "resonant",
            Term::Squelchy => "squelchy",
            Term::Wobble => "wobble",
            Term::SampleHold => "sample & hold",
            Term::Vibrato => "vibrato",
            Term::Detuned => "detuned",
            Term::Sub => "sub",
            Term::Driven => "driven",
            Term::Bitcrushed => "bitcrushed",
            Term::Downsampled => "downsampled",
            Term::Glide => "glide",
            Term::Breathy => "breathy",
        }
    }

    /// A short id for the page.
    pub fn id(self) -> String {
        self.name().replace(" & ", "_").replace(' ', "_")
    }

    /// What the word means, and the giveaway to listen for.
    pub fn means(self) -> &'static str {
        match self {
            Term::Bright => "Lots of high-frequency content: buzzy, cutting, close. The filter is wide open.",
            Term::Dark => "The highs filtered away: muffled, soft, as if through a wall. The cutoff is low.",
            Term::Hollow => {
                "Missing the even harmonics, which sounds woody or clarinet-like. A square wave instead of a saw."
            }
            Term::Plucky => "Each note hits and dies away even while the key is held: sustain at zero, short decay.",
            Term::Swell => "Each note fades in rather than starting at once: a slow amp attack.",
            Term::Resonant => "A whistling, nasal peak at the cutoff: high filter resonance.",
            Term::Squelchy => {
                "A resonant filter swept quickly down at each note's start, the 'yow' of acid bass: \
                 resonance plus a filter envelope with a short decay."
            }
            Term::Wobble => "Brightness pulsing up and down in a steady rhythm: an LFO on the cutoff.",
            Term::SampleHold => {
                "The brightness jumps between random levels in rhythm: a sample & hold LFO on the cutoff."
            }
            Term::Vibrato => "The pitch wavers up and down a little, like a singer's: an LFO on pitch.",
            Term::Detuned => "Two oscillators slightly apart in pitch, churning against each other: thick and wide.",
            Term::Sub => {
                "Extra weight an octave below the notes, felt more than heard on small speakers: a sub oscillator."
            }
            Term::Driven => {
                "Pushed into distortion: gritty, fuzzy, thicker and more compressed. A soft or hard drive stage."
            }
            Term::Bitcrushed => {
                "Grainy, crunchy, with a buzzy hiss that follows the sound: fewer bits per sample."
            }
            Term::Downsampled => {
                "A metallic, ringing, video-game grit, with odd tones that don't follow the melody: a lower sample rate."
            }
            Term::Glide => "Each note slides into the next instead of jumping: mono with portamento.",
            Term::Breathy => "A hiss of noise mixed in with the tone, like air in a flute: the noise source.",
        }
    }

    /// Its glossary entry (the anchor on glossary.html).
    pub fn glossary(self) -> &'static str {
        match self {
            Term::Bright | Term::Dark => "bright_vs_dark",
            Term::Hollow => "hollow",
            Term::Plucky => "plucky",
            Term::Swell => "swell",
            Term::Resonant => "resonant_vs_flat",
            Term::Squelchy => "squelchy___acid",
            Term::Wobble => "wobble___wub",
            Term::SampleHold => "sample___hold",
            Term::Vibrato => "vibrato",
            Term::Detuned => "detuned",
            Term::Sub => "sub___sub_bass",
            Term::Driven => "saturated___driven",
            Term::Bitcrushed => "bitcrushed",
            Term::Downsampled => "downsampled",
            Term::Glide => "glide___portamento",
            Term::Breathy => "breathy___airy",
        }
    }

    /// Whether a sketch has this quality, clearly enough to hear.
    pub fn present(self, s: &Sketch) -> bool {
        let lfo = |to: LfoTo, shapes: &[LfoShape], min_depth: f32| {
            s.lfo.as_ref().is_some_and(|l| l.to == to && shapes.contains(&l.shape) && l.depth >= min_depth)
        };
        match self {
            Term::Bright => s.cutoff_hz >= 4000.0,
            Term::Dark => s.cutoff_hz <= 500.0 && s.env_amount_hz < 500.0,
            Term::Hollow => matches!(s.wave, WaveKind::Square | WaveKind::Triangle),
            Term::Plucky => s.sustain <= 0.1 && s.decay_s <= 0.5,
            Term::Swell => s.attack_s >= 0.25,
            Term::Resonant => s.resonance >= 0.6,
            Term::Squelchy => s.resonance >= 0.6 && s.env_amount_hz >= 1500.0,
            Term::Wobble => lfo(LfoTo::Cutoff, &[LfoShape::Sine, LfoShape::Triangle], 500.0),
            Term::SampleHold => lfo(LfoTo::Cutoff, &[LfoShape::SampleHold], 500.0),
            Term::Vibrato => lfo(LfoTo::Pitch, &[LfoShape::Sine, LfoShape::Triangle], 0.008),
            Term::Detuned => s.detune.is_some_and(|c| c >= 7.0),
            Term::Sub => s.sub >= 0.3,
            Term::Driven => s.drive != DriveShape::Off && s.drive_amount >= 3.0,
            Term::Bitcrushed => (1..=6).contains(&s.bits),
            Term::Downsampled => s.downsample_hz > 0.0 && s.downsample_hz <= 6000.0,
            Term::Glide => s.glide_s.is_some_and(|g| g >= 0.06),
            Term::Breathy => s.noise >= 0.2,
        }
    }

    /// Give a sketch this quality, strongly.
    fn apply(self, s: &mut Sketch, rng: &mut Rng) {
        match self {
            Term::Bright => s.cutoff_hz = rng.log_range(6000.0, 10_000.0).round(),
            Term::Dark => s.cutoff_hz = rng.log_range(250.0, 400.0).round(),
            Term::Hollow => s.wave = WaveKind::Square,
            Term::Plucky => {
                s.attack_s = 0.002;
                s.decay_s = rng.range(0.15, 0.3);
                s.sustain = 0.0;
                s.release_s = 0.15;
            }
            Term::Swell => {
                s.attack_s = rng.range(0.4, 0.6);
                s.phrase = Phrase::Long;
            }
            Term::Resonant => s.resonance = rng.range(0.75, 0.9),
            Term::Squelchy => {
                s.resonance = rng.range(0.75, 0.88);
                s.cutoff_hz = rng.log_range(250.0, 450.0).round();
                s.env_amount_hz = rng.range(2500.0, 4000.0).round();
                s.filter_decay_s = rng.range(0.15, 0.3);
            }
            Term::Wobble => {
                let depth = (s.cutoff_hz * 0.8).round();
                s.lfo =
                    Some(LfoSketch { to: LfoTo::Cutoff, shape: LfoShape::Sine, rate_hz: rng.range(2.0, 5.0), depth });
            }
            Term::SampleHold => {
                let depth = (s.cutoff_hz * 0.8).round();
                s.lfo = Some(LfoSketch {
                    to: LfoTo::Cutoff,
                    shape: LfoShape::SampleHold,
                    rate_hz: rng.range(6.0, 10.0),
                    depth,
                });
            }
            Term::Vibrato => {
                s.lfo = Some(LfoSketch {
                    to: LfoTo::Pitch,
                    shape: LfoShape::Sine,
                    rate_hz: rng.range(5.0, 6.5),
                    depth: rng.range(0.015, 0.025),
                });
            }
            Term::Detuned => s.detune = Some(rng.range(15.0, 25.0).round()),
            Term::Sub => s.sub = rng.range(0.6, 0.8),
            Term::Driven => {
                s.drive = rng.pick(&[DriveShape::Soft, DriveShape::Hard]);
                s.drive_amount = rng.range(5.0, 9.0).round();
            }
            Term::Bitcrushed => s.bits = rng.pick(&[3, 4, 5]),
            Term::Downsampled => s.downsample_hz = rng.range(2000.0, 4000.0).round(),
            Term::Glide => s.glide_s = Some(rng.range(0.12, 0.2)),
            Term::Breathy => s.noise = rng.range(0.25, 0.4),
        }
    }
}

/// A plain sound none of the [`Term`]s describe (a test checks that).
fn neutral(rng: &mut Rng) -> Sketch {
    Sketch {
        register: rng.pick(&[Register::Low, Register::Mid]),
        phrase: rng.pick(&[Phrase::Short, Phrase::Long]),
        wave: WaveKind::Saw,
        cutoff_hz: rng.log_range(900.0, 2200.0).round(),
        resonance: rng.range(0.1, 0.3),
        attack_s: 0.01,
        decay_s: 0.3,
        sustain: 0.75,
        release_s: 0.2,
        ..Sketch::default()
    }
}

/// One question: the sound, four words to choose from (the answer among
/// them), and the same sound without its quality, for comparison.
pub struct NameRound {
    pub term: Term,
    pub options: Vec<Term>,
    pub sound: Sketch,
    pub without: Sketch,
}

pub fn round(rng: &mut Rng, term: Term) -> NameRound {
    let base = neutral(rng);
    let mut sound = base.clone();
    term.apply(&mut sound, rng);
    // A glide needs mono and overlapping notes to be heard at all, so the
    // comparison is the same mono legato line with the glide set to zero:
    // only the slide differs.
    let without = match term {
        Term::Glide => Sketch { glide_s: Some(0.0), ..base },
        // A swell plays the long phrase; so does its comparison.
        _ => Sketch { phrase: sound.phrase, ..base },
    };
    let mut wrong: Vec<Term> = Term::ALL.into_iter().filter(|t| !t.present(&sound)).collect();
    rng.shuffle(&mut wrong);
    let mut options: Vec<Term> = wrong.into_iter().take(3).chain([term]).collect();
    rng.shuffle(&mut options);
    NameRound { term, options, sound, without }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_neutral_sound_has_none_of_the_qualities() {
        let mut rng = Rng::new(1);
        for _ in 0..200 {
            let s = neutral(&mut rng);
            let present: Vec<_> = Term::ALL.iter().filter(|t| t.present(&s)).collect();
            assert!(present.is_empty(), "{present:?} in {s:?}");
        }
    }

    #[test]
    fn every_round_has_its_quality_and_three_wrong_choices_that_are_really_wrong() {
        let mut rng = Rng::new(2);
        for term in Term::ALL {
            for _ in 0..20 {
                let r = round(&mut rng, term);
                assert!(term.present(&r.sound), "{term:?} not present after applying it");
                assert!(!term.present(&r.without), "{term:?} still present in the comparison");
                assert_eq!(r.options.len(), 4);
                assert!(r.options.contains(&term));
                for o in r.options.iter().filter(|&&o| o != term) {
                    assert!(!o.present(&r.sound), "{o:?} is offered as wrong but fits the {term:?} sound");
                }
            }
        }
    }
}
