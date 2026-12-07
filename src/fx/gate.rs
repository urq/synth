//! # Gate: chopping the sound in rhythm
//!
//! A **tempo-synced gate** (often called a *trance gate*) switches the sound
//! on and off in a repeating rhythm locked to the tempo. Hold one long
//! chord or bass note through it and it comes out as a rhythmic part: the
//! chopped pads of trance, the stuttering bass of glitch.
//!
//! The rhythm is a pattern of steps, each one a note length long (usually a
//! sixteenth), written as a string:
//!
//! - `x` starts a pulse: the gate opens.
//! - `-` holds the pulse before it open through this step too.
//! - `.` is a rest: the gate stays closed.
//!
//! So `"xxxx"` is four separate sixteenth pulses, `"x---"` is one pulse a
//! quarter note long, and `"x..x..x."` is the 3-3-2 rhythm heard all over
//! dance music. A pulse closes a quarter of a step before its end (unless
//! the next step holds it), so back-to-back `x`s are heard as separate
//! chops rather than one long note. Spaces are ignored: `"x.x. xx.x"`.
//!
//! The gate opens and closes over a millisecond or so, not instantly:
//! instant switching would click (step 7 of the build again). The edges are
//! still short enough to sound hard and percussive.
//!
//! Timing is kept as a running count of steps with a fractional part,
//! rather than a whole number of samples per step. At 110 BPM a sixteenth
//! is 6545.45 samples, and rounding that to 6545 would drift the gate a few
//! milliseconds off the beat every minute.

use crate::signal::{Ctx, Signal};
use crate::tempo::Division;

/// The longest pattern: two bars of sixteenths.
pub const MAX_STEPS: usize = 32;
/// How long the gate takes to open fully, and to close.
const OPEN_S: f32 = 0.001;
const CLOSE_S: f32 = 0.003;
/// A pulse closes this fraction of a step early, unless held into the next.
const GAP: f64 = 0.25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Hit,
    Hold,
    Rest,
}

/// A gate rhythm. Fixed-size, so it can be sent to the audio thread
/// without allocating.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pattern {
    steps: [Step; MAX_STEPS],
    len: usize,
    /// How long each step is.
    pub step: Division,
}

impl Pattern {
    /// Read a pattern like `"x..x..x."`; see the module docs.
    pub fn parse(text: &str, step: Division) -> Result<Self, String> {
        let mut steps = [Step::Rest; MAX_STEPS];
        let mut len = 0;
        for c in text.chars().filter(|c| !c.is_whitespace()) {
            let s = match c {
                'x' | 'X' => Step::Hit,
                '-' => Step::Hold,
                '.' => Step::Rest,
                _ => return Err(format!("{c:?} in gate pattern {text:?}: use x (pulse), - (hold) or . (rest)")),
            };
            if s == Step::Hold && (len == 0 || steps[len - 1] == Step::Rest) {
                return Err(format!("a - in gate pattern {text:?} has no pulse before it to hold"));
            }
            if len == MAX_STEPS {
                return Err(format!("gate pattern {text:?} is longer than {MAX_STEPS} steps"));
            }
            steps[len] = s;
            len += 1;
        }
        if len == 0 {
            return Err("an empty gate pattern".into());
        }
        Ok(Self { steps, len, step })
    }

    /// Whether the gate is open `frac` (0..1) of the way through step `i`.
    fn open(&self, i: usize, frac: f64) -> bool {
        match self.steps[i % self.len] {
            Step::Rest => false,
            Step::Hit | Step::Hold => self.steps[(i + 1) % self.len] == Step::Hold || frac < 1.0 - GAP,
        }
    }
}

/// A tempo-synced gate. See the module docs.
#[derive(Debug, Clone)]
pub struct Gate {
    pattern: Option<Pattern>,
    /// Steps since the pattern started, with the fraction into the current one.
    steps: f64,
    /// How far one sample moves `steps`.
    per_sample: f64,
    /// The current level, 0 (closed) to 1 (open), moving toward the
    /// pattern's at the open and close speeds.
    level: f32,
    open_rate: f32,
    close_rate: f32,
    sample_rate: f32,
}

