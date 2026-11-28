//! # Filters: the "subtractive" in subtractive synthesis
//!
//! A filter changes the *balance* of frequencies in a sound. A **low-pass**
//! filter lets low frequencies through and turns high ones down, so it
//! makes a sound darker, duller, more muffled, like hearing music through a
//! wall. Its main setting is the **cutoff frequency**: roughly where "let
//! through" turns into "turn down". Sweep the cutoff and a bright saw goes
//! from buzzy to mellow to a dull thud; sweep it while a note plays and you
//! get the classic synth "wow".
//!
//! On a spectrum plot this is easy to see: the harmonics to the left of the
//! cutoff are untouched, and those to the right slope away. Subtractive
//! synthesis is exactly this: start with a harmonically rich wave and carve
//! harmonics away.
//!
//! ## The simplest filter: one pole
//!
//! Imagine the output as something that *chases* the input but can only move
//! part of the way each sample:
//!
//! ```text
//! y = y + g × (x − y)          x = input, y = output, g between 0 and 1
//! ```
//!
//! If the input changes slowly (a low frequency), the output keeps up easily
//! and the sound passes through unchanged. If the input wiggles fast (a high
//! frequency), the output can't keep up: by the time it has moved a little
//! toward the peak, the input has turned around. The fast wiggles come out
//! smaller. That's a low-pass filter in one line. It's also the same
//! "move a fraction of the way" step the envelope used, applied to audio.
//!
//! `g` sets how quickly the output follows, and therefore the cutoff:
//!
//! ```text
//! g = 1 − e^(−2π · cutoff / sample_rate)
//! ```
//!
//! The formula comes from matching the analog circuit's behavior (below),
//! and putting the sample rate in it means the cutoff stays put in Hz at
//! any sample rate.
//!
//! ## How the analog circuit did it
//!
//! A resistor feeding a capacitor: the **RC filter**. The capacitor's voltage
//! (the output) can only change as fast as current flows through the
//! resistor, and that current is proportional to the difference between
//! input and output: exactly `g × (x − y)`. The cutoff is `1 / (2π·R·C)`.
//!
//! ## Reading a filter: cutoff and slope
//!
//! - At the cutoff, the level is down **3 dB** (to about 71%), by convention.
//! - Above it, the level falls by a fixed number of dB per octave: the
//!   **slope**. One pole gives **6 dB per octave**: each doubling of
//!   frequency halves the amplitude. Gentle: it softens a sound rather than
//!   transforming it.
//!
//! The "pole" is the math name for one stage of this kind of smoothing.
//! Stack four of them and the slope steepens to 24 dB per octave, which is
//! the next step: the Moog ladder filter.

use crate::signal::{Ctx, Signal};

/// A one-pole low-pass filter. The cutoff is itself a signal, so it can be
/// fixed (`one_pole(saw, 800.0)`) or moved by an envelope or LFO.
#[derive(Debug, Clone)]
pub struct OnePole<S, C> {
    input: S,
    cutoff: C,
    /// The output, carried from one sample to the next: the filter's memory
    /// (the charge on the capacitor).
    z: f32,
}

/// Low-pass `input` at `cutoff_hz`.
pub fn one_pole<S: Signal, C: Signal>(input: S, cutoff_hz: C) -> OnePole<S, C> {
    OnePole { input, cutoff: cutoff_hz, z: 0.0 }
}

/// How far the output moves toward the input each sample, for a cutoff in Hz.
/// The cutoff is kept between 1 Hz and Nyquist, where the formula makes sense.
pub(crate) fn one_pole_coeff(cutoff_hz: f32, sample_rate: f32) -> f32 {
    let fc = cutoff_hz.clamp(1.0, sample_rate / 2.0);
    1.0 - (-std::f32::consts::TAU * fc / sample_rate).exp()
}

impl<S: Signal, C: Signal> Signal for OnePole<S, C> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let x = self.input.next(ctx);
        let g = one_pole_coeff(self.cutoff.next(ctx), ctx.sample_rate);
        self.z += g * (x - self.z);
        self.z
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signal::{testutil::gain_db_at, SignalExt};

    const RATE: f32 = 48_000.0;

    fn one_pole_gain(hz: f32) -> f32 {
        gain_db_at(|s| one_pole(s, 1000.0).boxed(), hz, RATE)
    }

    #[test]
    fn one_pole_passes_lows() {
        let g = one_pole_gain(50.0);
        assert!(g.abs() <= 0.5, "{g:.2} dB at 50 Hz");
    }

    #[test]
    fn one_pole_minus_3db_at_cutoff() {
        let g = one_pole_gain(1000.0);
        assert!((g + 3.0).abs() <= 1.0, "{g:.2} dB at the 1 kHz cutoff");
    }

    #[test]
    fn one_pole_slope_6db_per_octave() {
        let drop = one_pole_gain(4000.0) - one_pole_gain(8000.0);
        assert!((5.0..=7.0).contains(&drop), "{drop:.2} dB per octave");
    }

    #[test]
    fn coefficient_is_sample_rate_independent() {
        // Same cutoff, different rates: same −3 dB point.
        for rate in [44_100.0, 96_000.0] {
            let g = gain_db_at(|s| one_pole(s, 1000.0).boxed(), 1000.0, rate);
            assert!((g + 3.0).abs() <= 1.0, "{rate} Hz: {g:.2} dB");
        }
    }
}
