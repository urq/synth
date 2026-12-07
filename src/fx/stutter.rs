//! # Stutter: repeating a slice of sound
//!
//! The signature glitch effect: grab a short slice of what's playing and
//! loop it, "b-b-b-bass", in time with the music. Producers set the slice to
//! a note length and shorten it as they go (quarter, eighth, sixteenth,
//! thirty-second notes) for a rising, machine-gun build-up, then let go and
//! the music drops back in.
//!
//! How it works here:
//!
//! 1. **Capture.** When the stutter engages, it starts recording into a
//!    buffer and keeps passing the live sound through, for one slice. The
//!    slice starts the moment you engage, so it starts on your beat.
//! 2. **Loop.** Then it plays the recorded slice over and over, ignoring the
//!    live sound (which keeps going underneath, silently).
//! 3. **Shorten.** Asking for a shorter length while looping plays just the
//!    start of the same slice. A longer one than was recorded can't be
//!    played, so it stays at what was captured: start long and work down.
//!    Length changes wait for the end of the current repeat, so the rhythm
//!    stays on the beat.
//! 4. **Release.** Letting go crossfades back to the live sound.
//!
//! Cutting audio into loops makes clicks wherever a slice's end doesn't meet
//! its start (step 7's lesson again). So every repeat fades in and out over
//! 2 ms. At short lengths those fades are part of the sound: a 1/32 stutter
//! has a buzzy, gated edge.
//!
//! The buffer is allocated once, up front, so engaging the stutter never
//! allocates on the audio thread.

use crate::signal::{Ctx, Signal};
use crate::tempo::Division;

/// The longest slice: 4 s, a bar of 4/4 at 60 BPM.
const MAX_S: f32 = 4.0;
/// Fade at each end of a repeat, and the crossfade on release.
const FADE_S: f32 = 0.002;

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Off,
    Capturing,
    Looping,
    /// Crossfading from the loop back to the live sound.
    Releasing,
}

/// A stutter effect. See the module docs.
#[derive(Debug, Clone)]
pub struct Stutter {
    buf: Vec<f32>,
    state: State,
    /// Samples recorded since engaging.
    captured: usize,
    /// The current slice length, and the one to switch to at the next repeat.
    len: usize,
    next_len: usize,
    /// Position in the slice.
    pos: usize,
    /// How far into the release crossfade.
    released: usize,
    pub(crate) fade: usize,
    sample_rate: f32,
}

impl Stutter {
    pub fn new(sample_rate: f32) -> Self {
        let fade = (FADE_S * sample_rate).round().max(1.0) as usize;
        Self {
            buf: vec![0.0; (MAX_S * sample_rate) as usize],
            state: State::Off,
            captured: 0,
            len: 0,
            next_len: 0,
            pos: 0,
            released: 0,
            fade,
            sample_rate,
        }
    }

    /// Engage at a note length (re-engaging with a new length shortens the
    /// loop at the next repeat), or `None` to let go.
    pub fn set(&mut self, length: Option<Division>, bpm: f32) {
        let Some(d) = length else {
            match self.state {
                State::Looping => {
                    self.state = State::Releasing;
                    self.released = 0;
                }
                // Mid-capture the output is still the live sound.
                State::Capturing => self.state = State::Off,
                State::Off | State::Releasing => {}
            }
            return;
        };
        let len = ((d.seconds(bpm) * self.sample_rate).round() as usize).clamp(2 * self.fade + 1, self.buf.len());
        match self.state {
            State::Off | State::Releasing => {
                self.state = State::Capturing;
                self.captured = 0;
                self.pos = 0;
                self.len = len;
                self.next_len = len;
            }
            State::Capturing | State::Looping => {
                self.next_len = len;
                // A repeat that has only just started takes the new length
                // now: changes aimed at the beat arrive a sample after the
                // previous repeat wrapped.
                if self.state == State::Looping && self.pos == 0 {
                    self.len = len.min(self.captured);
                }
            }
        }
    }

    /// Gain at position `k` of a slice of `len`: fading in over the first
    /// few samples and out over the last few.
    fn window(&self, k: usize, len: usize) -> f32 {
        let fade = self.fade as f32;
        (k as f32 / fade).min((len - 1 - k) as f32 / fade).min(1.0)
    }

    /// Move to the next sample of the slice, starting the next repeat (at
    /// the new length, if one was asked for) at the end.
    fn advance(&mut self) {
        self.pos += 1;
        if self.pos >= self.len {
            self.pos = 0;
            self.len = self.next_len.min(self.captured);
        }
    }

    /// Whether it's off and passing the sound straight through.
    pub fn is_off(&self) -> bool {
        self.state == State::Off
    }

    /// One sample in, one sample out.
    pub fn process(&mut self, x: f32) -> f32 {
        match self.state {
            State::Off => x,
            State::Capturing => {
                self.buf[self.pos] = x;
                self.captured = self.pos + 1;
                // Live sound, but fading out at the very end of the slice so
                // it meets the first repeat (which fades in from silence).
                let tail = ((self.len - 1 - self.pos) as f32 / self.fade as f32).min(1.0);
                let out = x * tail;
                if self.captured == self.len {
                    self.state = State::Looping;
                }
                self.advance();
                out
            }
            State::Looping => {
                let out = self.buf[self.pos] * self.window(self.pos, self.len);
                self.advance();
                out
            }
            State::Releasing => {
                let looped = self.buf[self.pos] * self.window(self.pos, self.len);
                let r = self.released as f32 / self.fade as f32;
                self.released += 1;
                if self.released >= self.fade {
                    self.state = State::Off;
                }
                self.advance();
                looped * (1.0 - r) + x * r
            }
        }
    }
}

