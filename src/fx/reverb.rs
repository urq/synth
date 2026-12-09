//! # Reverb: putting the sound in a room
//!
//! Clap in a hall and you hear the clap, then the hall: thousands of
//! echoes off the walls, floor and ceiling, arriving from every direction,
//! so dense they blur into one smooth wash that fades away. That wash is
//! **reverberation**, and it's how we hear the size of a space: a small room
//! answers quickly and briefly, a cathedral late and for seconds. Nearly
//! every sound in a mix gets some reverb, because a completely dry sound
//! seems to come from nowhere.
//!
//! Four things describe a reverb, and they're the settings here:
//!
//! - **Size** (0–1): how long the wash takes to die away. Engineers measure
//!   it as **RT60**, the time to fall by 60 dB: a quarter second for a small
//!   room, two or more for a hall.
//! - **Damping** (0–1): how much faster the highs die than the lows. Air and
//!   soft surfaces soak up high frequencies, so real tails darken as they
//!   fade. Low damping is a bright, hard, tiled room; high is a warm,
//!   curtained one.
//! - **Pre-delay** (ms): a gap before the reverb starts. In a big space the
//!   first reflections arrive well after the direct sound; a short gap also
//!   keeps a sound's attack clear of its own reverb.
//! - **Mix** (0–1): how much reverb is blended in with the dry sound.
//!
//! ## Freeverb
//!
//! Simulating every reflection in a room is far too much work, so digital
//! reverbs fake the result. This one is **Freeverb** (Jezar Wakefield, 2000),
//! a classic built from two simple parts:
//!
//! - **Comb filters**: a delay line whose output is fed back into its own
//!   input, so a sound comes back again and again, a little quieter each
//!   time: a train of echoes, like bouncing between two walls. Eight of them
//!   run side by side, each with a different delay (25 to 37 ms), so their
//!   echoes interleave rather than line up. The feedback amount sets how
//!   long the echoes last (the size). A low-pass inside each loop makes the
//!   highs fade faster on every trip (the damping).
//! - **All-pass filters**: four in a row, after the combs. An all-pass passes
//!   every frequency at the same level but smears each one in time by a
//!   different amount, so every echo spreads into many: the **diffusion**
//!   that turns a rattle of distinct echoes into a smooth wash.
//!
//! The delay lengths are Freeverb's own: chosen so no two share a common
//! factor, so their echoes never pile up on the same moment and ring.

use crate::signal::{Ctx, Signal};

/// Freeverb's comb delays, in samples at 44.1 kHz (scaled to the rate).
const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
/// Its all-pass delays, likewise.
const ALLPASSES: [usize; 4] = [556, 441, 341, 225];
/// How much each all-pass feeds back.
const ALLPASS_FEEDBACK: f32 = 0.5;
/// Input level into the combs: eight of them sum to a lot.
const INPUT_GAIN: f32 = 0.015;
/// The longest pre-delay.
const MAX_PREDELAY_S: f32 = 0.25;

/// A reverb's settings. A mix of 0 is off.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ReverbSettings {
    pub mix: f32,
    pub size: f32,
    pub damping: f32,
    pub predelay_ms: f32,
}

impl Default for ReverbSettings {
    fn default() -> Self {
        Self::OFF
    }
}

impl ReverbSettings {
    /// Off (mix 0), with a medium room ready for when a mix is set.
    pub const OFF: Self = Self { mix: 0.0, size: 0.6, damping: 0.4, predelay_ms: 10.0 };

    pub fn is_on(&self) -> bool {
        self.mix > 0.0
    }

    /// The same room, switched off.
    pub fn off(self) -> Self {
        Self { mix: 0.0, ..self }
    }
}

/// A delay line: a fixed-length ring buffer.
#[derive(Debug, Clone)]
struct Delay {
    buf: Vec<f32>,
    pos: usize,
}

impl Delay {
    fn new(len: usize) -> Self {
        Self { buf: vec![0.0; len.max(1)], pos: 0 }
    }

    /// The sample from `buf.len()` samples ago, replaced by `x`.
    fn swap(&mut self, x: f32) -> f32 {
        let out = std::mem::replace(&mut self.buf[self.pos], x);
        self.pos = (self.pos + 1) % self.buf.len();
        out
    }
}

