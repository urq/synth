//! # Distortion: dirt on purpose
//!
//! Every effect so far has been *linear*: double the input and the output
//! doubles, so a sine stays a sine and only gets louder or quieter.
//! Distortion breaks that on purpose. It bends the waveform, and a bent
//! waveform is no longer a pure set of the input's frequencies: it gains
//! new **harmonics**. That's why distortion makes sounds thicker, brighter,
//! more aggressive, even with the filter closed.
//!
//! Four ways to do it, from gentle to wrecked:
//!
//! - **Soft clipping** (`.soft_clip()`, in [`crate::output`]): peaks are
//!   rounded off smoothly, like an overdriven tube amp or tape. Mostly odd
//!   harmonics, falling away gently: warm grit.
//! - **Hard clipping** ([`hard_clip`]): anything past ±1 is chopped flat.
//!   Push a sine hard enough and it becomes a square, with a square's
//!   bright, buzzy harmonics. Fuzz pedals live here.
//! - **Wavefolding** ([`fold`]): anything past ±1 is *reflected* back
//!   instead of chopped, so the harder you push, the more times the wave
//!   folds over on itself, each fold adding new wiggles. The sound changes
//!   character as the drive changes, which is why modern growl basses sweep
//!   the drive the way older synths swept the filter.
//! - **Bitcrushing and downsampling** ([`crush`], [`Downsample`]): instead
//!   of bending the wave, make it *coarse*. Bitcrushing allows only a few
//!   loudness steps (real audio uses 65,536; 3 bits allows 8), turning
//!   smooth curves into staircases: a fizzy, crunchy noise. Downsampling
//!   holds each value for a while, as if the sample rate were much lower,
//!   so harmonics fold back as aliasing (step 5's ghost tones, now on
//!   purpose): a metallic, early-video-game sound.
//!
//! The way to push a signal "hard" is to turn it up before the shaper:
//! `.scale(8.0).hard_clip()`. The bigger the gain, the more of the wave is
//! past ±1 and the more it's bent. That gain is called **drive**.
//!
//! One catch: the new harmonics can land above Nyquist and alias, just like
//! a naive oscillator's. Hard clipping and folding make the most. Commercial
//! distortion plugins **oversample** (run the shaper at several times the
//! sample rate, then filter) to reduce it. We don't, so heavy drive on high
//! notes picks up some digital fizz; on basses, the subject here, it's
//! mostly hidden.

use crate::signal::{Ctx, Signal};

/// Chop anything past ±1 flat.
pub fn hard_clip(x: f32) -> f32 {
    x.clamp(-1.0, 1.0)
}

/// Reflect anything past ±1 back inward, as many times as it takes: a
/// triangle wave of the input. Inside ±1 the signal is untouched.
pub fn fold(x: f32) -> f32 {
    // Map x so each 4-unit stretch is one up-and-down of a triangle that
    // passes through (−1, −1), (1, 1) and (3, −1).
    let t = (x + 1.0) / 4.0;
    4.0 * (t - (t + 0.5).floor()).abs() - 1.0
}

/// Round to one of the steps `bits` bits allow: 2^bits levels across ±1.
pub fn crush(x: f32, bits: u32) -> f32 {
    let steps = (1u32 << bits.clamp(1, 24).saturating_sub(1)) as f32;
    (x * steps).round() / steps
}

/// A signal through [`hard_clip`]. See [`crate::signal::SignalExt::hard_clip`].
#[derive(Debug, Clone)]
pub struct HardClip<S> {
    pub(crate) input: S,
}

impl<S: Signal> Signal for HardClip<S> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        hard_clip(self.input.next(ctx))
    }
}

/// A signal through [`fold`]. See [`crate::signal::SignalExt::fold`].
#[derive(Debug, Clone)]
pub struct Fold<S> {
    pub(crate) input: S,
}

impl<S: Signal> Signal for Fold<S> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        fold(self.input.next(ctx))
    }
}

/// A signal through [`crush`]. See [`crate::signal::SignalExt::bitcrush`].
#[derive(Debug, Clone)]
pub struct Bitcrush<S> {
    pub(crate) input: S,
    pub(crate) bits: u32,
}

