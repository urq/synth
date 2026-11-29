//! # LFOs: a hand that keeps turning a knob
//!
//! An **LFO** (low-frequency oscillator) is an oscillator running too slowly
//! to hear, usually somewhere between once every few seconds and about 20
//! times a second. Instead of being listened to, it's plugged into some
//! *other* part's input and moves it up and down for you, rhythmically:
//!
//! | plugged into   | you hear                                    |
//! |----------------|---------------------------------------------|
//! | pitch          | **vibrato**: a singer's or violinist's warble |
//! | volume         | **tremolo**: a pulsing, like a Fender amp   |
//! | filter cutoff  | **wah / wub**: the sound opens and closes   |
//!
//! Three settings: **rate** (how fast), **depth** (how far it pushes, which
//! we get by scaling its output), and **shape**: a smooth sine for vibrato,
//! a square for a trill or on/off chop, a saw for a repeating rise, and
//! **sample-and-hold**, which jumps to a new random level each cycle and
//! holds it: the "computer burbling" sound of countless sci-fi soundtracks.
//!
//! ## Control voltage: why this needs no new machinery
//!
//! On an analog modular synth there's one currency: voltage. An audio
//! oscillator outputs a fast-wiggling voltage you hear; an LFO outputs a
//! slow one; an envelope outputs a slow rise-and-fall. Any of them can be
//! patched into any input. We built the same thing: oscillators, envelopes
//! and filters already take *signals* for their pitch, level and cutoff, so
//! an LFO is just one more signal. Vibrato is
//!
//! ```text
//! saw(transpose(note(), lfo(LfoShape::Sine, 5.0).scale(0.02)))
//! ```
//!
//! "a saw whose pitch is the note, moved ±0.02 octaves by a 5 Hz sine".
//!
//! ## Why the shapes are naive
//!
//! Aliasing comes from harmonics above Nyquist. At 5 Hz, even a square's
//! thousandth harmonic is only 5 kHz, and the LFO is never heard directly
//! anyway, so the simple exact shapes are fine here.

use std::f32::consts::TAU;

use crate::noise::{white_noise, WhiteNoise};
use crate::signal::{Ctx, Signal};

/// The shape of the LFO's cycle. All run from −1 to +1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LfoShape {
    Sine,
    Triangle,
    /// Rises from −1 to +1, then drops back.
    Saw,
    /// +1 for the first half of each cycle, −1 for the second.
    Square,
    /// A new random level at the start of each cycle, held until the next.
    SampleHold,
}

/// A low-frequency oscillator. Output runs from −1 to +1; scale it for depth.
#[derive(Debug, Clone)]
pub struct Lfo {
    shape: LfoShape,
    rate_hz: f32,
    /// Position in the current cycle, in `[0, 1)`.
    phase: f32,
    /// The current sample-and-hold level.
    held: f32,
    rng: WhiteNoise,
}

/// An LFO of the given shape, cycling `rate_hz` times a second.
pub fn lfo(shape: LfoShape, rate_hz: f32) -> Lfo {
    let mut rng = white_noise(0x5eed);
    let held = rng.next(&Ctx::new(1.0));
    Lfo { shape, rate_hz, phase: 0.0, held, rng }
}

impl Lfo {
    /// Change speed. The phase carries on, so the output doesn't jump.
    pub fn set_rate(&mut self, rate_hz: f32) {
        self.rate_hz = rate_hz;
    }

    pub fn set_shape(&mut self, shape: LfoShape) {
        self.shape = shape;
    }
}

impl Signal for Lfo {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let p = self.phase;
        let out = match self.shape {
            LfoShape::Sine => (TAU * p).sin(),
            LfoShape::Triangle => 1.0 - 4.0 * ((p + 0.25).fract() - 0.5).abs(),
            LfoShape::Saw => 2.0 * p - 1.0,
            LfoShape::Square => {
                if p < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            LfoShape::SampleHold => self.held,
        };
        self.phase += self.rate_hz / ctx.sample_rate;
        if self.phase >= 1.0 {
            self.phase -= self.phase.floor();
            // A new cycle: sample a fresh random level and hold it.
            self.held = self.rng.next(ctx);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::render;
    use crate::signal::{testutil::zero_crossings, Ctx};

    const RATE: f32 = 48_000.0;
    const SHAPES: [LfoShape; 5] =
        [LfoShape::Sine, LfoShape::Triangle, LfoShape::Saw, LfoShape::Square, LfoShape::SampleHold];

    #[test]
    fn lfo_rate_is_correct() {
        let s = render(&mut lfo(LfoShape::Sine, 5.0), &Ctx::new(RATE), 1.0);
        let n = zero_crossings(&s);
        assert!((9..=11).contains(&n), "{n} crossings for 5 Hz");
    }

    #[test]
    fn lfo_range() {
        for shape in SHAPES {
            let s = render(&mut lfo(shape, 3.0), &Ctx::new(RATE), 1.0);
            assert!(s.iter().all(|x| (-1.0..=1.0).contains(x)), "{shape:?} out of range");
            assert!(s.iter().any(|&x| x.abs() > 0.3), "{shape:?} barely moves");
        }
    }

    #[test]
    fn sample_hold_steps() {
        let s = render(&mut lfo(LfoShape::SampleHold, 4.0), &Ctx::new(RATE), 1.0);
        let changes = s.windows(2).filter(|w| w[0] != w[1]).count();
        assert!((3..=5).contains(&changes), "{changes} steps in 1 s at 4 Hz");
    }

    #[test]
    fn set_rate_changes_speed_without_jumping() {
        let ctx = Ctx::new(RATE);
        let mut l = lfo(LfoShape::Sine, 1.0);
        let before: Vec<f32> = (0..1000).map(|_| l.next(&ctx)).collect();
        l.set_rate(10.0);
        let after: Vec<f32> = (0..1000).map(|_| l.next(&ctx)).collect();
        let jump = (after[0] - before[999]).abs();
        assert!(jump < 0.01, "jumped {jump} when the rate changed");
    }
}