impl Gate {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            pattern: None,
            steps: 0.0,
            per_sample: 0.0,
            level: 1.0,
            open_rate: 1.0 / (OPEN_S * sample_rate),
            close_rate: 1.0 / (CLOSE_S * sample_rate),
            sample_rate,
        }
    }

    /// Start gating with a pattern, or `None` to stop. Starting from off
    /// begins the pattern now; switching patterns with the same step length
    /// carries on from the current step, so it stays on the beat.
    pub fn set(&mut self, pattern: Option<Pattern>, bpm: f32) {
        if let Some(p) = pattern {
            let same_grid = self.pattern.is_some_and(|old| old.step == p.step);
            if !same_grid {
                self.steps = 0.0;
            }
            self.per_sample = 1.0 / (p.step.seconds(bpm) as f64 * self.sample_rate as f64);
        }
        self.pattern = pattern;
    }

    /// Whether it's stopped and fully open.
    pub fn is_off(&self) -> bool {
        self.pattern.is_none() && self.level == 1.0
    }

    /// One sample in, one sample out.
    pub fn process(&mut self, x: f32) -> f32 {
        let target = match &self.pattern {
            None => 1.0,
            Some(p) => {
                let i = self.steps.floor();
                let open = p.open(i as usize, self.steps - i);
                self.steps += self.per_sample;
                if open {
                    1.0
                } else {
                    0.0
                }
            }
        };
        self.level = if target > self.level {
            (self.level + self.open_rate).min(target)
        } else {
            (self.level - self.close_rate).max(target)
        };
        x * self.level
    }
}

/// A signal with a gate that starts and stops on a schedule. See
/// [`crate::signal::SignalExt::gate`].
pub struct Gated<S> {
    pub(crate) input: S,
    /// Made on the first sample, once the sample rate is known.
    pub(crate) gate: Option<Gate>,
    pub(crate) schedule: Vec<(f32, Option<Pattern>)>,
    pub(crate) next_change: usize,
    pub(crate) samples: u64,
}

