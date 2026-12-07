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

/// A one-pole **high-pass** filter: the opposite of [`OnePole`]. It keeps
/// what's above the cutoff and removes what's below, by subtracting the
/// low-pass's output from the input: whatever the low-pass lets through is
/// exactly what the high-pass takes away. 6 dB per octave, like its twin.
/// Hi-hats are noise with the lows taken away like this.
#[derive(Debug, Clone)]
pub struct HighPass<S, C> {
    input: S,
    cutoff: C,
    z: f32,
}

/// High-pass `input` at `cutoff_hz`.
pub fn highpass<S: Signal, C: Signal>(input: S, cutoff_hz: C) -> HighPass<S, C> {
    HighPass { input, cutoff: cutoff_hz, z: 0.0 }
}

impl<S: Signal, C: Signal> Signal for HighPass<S, C> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let x = self.input.next(ctx);
        let g = one_pole_coeff(self.cutoff.next(ctx), ctx.sample_rate);
        self.z += g * (x - self.z);
        x - self.z
    }
}

// ── The Moog ladder ─────────────────────────────────────────────────────────
//
// # The Moog ladder filter
//
// Robert Moog's 1965 patent: four low-pass stages built from matched pairs of
// transistors, stacked like the rungs of a ladder, with the output fed back
// to the input. It's the sound of the Minimoog, and the reason "Moog bass"
// is a phrase.
//
// ## Four poles: 24 dB per octave
//
// Each rung is a one-pole low-pass like the one above, and each one cuts
// another 6 dB per octave above the cutoff, so four in a row cut 24. That
// steep slope is why the ladder sounds *thick* rather than merely dull: it
// leaves the harmonics below the cutoff nearly untouched and removes those
// above it decisively, so sweeping the cutoff changes the character of the
// sound instead of just its brightness.
//
// ## Feedback: resonance
//
// The output is subtracted from the input:
//
//   stages_input = x − k × output
//
// At most frequencies this just takes a bit of level away. But at the cutoff,
// the four stages together delay the signal by exactly half a cycle, which
// flips it upside down, so subtracting it *adds* it. Frequencies right at the
// cutoff get reinforced on every trip around the loop: a peak forms there,
// singing out over the rest of the sound. That's **resonance**, also called
// emphasis (the Minimoog's knob) or Q.
//
// Four stages each pass ¼ of the signal at the cutoff (−3 dB each, four times
// over is −12 dB, a quarter), so when the feedback amount k reaches 4 the loop
// exactly makes up for that loss. Anything at the cutoff then sustains itself
// forever: the filter **self-oscillates**, producing a pure sine at the cutoff
// with no input at all. Our resonance knob runs 0 to 1, where 1 means k = 4.
//
// A side effect players know well: more resonance means less bass, because
// the feedback subtracts low frequencies too. The real Moog does this, so ours
// does.
//
// ## Saturation: why the tanh
//
// With heavy resonance the signal circulating in the loop can grow huge. In
// the real circuit the transistors run out of range and round the peaks off
// smoothly, which keeps self-oscillation at a steady level and gives the
// filter its warm, slightly overdriven character when pushed. We copy that
// with `tanh`, a curve that's straight near zero and bends gently toward a
// ceiling (the soft clipper from step 1). It sits where the feedback rejoins
// the input, which is where the circuit's transistors would saturate.
//
// ## The digital model
//
// The obvious digital version (four one-poles, with last sample's output fed
// back) gets the tuning wrong: that one-sample delay in the loop throws off
// both the cutoff and the self-oscillation point, badly at high cutoffs. We
// use a **zero-delay feedback** (ZDF, or "topology-preserving transform")
// ladder after Vadim Zavalishin's *The Art of VA Filter Design*:
//
// - Each stage is a trapezoidal one-pole, where `g = tan(π·fc / fs)`. The
//   `tan` "pre-warps" the cutoff so it lands exactly where asked, even close
//   to Nyquist.
// - Each stage's output is `y = G·input + (1 − G)·state`, with `G = g/(1+g)`.
//   Chaining four, the final output is `G⁴·input + S`, where `S` collects
//   what the four stored states contribute. Because the input itself depends
//   on the output (`x − k·out`), that's an equation with `out` on both sides,
//   and we solve it directly:  `out = (G⁴·x + S) / (1 + k·G⁴)`.
// - That predicted output sets the feedback, the saturator shapes it, and the
//   four stages then run for real and update their states.
//
// Solving the loop exactly, instead of waiting a sample, keeps the cutoff
// where it should be and k = 4 the threshold at every cutoff.

/// How hard the signal must push before the saturator bends. Large enough
/// that normal levels pass almost untouched; the curve only bites when
/// resonance builds the loop signal up.
const HEADROOM: f32 = 3.0;

