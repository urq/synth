//! # Voices
//!
//! A **voice** is one complete copy of the sound chain: oscillators, mixer,
//! filter, envelopes, all able to play one note. A polyphonic synth is just
//! several voices side by side (that's the next step); a monophonic one like
//! the Minimoog has exactly one.
//!
//! A voice is split in two: the **graph**, everything up to the amplifier,
//! and the **amp envelope**, kept separate so the engine can ask the one
//! question it needs to manage voices: *has this voice finished sounding?*
//! Once the amp envelope's release ends, the voice is idle and free to play
//! another note.

use crate::env::Adsr;
use crate::signal::{Ctx, Signal};

/// One playable copy of a patch: a sound graph and the envelope that sets
/// its volume.
pub struct Voice {
    graph: Box<dyn Signal>,
    amp_env: Adsr,
}

impl Voice {
    pub fn new(graph: Box<dyn Signal>, amp_env: Adsr) -> Self {
        Self { graph, amp_env }
    }

    /// The next sample: the graph, through the amplifier (the amp envelope),
    /// scaled by how hard the note was played.
    pub fn next(&mut self, ctx: &Ctx) -> f32 {
        self.graph.next(ctx) * self.amp_env.next(ctx) * ctx.velocity
    }

    /// True once the amp envelope has finished its release.
    pub fn is_idle(&self) -> bool {
        self.amp_env.is_idle()
    }
}

/// A voice is a signal too, so it can be rendered or played like any other.
impl Signal for Voice {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        Voice::next(self, ctx)
    }
}
