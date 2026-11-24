//! # Signals: the one idea everything else is built on
//!
//! Digital audio is just a list of numbers. A speaker cone can only be at one
//! position at a time, so "sound" is a stream of positions, called **samples**,
//! each a number between −1.0 and +1.0. Play 44,100 of them per second (the
//! **sample rate**) and the ear hears a continuous wave.
//!
//! A **signal** is anything that produces that stream one sample at a time.
//! Each call to [`Signal::next`] is one tick of the clock: "give me the next
//! number." Oscillators, filters, envelopes and LFOs are all signals, and so
//! is a plain constant like `0.5`. That mirrors an analog modular synth,
//! where every module speaks the same language (voltage) and any output can
//! be patched into any input.
//!
//! Some signals carry **state** from one tick to the next: an oscillator
//! remembers where it is in its cycle, a filter remembers its last output.
//! That's why `next` takes `&mut self`. The state is explicit and lives in
//! the struct; nothing is hidden in globals.
//!
//! Everything a signal might need to know about the world (the sample rate,
//! which note is playing, whether the key is held) arrives in a [`Ctx`] on
//! every tick.

/// What the world looks like on this tick.
///
/// Passing this in explicitly, rather than storing it in each component,
/// means one voice can change note or gate and every component inside it
/// sees the change on the very next sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ctx {
    /// Samples per second. Never assume 44,100: devices commonly run at 48,000.
    pub sample_rate: f32,
    /// Frequency in Hz of the note this voice is playing.
    pub freq: f32,
    /// True while the key is held down.
    pub gate: bool,
    /// True for exactly one sample when a new note starts.
    pub trigger: bool,
    /// How hard the note was played, 0.0 to 1.0.
    pub velocity: f32,
}

impl Ctx {
    /// A context at the given sample rate, playing A440, key not held.
    pub fn new(sample_rate: f32) -> Self {
        Self { sample_rate, freq: 440.0, gate: false, trigger: false, velocity: 1.0 }
    }
}

/// Something that produces one sample per tick.
///
/// `Send` because voices will eventually run on a dedicated audio thread.
pub trait Signal: Send {
    fn next(&mut self, ctx: &Ctx) -> f32;
}

/// A plain number is a signal that never changes, like a knob nobody touches.
/// This lets any parameter accept either a fixed value or another signal.
impl Signal for f32 {
    fn next(&mut self, _ctx: &Ctx) -> f32 {
        *self
    }
}

/// A boxed signal is still a signal, so patches built at runtime (from a file,
/// say) work everywhere a concrete type does.
impl<S: Signal + ?Sized> Signal for Box<S> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        (**self).next(ctx)
    }
}

#[cfg(test)]
pub(crate) mod testutil {
    /// Count sign changes. A wave at `f` Hz crosses zero `2·f` times a second,
    /// so this is a cheap, robust pitch meter.
    pub fn zero_crossings(samples: &[f32]) -> usize {
        samples.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count()
    }
}