impl<S: Signal> Signal for Bitcrush<S> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        crush(self.input.next(ctx), self.bits)
    }
}

/// Holds each sample until it's time for the next one at a lower rate. See
/// [`crate::signal::SignalExt::downsample`].
#[derive(Debug, Clone)]
pub struct Downsample<S> {
    pub(crate) input: S,
    pub(crate) rate_hz: f32,
    /// How far through the current hold, 0..1; a new value at 1.
    pub(crate) phase: f32,
    pub(crate) held: f32,
}

impl<S: Signal> Signal for Downsample<S> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        // The input keeps running every sample (filters and envelopes need
        // to); we just only look at it now and then.
        let x = self.input.next(ctx);
        self.phase += self.rate_hz / ctx.sample_rate;
        if self.phase >= 1.0 {
            self.phase -= self.phase.floor();
            self.held = x;
        }
        self.held
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::osc::sine;
    use crate::plot::spectrum_db;
    use crate::signal::{Ctx, Signal, SignalExt};

    const RATE: f32 = 48_000.0;

    fn run(mut s: impl Signal, n: usize) -> Vec<f32> {
        let ctx = Ctx::new(RATE);
        (0..n).map(|_| s.next(&ctx)).collect()
    }

    /// Level in dB of the strongest bin within 5 Hz of `hz`.
    fn level_at(samples: &[f32], hz: f32) -> f32 {
        spectrum_db(samples, RATE)
            .into_iter()
            .filter(|(f, _)| (f - hz).abs() < 5.0)
            .map(|(_, db)| db)
            .fold(-200.0, f32::max)
    }

    #[test]
    fn hard_clip_flattens_peaks() {
        assert_eq!(hard_clip(3.0), 1.0);
        assert_eq!(hard_clip(-3.0), -1.0);
        assert_eq!(hard_clip(0.5), 0.5, "below the ceiling, nothing changes");
    }

    #[test]
    fn fold_reflects_past_the_edges() {
        assert!((fold(0.3) - 0.3).abs() < 1e-6, "inside ±1, nothing changes");
        assert!((fold(1.5) - 0.5).abs() < 1e-6, "half a unit past +1 folds back to 0.5");
        assert!((fold(3.0) + 1.0).abs() < 1e-6, "two units past, all the way down to −1");
        assert!((fold(-1.5) + 0.5).abs() < 1e-6, "the same on the negative side");
        assert!((-100..=100).all(|i| fold(i as f32 / 3.0).abs() <= 1.0 + 1e-6), "always within ±1");
    }

    #[test]
    fn bitcrush_leaves_only_a_few_levels() {
        let out = run(sine(220.0).bitcrush(3), 4800);
        let mut levels: Vec<i32> = out.iter().map(|x| (x * 1000.0).round() as i32).collect();
        levels.sort_unstable();
        levels.dedup();
        assert!(levels.len() <= 9, "3 bits: at most 2³ + 1 levels, found {}", levels.len());
        assert!(levels.len() >= 5, "but a sine should still visit most of them");
    }

    #[test]
    fn downsample_holds_each_value() {
        let out = run(sine(220.0).downsample(1000.0), 48_000);
        let changes = out.windows(2).filter(|w| w[0] != w[1]).count();
        assert!((995..=1001).contains(&changes), "1000 new values a second, got {changes}");
    }

    #[test]
    fn shaping_adds_harmonics() {
        // A pure 200 Hz sine has nothing at 600 Hz (its 3rd harmonic).
        let clean = run(sine(200.0), 48_000);
        assert!(level_at(&clean, 600.0) < -80.0);
        for (name, shaped) in [
            ("soft", run(sine(200.0).scale(4.0).soft_clip(), 48_000)),
            ("hard", run(sine(200.0).scale(4.0).hard_clip(), 48_000)),
            ("fold", run(sine(200.0).scale(2.0).fold(), 48_000)),
        ] {
            assert!(level_at(&shaped, 600.0) > -30.0, "{name}: driving it should create a 3rd harmonic");
        }
    }
}
