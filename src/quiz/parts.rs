//! # Take it apart
//!
//! One sound; name every part of it, the way you'd rebuild it on a synth:
//! which waveform, what's layered with it, what the filter is doing, the
//! loudness shape, any movement, any grit. Each part is scored on its own,
//! so you can see which ones your ear already gets and which it doesn't yet.
//!
//! A sound is six choices, one per [`SECTIONS`] entry. The page also gets a
//! **reference shelf**: a plain sound with each choice swapped in on its
//! own, so a wrong answer can be heard next to the right one.

use crate::lfo::LfoShape;
use crate::patch::{DriveShape, WaveKind};
use crate::quiz::{LfoSketch, LfoTo, Phrase, Register, Rng, Sketch};

/// One part of a sound, and the choices for it.
pub struct Section {
    pub name: &'static str,
    pub options: &'static [&'static str],
    /// What each option means, in the same order.
    pub hints: &'static [&'static str],
}

pub const SECTIONS: [Section; 6] = [
    Section {
        name: "Waveform",
        options: &["saw", "square", "triangle"],
        hints: &[
            "every harmonic: bright, buzzy, brassy",
            "odd harmonics only: hollow, woody, reedy",
            "faint odd harmonics: soft, flute-like, close to a sine",
        ],
    },
    Section {
        name: "Layer",
        options: &["none", "detuned copy", "sub octave"],
        hints: &[
            "one oscillator alone",
            "a second oscillator a little out of tune: churning, wide",
            "a sine an octave below: extra weight underneath",
        ],
    },
    Section {
        name: "Filter",
        options: &["open", "dark", "resonant", "envelope sweep"],
        hints: &[
            "cutoff high: everything gets through",
            "cutoff low: muffled",
            "a whistling peak at the cutoff",
            "each note starts bright and quickly closes: 'yow'",
        ],
    },
    Section {
        name: "Envelope",
        options: &["organ", "pluck", "pad"],
        hints: &[
            "on and off like a switch, full level while held",
            "hits, then dies away even while held",
            "fades in slowly, rings on after release",
        ],
    },
    Section {
        name: "Movement",
        options: &["none", "vibrato", "wobble"],
        hints: &["steady", "the pitch wavers", "the brightness pulses"],
    },
    Section {
        name: "Drive",
        options: &["none", "soft", "fold", "bitcrush"],
        hints: &[
            "clean",
            "warm, thick saturation",
            "a growling, vowel-like, hollow-metal distortion",
            "grainy, crunchy, metallic: fewer bits and a lower sample rate",
        ],
    },
];

/// A choice for each section, by index into its options.
pub type Choice = [usize; 6];

/// The plain sound every choice is a change from: saw, alone, filter open,
/// organ envelope, steady, clean. It's also where `synth match` starts.
pub const PLAIN: Choice = [0; 6];

/// Build the sound for a set of choices.
pub fn build(choice: Choice, register: Register, phrase: Phrase) -> Sketch {
    let mut s = Sketch { register, phrase, ..Sketch::default() };
    s.wave = [WaveKind::Saw, WaveKind::Square, WaveKind::Triangle][choice[0]];
    match choice[1] {
        1 => s.detune = Some(18.0),
        2 => s.sub = 0.7,
        _ => {}
    }
    (s.cutoff_hz, s.resonance) = match choice[2] {
        0 => (9000.0, 0.0),
        1 => (380.0, 0.0),
        2 => (900.0, 0.8),
        _ => {
            s.env_amount_hz = 3500.0;
            s.filter_decay_s = 0.25;
            (250.0, 0.4)
        }
    };
    (s.attack_s, s.decay_s, s.sustain, s.release_s) = match choice[3] {
        0 => (0.005, 0.0, 1.0, 0.05),
        1 => (0.002, 0.3, 0.0, 0.2),
        _ => (0.45, 0.0, 1.0, 0.7),
    };
    s.lfo = match choice[4] {
        1 => Some(LfoSketch { to: LfoTo::Pitch, shape: LfoShape::Sine, rate_hz: 5.5, depth: 0.02 }),
        // Deep enough to hear whether the filter is open or nearly shut.
        2 => {
            let depth = (s.cutoff_hz * 0.8).max(800.0);
            Some(LfoSketch { to: LfoTo::Cutoff, shape: LfoShape::Sine, rate_hz: 3.0, depth })
        }
        _ => None,
    };
    match choice[5] {
        1 => (s.drive, s.drive_amount) = (DriveShape::Soft, 6.0),
        2 => (s.drive, s.drive_amount) = (DriveShape::Fold, 3.0),
        // Bits alone barely change a steady, bright tone (the rounding error
        // repeats every cycle, so it just reshapes the harmonics); the lower
        // sample rate adds the unmistakable metallic edge.
        3 => (s.bits, s.downsample_hz) = (4, 6000.0),
        _ => {}
    }
    s
}

/// A random sound: every section chosen at random, in a random register
/// and phrase.
pub fn random(rng: &mut Rng) -> (Choice, Sketch) {
    let choice: Choice = std::array::from_fn(|i| rng.index(SECTIONS[i].options.len()));
    let sketch = build(choice, rng.pick(&[Register::Low, Register::Mid]), rng.pick(&[Phrase::Short, Phrase::Long]));
    (choice, sketch)
}

/// The reference shelf: (section, option, sound) for every option, each
/// the plain sound with only that one section changed. The long phrase,
/// so pads and movement have room.
pub fn shelf() -> Vec<(usize, usize, Sketch)> {
    let mut out = Vec::new();
    for (i, section) in SECTIONS.iter().enumerate() {
        for o in 0..section.options.len() {
            let mut choice = PLAIN;
            choice[i] = o;
            out.push((i, o, build(choice, Register::Mid, Phrase::Long)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_and_hints_line_up() {
        for s in &SECTIONS {
            assert_eq!(s.options.len(), s.hints.len(), "{}", s.name);
        }
    }

    #[test]
    fn every_combination_builds() {
        let mut rng = Rng::new(4);
        for _ in 0..50 {
            let (_, sketch) = random(&mut rng);
            let out = sketch.render();
            assert!(out.iter().all(|x| x.is_finite()));
            assert!(out.iter().any(|x| x.abs() > 0.05), "silent: {}", sketch.toml());
        }
    }

    #[test]
    fn the_shelf_changes_one_section_at_a_time() {
        let shelf = shelf();
        assert_eq!(shelf.len(), SECTIONS.iter().map(|s| s.options.len()).sum::<usize>());
        let plain = build(PLAIN, Register::Mid, Phrase::Long);
        for (i, o, sketch) in &shelf {
            assert_eq!(*o == 0, *sketch == plain, "section {i} option {o}");
        }
    }
}
