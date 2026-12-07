//! # Tape stop and reverse
//!
//! Two effects that imitate handling a tape or a record by hand, both
//! staples of glitch music.
//!
//! **Tape stop**: the sound slows down to a halt, like pulling the plug on a
//! tape machine or pressing stop on a turntable. Speed and pitch fall
//! together, because playing a recording slower stretches every wave:
//! at half speed everything is an octave lower. The pitch dives slowly at
//! first, then faster and faster as the tape crawls to a stop.
//!
//! **Reverse**: the last beat plays backwards, over and over while the key
//! is held. Reversed sounds swell in where they used to fade out: a pluck's
//! decay becomes a rising "whoosh" that cuts off sharply.
//!
//! Both work from a **history**: a buffer that records the last few seconds
//! of the sound as it passes through.
//!
//! - Tape stop reads the history with a **read head** that starts at the
//!   newest sample and moves forward more slowly each sample (1, 0.999,
//!   0.998, ...). The live sound keeps being recorded ahead of it. A speed
//!   below 1 lands the read head between two recorded samples, so it
//!   **interpolates**: at position 10.25 it takes 75% of sample 10 plus 25%
//!   of sample 11, the straight line between them.
//! - Reverse stops recording (so the beat it's playing can't be overwritten)
//!   and reads the history backwards from the moment you engage.
//!
//! As with the stutter, the effect fades wherever it would otherwise jump:
//! the tape stop fades out as it crawls to a halt, reverse fades at each
//! repeat, and letting go crossfades back to the live sound. Switching
//! straight from one to the other goes through the live sound for a few
//! milliseconds, so there's no jump between them either.
//!
//! The history is allocated up front, so neither effect ever allocates on
//! the audio thread.

use crate::signal::{Ctx, Signal};

/// How much sound the history keeps.
const HISTORY_S: f32 = 4.0;
/// How long a tape stop takes, in beats: one beat at the current tempo.
const STOP_BEATS: f32 = 1.0;
/// How much is reversed, in beats.
const REVERSE_BEATS: f32 = 1.0;
/// The fade at each end of a reversed repeat.
const FADE_S: f32 = 0.002;
/// The crossfade back to the live sound on letting go.
const RELEASE_S: f32 = 0.005;
/// The tape stop fades out over its last tenth of speed, so it ends in
/// silence rather than stuck on one sample.
const FADE_BELOW_SPEED: f32 = 0.1;

/// Which tape effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TapeMode {
    Stop,
    Reverse,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Off,
    On(TapeMode),
    /// Crossfading from this mode's sound back to the live sound.
    Releasing(TapeMode),
}

/// Tape stop and reverse. See the module docs.
#[derive(Debug, Clone)]
pub struct Tape {
    history: Vec<f32>,
    /// Samples recorded so far; sample `n` lives at `history[n % len]`.
    written: u64,
    state: State,
    /// A mode to start once the current release finishes.
    pending: Option<TapeMode>,
    // Tape stop: where the read head is (in recorded samples), how fast it
    // moves, and how much slower it gets each sample.
    read: f64,
    speed: f32,
    slowdown: f32,
    // Reverse: the sample before which it starts, the length of the
    // reversed slice, the position in it, and whether this is the first
    // pass (which starts right where the live sound was, so needs no fade).
    anchor: u64,
    len: usize,
    pos: usize,
    first_pass: bool,
    /// How far into the release crossfade.
    released: usize,
    fade: usize,
    release_len: usize,
    sample_rate: f32,
    bpm: f32,
}

