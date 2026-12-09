//! # Bell EQ: boosting or cutting one band
//!
//! An **equalizer** turns some frequencies up or down and leaves the rest
//! alone. The most common kind of band is the **bell** (or *peaking*) band,
//! named after the shape it draws on a frequency graph: a smooth hill (a
//! boost) or valley (a cut) centred on one frequency. Three settings:
//!
//! - **Frequency**: where the bell is centred.
//! - **Gain** (dB): how far up (+) or down (−) the centre goes. +6 dB is
//!   twice the amplitude there; −6 dB half.
//! - **Q**: how narrow it is. Q 0.7 is broad and musical, touching about two
//!   octaves; Q 4 is narrow; Q 10 picks out a single pitch. (Q is the centre
//!   frequency divided by the band's width.)
//!
//! Engineers mostly **cut** to fix things (a "boxy" hump around 300–500 Hz,
//! a "honky" one near 1 kHz, a harsh whistle up high) and **boost** broadly
//! to flatter (a little "presence" around 3–5 kHz, "air" up past 10 kHz). A
//! classic way to find a problem: boost a narrow band a lot, sweep it until
//! the problem jumps out, then turn the boost into a cut.
//!
//! ## The biquad
//!
//! Nearly every digital EQ band is a **biquad**: a filter that remembers its
//! last two inputs and last two outputs and mixes all five numbers with five
//! coefficients,
//!
//! ```text
//! y = b0·x + b1·x₁ + b2·x₂ − a1·y₁ − a2·y₂
//! ```
//!
//! ("bi-quadratic": two of each). Which five coefficients decides whether it's
//! a low-pass, high-pass, bell, shelf or notch; the formulas for each come
//! from Robert Bristow-Johnson's *Audio EQ Cookbook*, which almost every
//! plugin uses. The cookbook's bell is below, in [`BellCoefficients::new`].
//! It works out that at the centre frequency the gain is exactly the dB you
//! asked for, and far from it the gain is exactly 0 dB: untouched.

use std::f32::consts::TAU;

use crate::signal::{Ctx, Signal};

/// The most bands one EQ has.
pub const MAX_BANDS: usize = 4;

/// One bell band's settings.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct BellBand {
    pub freq_hz: f32,
    pub gain_db: f32,
    pub q: f32,
}

impl Default for BellBand {
    /// A flat band at 1 kHz: no change until it's given a gain.
    fn default() -> Self {
        Self { freq_hz: 1000.0, gain_db: 0.0, q: 0.7 }
    }
}

/// A biquad's five coefficients, already divided by a0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BellCoefficients {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl BellCoefficients {
    /// The Audio EQ Cookbook's peaking EQ.
    pub fn new(band: BellBand, sample_rate: f32) -> Self {
        let f = band.freq_hz.clamp(20.0, 0.45 * sample_rate);
        let a = 10f32.powf(band.gain_db.clamp(-30.0, 30.0) / 40.0); // the square root of the linear gain
        let w0 = TAU * f / sample_rate;
        let alpha = w0.sin() / (2.0 * band.q.clamp(0.1, 30.0));
        let cos = w0.cos();
        let a0 = 1.0 + alpha / a;
        Self {
            b0: (1.0 + alpha * a) / a0,
            b1: -2.0 * cos / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha / a) / a0,
        }
    }

    /// Leaves everything as it is.
    pub const FLAT: Self = Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };
}

/// A biquad's memory: the last two inputs and outputs.
#[derive(Debug, Clone, Copy, Default)]
pub struct Biquad {
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Biquad {
    pub fn process(&mut self, c: &BellCoefficients, x: f32) -> f32 {
        let y = c.b0 * x + c.b1 * self.x1 + c.b2 * self.x2 - c.a1 * self.y1 - c.a2 * self.y2;
        (self.x2, self.x1) = (self.x1, x);
        (self.y2, self.y1) = (self.y1, y);
        y
    }
}

/// Up to [`MAX_BANDS`] bands, fixed-size so they can travel to the audio
/// thread without allocating.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EqBands {
    bands: [BellBand; MAX_BANDS],
    len: usize,
}