/// A feedback comb with a low-pass in its loop.
#[derive(Debug, Clone)]
struct Comb {
    delay: Delay,
    /// The loop's low-pass memory.
    damped: f32,
}

impl Comb {
    fn process(&mut self, x: f32, feedback: f32, damping: f32) -> f32 {
        let out = self.delay.buf[self.delay.pos];
        self.damped = out * (1.0 - damping) + self.damped * damping;
        self.delay.swap(x + self.damped * feedback);
        out
    }
}

/// An all-pass: every frequency through at the same level, each delayed by
/// a different amount.
#[derive(Debug, Clone)]
struct Allpass {
    delay: Delay,
}

impl Allpass {
    fn process(&mut self, x: f32) -> f32 {
        let delayed = self.delay.buf[self.delay.pos];
        self.delay.swap(x + delayed * ALLPASS_FEEDBACK);
        delayed - x
    }
}

/// A Freeverb reverb. See the module docs.
#[derive(Debug, Clone)]
pub struct Reverb {
    settings: ReverbSettings,
    predelay: Vec<f32>,
    predelay_pos: usize,
    predelay_len: usize,
    combs: Vec<Comb>,
    allpasses: Vec<Allpass>,
    /// The mix in use, gliding to the settings' so switching can't click.
    mix: f32,
    sample_rate: f32,
}

impl Reverb {
    /// Allocates every delay line, so make it before audio starts.
    pub fn new(sample_rate: f32) -> Self {
        let scale = |n: usize| (n as f32 * sample_rate / 44_100.0).round() as usize;
        let mut r = Self {
            settings: ReverbSettings::OFF,
            predelay: vec![0.0; (MAX_PREDELAY_S * sample_rate) as usize + 1],
            predelay_pos: 0,
            predelay_len: 1,
            combs: COMBS.iter().map(|&n| Comb { delay: Delay::new(scale(n)), damped: 0.0 }).collect(),
            allpasses: ALLPASSES.iter().map(|&n| Allpass { delay: Delay::new(scale(n)) }).collect(),
            mix: 0.0,
            sample_rate,
        };
        r.set(ReverbSettings::OFF);
        r
    }

    pub fn set(&mut self, settings: ReverbSettings) {
        let s = ReverbSettings {
            mix: settings.mix.clamp(0.0, 1.0),
            size: settings.size.clamp(0.0, 1.0),
            damping: settings.damping.clamp(0.0, 1.0),
            predelay_ms: settings.predelay_ms.clamp(0.0, MAX_PREDELAY_S * 1000.0),
        };
        self.predelay_len = ((s.predelay_ms / 1000.0 * self.sample_rate) as usize).clamp(1, self.predelay.len());
        self.settings = s;
    }

    /// Whether it's off and its tail has died away.
    pub fn is_off(&self) -> bool {
        !self.settings.is_on() && self.mix == 0.0
    }

    /// One sample in, the dry sound plus the reverb out.
    pub fn process(&mut self, x: f32) -> f32 {
        let target = self.settings.mix;
        self.mix += (target - self.mix).clamp(-0.001, 0.001);
        // Keep the reverb running even at mix 0, so switching it on finds a
        // room that's already listening rather than one starting from silence.
        let s = &self.settings;
        // Freeverb's mapping: size 0–1 is feedback 0.70–0.98, damping 0–1 is
        // 0–0.4 of the loop's signal lost to the low-pass each trip.
        let (feedback, damping) = (0.7 + 0.28 * s.size, 0.4 * s.damping);

        self.predelay[self.predelay_pos] = x;
        let read = (self.predelay_pos + self.predelay.len() - self.predelay_len + 1) % self.predelay.len();
        let delayed = self.predelay[read];
        self.predelay_pos = (self.predelay_pos + 1) % self.predelay.len();

        let input = delayed * INPUT_GAIN;
        let mut wet: f32 = self.combs.iter_mut().map(|c| c.process(input, feedback, damping)).sum();
        for a in &mut self.allpasses {
            wet = a.process(wet);
        }
        x * (1.0 - 0.5 * self.mix) + wet * self.mix * 3.0
    }
}