impl Tape {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            history: vec![0.0; (HISTORY_S * sample_rate) as usize],
            written: 0,
            state: State::Off,
            pending: None,
            read: 0.0,
            speed: 0.0,
            slowdown: 0.0,
            anchor: 0,
            len: 0,
            pos: 0,
            first_pass: true,
            released: 0,
            fade: (FADE_S * sample_rate).round().max(1.0) as usize,
            release_len: (RELEASE_S * sample_rate).round().max(1.0) as usize,
            sample_rate,
            bpm: 120.0,
        }
    }

    /// Engage a mode, or `None` to let go.
    pub fn set(&mut self, mode: Option<TapeMode>, bpm: f32) {
        self.bpm = bpm;
        match (self.state, mode) {
            (State::Off, Some(m)) => self.engage(m),
            (State::Off, None) => {}
            (State::On(m), None) => self.release(m, None),
            (State::On(m), Some(new)) if new != m => self.release(m, Some(new)),
            (State::On(_), Some(_)) => {}
            (State::Releasing(_), wanted) => self.pending = wanted,
        }
    }

    fn release(&mut self, from: TapeMode, then: Option<TapeMode>) {
        self.state = State::Releasing(from);
        self.released = 0;
        self.pending = then;
    }

    fn engage(&mut self, mode: TapeMode) {
        let beat_s = 60.0 / self.bpm;
        match mode {
            TapeMode::Stop => {
                // The next sample to arrive is the first one read, at full speed.
                self.read = self.written as f64;
                self.speed = 1.0;
                self.slowdown = 1.0 / (STOP_BEATS * beat_s * self.sample_rate);
            }
            TapeMode::Reverse => {
                let wanted = (REVERSE_BEATS * beat_s * self.sample_rate) as usize;
                let recorded = self.written.min(self.history.len() as u64) as usize;
                self.len = wanted.min(recorded);
                if self.len <= 2 * self.fade {
                    return; // nothing recorded yet to reverse
                }
                self.anchor = self.written;
                self.pos = 0;
                self.first_pass = true;
            }
        }
        self.state = State::On(mode);
    }

    fn recorded(&self, n: u64) -> f32 {
        self.history[(n % self.history.len() as u64) as usize]
    }

    /// The history at a fractional position, by straight-line interpolation
    /// between the two recorded samples around it.
    fn read_at(&self, pos: f64) -> f32 {
        let n = pos.floor() as u64;
        let frac = (pos - n as f64) as f32;
        let a = self.recorded(n);
        // The sample after `n` may not have been recorded yet; at full speed
        // `frac` is 0 then and it isn't needed.
        let b = if n + 1 < self.written { self.recorded(n + 1) } else { a };
        a + (b - a) * frac
    }

    /// The effect's next sample, moving it along.
    fn wet(&mut self, mode: TapeMode) -> f32 {
        match mode {
            TapeMode::Stop => {
                if self.speed <= 0.0 {
                    return 0.0;
                }
                let out = self.read_at(self.read) * (self.speed / FADE_BELOW_SPEED).min(1.0);
                self.read += self.speed as f64;
                self.speed -= self.slowdown;
                out
            }
            TapeMode::Reverse => {
                let fade = self.fade as f32;
                let fade_in = if self.first_pass { 1.0 } else { self.pos as f32 / fade };
                let fade_out = (self.len - 1 - self.pos) as f32 / fade;
                let out = self.recorded(self.anchor - 1 - self.pos as u64) * fade_in.min(fade_out).min(1.0);
                self.pos += 1;
                if self.pos >= self.len {
                    self.pos = 0;
                    self.first_pass = false;
                }
                out
            }
        }
    }

    /// Whether it's off and passing the sound straight through.
    pub fn is_off(&self) -> bool {
        self.state == State::Off
    }

    /// One sample in, one sample out.
    pub fn process(&mut self, x: f32) -> f32 {
        // Record, except while reversing, so the beat being played backwards
        // stays intact however long the key is held.
        let reversing = matches!(self.state, State::On(TapeMode::Reverse) | State::Releasing(TapeMode::Reverse));
        if !reversing {
            let i = (self.written % self.history.len() as u64) as usize;
            self.history[i] = x;
            self.written += 1;
        }
        match self.state {
            State::Off => x,
            State::On(mode) => self.wet(mode),
            State::Releasing(mode) => {
                let r = self.released as f32 / self.release_len as f32;
                let out = self.wet(mode) * (1.0 - r) + x * r;
                self.released += 1;
                if self.released >= self.release_len {
                    self.state = State::Off;
                    if let Some(next) = self.pending.take() {
                        self.engage(next);
                    }
                }
                out
            }
        }
    }
}

/// A signal with tape effects that engage and let go on a schedule. See
/// [`crate::signal::SignalExt::tape`].
pub struct Taped<S> {
    pub(crate) input: S,
    /// Made on the first sample, once the sample rate is known.
    pub(crate) tape: Option<Tape>,
    pub(crate) schedule: Vec<(f32, Option<TapeMode>)>,
    pub(crate) next_change: usize,
    pub(crate) samples: u64,
}