impl EqBands {
    /// The first [`MAX_BANDS`] of `bands`.
    pub fn new(bands: &[BellBand]) -> Self {
        let mut out = Self::default();
        for (slot, &b) in out.bands.iter_mut().zip(bands) {
            *slot = b;
            out.len += 1;
        }
        out
    }

    pub fn as_slice(&self) -> &[BellBand] {
        &self.bands[..self.len]
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// Up to [`MAX_BANDS`] bell bands in a row, for the mix bus.
#[derive(Debug, Clone)]
pub struct Eq {
    bands: [(BellCoefficients, Biquad); MAX_BANDS],
    sample_rate: f32,
}

impl Eq {
    pub fn new(sample_rate: f32) -> Self {
        Self { bands: [(BellCoefficients::FLAT, Biquad::default()); MAX_BANDS], sample_rate }
    }

    /// Set the bands; bands beyond those given are flat. Each band keeps its
    /// memory, so changing a setting mid-note doesn't click.
    pub fn set(&mut self, bands: &[BellBand]) {
        for (i, (c, _)) in self.bands.iter_mut().enumerate() {
            *c = bands.get(i).map_or(BellCoefficients::FLAT, |&b| BellCoefficients::new(b, self.sample_rate));
        }
    }

    pub fn process(&mut self, x: f32) -> f32 {
        self.bands.iter_mut().fold(x, |x, (c, state)| state.process(c, x))
    }
}

/// A signal through one bell band whose frequency can move. See
/// [`crate::signal::SignalExt::bell`].
pub struct Bell<S, F> {
    pub(crate) input: S,
    pub(crate) freq: F,
    pub(crate) gain_db: f32,
    pub(crate) q: f32,
    pub(crate) state: Biquad,
}

impl<S: Signal, F: Signal> Signal for Bell<S, F> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let x = self.input.next(ctx);
        let band = BellBand { freq_hz: self.freq.next(ctx), gain_db: self.gain_db, q: self.q };
        self.state.process(&BellCoefficients::new(band, ctx.sample_rate), x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::compressor::to_db;
    use crate::signal::testutil::gain_db_at;
    use crate::signal::SignalExt;

    const RATE: f32 = 48_000.0;

    fn gain(band: BellBand, hz: f32) -> f32 {
        gain_db_at(move |s| s.bell(band.freq_hz, band.gain_db, band.q).boxed(), hz, RATE)
    }

    #[test]
    fn the_centre_gets_exactly_the_gain_asked_for() {
        for gain_db in [6.0, -9.0, 12.0] {
            let g = gain(BellBand { freq_hz: 1000.0, gain_db, q: 1.0 }, 1000.0);
            assert!((g - gain_db).abs() < 0.5, "asked {gain_db} dB, got {g:.2}");
        }
    }

    #[test]
    fn far_away_nothing_changes() {
        let band = BellBand { freq_hz: 1000.0, gain_db: 9.0, q: 2.0 };
        assert!(gain(band, 60.0).abs() < 0.3);
        assert!(gain(band, 12_000.0).abs() < 0.3);
    }

    #[test]
    fn a_higher_q_is_narrower() {
        let half_octave_up = |q| gain(BellBand { freq_hz: 1000.0, gain_db: 12.0, q }, 1414.0);
        assert!(half_octave_up(0.7) > half_octave_up(6.0) + 6.0);
    }

    #[test]
    fn eq_bands_stack_and_extra_bands_are_flat() {
        let mut eq = Eq::new(RATE);
        eq.set(&[BellBand { freq_hz: 500.0, gain_db: 6.0, q: 1.0 }, BellBand { freq_hz: 500.0, gain_db: 6.0, q: 1.0 }]);
        let sine = |i: usize| (TAU * 500.0 * i as f32 / RATE).sin();
        let out: Vec<f32> = (0..48_000).map(|i| eq.process(0.1 * sine(i))).collect();
        let peak = out[24_000..].iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!((to_db(peak / 0.1) - 12.0).abs() < 0.5, "two +6 dB bands make +12: {}", to_db(peak / 0.1));
    }

    #[test]
    fn an_empty_eq_changes_nothing() {
        let mut eq = Eq::new(RATE);
        eq.set(&[]);
        assert_eq!(eq.process(0.37), 0.37);
    }
}