/// A signal with a stutter that engages and lets go on a schedule. See
/// [`crate::signal::SignalExt::stutter`].
pub struct Stuttered<S> {
    pub(crate) input: S,
    /// Made on the first sample, once the sample rate is known.
    pub(crate) stutter: Option<Stutter>,
    pub(crate) schedule: Vec<(f32, Option<Division>)>,
    pub(crate) next_change: usize,
    pub(crate) samples: u64,
}

impl<S: Signal> Signal for Stuttered<S> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let stutter = self.stutter.get_or_insert_with(|| Stutter::new(ctx.sample_rate));
        let now = self.samples as f32 / ctx.sample_rate;
        while let Some(&(at, length)) = self.schedule.get(self.next_change)
            && at <= now
        {
            stutter.set(length, ctx.tempo_bpm);
            self.next_change += 1;
        }
        self.samples += 1;
        stutter.process(self.input.next(ctx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempo::div;

    const RATE: f32 = 48_000.0;
    /// A 1/16 note at 120 BPM: 0.125 s.
    const SIXTEENTH: usize = 6_000;

    fn ramp(n: usize) -> Vec<f32> {
        (0..n).map(|i| (i % 10_000) as f32 / 10_000.0).collect()
    }

    #[test]
    fn passes_through_when_off() {
        let mut s = Stutter::new(RATE);
        for x in ramp(1000) {
            assert_eq!(s.process(x), x);
        }
    }

    #[test]
    fn captures_one_slice_then_repeats_it() {
        let mut s = Stutter::new(RATE);
        s.set(Some(div(1, 16)), 120.0);
        let input = ramp(4 * SIXTEENTH);
        let out: Vec<f32> = input.iter().map(|&x| s.process(x)).collect();
        let fade = s.fade;
        for k in 0..SIXTEENTH - fade {
            assert_eq!(out[k], input[k], "first slice: the live sound passes through while it's recorded");
        }
        for repeat in 1..4 {
            for k in fade..SIXTEENTH - fade {
                assert_eq!(out[repeat * SIXTEENTH + k], input[k], "repeat {repeat}: the captured slice again");
            }
        }
    }

    #[test]
    fn a_shorter_length_loops_the_start_of_the_slice() {
        let mut s = Stutter::new(RATE);
        s.set(Some(div(1, 8)), 120.0);
        let input = ramp(2 * SIXTEENTH);
        input.iter().for_each(|&x| {
            s.process(x);
        });
        // A quarter of the way into the first repeat, ask for sixteenths.
        // The repeat under way finishes first, so the change lands on the
        // beat; then the sixteenths begin.
        let quarter = SIXTEENTH / 2;
        let mut out: Vec<f32> = (0..quarter).map(|_| s.process(0.0)).collect();
        s.set(Some(div(1, 16)), 120.0);
        out.extend((0..4 * SIXTEENTH - quarter).map(|_| s.process(0.0)));
        let fade = s.fade;
        for k in fade..2 * SIXTEENTH - fade {
            assert_eq!(out[k], input[k], "the current eighth plays out");
        }
        for repeat in 2..4 {
            for k in fade..SIXTEENTH - fade {
                assert_eq!(out[repeat * SIXTEENTH + k], input[k], "then loops the first sixteenth of the eighth");
            }
        }
    }

    #[test]
    fn a_change_right_on_a_boundary_applies_to_that_repeat() {
        // Schedules and players aim at the beat; the repeat ending there
        // wraps a sample earlier, and the change must still catch it.
        let mut s = Stutter::new(RATE);
        s.set(Some(div(1, 8)), 120.0);
        for x in ramp(2 * SIXTEENTH) {
            s.process(x); // capture: exactly one eighth
        }
        s.set(Some(div(1, 16)), 120.0); // the first repeat is just starting
        let out: Vec<f32> = (0..2 * SIXTEENTH).map(|_| s.process(0.0)).collect();
        let fade = s.fade;
        for k in fade..SIXTEENTH - fade {
            assert_eq!(out[SIXTEENTH + k], out[k], "already looping sixteenths");
        }
    }

    #[test]
    fn releasing_returns_to_the_live_sound() {
        let mut s = Stutter::new(RATE);
        s.set(Some(div(1, 16)), 120.0);
        for x in ramp(3 * SIXTEENTH) {
            s.process(x);
        }
        s.set(None, 120.0);
        let later: Vec<f32> = (0..1000).map(|i| s.process(i as f32)).collect();
        assert_eq!(later[999], 999.0, "after the crossfade it's the live input again");
    }

    #[test]
    fn never_clicks() {
        // A sine moves at most 0.0144 per sample here; a click would jump far more.
        let sine = |i: usize| 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / RATE).sin();
        let mut s = Stutter::new(RATE);
        let mut out = Vec::new();
        for i in 0..48_000 {
            match i {
                1_000 => s.set(Some(div(1, 8)), 120.0),
                20_000 => s.set(Some(div(1, 16)), 120.0),
                30_000 => s.set(Some(div(1, 32)), 120.0),
                40_000 => s.set(None, 120.0),
                _ => {}
            }
            out.push(s.process(sine(i)));
        }
        let max_step = out.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(max_step < 0.05, "a jump of {max_step}");
    }

    #[test]
    fn stutter_combinator_follows_its_schedule() {
        use crate::signal::{Ctx, Signal, SignalExt};
        let mut sig = crate::osc::saw(110.0).stutter(&[(0.5, Some(div(1, 16)))]);
        let mut plain = crate::osc::saw(110.0);
        let ctx = Ctx::new(RATE);
        for i in 0..24_000 {
            assert_eq!(sig.next(&ctx), plain.next(&ctx), "untouched before 0.5 s (sample {i})");
        }
    }
}