impl<S: Signal> Signal for Taped<S> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let tape = self.tape.get_or_insert_with(|| Tape::new(ctx.sample_rate));
        let now = self.samples as f32 / ctx.sample_rate;
        while let Some(&(at, mode)) = self.schedule.get(self.next_change)
            && at <= now
        {
            tape.set(mode, ctx.tempo_bpm);
            self.next_change += 1;
        }
        self.samples += 1;
        tape.process(self.input.next(ctx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;
    /// One beat at 120 BPM.
    const BEAT: usize = 24_000;

    fn sine(hz: f32, i: usize) -> f32 {
        0.5 * (std::f32::consts::TAU * hz * i as f32 / RATE).sin()
    }

    /// Feed `input`, applying `(sample, mode)` changes, and collect the output.
    fn run(input: &[f32], changes: &[(usize, Option<TapeMode>)]) -> Vec<f32> {
        let mut t = Tape::new(RATE);
        input
            .iter()
            .enumerate()
            .map(|(i, &x)| {
                for &(at, mode) in changes {
                    if at == i {
                        t.set(mode, 120.0);
                    }
                }
                t.process(x)
            })
            .collect()
    }

    /// Upward zero crossings in a slice: a rough frequency measure.
    fn crossings(s: &[f32]) -> usize {
        s.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count()
    }

    #[test]
    fn passes_through_when_off() {
        let input: Vec<f32> = (0..1000).map(|i| sine(440.0, i)).collect();
        assert_eq!(run(&input, &[]), input);
    }

    #[test]
    fn tape_stop_starts_seamlessly_then_falls_in_pitch_and_ends_silent() {
        let input: Vec<f32> = (0..3 * BEAT).map(|i| sine(440.0, i)).collect();
        let out = run(&input, &[(BEAT, Some(TapeMode::Stop))]);
        assert_eq!(out[..BEAT + 1], input[..BEAT + 1], "the first stopped sample is the live one, at full speed");
        // Quarter-beat windows through the stop: each has fewer cycles.
        let q = BEAT / 4;
        let counts: Vec<usize> = (0..4).map(|k| crossings(&out[BEAT + k * q..BEAT + (k + 1) * q])).collect();
        assert!(counts.windows(2).all(|w| w[1] < w[0]), "the pitch keeps falling: {counts:?}");
        assert!(out[2 * BEAT + 100..].iter().all(|&x| x == 0.0), "silent once stopped");
    }

    #[test]
    fn reverse_plays_the_last_beat_backwards_and_repeats_it() {
        let input: Vec<f32> = (0..4 * BEAT).map(|i| i as f32 / (4 * BEAT) as f32).collect();
        let out = run(&input, &[(2 * BEAT, Some(TapeMode::Reverse))]);
        let fade = (FADE_S * RATE) as usize;
        for k in 0..BEAT - fade {
            assert_eq!(out[2 * BEAT + k], input[2 * BEAT - 1 - k], "first pass, sample {k}: backwards from the press");
        }
        for k in fade..BEAT - fade {
            assert_eq!(out[3 * BEAT + k], input[2 * BEAT - 1 - k], "second pass, sample {k}: the same beat again");
        }
    }

    #[test]
    fn letting_go_returns_to_the_live_sound() {
        let input: Vec<f32> = (0..3 * BEAT).map(|i| sine(440.0, i)).collect();
        for mode in [TapeMode::Stop, TapeMode::Reverse] {
            let out = run(&input, &[(BEAT, Some(mode)), (BEAT + BEAT / 2, None)]);
            let after = BEAT + BEAT / 2 + (RELEASE_S * RATE) as usize + 1;
            assert_eq!(out[after..], input[after..], "{mode:?}: live again after the crossfade");
        }
    }

    #[test]
    fn switching_between_modes_goes_through_the_live_sound() {
        let input: Vec<f32> = (0..3 * BEAT).map(|i| sine(220.0, i)).collect();
        let mut t = Tape::new(RATE);
        t.set(Some(TapeMode::Stop), 120.0);
        input[..BEAT / 2].iter().for_each(|&x| {
            t.process(x);
        });
        t.set(Some(TapeMode::Reverse), 120.0);
        assert_eq!(t.state, State::Releasing(TapeMode::Stop));
        for &x in &input[BEAT / 2..BEAT] {
            t.process(x);
        }
        assert_eq!(t.state, State::On(TapeMode::Reverse), "reverse starts once the release is done");
    }

    #[test]
    fn never_clicks() {
        // A 220 Hz sine moves at most 0.0072 per sample; a click jumps far more.
        let input: Vec<f32> = (0..5 * BEAT).map(|i| sine(220.0, i)).collect();
        let out = run(
            &input,
            &[
                (BEAT / 3, Some(TapeMode::Stop)),
                (BEAT + BEAT / 2, None),
                (2 * BEAT, Some(TapeMode::Reverse)),
                (3 * BEAT + 777, Some(TapeMode::Stop)),
                (4 * BEAT, None),
            ],
        );
        let max_step = out.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(max_step < 0.03, "a jump of {max_step}");
    }

    #[test]
    fn reverse_with_nothing_recorded_does_nothing() {
        let out = run(&[0.5; 10], &[(0, Some(TapeMode::Reverse))]);
        assert_eq!(out, vec![0.5; 10]);
    }

    #[test]
    fn tape_combinator_follows_its_schedule() {
        use crate::signal::SignalExt;
        let mut sig = crate::osc::saw(110.0).tape(&[(0.5, Some(TapeMode::Stop))]);
        let mut plain = crate::osc::saw(110.0);
        let ctx = Ctx::new(RATE);
        for i in 0..24_001 {
            assert_eq!(sig.next(&ctx), plain.next(&ctx), "untouched until the stop begins (sample {i})");
        }
    }
}
