//! # Oscillators: where sound starts
//!
//! An oscillator makes a wave that repeats at a steady rate. The number of
//! repeats per second is its **frequency** in hertz (Hz), and the ear hears
//! frequency as pitch: 440 Hz is the A above middle C, 880 Hz is the A an
//! octave higher. Doubling the frequency always raises the pitch one octave.
//!
//! ## How the analog circuit did it
//!
//! A classic analog oscillator charges a capacitor with a steady current, so
//! its voltage rises in a straight line. When the voltage hits a threshold a
//! switch dumps the charge and the ramp starts again. That rise-and-reset
//! *is* the oscillator; how fast the capacitor charges sets the pitch.
//!
//! ## How ours works: the phase accumulator
//!
//! We keep a number called the **phase** that tracks how far through one
//! cycle the wave is: 0.0 is the start, 0.5 is halfway, and at 1.0 it wraps
//! back to 0.0. It's the digital twin of that charging capacitor.
//!
//! Each sample, the phase moves forward by `freq / sample_rate`. At 440 Hz
//! and 44,100 samples per second that's about 0.00998, so it takes ~100
//! samples to complete a cycle, and 440 cycles fit into each second.
//!
//! To turn phase into sound we feed it through a shape. For a sine wave the
//! shape is `sin(2π · phase)`: one full turn of the circle per cycle. Later
//! we'll feed the same phase into other shapes (saw, square, triangle).
//!
//! A sine is the purest possible tone: a single frequency with no overtones.
//! It sounds soft and flute-like, and it's the building block every other
//! sound can be described in terms of.

use std::f32::consts::TAU;

use crate::signal::{Ctx, Signal};

/// Where an oscillator gets its pitch from.
///
/// Temporary: once we have combinators, any signal will be able to drive
/// pitch, so modulation (vibrato, glide) falls out for free.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Freq {
    /// Follow the note being played (`ctx.freq`).
    Note,
    /// A fixed frequency in Hz.
    Hz(f32),
}

impl Freq {
    fn hz(self, ctx: &Ctx) -> f32 {
        match self {
            Freq::Note => ctx.freq,
            Freq::Hz(hz) => hz,
        }
    }
}

/// A sine-wave oscillator.
#[derive(Debug, Clone)]
pub struct Sine {
    /// Position within the current cycle, always in `[0, 1)`.
    phase: f32,
    freq: Freq,
}

/// A sine wave at the given frequency, starting at phase 0.
pub fn sine(freq: Freq) -> Sine {
    Sine { phase: 0.0, freq }
}

impl Signal for Sine {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let out = (TAU * self.phase).sin();
        // Advance, then wrap back into [0, 1). `floor` rather than `-= 1.0`
        // so a frequency above the sample rate can't leave phase out of range.
        self.phase += self.freq.hz(ctx) / ctx.sample_rate;
        self.phase -= self.phase.floor();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::render;
    use crate::signal::{testutil::zero_crossings, Ctx};

    fn crossings_at(sample_rate: f32) -> usize {
        let out = render(&mut sine(Freq::Hz(440.0)), &Ctx::new(sample_rate), 1.0);
        zero_crossings(&out)
    }

    #[test]
    fn sine_has_correct_pitch_44k() {
        let n = crossings_at(44_100.0);
        assert!((878..=882).contains(&n), "got {n} crossings");
    }

    #[test]
    fn sine_has_correct_pitch_48k() {
        let n = crossings_at(48_000.0);
        assert!((878..=882).contains(&n), "got {n} crossings");
    }

    #[test]
    fn sine_amplitude_is_unit() {
        let out = render(&mut sine(Freq::Hz(440.0)), &Ctx::new(48_000.0), 1.0);
        let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!((0.99..=1.0).contains(&peak), "peak {peak}");
    }
}
