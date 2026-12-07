//! # Sidechain pump: the mix breathing in time
//!
//! In dance music the kick drum gets room by turning everything else down
//! for a moment each time it hits. A **compressor** on the mix listens to
//! the kick instead of the mix itself (the kick feeds its **sidechain**
//! input), so every kick pushes the music down, and it swells back up
//! before the next. Pushed hard, that ducking becomes a sound of its own:
//! the whole track **pumps**, breathing in and out on every beat. French
//! house made it famous, and Justice pushes it to extremes.
//!
//! We have no kick yet, so this pump makes the same movement directly: a
//! volume curve that repeats once per note length (usually a beat), locked
//! to the tempo. Producers call this a "fake sidechain", and plenty of them
//! use it on purpose: the shape is exact and doesn't depend on the drums.
//!
//! Each cycle:
//!
//! 1. **Duck**: over 5 ms the level drops by `depth` (0.8 leaves 20%). Fast,
//!    like a compressor grabbing a kick, but not instant, which would click.
//! 2. **Recover**: the level swells back to full over `release` (a fraction
//!    of the cycle), along a curve that starts quickly and eases in, the way
//!    a compressor lets go. Short release: choppy and tight. Long release:
//!    the music never quite recovers, and it sounds like it's breathing.
//!
//! With no drums to follow, the pump keeps its own time, starting its count
//! from your first note after a silence, so what you play lands on its beat.

use crate::signal::{Ctx, Signal};
use crate::tempo::Division;

/// How long the duck takes.
const ATTACK_S: f32 = 0.005;
/// How long a change of depth (switching on, off, or bypassing) takes, so
/// it can't click.
const DEPTH_GLIDE_S: f32 = 0.01;

/// The pump's shape.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PumpSettings {
    /// How often it pumps: "1/4" every beat, "1/8" twice a beat.
    pub rate: Division,
    /// How far the level drops, 0 (off) to 1 (silence). 0.8 is a classic pump.
    pub depth: f32,
    /// How much of each cycle the recovery takes, 0.1 (tight) to 0.95
    /// (breathing).
    pub release: f32,
}

impl Default for PumpSettings {
    /// Off (depth 0), with a classic shape ready for when depth is set.
    fn default() -> Self {
        Self::OFF
    }
}

impl PumpSettings {
    pub const OFF: Self = Self { rate: Division::QUARTER, depth: 0.0, release: 0.6 };

    pub fn is_on(&self) -> bool {
        self.depth > 0.0
    }

    /// The same shape, switched off.
    pub fn off(self) -> Self {
        Self { depth: 0.0, ..self }
    }

    /// Settings kept within sensible ranges.
    fn clamped(self) -> Self {
        Self { depth: self.depth.clamp(0.0, 1.0), release: self.release.clamp(0.05, 0.95), ..self }
    }
}

/// A sidechain pump. See the module docs.
#[derive(Debug, Clone)]
pub struct Pump {
    settings: PumpSettings,
    /// Cycles since the count started, with the fraction into the current one.
    cycles: f64,
    per_sample: f64,
    /// The depth in use, gliding toward the settings' depth.
    depth: f32,
    depth_step: f32,
    sample_rate: f32,
}

impl Pump {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            settings: PumpSettings::OFF,
            cycles: 0.0,
            per_sample: 0.0,
            depth: 0.0,
            depth_step: 1.0 / (DEPTH_GLIDE_S * sample_rate),
            sample_rate,
        }
    }

    /// New settings. The count carries on, so changing the shape mid-phrase
    /// stays on the beat.
    pub fn set(&mut self, settings: PumpSettings, bpm: f32) {
        self.settings = settings.clamped();
        self.per_sample = 1.0 / (self.settings.rate.seconds(bpm) as f64 * self.sample_rate as f64);
    }

    /// Start counting from now: this moment is the start of a cycle.
    pub fn restart(&mut self) {
        self.cycles = 0.0;
    }

    /// The volume curve's level `frac` (0..1) of the way through a cycle,
    /// at full depth: 0 at the bottom of the duck, 1 when fully recovered.
    fn shape(&self, frac: f32) -> f32 {
        // The duck's 5 ms as a fraction of a cycle.
        let attack = ATTACK_S * self.per_sample as f32 * self.sample_rate;
        if frac < attack {
            1.0 - frac / attack
        } else {
            let p = ((frac - attack) / self.settings.release).min(1.0);
            // Fast at first, easing in: the reverse of the duck's ramp.
            1.0 - (1.0 - p) * (1.0 - p)
        }
    }

    pub fn is_off(&self) -> bool {
        !self.settings.is_on() && self.depth == 0.0
    }

    /// One sample in, one sample out.
    pub fn process(&mut self, x: f32) -> f32 {
        let target = self.settings.depth;
        self.depth = if target > self.depth {
            (self.depth + self.depth_step).min(target)
        } else {
            (self.depth - self.depth_step).max(target)
        };
        let frac = self.cycles.fract() as f32;
        self.cycles += self.per_sample;
        if self.depth == 0.0 {
            return x;
        }
        let level = self.shape(frac);
        x * (1.0 - self.depth * (1.0 - level))
    }
}

