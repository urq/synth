//! # Envelopes: how a note changes over time
//!
//! A real instrument's loudness isn't a switch. A plucked string is loudest
//! the instant it's plucked and fades away; a bowed violin swells in; an
//! organ is steady while the key is held. That shape over time is the
//! **envelope**, and it's as much a part of an instrument's identity as its
//! tone. A piano note played backwards doesn't sound like a piano at all.
//!
//! ## ADSR
//!
//! Almost every synth describes the envelope with four settings:
//!
//! ```text
//!  level
//!   1 ┤   /\
//!     ┤  /  \___________          A  attack:  time to rise from 0 to full
//!   S ┤ /               \         D  decay:   time to fall from full to S
//!     ┤/                 \        S  sustain: the level held while the key is down
//!   0 ┼──────────────────────     R  release: time to fade to silence after letting go
//!      A  D    S         R
//!      ↑ key down        ↑ key up
//! ```
//!
//! Three are *times*; sustain is a *level*. A few settings cover a huge range:
//!
//! | sound   | A      | D      | S   | R      |
//! |---------|--------|--------|-----|--------|
//! | organ   | ~0     | –      | 1.0 | ~0     |
//! | pluck   | ~0     | short  | 0   | short  |
//! | piano   | ~0     | long   | 0   | medium |
//! | pad     | slow   | –      | 1.0 | slow   |
//! | brass   | medium | short  | 0.7 | short  |
//!
//! ## The amplifier (VCA)
//!
//! The envelope makes no sound itself. It's a slow control signal from 0 to 1,
//! and it shapes a sound by **multiplying** it: `osc.mul(env)`. At 0 the
//! oscillator is silenced, at 1 it passes at full volume. On an analog synth
//! that multiplier is the **VCA**, voltage-controlled amplifier, and the
//! envelope's output voltage was patched into its control input. Ours is just
//! [`SignalExt::mul`](crate::signal::SignalExt::mul); no new part needed.
//!
//! This also removes the clicks from step 4. Even a 2 ms attack and release
//! turn an instant jump into a smooth ramp, and a ramp has no burst of high
//! frequencies.
//!
//! ## Why the segments curve
//!
//! An analog envelope generator charges and discharges a capacitor through a
//! resistor, and capacitor voltage moves **exponentially**: fast at first,
//! slowing as it nears its target. We copy that. Each sample, the level moves
//! a fixed fraction of the remaining distance to its target:
//!
//! ```text
//! level = target + (level − target) × c        (c slightly below 1)
//! ```
//!
//! That one line is a digital RC circuit. It also matches hearing: a fade
//! that falls by equal *ratios* in equal time (equal dB per second) sounds
//! even, whereas a straight-line fade seems to hang on and then vanish.
//!
//! An exponential never quite arrives, so we need conventions for the times:
//!
//! - **Attack** aims *past* full, at 1.2, and stops when it reaches 1.0, just
//!   as analog attacks charge toward a voltage above their peak. That keeps
//!   it fast and decisive right to the top instead of crawling the last bit.
//! - **Decay and release** count as finished when the remaining distance is
//!   down to 0.1% (−60 dB). Release then snaps to exactly 0 and the
//!   envelope goes **idle**, so the engine knows the voice is free.

use crate::signal::{Ctx, Signal};

/// Times shorter than this would mean dividing by (nearly) zero. Half a
/// millisecond is about 22 samples: as fast as you'd ever want.
const MIN_TIME: f32 = 0.0005;
/// The attack charges toward this, then stops at 1.0.
const ATTACK_TARGET: f32 = 1.2;
/// "Finished" for decay and release: within 0.1% (−60 dB) of the target.
const SETTLED: f32 = 0.001;

/// Which part of the envelope is playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Silent, waiting for a note.
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

/// An ADSR envelope generator. Its output is a level from 0 to 1.
#[derive(Debug, Clone)]
pub struct Adsr {
    attack: f32,
    decay: f32,
    sustain: f32,
    release: f32,
    stage: Stage,
    level: f32,
}

/// An envelope with the given times (seconds) and sustain level (0 to 1).
pub fn adsr(attack_s: f32, decay_s: f32, sustain: f32, release_s: f32) -> Adsr {
    let mut env = Adsr { attack: 0.0, decay: 0.0, sustain: 0.0, release: 0.0, stage: Stage::Idle, level: 0.0 };
    env.set(attack_s, decay_s, sustain, release_s);
    env
}

impl Adsr {
    /// Change the settings, even mid-note. The level carries on from where it
    /// is, so nothing jumps.
    pub fn set(&mut self, attack_s: f32, decay_s: f32, sustain: f32, release_s: f32) {
        self.attack = attack_s.max(MIN_TIME);
        self.decay = decay_s.max(MIN_TIME);
        self.sustain = sustain.clamp(0.0, 1.0);
        self.release = release_s.max(MIN_TIME);
    }

    /// True once the release has finished (or before any note).
    pub fn is_idle(&self) -> bool {
        self.stage == Stage::Idle
    }

    pub fn stage(&self) -> Stage {
        self.stage
    }
}

