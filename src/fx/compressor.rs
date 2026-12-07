//! # Compressor: automatic volume control
//!
//! A compressor turns a sound down while it's loud, so the loud and quiet
//! parts end up closer together. Then the whole thing can be turned up
//! (**makeup gain**), and the quiet parts come up with it. Every finished
//! track has been through several: compression is what makes music sound
//! dense, punchy and loud, and pushed hard, squashed and aggressive.
//!
//! Five settings, found on nearly every compressor:
//!
//! - **Threshold** (dB): the level where it starts to act. Below it,
//!   nothing happens.
//! - **Ratio**: how hard it pushes back above the threshold. At 4:1, a sound
//!   that goes 8 dB over comes out only 2 dB over. At 20:1 and up, nothing
//!   gets past the threshold: that's a **limiter**. 1:1 is off. (Any attack
//!   time lets the first sliver of a peak past; the "brickwall" limiters
//!   that finish a track delay the sound a few milliseconds, **look ahead**,
//!   and are already turning down when the peak arrives.)
//! - **Attack** (ms): how fast it clamps down once the sound goes over. Fast
//!   catches the very start of each note; slower lets that **transient**
//!   (the click or hit at a note's start) through before clamping, which
//!   makes things punchier.
//! - **Release** (ms): how fast it lets go once the sound drops back. Short
//!   release follows every wiggle and can sound jittery or distorted; long
//!   release smooths everything into one movement, and when it's long and
//!   the compression deep, you hear the level breathe: **pumping**.
//! - **Makeup** (dB): gain after compressing, to bring the level back up.
//!
//! **Decibels.** The ear judges loudness by ratios, not differences: going
//! from 0.1 to 0.2 sounds like the same step as 0.4 to 0.8. Decibels count
//! those ratios: every 6 dB doubles the amplitude, −6 dB halves it, and
//! 0 dB is full scale (±1). So the compressor works in dB throughout.
//!
//! How it works, each sample:
//!
//! 1. **Detect**: measure the level of the **key** signal in dB. Usually the
//!    key is the sound itself. Feed it something else and you have a
//!    **sidechain** compressor (that's the kick drum's job, a later step).
//! 2. **Compute**: how far over the threshold, and so how many dB to take
//!    off: `over × (1 − 1/ratio)`.
//! 3. **Smooth**: move the gain reduction toward that, quickly (attack) when
//!    it needs to grow and slowly (release) when it shrinks.
//! 4. **Apply**: turn the sound down by the gain reduction, then up by the
//!    makeup gain.
//!
//! **Lookahead.** The level is measured as the sound arrives, but the sound
//! itself is let out 2 ms later. So by the time the start of a note comes
//! out, the compressor has already begun turning down, and a sudden hit
//! can't spike past it. (A slow attack still lets a hit through on purpose:
//! that's punch.) Two milliseconds of delay is far too short to hear.
//!
//! The amount of gain reduction moment to moment is what engineers watch on
//! a compressor's meter; the play window's title shows it, next to the level
//! coming in, so you can see where the threshold sits.
//!
//! **What it can and can't change.** A compressor only reshapes loudness
//! that *changes*: loud and soft notes, a note's hit against its tail, one
//! note against a big chord, drums against everything. On a steady held
//! note it just turns the level down by a fixed amount, and makeup gain
//! puts it back: you hear no difference at all.

use crate::signal::{Ctx, Signal};

/// How far ahead the compressor sees. It delays everything after it in
/// the effects chain by this much, on or off, so switching it never jumps.
pub const LOOKAHEAD_S: f32 = 0.002;
/// How fast the input meter falls back after a peak.
const METER_FALL_DB_PER_S: f32 = 20.0;

/// A compressor's settings. A ratio of 1 is off.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct CompressorSettings {
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
}

impl Default for CompressorSettings {
    /// Off (ratio 1), with a typical mix-bus shape ready for a ratio.
    fn default() -> Self {
        Self::OFF
    }
}

impl CompressorSettings {
    pub const OFF: Self = Self { threshold_db: -18.0, ratio: 1.0, attack_ms: 10.0, release_ms: 150.0, makeup_db: 0.0 };

    pub fn is_on(&self) -> bool {
        self.ratio > 1.0
    }

    /// The same settings, switched off.
    pub fn off(self) -> Self {
        Self { ratio: 1.0, makeup_db: 0.0, ..self }
    }
}

/// Decibels from an amplitude: 1.0 is 0 dB, 0.5 about −6 dB.
pub fn to_db(amplitude: f32) -> f32 {
    20.0 * amplitude.max(1e-6).log10()
}

