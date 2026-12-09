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

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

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
    /// The music's tempo in beats per minute, for anything that keeps time
    /// in note lengths (see [`crate::tempo`]).
    pub tempo_bpm: f32,
}

impl Ctx {
    /// A context at the given sample rate, playing A440, key not held, at
    /// 120 BPM.
    pub fn new(sample_rate: f32) -> Self {
        Self { sample_rate, freq: 440.0, gate: false, trigger: false, velocity: 1.0, tempo_bpm: 120.0 }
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

/// A number shared between threads that is also a signal: a knob, or a
/// patch point.
///
/// Whoever holds one can turn it (`set`); anything holding a clone reads it,
/// and because it's a [`Signal`] it plugs straight into a cutoff, a pitch, a
/// level. The live window uses knobs for its controls; voices use them as
/// internal patch points that modulation writes and parts read. Stored as the bits of an `f32` in an atomic, since there's no
/// atomic float.
#[derive(Debug, Clone, Default)]
pub struct Knob(Arc<AtomicU32>);

impl Knob {
    pub fn new(value: f32) -> Self {
        Self(Arc::new(AtomicU32::new(value.to_bits())))
    }

    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }

    pub fn set(&self, value: f32) {
        self.0.store(value.to_bits(), Ordering::Relaxed);
    }
}

impl Signal for Knob {
    fn next(&mut self, _ctx: &Ctx) -> f32 {
        self.get()
    }
}

// ── Combinators ─────────────────────────────────────────────────────────────
//
// Because every part is a signal, wiring parts together is just arithmetic on
// streams of numbers, one sample at a time. These methods are the patch
// cables. They work like Rust's iterator adapters: each wraps its inputs in a
// small struct, and calling `next` on the outer one pulls a sample through the
// whole chain.
//
//   saw(note()).mix(saw(note().scale(1.005)), 0.5)
//
// reads as "a saw at the note, mixed half-and-half with a saw 0.5% sharper".
// Nothing runs until something asks for samples.

/// Patch-cable methods available on every signal.
pub trait SignalExt: Signal + Sized {
    /// Sum two signals sample by sample. This is all a mixer does.
    fn add<B: Signal>(self, b: B) -> Add<Self, B> {
        Add { a: self, b }
    }

    /// Multiply two signals sample by sample. With one of them slow (an
    /// envelope, an LFO), this is a volume control that moves on its own:
    /// exactly what an analog VCA (voltage-controlled amplifier) does.
    fn mul<B: Signal>(self, b: B) -> Mul<Self, B> {
        Mul { a: self, b }
    }

    /// Multiply by a constant: a fixed volume knob, or a fixed frequency ratio.
    fn scale(self, k: f32) -> Mul<Self, f32> {
        self.mul(k)
    }

    /// Add a constant: shifts the whole signal up or down.
    fn offset(self, k: f32) -> Add<Self, f32> {
        self.add(k)
    }

    /// Crossfade: `b_level` 0.0 is all `self`, 1.0 is all `b`, 0.5 is an
    /// even blend. Unlike `add`, the result stays in the same range as the
    /// inputs.
    fn mix<B: Signal>(self, b: B, b_level: f32) -> Mix<Self, B> {
        Mix { a: self, b, b_level }
    }

    /// Keep what's above `cutoff_hz`, gently (6 dB per octave). See
    /// [`crate::filter::HighPass`].
    fn highpass<C: Signal>(self, cutoff_hz: C) -> crate::filter::HighPass<Self, C> {
        crate::filter::highpass(self, cutoff_hz)
    }

    /// Run through a Moog-style ladder low-pass. See [`crate::filter::Ladder`].
    fn ladder<C: Signal, R: Signal>(self, cutoff_hz: C, resonance: R) -> crate::filter::Ladder<Self, C, R> {
        crate::filter::ladder(self, cutoff_hz, resonance)
    }

    /// Run through the ladder as a low-pass, high-pass or band-pass. See
    /// [`crate::filter::FilterMode`].
    fn ladder_mode<C: Signal, R: Signal>(
        self,
        cutoff_hz: C,
        resonance: R,
        mode: crate::filter::FilterMode,
    ) -> crate::filter::Ladder<Self, C, R> {
        crate::filter::ladder_mode(self, cutoff_hz, resonance, mode)
    }

