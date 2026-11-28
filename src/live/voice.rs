//! The playground voice: whatever we've built so far, wired up to play live.
//!
//! Each step adds its new piece here, so it can be played the moment it
//! exists. Edit freely and re-run `synth play` to hear changes.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;

use crate::env::{adsr, Adsr};
use crate::filter::{ladder, Ladder};
use crate::lfo::{lfo, Lfo, LfoShape};
use crate::noise::{white_noise, WhiteNoise};
use crate::osc::{osc, transpose, Osc, Transpose, Waveform};
use crate::signal::{note, Ctx, Mul, Note, Signal, SignalExt};

/// The shapes the waveform buttons choose between, in button order.
pub const WAVES: [Waveform; 5] = [
    Waveform::Sine,
    Waveform::Triangle,
    Waveform::Square { width: 0.5 },
    Waveform::Square { width: 0.15 },
    Waveform::Saw,
];

/// How far the second oscillator is tuned above the first: 0.6% sharp,
/// about a tenth of a semitone. At A440 that's ~2.6 Hz apart, so the two
/// drift in and out of step about 2.6 times a second.
pub const DETUNE: f32 = 1.006;

/// Envelope presets that `P` cycles through: (name, [attack s, decay s,
/// sustain level, release s]).
pub const ENVELOPES: [(&str, [f32; 4]); 5] = [
    ("organ", [0.003, 0.0, 1.0, 0.01]),
    ("pluck", [0.002, 0.3, 0.0, 0.15]),
    ("piano-ish", [0.002, 1.8, 0.0, 0.4]),
    ("brass", [0.06, 0.15, 0.7, 0.12]),
    ("pad", [0.8, 0.5, 0.8, 1.5]),
];

/// Where the LFO is plugged in, cycled with `L`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LfoTarget {
    Off,
    /// Pitch: ±0.03 octaves (about a third of a semitone).
    Vibrato,
    /// Volume: swinging between 20% and 100%.
    Tremolo,
    /// Filter cutoff: ±2 octaves around the cutoff setting.
    Filter,
}

/// LFO destinations in the order `L` cycles through them.
pub const LFO_TARGETS: [LfoTarget; 4] = [LfoTarget::Off, LfoTarget::Vibrato, LfoTarget::Tremolo, LfoTarget::Filter];
/// LFO shapes in the order `O` cycles through them.
pub const LFO_SHAPES: [LfoShape; 5] = [LfoShape::Sine, LfoShape::Triangle, LfoShape::Square, LfoShape::Saw, LfoShape::SampleHold];

/// A number shared between threads that is also a signal: a knob.
///
/// The window turns it (`set`); anything holding a clone can read it, and
/// because it's a [`Signal`] it plugs straight into a cutoff, a pitch, a
/// level. Stored as the bits of an `f32` in an atomic, since there's no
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

/// Settings the window changes while you play, shared with the audio thread.
///
/// Each field is an atomic (or a [`Knob`], which wraps one): the simplest
/// thing two threads can share without either ever waiting. The window
/// writes, the voice reads every sample.
#[derive(Debug)]
pub struct Controls {
    /// Index into [`WAVES`].
    pub wave: AtomicUsize,
    /// PolyBLEP on (true) or naive, aliasing shapes (false).
    pub band_limited: AtomicBool,
    /// Mix in a second oscillator, slightly sharp.
    pub detune: AtomicBool,
    /// Mix in white noise.
    pub noise: AtomicBool,
    /// Index into [`ENVELOPES`].
    pub envelope: AtomicUsize,
    /// Filter cutoff in Hz.
    pub cutoff: Knob,
    /// Filter resonance, 0 to about 1.05.
    pub resonance: Knob,
    /// Index into [`LFO_TARGETS`].
    pub lfo_target: AtomicUsize,
    /// Index into [`LFO_SHAPES`].
    pub lfo_shape: AtomicUsize,
    /// LFO speed in Hz.
    pub lfo_rate: Knob,
}

/// Cutoff range for the live filter. At the top it's effectively open.
pub const CUTOFF_RANGE: (f32, f32) = (40.0, 20_000.0);
/// LFO rate range in Hz.
pub const LFO_RATE_RANGE: (f32, f32) = (0.1, 20.0);

impl Controls {
    pub fn cutoff(&self) -> f32 {
        self.cutoff.get()
    }

    pub fn set_cutoff(&self, hz: f32) {
        self.cutoff.set(hz.clamp(CUTOFF_RANGE.0, CUTOFF_RANGE.1));
    }

    pub fn resonance(&self) -> f32 {
        self.resonance.get()
    }

    /// 0 is none, 1 is the edge of self-oscillation; allowed a little past.
    pub fn set_resonance(&self, r: f32) {
        self.resonance.set(r.clamp(0.0, 1.05));
    }