/// An amplitude from decibels.
pub fn from_db(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// A compressor. See the module docs.
#[derive(Debug, Clone)]
pub struct Compressor {
    settings: CompressorSettings,
    /// The current gain reduction in dB (0 = untouched).
    reduction_db: f32,
    /// The makeup gain in use, gliding to the settings' so changes can't click.
    makeup: f32,
    /// How much of the gap to close each sample, for attack and release.
    attack: f32,
    release: f32,
    /// The lookahead: the last 2 ms of sound, oldest at `delay_pos`, and
    /// the key's level over the same 2 ms.
    delay: Vec<f32>,
    key_window: Vec<f32>,
    delay_pos: usize,
    /// The input meter: the recent peak level in dB, falling back slowly.
    meter_db: f32,
    meter_fall: f32,
    sample_rate: f32,
}

impl Compressor {
    pub fn new(sample_rate: f32) -> Self {
        let mut c = Self {
            settings: CompressorSettings::OFF,
            reduction_db: 0.0,
            makeup: 1.0,
            attack: 0.0,
            release: 0.0,
            delay: vec![0.0; ((LOOKAHEAD_S * sample_rate).round() as usize).max(1)],
            key_window: vec![0.0; ((LOOKAHEAD_S * sample_rate).round() as usize).max(1)],
            delay_pos: 0,
            meter_db: -120.0,
            meter_fall: METER_FALL_DB_PER_S / sample_rate,
            sample_rate,
        };
        c.set(CompressorSettings::OFF);
        c
    }

    pub fn set(&mut self, settings: CompressorSettings) {
        // A one-pole smoother (as in step 8's filter): closing a fixed share
        // of the gap each sample gets about 63% of the way in `ms`.
        let coefficient = |ms: f32| 1.0 - (-1.0 / (ms.max(0.01) * 0.001 * self.sample_rate)).exp();
        self.attack = coefficient(settings.attack_ms);
        self.release = coefficient(settings.release_ms);
        self.settings = CompressorSettings { ratio: settings.ratio.max(1.0), ..settings };
    }

    /// How many dB it's turning the sound down right now.
    pub fn gain_reduction_db(&self) -> f32 {
        self.reduction_db
    }

    /// The level coming in, in dB: its recent peak, falling back slowly
    /// enough to read.
    pub fn input_level_db(&self) -> f32 {
        self.meter_db
    }

    pub fn is_off(&self) -> bool {
        !self.settings.is_on() && self.reduction_db < 0.01
    }

    /// One sample in, one out, with the level measured from `key`: the
    /// sample itself for ordinary compression, another signal for a
    /// sidechain.
    pub fn process_keyed(&mut self, x: f32, key: f32) -> f32 {
        // Let out the sound from 2 ms ago; this one waits its turn.
        let delayed = std::mem::replace(&mut self.delay[self.delay_pos], x);
        self.key_window[self.delay_pos] = key.abs();
        self.delay_pos = (self.delay_pos + 1) % self.delay.len();

        // React to the loudest moment between what's going out and what
        // just came in, so the turning down covers all of it.
        let level = to_db(self.key_window.iter().fold(0.0, |m: f32, &k| m.max(k)));
        self.meter_db = level.max(self.meter_db - self.meter_fall);
        let s = &self.settings;
        let over = level - s.threshold_db;
        let wanted = if s.is_on() && over > 0.0 { over * (1.0 - 1.0 / s.ratio) } else { 0.0 };
        let speed = if wanted > self.reduction_db { self.attack } else { self.release };
        self.reduction_db += speed * (wanted - self.reduction_db);
        let makeup = from_db(if s.is_on() { s.makeup_db } else { 0.0 });
        self.makeup += 0.001 * (makeup - self.makeup);
        delayed * from_db(-self.reduction_db) * self.makeup
    }

    pub fn process(&mut self, x: f32) -> f32 {
        self.process_keyed(x, x)
    }
}

/// A signal through a compressor. See [`crate::signal::SignalExt::compress`].
pub struct Compressed<S> {
    pub(crate) input: S,
    /// Made on the first sample, once the sample rate is known.
    pub(crate) compressor: Option<Compressor>,
    pub(crate) settings: CompressorSettings,
}

impl<S: Signal> Signal for Compressed<S> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let settings = self.settings;
        let c = self.compressor.get_or_insert_with(|| {
            let mut c = Compressor::new(ctx.sample_rate);
            c.set(settings);
            c.makeup = from_db(settings.makeup_db); // at its level from the first sample
            c
        });
        c.process(self.input.next(ctx))
    }
}

/// A signal compressed by another signal's level: a sidechain. See
/// [`crate::signal::SignalExt::sidechain`].
pub struct Sidechained<S, K> {
    pub(crate) input: S,
    pub(crate) key: K,
    pub(crate) compressor: Option<Compressor>,
    pub(crate) settings: CompressorSettings,
}

