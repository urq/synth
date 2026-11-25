//! The playground voice: whatever we've built so far, wired up to play live.
//!
//! Each step adds its new piece here, so it can be played the moment it
//! exists. Edit freely and re-run `synth play` to hear changes.

use crate::osc::{osc, Freq, Waveform};
use crate::signal::Signal;

/// Step 4: a naive saw following the played note.
pub fn playground_voice() -> Box<dyn Signal> {
    Box::new(osc(Waveform::Saw, Freq::Note).naive())
}