    /// Boost or cut a band around `freq_hz` by `gain_db`, `q` narrow: a
    /// bell EQ band. The frequency can move. See [`crate::fx::eq`].
    fn bell<F: Signal>(self, freq_hz: F, gain_db: f32, q: f32) -> crate::fx::eq::Bell<Self, F> {
        crate::fx::eq::Bell { input: self, freq: freq_hz, gain_db, q, state: Default::default() }
    }

    /// Slide toward each new value instead of jumping: on a frequency
    /// signal like `note()`, that's glide (portamento). See [`crate::glide`].
    fn glide(self, time_s: f32) -> crate::glide::Glided<Self> {
        crate::glide::Glided { input: self, glide: crate::glide::Glide::new(time_s), started: false }
    }

    /// Bend through the soft clipper. Feeding it a loud signal (`.scale(8.0)`
    /// first) is saturation, or drive. See [`crate::output::soft_clip`].
    fn soft_clip(self) -> crate::output::SoftClip<Self> {
        crate::output::SoftClip { input: self }
    }

    /// Chop everything past ±1 flat. See [`crate::distort`].
    fn hard_clip(self) -> crate::distort::HardClip<Self> {
        crate::distort::HardClip { input: self }
    }

    /// Fold everything past ±1 back inward. See [`crate::distort`].
    fn fold(self) -> crate::distort::Fold<Self> {
        crate::distort::Fold { input: self }
    }

    /// Allow only 2^bits loudness steps. See [`crate::distort`].
    fn bitcrush(self, bits: u32) -> crate::distort::Bitcrush<Self> {
        crate::distort::Bitcrush { input: self, bits }
    }

    /// Take a new value only `rate_hz` times a second, holding it between.
    /// See [`crate::distort`].
    fn downsample(self, rate_hz: f32) -> crate::distort::Downsample<Self> {
        crate::distort::Downsample { input: self, rate_hz, phase: 0.0, held: 0.0 }
    }

    /// Stutter on a schedule: at each `(seconds, length)` the stutter engages
    /// at that note length, or lets go for `None`. For demos and renders;
    /// live play drives a [`crate::fx::stutter::Stutter`] from the keys.
    fn stutter(self, schedule: &[(f32, Option<crate::tempo::Division>)]) -> crate::fx::stutter::Stuttered<Self> {
        crate::fx::stutter::Stuttered {
            input: self,
            stutter: None,
            schedule: schedule.to_vec(),
            next_change: 0,
            samples: 0,
        }
    }

    /// Gate on a schedule: at each `(seconds, pattern)` the gate starts that
    /// rhythm, or stops for `None`. For demos and renders; live play drives
    /// a [`crate::fx::gate::Gate`] from the keys.
    fn gate(self, schedule: &[(f32, Option<crate::fx::gate::Pattern>)]) -> crate::fx::gate::Gated<Self> {
        crate::fx::gate::Gated { input: self, gate: None, schedule: schedule.to_vec(), next_change: 0, samples: 0 }
    }

    /// Through a compressor. See [`crate::fx::compressor`].
    fn compress(self, settings: crate::fx::compressor::CompressorSettings) -> crate::fx::compressor::Compressed<Self> {
        crate::fx::compressor::Compressed { input: self, compressor: None, settings }
    }

    /// Compressed by `key`'s level rather than its own: a sidechain, which
    /// turns this down whenever the key is loud (say, a kick drum). The
    /// key is only listened to, never heard. See [`crate::fx::compressor`].
    fn sidechain<K: Signal>(
        self,
        key: K,
        settings: crate::fx::compressor::CompressorSettings,
    ) -> crate::fx::compressor::Sidechained<Self, K> {
        crate::fx::compressor::Sidechained { input: self, key, compressor: None, settings }
    }

    /// Put it in a room. See [`crate::fx::reverb`].
    fn reverb(self, settings: crate::fx::reverb::ReverbSettings) -> crate::fx::reverb::Reverbed<Self> {
        crate::fx::reverb::Reverbed { input: self, reverb: None, settings }
    }

    /// A sidechain pump running from the first sample. For demos and
    /// renders; live play takes its pump from the effects file.
    fn pump(self, settings: crate::fx::pump::PumpSettings) -> crate::fx::pump::Pumped<Self> {
        crate::fx::pump::Pumped { input: self, pump: None, settings }
    }