impl<S: Signal, K: Signal> Signal for Sidechained<S, K> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let settings = self.settings;
        let c = self.compressor.get_or_insert_with(|| {
            let mut c = Compressor::new(ctx.sample_rate);
            c.set(settings);
            c.makeup = from_db(settings.makeup_db);
            c
        });
        let key = self.key.next(ctx);
        c.process_keyed(self.input.next(ctx), key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn settings(threshold_db: f32, ratio: f32) -> CompressorSettings {
        CompressorSettings { threshold_db, ratio, attack_ms: 1.0, release_ms: 50.0, makeup_db: 0.0 }
    }

    /// The peak of a 100 Hz sine at `amplitude` once the compressor settles.
    fn settled_peak(c: &mut Compressor, amplitude: f32) -> f32 {
        let sine = |i: usize| amplitude * (std::f32::consts::TAU * 100.0 * i as f32 / RATE).sin();
        let out: Vec<f32> = (0..RATE as usize).map(|i| c.process(sine(i))).collect();
        out[out.len() / 2..].iter().fold(0.0, |m, x| m.max(x.abs()))
    }

    #[test]
    fn decibels_count_ratios() {
        assert!((to_db(1.0)).abs() < 1e-6);
        assert!((to_db(0.5) + 6.02).abs() < 0.01, "halving is about −6 dB");
        assert!((from_db(-6.02) - 0.5).abs() < 0.001);
    }

    #[test]
    fn off_leaves_the_sound_alone() {
        let mut c = Compressor::new(RATE);
        assert!((settled_peak(&mut c, 0.9) - 0.9).abs() < 1e-3);
        assert!(c.is_off());
    }

    #[test]
    fn below_the_threshold_nothing_happens() {
        let mut c = Compressor::new(RATE);
        c.set(settings(-12.0, 4.0));
        let peak = settled_peak(&mut c, from_db(-20.0));
        assert!((to_db(peak) + 20.0).abs() < 0.1, "still −20 dB: {}", to_db(peak));
    }

    #[test]
    fn above_it_the_ratio_shrinks_the_overshoot() {
        // A peak 8 dB over the threshold at 4:1 comes out 2 dB over.
        let mut c = Compressor::new(RATE);
        c.set(settings(-20.0, 4.0));
        let peak = to_db(settled_peak(&mut c, from_db(-12.0)));
        assert!((peak + 18.0).abs() < 0.5, "expected about −18 dB, got {peak:.1}");
    }

    #[test]
    fn a_limiter_holds_the_threshold() {
        // With a near-instant attack. At 1 ms, each peak gets about half a
        // dB past before the limiter catches it (see the module docs).
        let mut c = Compressor::new(RATE);
        c.set(CompressorSettings { attack_ms: 0.02, ..settings(-10.0, 100.0) });
        let peak = to_db(settled_peak(&mut c, 1.0));
        assert!(peak < -9.8, "nothing much past −10 dB: {peak:.1}");
    }

    #[test]
    fn makeup_gain_turns_it_back_up() {
        let mut c = Compressor::new(RATE);
        c.set(CompressorSettings { makeup_db: 6.0, ..settings(-20.0, 4.0) });
        let peak = to_db(settled_peak(&mut c, from_db(-12.0)));
        assert!((peak + 12.0).abs() < 0.5, "−18 dB plus 6 dB makeup: {peak:.1}");
    }

    #[test]
    fn slow_attack_lets_the_start_of_a_note_through() {
        // A sudden full-level burst: with a 30 ms attack the first few
        // milliseconds pass almost untouched; with 0.1 ms they're caught.
        let burst =
            |c: &mut Compressor| -> f32 { (0..(0.003 * RATE) as usize).map(|_| c.process(1.0)).last().unwrap() };
        let mut slow = Compressor::new(RATE);
        slow.set(CompressorSettings { attack_ms: 30.0, ..settings(-20.0, 10.0) });
        let mut fast = Compressor::new(RATE);
        fast.set(CompressorSettings { attack_ms: 0.1, ..settings(-20.0, 10.0) });
        assert!(burst(&mut slow) > 0.5 && burst(&mut fast) < 0.2);
    }

    #[test]
    fn lookahead_catches_the_start_of_a_note() {
        // Silence, then a sudden full-level sine: with a fast attack the
        // very first peaks out are already held near the threshold.
        let mut c = Compressor::new(RATE);
        c.set(CompressorSettings { attack_ms: 0.5, ..settings(-20.0, 20.0) });
        let sine = |i: usize| (std::f32::consts::TAU * 220.0 * i as f32 / RATE).sin();
        let out: Vec<f32> = (0..4800).map(|i| c.process(if i < 1000 { 0.0 } else { sine(i) })).collect();
        let peak = to_db(out.iter().fold(0.0, |m, x| m.max(x.abs())));
        assert!(peak < -16.0, "no spike at the start: the peak is {peak:.1} dB, the threshold −20");
    }

    #[test]
    fn the_meter_shows_the_level_coming_in() {
        let mut c = Compressor::new(RATE);
        for _ in 0..1000 {
            c.process(0.5);
        }
        assert!((c.input_level_db() + 6.0).abs() < 0.1);
        for _ in 0..(RATE as usize / 10) {
            c.process(0.0);
        }
        assert!((c.input_level_db() + 8.0).abs() < 0.2, "falls 2 dB in 0.1 s: {}", c.input_level_db());
    }

    #[test]
    fn a_key_signal_controls_the_ducking() {
        // Sidechain: the sound is steady and quiet, the key is loud, and
        // it's the key that pushes the sound down.
        let mut c = Compressor::new(RATE);
        c.set(settings(-20.0, 10.0));
        let out = (0..4800).map(|_| c.process_keyed(0.05, 1.0)).last().unwrap();
        assert!(out < 0.01, "ducked by the key: {out}");
        assert!(c.gain_reduction_db() > 15.0);
    }
}