impl<S: Signal> Signal for Gated<S> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let gate = self.gate.get_or_insert_with(|| Gate::new(ctx.sample_rate));
        let now = self.samples as f32 / ctx.sample_rate;
        while let Some(&(at, pattern)) = self.schedule.get(self.next_change)
            && at <= now
        {
            gate.set(pattern, ctx.tempo_bpm);
            self.next_change += 1;
        }
        self.samples += 1;
        gate.process(self.input.next(ctx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempo::div;

    const RATE: f32 = 48_000.0;
    /// A sixteenth at 120 BPM.
    const STEP: usize = 6_000;

    fn pattern(s: &str) -> Pattern {
        Pattern::parse(s, div(1, 16)).unwrap()
    }

    /// The gate's level over `n` samples of a constant 1.0 input.
    fn levels(p: Option<Pattern>, bpm: f32, n: usize) -> Vec<f32> {
        let mut g = Gate::new(RATE);
        g.set(p, bpm);
        (0..n).map(|_| g.process(1.0)).collect()
    }

    #[test]
    fn patterns_parse_and_bad_ones_say_why() {
        assert_eq!(pattern("x.x. xx-x").len, 8, "spaces are ignored");
        assert!(Pattern::parse("x.o.", div(1, 16)).unwrap_err().contains("'o'"));
        assert!(Pattern::parse("-x", div(1, 16)).unwrap_err().contains("no pulse before it"));
        assert!(Pattern::parse("x.-", div(1, 16)).unwrap_err().contains("no pulse before it"));
        assert!(Pattern::parse(&"x".repeat(33), div(1, 16)).is_err());
        assert!(Pattern::parse("", div(1, 16)).is_err());
    }

    #[test]
    fn off_passes_the_sound_through() {
        assert!(levels(None, 120.0, 1000).iter().all(|&l| l == 1.0));
    }

    #[test]
    fn pulses_open_for_three_quarters_of_a_step_and_rests_stay_shut() {
        let l = levels(Some(pattern("x.")), 120.0, 4 * STEP);
        // Fully shut within the close time, give or take float rounding.
        let close = (CLOSE_S * RATE) as usize + 2;
        assert!(l[..STEP * 3 / 4].iter().all(|&x| x == 1.0), "open for the first three quarters");
        assert!(l[STEP * 3 / 4 + close..STEP].iter().all(|&x| x == 0.0), "shut for the gap");
        assert!(l[STEP..2 * STEP].iter().all(|&x| x == 0.0), "shut through the rest");
        assert_eq!(l[2 * STEP + STEP / 2], 1.0, "open again as the pattern repeats");
    }

    #[test]
    fn held_steps_join_a_pulse_into_one_long_note() {
        let l = levels(Some(pattern("x--.")), 120.0, 4 * STEP);
        assert!(l[..STEP * 11 / 4].iter().all(|&x| x == 1.0), "open through all three steps, closing only in the last");
        assert_eq!(l[3 * STEP + 10], 0.0);
    }

    #[test]
    fn stays_on_the_beat_at_awkward_tempos() {
        // At 110 BPM a sixteenth is 6545.45 samples. After 64 bars (1024
        // steps) the gate must still open within a sample of the true beat.
        let bpm = 110.0;
        let step = div(1, 16).seconds(bpm) as f64 * RATE as f64;
        let mut g = Gate::new(RATE);
        g.set(Some(pattern("x.")), bpm);
        let target = (1024.0 * step).ceil() as usize;
        let mut was_shut = false;
        let mut opened_at = None;
        for i in 0..target + 50 {
            let l = g.process(1.0);
            if i > target - 1000 {
                was_shut |= l == 0.0;
                if was_shut && l > 0.0 && opened_at.is_none() {
                    opened_at = Some(i);
                }
            }
        }
        let at = opened_at.expect("the gate opens on step 1024");
        assert!(at.abs_diff(target) <= 1, "opened at {at}, the beat is at {target}");
    }

    #[test]
    fn switching_patterns_keeps_the_place_in_the_bar() {
        let mut g = Gate::new(RATE);
        g.set(Some(pattern("x...x...")), 120.0);
        for _ in 0..STEP * 3 + STEP / 2 {
            g.process(1.0);
        }
        g.set(Some(pattern("...x....")), 120.0);
        let still_step_3: Vec<f32> = (0..STEP / 8).map(|_| g.process(1.0)).collect();
        assert!(still_step_3.last() == Some(&1.0), "the new pattern's step 3 is open: it carried on from step 3");
    }

    #[test]
    fn never_clicks() {
        let sine = |i: usize| 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / RATE).sin();
        let mut g = Gate::new(RATE);
        let mut out = Vec::new();
        for i in 0..4 * 8 * STEP {
            if i == 777 {
                g.set(Some(pattern("x.xx.x-x")), 120.0);
            }
            if i == 3 * 8 * STEP + 123 {
                g.set(None, 120.0);
            }
            out.push(g.process(sine(i)));
        }
        // The sine moves 0.0144 per sample at most; the 1 ms opening adds
        // up to 0.5 / 48 ≈ 0.0104 on top.
        let max_step = out.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(max_step < 0.03, "a jump of {max_step}");
    }

    #[test]
    fn gate_combinator_follows_its_schedule() {
        use crate::signal::SignalExt;
        let ctx = Ctx::new(RATE);
        let mut sig = 1.0f32.gate(&[(0.5, Some(pattern(".")))]);
        let out: Vec<f32> = (0..30_000).map(|_| sig.next(&ctx)).collect();
        assert!(out[..24_000].iter().all(|&x| x == 1.0), "open before 0.5 s");
        assert_eq!(out[29_999], 0.0, "shut by the rest after");
    }
}
