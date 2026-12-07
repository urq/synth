//! # Effects: processing the finished sound
//!
//! Everything up to now builds a voice. Effects come after: they take the
//! mixed output of every voice and transform it, the way pedals or a
//! mixing desk's effects work on a whole instrument. Each effect is plain
//! sample-in, sample-out processing, so it works on live play and renders
//! alike.

pub mod compressor;
pub mod drive;
pub mod gate;
pub mod pump;
pub mod settings;
pub mod stutter;
pub mod tape;

use crate::event::NoteEvent;
use crate::fx::compressor::{Compressor, CompressorSettings};
use crate::fx::drive::DriveSettings;
use crate::fx::gate::{Gate, Pattern};
use crate::fx::pump::{Pump, PumpSettings};
use crate::fx::stutter::Stutter;
use crate::fx::tape::{Tape, TapeMode};
use crate::tempo::Division;

/// A change to one of the effects: what a held key does live, or one line
/// of a scripted performance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FxChange {
    /// Distort the whole mix with these settings (`DriveSettings::OFF` for none).
    Drive(DriveSettings),
    /// Compress the mix with these settings (`CompressorSettings::OFF` for none).
    Compressor(CompressorSettings),
    /// Pump the mix with these settings (`PumpSettings::OFF` for none).
    Pump(PumpSettings),
    /// Gate with this rhythm, or stop.
    Gate(Option<Pattern>),
    /// Stutter at this note length, or let go.
    Stutter(Option<Division>),
    /// Tape stop or reverse, or let go.
    Tape(Option<TapeMode>),
}

/// Every effect, in order: bus drive, compressor, pump, gate, stutter, tape.
/// The drive comes first so it works on the whole mix as played, then the
/// compressor and the pump, as they'd sit on a mix bus. The gate chops
/// that, a stutter repeats the gated sound, and a tape stop slows down a
/// stutter too.
///
/// It also watches the notes being played, so the pump can start its count
/// on the first note after a silence.
///
/// Live play and offline renders both use this, so a scripted demo sounds
/// exactly like playing the keys.
pub struct Chain {
    drive: DriveSettings,
    compressor: Compressor,
    pump: Pump,
    /// Which keys are down, to notice the first note after a silence.
    held: [bool; 128],
    gate: Gate,
    stutter: Stutter,
    tape: Tape,
    /// The tempo the effects keep time by.
    bpm: f32,
}

impl Chain {
    /// Allocates every effect's buffers, so build it before audio starts.
    pub fn new(sample_rate: f32, bpm: f32) -> Self {
        Self {
            drive: DriveSettings::OFF,
            compressor: Compressor::new(sample_rate),
            pump: Pump::new(sample_rate),
            held: [false; 128],
            gate: Gate::new(sample_rate),
            stutter: Stutter::new(sample_rate),
            tape: Tape::new(sample_rate),
            bpm,
        }
    }

    pub fn apply(&mut self, change: FxChange) {
        match change {
            FxChange::Drive(d) => self.drive = d,
            FxChange::Compressor(c) => self.compressor.set(c),
            FxChange::Pump(p) => self.pump.set(p, self.bpm),
            FxChange::Gate(p) => self.gate.set(p, self.bpm),
            FxChange::Stutter(d) => self.stutter.set(d, self.bpm),
            FxChange::Tape(m) => self.tape.set(m, self.bpm),
        }
    }

    /// A note was played or released.
    pub fn note(&mut self, ev: NoteEvent) {
        match ev {
            NoteEvent::On { key, .. } => {
                if !self.held.contains(&true) {
                    self.pump.restart();
                }
                self.held[key as usize & 127] = true;
            }
            NoteEvent::Off { key } => self.held[key as usize & 127] = false,
            NoteEvent::AllOff => self.held = [false; 128],
        }
    }

    pub fn process(&mut self, x: f32) -> f32 {
        let x = self.pump.process(self.compressor.process(self.drive.process(x)));
        self.tape.process(self.stutter.process(self.gate.process(x)))
    }

    /// How many dB the compressor is turning the mix down right now.
    pub fn gain_reduction_db(&self) -> f32 {
        self.compressor.gain_reduction_db()
    }

    /// The level going into the compressor, in dB (its recent peak).
    pub fn compressor_input_db(&self) -> f32 {
        self.compressor.input_level_db()
    }

    /// Whether every effect that holds sound over time is off (the drive
    /// holds none: silence in is silence out).
    pub fn is_off(&self) -> bool {
        self.gate.is_off() && self.stutter.is_off() && self.tape.is_off()
    }
}