    /// Tape stop or reverse on a schedule: at each `(seconds, mode)` that mode
    /// engages, or lets go for `None`. For demos and renders; live play
    /// drives a [`crate::fx::tape::Tape`] from the keys.
    fn tape(self, schedule: &[(f32, Option<crate::fx::tape::TapeMode>)]) -> crate::fx::tape::Taped<Self> {
        crate::fx::tape::Taped { input: self, tape: None, schedule: schedule.to_vec(), next_change: 0, samples: 0 }
    }

    /// Erase the concrete type, so differently-built signals can be stored
    /// side by side (in a `Vec`, or chosen at runtime from a patch file).
    fn boxed(self) -> Box<dyn Signal>
    where
        Self: 'static,
    {
        Box::new(self)
    }
}

impl<S: Signal> SignalExt for S {}

/// `a + b`, sample by sample. See [`SignalExt::add`].
#[derive(Debug, Clone)]
pub struct Add<A, B> {
    a: A,
    b: B,
}

impl<A: Signal, B: Signal> Signal for Add<A, B> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        self.a.next(ctx) + self.b.next(ctx)
    }
}

/// `a × b`, sample by sample. See [`SignalExt::mul`].
#[derive(Debug, Clone)]
pub struct Mul<A, B> {
    a: A,
    b: B,
}

impl<A: Signal, B: Signal> Signal for Mul<A, B> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        self.a.next(ctx) * self.b.next(ctx)
    }
}

/// A crossfade between two signals. See [`SignalExt::mix`].
#[derive(Debug, Clone)]
pub struct Mix<A, B> {
    a: A,
    b: B,
    b_level: f32,
}

impl<A: Signal, B: Signal> Signal for Mix<A, B> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        self.a.next(ctx) * (1.0 - self.b_level) + self.b.next(ctx) * self.b_level
    }
}

/// The frequency of the note being played, as a signal. Feed it to an
/// oscillator to make it follow the keyboard: `saw(note())`.
#[derive(Debug, Clone, Copy)]
pub struct Note;

/// See [`Note`].
pub fn note() -> Note {
    Note
}

impl Signal for Note {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        ctx.freq
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(mut s: impl Signal) -> f32 {
        s.next(&Ctx::new(48_000.0))
    }

    #[test]
    fn mix_is_weighted_sum() {
        assert_eq!(first(1.0f32.mix(0.0, 0.25)), 0.75);
        assert_eq!(first(0.0f32.mix(1.0, 0.25)), 0.25);
    }

    #[test]
    fn arithmetic_combinators() {
        assert_eq!(first(2.0f32.add(3.0)), 5.0);
        assert_eq!(first(2.0f32.mul(3.0)), 6.0);
        assert_eq!(first(2.0f32.scale(0.5).offset(1.0)), 2.0);
    }

    #[test]
    fn boxed_is_still_a_signal() {
        assert_eq!(first(2.0f32.add(1.0).boxed()), 3.0);
    }
}

#[cfg(test)]
pub(crate) mod testutil {
    use super::{Ctx, Signal};
    use crate::osc::{sine, Osc};

    /// How much a processor changes the level of a sine at `hz`, in dB.
    /// `build` wraps a full-scale sine in the processor under test. The first
    /// 0.2 s is skipped so the filter has settled.
    pub fn gain_db_at(build: impl Fn(Osc<f32>) -> Box<dyn Signal>, hz: f32, sample_rate: f32) -> f32 {
        let ctx = Ctx::new(sample_rate);
        let mut sig = build(sine(hz));
        let out: Vec<f32> =
            (0..(sample_rate as usize)).map(|_| sig.next(&ctx)).skip((0.2 * sample_rate) as usize).collect();
        let rms = (out.iter().map(|x| x * x).sum::<f32>() / out.len() as f32).sqrt();
        20.0 * (rms / std::f32::consts::FRAC_1_SQRT_2).log10()
    }

    /// Count sign changes. A wave at `f` Hz crosses zero `2·f` times a second,
    /// so this is a cheap, robust pitch meter.
    pub fn zero_crossings(samples: &[f32]) -> usize {
        samples.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count()
    }
}
