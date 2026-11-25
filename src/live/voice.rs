//! The playground voice: whatever we've built so far, wired up to play live.
//!
//! Each step adds its new piece here, so it can be played the moment it
//! exists. Edit freely and re-run `synth play` to hear changes.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use crate::osc::{osc, Freq, Osc, Waveform};
use crate::signal::{Ctx, Signal};

/// The shapes the waveform buttons choose between, in button order.
pub const WAVES: [Waveform; 5] = [
    Waveform::Sine,
    Waveform::Triangle,
    Waveform::Square { width: 0.5 },
    Waveform::Square { width: 0.15 },
    Waveform::Saw,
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
}

impl Default for Controls {
    /// Saw, band-limited.
    fn default() -> Self {
        Self { wave: AtomicUsize::new(4), band_limited: AtomicBool::new(true) }
    }
}

/// Step 5: an oscillator following the played note, its shape picked by the
/// waveform buttons and its anti-aliasing toggled with `B`.
pub fn playground_voice(controls: Arc<Controls>) -> Box<dyn Signal> {
    Box::new(Playground { osc: osc(WAVES[0], Freq::Note), controls })
}

struct Playground {
    osc: Osc,
    controls: Arc<Controls>,
}

impl Signal for Playground {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        // Cheap to set every sample; neither call resets the phase.
        self.osc.set_wave(WAVES[self.controls.wave.load(Ordering::Relaxed) % WAVES.len()]);
        self.osc.set_band_limited(self.controls.band_limited.load(Ordering::Relaxed));
        self.osc.next(ctx)
    }
}
