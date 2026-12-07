//! # Effects: processing the finished sound
//!
//! Everything up to now builds a voice. Effects come after: they take the
//! mixed output of every voice and transform it, the way pedals or a
//! mixing desk's effects work on a whole instrument. Each effect is plain
//! sample-in, sample-out processing, so it works on live play and renders
//! alike.

pub mod gate;
pub mod settings;
pub mod stutter;
pub mod tape;

use crate::fx::gate::{Gate, Pattern};
use crate::fx::stutter::Stutter;
use crate::fx::tape::{Tape, TapeMode};
use crate::tempo::Division;

/// A change to one of the effects: what a held key does live, or one line
/// of a scripted performance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FxChange {
    /// Gate with this rhythm, or stop.
    Gate(Option<Pattern>),
    /// Stutter at this note length, or let go.
    Stutter(Option<Division>),
    /// Tape stop or reverse, or let go.
    Tape(Option<TapeMode>),
}

/// Every effect, in order: gate, then stutter, then tape. A stutter repeats
/// the gated sound, and a tape stop slows down a stutter too.
///
/// Live play and offline renders both use this, so a scripted demo sounds
/// exactly like playing the keys.
pub struct Chain {
    gate: Gate,
    stutter: Stutter,
    tape: Tape,
    /// The tempo the effects keep time by.
    bpm: f32,
}

impl Chain {
    /// Allocates every effect's buffers, so build it before audio starts.
    pub fn new(sample_rate: f32, bpm: f32) -> Self {
        Self { gate: Gate::new(sample_rate), stutter: Stutter::new(sample_rate), tape: Tape::new(sample_rate), bpm }
    }

    pub fn apply(&mut self, change: FxChange) {
        match change {
            FxChange::Gate(p) => self.gate.set(p, self.bpm),
            FxChange::Stutter(d) => self.stutter.set(d, self.bpm),
            FxChange::Tape(m) => self.tape.set(m, self.bpm),
        }
    }

    pub fn process(&mut self, x: f32) -> f32 {
        self.tape.process(self.stutter.process(self.gate.process(x)))
    }

    /// Whether every effect is off and passing the sound straight through.
    pub fn is_off(&self) -> bool {
        self.gate.is_off() && self.stutter.is_off() && self.tape.is_off()
    }
}