/// A Moog-style 4-pole (24 dB/octave) resonant low-pass filter.
///
/// `cutoff` is in Hz (kept within 20 Hz to 45% of the sample rate) and
/// `resonance` runs from 0 (none) to 1 (the edge of self-oscillation),
/// allowed up to 1.1. Both are signals, so both can be modulated.
#[derive(Debug, Clone)]
pub struct Ladder<S, C, R> {
    input: S,
    cutoff: C,
    resonance: R,
    /// Each stage's stored state (its "capacitor").
    stages: [f32; 4],
}

/// A Moog-style ladder low-pass on `input`. See [`Ladder`].
pub fn ladder<S: Signal, C: Signal, R: Signal>(input: S, cutoff_hz: C, resonance: R) -> Ladder<S, C, R> {
    Ladder { input, cutoff: cutoff_hz, resonance, stages: [0.0; 4] }
}

impl<S: Signal, C: Signal, R: Signal> Signal for Ladder<S, C, R> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let x = self.input.next(ctx);
        let fc = self.cutoff.next(ctx).clamp(20.0, 0.45 * ctx.sample_rate);
        let k = 4.0 * self.resonance.next(ctx).clamp(0.0, 1.1);

        let g = (std::f32::consts::PI * fc / ctx.sample_rate).tan();
        let big_g = g / (1.0 + g);

        // What the stored states contribute to the final output: each
        // stage's (1 − G)·state, passed through the stages after it.
        let s = self.stages.iter().fold(0.0, |acc, &st| acc * big_g + (1.0 - big_g) * st);
        let g4 = big_g.powi(4);
        let predicted = (g4 * x + s) / (1.0 + k * g4);

        // Feedback, softly limited where the real transistors would saturate.
        let mut signal = HEADROOM * ((x - k * predicted) / HEADROOM).tanh();

        // Run the four trapezoidal one-pole stages.
        for st in &mut self.stages {
            let v = big_g * (signal - *st);
            let y = v + *st;
            *st = y + v;
            signal = y;
        }
        signal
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

    fn ladder_gain(hz: f32, res: f32) -> f32 {
        gain_db_at(move |s| s.ladder(1000.0, res).boxed(), hz, RATE)
    }

    #[test]
    fn ladder_passes_lows() {
        let g = ladder_gain(50.0, 0.0);
        assert!(g.abs() <= 1.0, "{g:.2} dB at 50 Hz");
    }

    #[test]
    fn ladder_slope_24db_per_octave() {
        let drop = ladder_gain(4000.0, 0.0) - ladder_gain(8000.0, 0.0);
        assert!((20.0..=28.0).contains(&drop), "{drop:.2} dB per octave");
    }

    #[test]
    fn resonance_makes_a_peak() {
        let (flat, resonant) = (ladder_gain(1000.0, 0.0), ladder_gain(1000.0, 0.9));
        assert!(resonant >= flat + 6.0, "at cutoff: res 0 {flat:.1} dB, res 0.9 {resonant:.1} dB");
    }

    #[test]
    fn full_resonance_self_oscillates() {
        // One click, then silence. Past full resonance the filter keeps
        // ringing on its own, as a sine at the cutoff.
        let ctx = crate::signal::Ctx::new(RATE);
        let mut f = ladder(Impulse(true), 1000.0, 1.05);
        let out: Vec<f32> = (0..2 * RATE as usize).map(|_| f.next(&ctx)).collect();
        let second = &out[RATE as usize..];
        let rms = (second.iter().map(|x| x * x).sum::<f32>() / second.len() as f32).sqrt();
        assert!(rms > 0.01, "rms {rms} in the second second");
        let spec = crate::plot::spectrum_db(second, RATE);
        let (hz, _) = spec.into_iter().fold((0.0, f32::MIN), |a, b| if b.1 > a.1 { b } else { a });
        assert!((900.0..=1100.0).contains(&hz), "rings at {hz} Hz");
    }

    #[test]
    fn ladder_never_explodes() {
        // Worst case: beyond full resonance, full-scale saw, cutoff swept
        // across the whole range.
        let ctx = crate::signal::Ctx::new(RATE);
        let n = 4 * RATE as usize;
        let mut i = 0usize;
        let sweep = std::iter::from_fn(move || {
            i += 1;
            Some(20.0 * 1000f32.powf(i as f32 / n as f32))
        });
        let mut f = ladder(crate::osc::saw(110.0), FromIter(sweep), 1.1);
        for _ in 0..n {
            let y = f.next(&ctx);
            assert!(y.is_finite() && y.abs() < 4.0, "output {y}");
        }
    }

    /// 1.0 on the first sample, then silence.
    struct Impulse(bool);
    impl Signal for Impulse {
        fn next(&mut self, _: &crate::signal::Ctx) -> f32 {
            std::mem::replace(&mut self.0, false) as u8 as f32
        }
    }

    /// Any iterator of numbers as a signal.
    struct FromIter<I>(I);
    impl<I: Iterator<Item = f32> + Send> Signal for FromIter<I> {
        fn next(&mut self, _: &crate::signal::Ctx) -> f32 {
            self.0.next().unwrap_or(0.0)
        }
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