    pub fn set_lfo_rate(&self, hz: f32) {
        self.lfo_rate.set(hz.clamp(LFO_RATE_RANGE.0, LFO_RATE_RANGE.1));
    }

    pub fn lfo_target(&self) -> LfoTarget {
        LFO_TARGETS[self.lfo_target.load(Ordering::Relaxed) % LFO_TARGETS.len()]
    }

    pub fn lfo_shape(&self) -> LfoShape {
        LFO_SHAPES[self.lfo_shape.load(Ordering::Relaxed) % LFO_SHAPES.len()]
    }
}

impl Default for Controls {
    /// A single band-limited saw, filter open, LFO off.
    fn default() -> Self {
        Self {
            wave: AtomicUsize::new(4),
            band_limited: AtomicBool::new(true),
            detune: AtomicBool::new(false),
            noise: AtomicBool::new(false),
            envelope: AtomicUsize::new(0),
            cutoff: Knob::new(CUTOFF_RANGE.1),
            resonance: Knob::new(0.0),
            lfo_target: AtomicUsize::new(0),
            lfo_shape: AtomicUsize::new(0),
            lfo_rate: Knob::new(5.0),
        }
    }
}

/// Step 10: two oscillators (the second slightly sharp) and a noise source,
/// through a Moog-style ladder filter, shaped by an envelope, with an LFO
/// that can be plugged into the pitch, the cutoff or the volume.
pub fn playground_voice(controls: Arc<Controls>) -> Box<dyn Signal> {
    let [a, d, s, r] = ENVELOPES[0].1;
    // Patch points the LFO drives. Each is a knob the voice turns itself,
    // sample by sample, and the parts below read.
    let pitch_mod = Knob::new(0.0); // octaves
    let cutoff_mod = Knob::new(0.0); // octaves
    let source = Source {
        osc_a: osc(WAVES[0], transpose(note(), pitch_mod.clone())),
        osc_b: osc(WAVES[0], transpose(note().scale(DETUNE), pitch_mod.clone())),
        noise: white_noise(1),
        controls: controls.clone(),
    };
    Box::new(Playground {
        filtered: ladder(source, transpose(controls.cutoff.clone(), cutoff_mod.clone()), controls.resonance.clone()),
        env: adsr(a, d, s, r),
        lfo: lfo(LfoShape::Sine, 5.0),
        pitch_mod,
        cutoff_mod,
        controls,
    })
}

/// Everything before the filter: the oscillators and noise, mixed.
struct Source {
    osc_a: Osc<Transpose<Note, Knob>>,
    osc_b: Osc<Transpose<Mul<Note, f32>, Knob>>,
    noise: WhiteNoise,
    controls: Arc<Controls>,
}

impl Signal for Source {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let c = &self.controls;
        let wave = WAVES[c.wave.load(Ordering::Relaxed) % WAVES.len()];
        let band_limited = c.band_limited.load(Ordering::Relaxed);
        self.osc_a.set_wave(wave);
        self.osc_a.set_band_limited(band_limited);
        self.osc_b.set_wave(wave);
        self.osc_b.set_band_limited(band_limited);

        // Always run every part, even when muted, so each keeps its phase
        // and switching one on doesn't start it from a jarring point.
        let a = self.osc_a.next(ctx);
        let b = self.osc_b.next(ctx);
        let n = self.noise.next(ctx);

        let tone = if c.detune.load(Ordering::Relaxed) { 0.5 * a + 0.5 * b } else { a };
        if c.noise.load(Ordering::Relaxed) { 0.75 * tone + 0.25 * n } else { tone }
    }
}

struct Playground {
    filtered: Ladder<Source, Transpose<Knob, Knob>, Knob>,
    env: Adsr,
    lfo: Lfo,
    pitch_mod: Knob,
    cutoff_mod: Knob,
    controls: Arc<Controls>,
}

impl Signal for Playground {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let c = &self.controls;
        let [at, de, su, re] = ENVELOPES[c.envelope.load(Ordering::Relaxed) % ENVELOPES.len()].1;
        self.env.set(at, de, su, re);

        // The LFO runs first; its value is routed to one destination.
        self.lfo.set_rate(c.lfo_rate.get());
        self.lfo.set_shape(c.lfo_shape());
        let wobble = self.lfo.next(ctx);
        let target = c.lfo_target();
        self.pitch_mod.set(if target == LfoTarget::Vibrato { 0.03 * wobble } else { 0.0 });
        self.cutoff_mod.set(if target == LfoTarget::Filter { 2.0 * wobble } else { 0.0 });
        let tremolo = if target == LfoTarget::Tremolo { 0.6 + 0.4 * wobble } else { 1.0 };

        // The VCA: the envelope (and tremolo) set the volume, sample by sample.
        self.filtered.next(ctx) * self.env.next(ctx) * tremolo
    }
}
