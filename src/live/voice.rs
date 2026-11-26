//! The playground voice: whatever we've built so far, wired up to play live.
//!
//! Each step adds its new piece here, so it can be played the moment it
//! exists. Edit freely and re-run `synth play` to hear changes.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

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
}

impl Default for Controls {
    /// A single band-limited saw.
    fn default() -> Self {
        Self {
            wave: AtomicUsize::new(4),
            band_limited: AtomicBool::new(true),
            detune: AtomicBool::new(false),
            noise: AtomicBool::new(false),
        }
    }
}

/// Step 6: two oscillators (the second slightly sharp) and a noise source,
/// mixed according to the controls.
pub fn playground_voice(controls: Arc<Controls>) -> Box<dyn Signal> {
    Box::new(Playground {
        osc_a: osc(WAVES[0], note()),
        osc_b: osc(WAVES[0], note().scale(DETUNE)),
        noise: white_noise(1),
        controls,
    })
}

struct Playground {
    osc_a: Osc<Note>,
    osc_b: Osc<Mul<Note, f32>>,
    noise: WhiteNoise,
    controls: Arc<Controls>,
}

impl Signal for Playground {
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
