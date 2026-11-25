//! The playground voice: whatever we've built so far, wired up to play live.
//!
//! Each step adds its new piece here, so it can be played the moment it
//! exists. Edit freely and re-run `synth play` to hear changes.

use std::sync::atomic::{AtomicUsize, Ordering};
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

/// Which entry of [`WAVES`] is selected, shared between the window (which
/// writes it) and the audio thread (which reads it). An atomic number is
/// the simplest thing two threads can share without either ever waiting.
pub type WaveChoice = Arc<AtomicUsize>;

/// Step 4: a naive oscillator following the played note, its shape picked
/// by the waveform buttons.
pub fn playground_voice(choice: WaveChoice) -> Box<dyn Signal> {
    let current = choice.load(Ordering::Relaxed);
    Box::new(Playground { osc: osc(WAVES[current], Freq::Note).naive(), choice, current })
}

struct Playground {
    osc: Osc,
    choice: WaveChoice,
    current: usize,
}

impl Signal for Playground {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let wanted = self.choice.load(Ordering::Relaxed) % WAVES.len();
        if wanted != self.current {
            self.current = wanted;
            self.osc.set_wave(WAVES[wanted]);
        }
        self.osc.next(ctx)
    }
}