/// The per-sample factor `c` for a segment where the distance to the target
/// shrinks by `ratio` over `seconds`: `c^(seconds × rate) = ratio`.
fn coeff(seconds: f32, ratio: f32, sample_rate: f32) -> f32 {
    ratio.powf(1.0 / (seconds * sample_rate))
}

impl Signal for Adsr {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        // Gate changes first. A trigger restarts the attack *from the current
        // level*, so a new note during a release doesn't click back to zero.
        if ctx.trigger {
            self.stage = Stage::Attack;
        } else if !ctx.gate && matches!(self.stage, Stage::Attack | Stage::Decay | Stage::Sustain) {
            self.stage = Stage::Release;
        }

        let rate = ctx.sample_rate;
        match self.stage {
            Stage::Idle => self.level = 0.0,
            Stage::Attack => {
                // From 0, the distance to 1.2 must shrink from 1.2 to 0.2
                // (where the level reaches 1.0) over the attack time.
                let c = coeff(self.attack, (ATTACK_TARGET - 1.0) / ATTACK_TARGET, rate);
                self.level = ATTACK_TARGET + (self.level - ATTACK_TARGET) * c;
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => {
                let c = coeff(self.decay, SETTLED, rate);
                self.level = self.sustain + (self.level - self.sustain) * c;
                if (self.level - self.sustain).abs() <= SETTLED * (1.0 - self.sustain) {
                    self.level = self.sustain;
                    self.stage = Stage::Sustain;
                }
            }
            Stage::Sustain => self.level = self.sustain,
            Stage::Release => {
                self.level *= coeff(self.release, SETTLED, rate);
                if self.level <= SETTLED {
                    self.level = 0.0;
                    self.stage = Stage::Idle;
                }
            }
        }
        self.level
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signal::{Ctx, Signal};

    const RATES: [f32; 2] = [44_100.0, 48_000.0];

    /// Drive an envelope: trigger at 0, gate held for `hold_s`, then released;
    /// return its level at every sample for `total_s`.
    fn drive(env: &mut Adsr, rate: f32, hold_s: f32, total_s: f32) -> Vec<f32> {
        let mut ctx = Ctx::new(rate);
        (0..(total_s * rate) as usize)
            .map(|i| {
                ctx.trigger = i == 0;
                ctx.gate = (i as f32) < hold_s * rate;
                env.next(&ctx)
            })
            .collect()
    }

    fn max_step(levels: &[f32]) -> f32 {
        levels.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn attack_reaches_peak_on_time() {
        for rate in RATES {
            let levels = drive(&mut adsr(0.1, 0.2, 0.6, 0.2), rate, 1.0, 0.3);
            let first = levels.iter().position(|&l| l >= 0.999).expect("never reached the peak");
            let t = first as f32 / rate;
            assert!((0.095..=0.105).contains(&t), "{rate} Hz: peak at {t:.4} s");
        }
    }

    #[test]
    fn sustain_holds() {
        for rate in RATES {
            let levels = drive(&mut adsr(0.1, 0.2, 0.6, 0.2), rate, 1.0, 0.36);
            let last = *levels.last().unwrap();
            assert!((last - 0.6).abs() < 0.01, "{rate} Hz: level {last} at A+D+60 ms");
        }
    }

    #[test]
    fn release_reaches_silence() {
        for rate in RATES {
            let mut env = adsr(0.01, 0.05, 1.0, 0.2);
            let levels = drive(&mut env, rate, 0.5, 1.0);
            let silent = levels.iter().skip((0.5 * rate) as usize).position(|&l| l == 0.0).expect("never went silent");
            let t = silent as f32 / rate;
            assert!((0.18..=0.22).contains(&t), "{rate} Hz: silent {t:.3} s after release");
            assert!(env.is_idle());
        }
    }

    #[test]
    fn release_from_attack_is_smooth() {
        for rate in RATES {
            // Let go 30 ms into a 100 ms attack: the level should turn around
            // and fall from wherever it was, with no jump.
            let levels = drive(&mut adsr(0.1, 0.1, 0.5, 0.2), rate, 0.03, 0.5);
            assert!(max_step(&levels) < 0.01, "{rate} Hz: step {}", max_step(&levels));
        }
    }

    #[test]
    fn retrigger_starts_from_current_level() {
        for rate in RATES {
            let mut env = adsr(0.05, 0.1, 0.8, 0.5);
            let mut ctx = Ctx::new(rate);
            let mut levels = Vec::new();
            for i in 0..(1.0 * rate) as usize {
                let t = i as f32 / rate;
                // Note 1 held to 0.3 s, then a new note at 0.4 s mid-release.
                ctx.trigger = i == 0 || i == (0.4 * rate) as usize;
                ctx.gate = t < 0.3 || t >= 0.4;
                levels.push(env.next(&ctx));
            }
            assert!(max_step(&levels) < 0.01, "{rate} Hz: step {}", max_step(&levels));
            assert_eq!(env.stage(), Stage::Sustain);
        }
    }

    #[test]
    fn idle_before_any_note() {
        let mut env = adsr(0.01, 0.1, 0.5, 0.1);
        assert!(env.is_idle());
        assert_eq!(env.next(&Ctx::new(48_000.0)), 0.0);
    }
}
