//! # Glide (portamento)
//!
//! Instead of jumping straight to a new note, the pitch **slides** there,
//! like a trombone or a singer sliding between notes. On a Minimoog lead it's
//! half the character: phrases swoop and scoop rather than step.
//!
//! The Minimoog's glide is an RC circuit again (a capacitor smoothing the
//! keyboard's pitch voltage), so it moves **exponentially**: quickly at
//! first, easing into the target. And because the keyboard voltage is
//! 1 volt per *octave*, the smoothing happens in octaves, not Hz: gliding
//! up an octave takes as long as gliding down one, and the slide sounds even
//! to the ear (pitch, like loudness, is heard in ratios).
//!
//! So we do exactly that: track the pitch as `log2(Hz)` (octaves), move it a
//! fixed fraction of the remaining distance each sample, convert back. The
//! glide time is when it has covered 99.9% of the distance, the same
//! "settled" convention as the envelopes. Most of the audible slide happens
//! in the first quarter of that time.

use crate::signal::{Ctx, Signal};

/// What's left of the distance when the glide time is up: 0.1%.
const SETTLED: f32 = 0.001;

/// Smooths a stream of target frequencies into a sliding pitch.
#[derive(Debug, Clone)]
pub struct Glide {
    /// The current pitch, in octaves (log2 of Hz).
    current: f32,
    time_s: f32,
}

impl Glide {
    /// A glide taking `time_s` seconds to (99.9%) arrive. 0 means no glide.
    pub fn new(time_s: f32) -> Self {
        Self { current: 440f32.log2(), time_s: time_s.max(0.0) }
    }

    /// Go straight to `hz` without sliding (a fresh note after silence).
    pub fn jump_to(&mut self, hz: f32) {
        self.current = hz.log2();
    }

    /// One sample of sliding toward `target_hz`; returns the current Hz.
    pub fn next(&mut self, target_hz: f32, sample_rate: f32) -> f32 {
        let target = target_hz.log2();
        if self.time_s <= 0.0 {
            self.current = target;
        } else {
            let c = SETTLED.powf(1.0 / (self.time_s * sample_rate));
            self.current = target + (self.current - target) * c;
        }
        self.current.exp2()
    }
}

/// A frequency signal with glide applied. See [`crate::signal::SignalExt::glide`].
#[derive(Debug, Clone)]
pub struct Glided<S> {
    pub(crate) input: S,
    pub(crate) glide: Glide,
    /// Whether any sample has been made yet: the very first note starts on
    /// its pitch rather than sliding in from the glide's default.
    pub(crate) started: bool,
}

impl<S: Signal> Signal for Glided<S> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let target = self.input.next(ctx);
        if !self.started {
            self.glide.jump_to(target);
            self.started = true;
        }
        self.glide.next(target, ctx.sample_rate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    #[test]
    fn glided_signal_slides_between_notes() {
        use crate::signal::{note, Ctx, Signal, SignalExt};
        let mut pitch = note().glide(0.1);
        let mut ctx = Ctx { freq: 220.0, ..Ctx::new(RATE) };
        assert_eq!(pitch.next(&ctx), 220.0, "the first note starts on pitch, not sliding in from somewhere");
        ctx.freq = 440.0;
        let path: Vec<f32> = (0..(0.2 * RATE) as usize).map(|_| pitch.next(&ctx)).collect();
        assert!(path[0] < 230.0, "a new note doesn't jump");
        let t = path.iter().position(|&hz| cents(hz, 440.0) <= 1.0).unwrap() as f32 / RATE;
        assert!((0.09..=0.11).contains(&t), "arrives at the glide time, got {t:.4} s");
    }

    fn cents(a: f32, b: f32) -> f32 {
        1200.0 * (a / b).log2().abs()
    }

    #[test]
    fn glide_reaches_target() {
        let mut g = Glide::new(0.1);
        g.jump_to(220.0);
        let path: Vec<f32> = (0..(0.2 * RATE) as usize).map(|_| g.next(440.0, RATE)).collect();
        let arrived = path.iter().position(|&hz| cents(hz, 440.0) <= 1.0).expect("never arrived");
        let t = arrived as f32 / RATE;
        assert!((0.09..=0.11).contains(&t), "within 1 cent at {t:.4} s");
    }

    #[test]
    fn glide_is_exponential_in_pitch() {
        // Like an RC circuit, it covers most of the distance early: the
        // halfway pitch (311 Hz, half an octave up from 220) comes after only
        // ~10% of the glide time, then it eases into the target.
        let mut g = Glide::new(0.1);
        g.jump_to(220.0);
        let path: Vec<f32> = (0..(0.2 * RATE) as usize).map(|_| g.next(440.0, RATE)).collect();
        let halfway = path.iter().position(|&hz| hz >= 311.13).unwrap() as f32 / RATE;
        assert!((0.007..=0.013).contains(&halfway), "halfway at {halfway:.4} s");
        assert!(path.windows(2).all(|w| w[1] >= w[0]), "rises steadily, never overshoots");
    }

    #[test]
    fn zero_glide_is_instant() {
        let mut g = Glide::new(0.0);
        g.jump_to(220.0);
        assert_eq!(g.next(440.0, RATE), 440.0);
    }

    #[test]
    fn glide_down_works_too() {
        let mut g = Glide::new(0.05);
        g.jump_to(880.0);
        for _ in 0..(0.1 * RATE) as usize {
            g.next(110.0, RATE);
        }
        assert!(cents(g.next(110.0, RATE), 110.0) < 1.0);
    }
}
