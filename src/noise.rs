//! # Noise
//!
//! **White noise** is a new random value every sample, with no pattern at
//! all. Because nothing repeats, it has no pitch; and because every
//! frequency is equally likely to be in there, its spectrum is flat, the way
//! white light contains every color. It sounds like steam, surf, or a radio
//! between stations.
//!
//! On a synth it's raw material for anything that isn't a clean tone: the
//! breath in a flute patch, the snap of a snare, wind, the hiss of a hi-hat.
//! Run through a filter, it becomes "colored": a low-pass makes a rumble, a
//! resonant filter makes a whistling, pitched wind.
//!
//! ## How the analog circuit did it
//!
//! Analog synths amplified the random jitter of electrons in a transistor
//! junction or diode, which is naturally white noise. Electronics are noisy;
//! the noise generator just turned that up instead of suppressing it.
//!
//! ## How ours works
//!
//! Computers can't make true randomness cheaply, so we use a
//! **pseudo-random** generator: a tiny formula whose output looks random but
//! is fully determined by a starting number, the **seed**. Ours is
//! *xorshift*: shift the bits of a 32-bit number a few places, mix them back
//! in with XOR, and repeat. It takes a few nanoseconds, never allocates, and
//! repeats only after about 4 billion samples (over a day of audio). The
//! same seed always gives the same noise, which keeps tests and renders
//! repeatable.

use crate::signal::{Ctx, Signal};

/// White noise from a xorshift generator. Output is uniform in −1..1.
#[derive(Debug, Clone)]
pub struct WhiteNoise {
    state: u32,
}

/// White noise starting from `seed`. Different seeds give different
/// (but equally white) noise.
pub fn white_noise(seed: u32) -> WhiteNoise {
    // Xorshift gets stuck at zero forever, so nudge a zero seed.
    WhiteNoise { state: if seed == 0 { 0x9E37_79B9 } else { seed } }
}

impl WhiteNoise {
    /// The next pseudo-random 32-bit number.
    fn next_u32(&mut self) -> u32 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.state = x;
        x
    }
}

impl Signal for WhiteNoise {
    fn next(&mut self, _ctx: &Ctx) -> f32 {
        // Scale 0..=u32::MAX to −1..=1.
        self.next_u32() as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::render;
    use crate::signal::Ctx;

    const RATE: f32 = 48_000.0;

    #[test]
    fn noise_is_bounded_and_zero_mean() {
        let s = render(&mut white_noise(1), &Ctx::new(RATE), 1.0);
        assert!(s.iter().all(|x| x.abs() <= 1.0));
        let mean = s.iter().sum::<f32>() / s.len() as f32;
        let rms = (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt();
        assert!(mean.abs() < 0.02, "mean {mean}");
        assert!((0.5..=0.65).contains(&rms), "rms {rms}");
    }

    #[test]
    fn noise_is_flat() {
        let s = render(&mut white_noise(7), &Ctx::new(RATE), 1.0);
        let spec = crate::plot::spectrum_db(&s, RATE);
        let avg = |lo: f32, hi: f32| {
            let band: Vec<f32> = spec.iter().filter(|(hz, _)| (lo..hi).contains(hz)).map(|&(_, db)| db).collect();
            band.iter().sum::<f32>() / band.len() as f32
        };
        let (low, high) = (avg(200.0, 2_000.0), avg(5_000.0, 15_000.0));
        assert!((low - high).abs() < 3.0, "low band {low:.1} dB, high band {high:.1} dB");
    }

    #[test]
    fn same_seed_same_noise() {
        let ctx = Ctx::new(RATE);
        assert_eq!(render(&mut white_noise(3), &ctx, 0.01), render(&mut white_noise(3), &ctx, 0.01));
        assert_ne!(render(&mut white_noise(3), &ctx, 0.01), render(&mut white_noise(4), &ctx, 0.01));
    }
}