/// A signal with a pump running from its first sample. See
/// [`crate::signal::SignalExt::pump`].
pub struct Pumped<S> {
    pub(crate) input: S,
    /// Made on the first sample, once the sample rate is known.
    pub(crate) pump: Option<Pump>,
    pub(crate) settings: PumpSettings,
}

impl<S: Signal> Signal for Pumped<S> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let settings = self.settings;
        let pump = self.pump.get_or_insert_with(|| {
            let mut p = Pump::new(ctx.sample_rate);
            p.set(settings, ctx.tempo_bpm);
            p.depth = settings.clamped().depth; // already pumping at the first sample
            p
        });
        pump.process(self.input.next(ctx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempo::div;

    const RATE: f32 = 48_000.0;
    /// A beat at 120 BPM.
    const BEAT: usize = 24_000;

    fn classic() -> PumpSettings {
        PumpSettings { rate: div(1, 4), depth: 0.8, release: 0.6 }
    }

    /// The pump's level over `n` samples of a constant 1.0 input, already
    /// at full depth.
    fn levels(s: PumpSettings, n: usize) -> Vec<f32> {
        let mut p = Pump::new(RATE);
        p.set(s, 120.0);
        p.depth = s.depth;
        (0..n).map(|_| p.process(1.0)).collect()
    }

    #[test]
    fn off_passes_the_sound_through() {
        let mut p = Pump::new(RATE);
        p.set(PumpSettings::OFF, 120.0);
        assert!((0..1000).all(|_| p.process(0.5) == 0.5));
        assert!(p.is_off());
    }

    #[test]
    fn ducks_on_every_beat_and_recovers_in_between() {
        let l = levels(classic(), 4 * BEAT);
        let attack = (ATTACK_S * RATE) as usize;
        for beat in 0..4 {
            let start = beat * BEAT;
            let bottom = l[start + attack];
            assert!((bottom - 0.2).abs() < 0.01, "beat {beat}: ducks to 20%, got {bottom}");
            assert!(l[start + BEAT * 7 / 10] > 0.99, "beat {beat}: recovered by 70% of the beat");
        }
    }

    #[test]
    fn a_shorter_release_recovers_sooner() {
        let tight = levels(PumpSettings { release: 0.2, ..classic() }, BEAT);
        let breathing = levels(PumpSettings { release: 0.9, ..classic() }, BEAT);
        assert!(tight[BEAT / 4] > breathing[BEAT / 4] + 0.2);
    }

    #[test]
    fn eighths_pump_twice_as_often() {
        let l = levels(PumpSettings { rate: div(1, 8), ..classic() }, BEAT);
        let attack = (ATTACK_S * RATE) as usize;
        assert!(l[BEAT / 2 + attack] < 0.25, "a second duck halfway through the beat");
    }

    #[test]
    fn restarting_puts_a_duck_right_now() {
        let mut p = Pump::new(RATE);
        p.set(classic(), 120.0);
        p.depth = 0.8;
        for _ in 0..BEAT / 2 {
            p.process(1.0);
        }
        p.restart();
        let attack = (ATTACK_S * RATE) as usize;
        let after: Vec<f32> = (0..attack + 1).map(|_| p.process(1.0)).collect();
        assert!(after[attack] < 0.21, "ducked again within the attack: {}", after[attack]);
    }

    #[test]
    fn never_clicks() {
        // A 220 Hz sine moves 0.0144 per sample at most; switching the pump
        // on, off and restarting must stay close to that.
        let sine = |i: usize| 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / RATE).sin();
        let mut p = Pump::new(RATE);
        let mut out = Vec::new();
        for i in 0..4 * BEAT {
            match i {
                1000 => p.set(classic(), 120.0),
                30_000 => p.restart(),
                50_000 => p.set(classic().off(), 120.0),
                70_000 => p.set(PumpSettings { depth: 1.0, ..classic() }, 120.0),
                _ => {}
            }
            out.push(p.process(sine(i)));
        }
        let max_step = out.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(max_step < 0.04, "a jump of {max_step}");
    }
}