/// A signal through a reverb. See [`crate::signal::SignalExt::reverb`].
pub struct Reverbed<S> {
    pub(crate) input: S,
    /// Made on the first sample, once the sample rate is known.
    pub(crate) reverb: Option<Reverb>,
    pub(crate) settings: ReverbSettings,
}

impl<S: Signal> Signal for Reverbed<S> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let settings = self.settings;
        let r = self.reverb.get_or_insert_with(|| {
            let mut r = Reverb::new(ctx.sample_rate);
            r.set(settings);
            r.mix = r.settings.mix; // fully on from the first sample
            r
        });
        r.process(self.input.next(ctx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn room(size: f32, damping: f32) -> ReverbSettings {
        ReverbSettings { mix: 1.0, size, damping, predelay_ms: 0.0 }
    }

    /// The reverb's response to one click, `seconds` long.
    fn impulse(settings: ReverbSettings, seconds: f32) -> Vec<f32> {
        let mut r = Reverb::new(RATE);
        r.set(settings);
        r.mix = r.settings.mix;
        (0..(seconds * RATE) as usize).map(|i| r.process(if i == 0 { 1.0 } else { 0.0 })).collect()
    }

    /// How long until the tail falls 60 dB below its loudest (RT60), using
    /// 10 ms windows.
    fn rt60(s: &[f32]) -> f32 {
        let w = (0.01 * RATE) as usize;
        let levels: Vec<f32> = s.chunks(w).map(|c| c.iter().map(|x| x * x).sum::<f32>().sqrt()).collect();
        let peak = levels.iter().fold(0.0f32, |m, &x| m.max(x));
        let last = levels.iter().rposition(|&l| l > peak * 0.001).unwrap_or(0);
        last as f32 * 0.01
    }

    #[test]
    fn off_passes_the_sound_through() {
        let mut r = Reverb::new(RATE);
        assert!((0..2000).all(|i| r.process((i as f32 * 0.01).sin()) == (i as f32 * 0.01).sin()));
        assert!(r.is_off());
    }

    #[test]
    fn a_click_rings_on_and_dies_away() {
        let s = impulse(room(0.6, 0.4), 4.0);
        let tail = &s[(0.3 * RATE) as usize..(0.4 * RATE) as usize];
        assert!(tail.iter().any(|x| x.abs() > 1e-4), "still ringing 300 ms after the click");
        assert!(s[(3.5 * RATE) as usize..].iter().all(|x| x.abs() < 1e-4), "gone after 3.5 s");
        assert!(s.iter().all(|x| x.is_finite()));
    }

    #[test]
    fn a_bigger_room_rings_longer() {
        let (small, big) = (rt60(&impulse(room(0.2, 0.4), 8.0)), rt60(&impulse(room(0.9, 0.4), 8.0)));
        assert!(big > small * 2.0, "RT60: small {small:.2} s, big {big:.2} s");
    }

    #[test]
    fn damping_darkens_the_tail() {
        // Brightness by zero crossings in the tail.
        let crossings = |s: &[f32]| s.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        let tail = |damping| {
            let s = impulse(room(0.8, damping), 1.5);
            crossings(&s[(0.5 * RATE) as usize..])
        };
        assert!(tail(0.0) > tail(1.0) * 3 / 2, "bright {} vs damped {}", tail(0.0), tail(1.0));
    }

    #[test]
    fn predelay_holds_the_reverb_back() {
        let s = impulse(ReverbSettings { predelay_ms: 50.0, ..room(0.6, 0.4) }, 0.2);
        // Past the dry click, nothing until 50 ms plus the shortest comb (25 ms).
        let first = s[1..].iter().position(|x| x.abs() > 1e-6).map(|i| i + 1).unwrap();
        assert!(first as f32 >= 0.074 * RATE, "the reverb starts at {:.1} ms", first as f32 / RATE * 1000.0);
    }

    #[test]
    fn the_biggest_room_never_blows_up() {
        let mut r = Reverb::new(RATE);
        r.set(room(1.0, 0.0));
        r.mix = 1.0;
        let sine = |i: usize| 0.8 * (std::f32::consts::TAU * 220.0 * i as f32 / RATE).sin();
        let out: Vec<f32> = (0..(10.0 * RATE) as usize).map(|i| r.process(sine(i))).collect();
        assert!(out.iter().all(|x| x.is_finite() && x.abs() < 4.0));
    }
}
