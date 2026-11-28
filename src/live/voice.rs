//! The playground voice: whatever we've built so far, wired up to play live.
//!
//! Each step adds its new piece here, so it can be played the moment it
//! exists. Edit freely and re-run `synth play` to hear changes.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;

use crate::env::{adsr, Adsr};
use crate::filter::{ladder, Ladder};
use crate::noise::{white_noise, WhiteNoise};
use crate::osc::{osc, Osc, Waveform};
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

/// Settings the window changes while you play, shared with the audio thread.
///
/// Each field is an atomic: the simplest thing two threads can share without
/// either ever waiting. The window writes, the voice reads every sample.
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
    /// Filter cutoff in Hz, stored as the bits of an `f32` (there's no
    /// atomic float). Use [`Controls::cutoff`] and [`Controls::set_cutoff`].
    cutoff_bits: AtomicU32,
    /// Filter resonance 0..=1, as `f32` bits like the cutoff.
    resonance_bits: AtomicU32,
}

/// Cutoff range for the live filter. At the top it's effectively open.
pub const CUTOFF_RANGE: (f32, f32) = (40.0, 20_000.0);

impl Controls {
    pub fn cutoff(&self) -> f32 {
        f32::from_bits(self.cutoff_bits.load(Ordering::Relaxed))
    }

    pub fn set_cutoff(&self, hz: f32) {
        let hz = hz.clamp(CUTOFF_RANGE.0, CUTOFF_RANGE.1);
        self.cutoff_bits.store(hz.to_bits(), Ordering::Relaxed);
    }

    pub fn resonance(&self) -> f32 {
        f32::from_bits(self.resonance_bits.load(Ordering::Relaxed))
    }

    /// 0 is none, 1 is the edge of self-oscillation; allowed a little past.
    pub fn set_resonance(&self, r: f32) {
        self.resonance_bits.store(r.clamp(0.0, 1.05).to_bits(), Ordering::Relaxed);
    }
}

impl Default for Controls {
    /// A single band-limited saw.
    fn default() -> Self {
        Self {
            wave: AtomicUsize::new(4),
            band_limited: AtomicBool::new(true),
            detune: AtomicBool::new(false),
            noise: AtomicBool::new(false),
            envelope: AtomicUsize::new(0),
            cutoff_bits: AtomicU32::new(CUTOFF_RANGE.1.to_bits()),
            resonance_bits: AtomicU32::new(0f32.to_bits()),
        }
    }
}

/// Step 9: two oscillators (the second slightly sharp) and a noise source,
/// mixed according to the controls, through a Moog-style ladder filter
/// (↑/↓ cutoff, ←/→ resonance), then shaped by an envelope (the VCA).
pub fn playground_voice(controls: Arc<Controls>) -> Box<dyn Signal> {
    let [a, d, s, r] = ENVELOPES[0].1;
    let source = Source {
        osc_a: osc(WAVES[0], note()),
        osc_b: osc(WAVES[0], note().scale(DETUNE)),
        noise: white_noise(1),
        controls: controls.clone(),
    };
    Box::new(Playground {
        filtered: ladder(source, LiveCutoff(controls.clone()), LiveResonance(controls.clone())),
        env: adsr(a, d, s, r),
        controls,
    })
}

/// Everything before the filter: the oscillators and noise, mixed.
struct Source {
    osc_a: Osc<Note>,
    osc_b: Osc<Mul<Note, f32>>,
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

/// The cutoff knob, as a signal: whatever the window last set.
struct LiveCutoff(Arc<Controls>);

impl Signal for LiveCutoff {
    fn next(&mut self, _ctx: &Ctx) -> f32 {
        self.0.cutoff()
    }
}

/// The resonance knob, as a signal.
struct LiveResonance(Arc<Controls>);

impl Signal for LiveResonance {
    fn next(&mut self, _ctx: &Ctx) -> f32 {
        self.0.resonance()
    }
}

struct Playground {
    filtered: Ladder<Source, LiveCutoff, LiveResonance>,
    env: Adsr,
    controls: Arc<Controls>,
}

impl Signal for Playground {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let [at, de, su, re] = ENVELOPES[self.controls.envelope.load(Ordering::Relaxed) % ENVELOPES.len()].1;
        self.env.set(at, de, su, re);
        // The VCA: the envelope sets the volume, sample by sample.
        self.filtered.next(ctx) * self.env.next(ctx)
    }
}
