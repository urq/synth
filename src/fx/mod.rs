//! # Effects: processing the finished sound
//!
//! Everything up to now builds a voice. Effects come after: they take the
//! mixed output of every voice and transform it, the way pedals or a
//! mixing desk's effects work on a whole instrument. Each effect is plain
//! sample-in, sample-out processing, so it works on live play and renders
//! alike.

pub mod compressor;
pub mod drive;
pub mod eq;
pub mod gate;
pub mod pump;
pub mod reverb;
pub mod settings;
pub mod stutter;
pub mod tape;

use crate::event::NoteEvent;
use crate::fx::compressor::{Compressor, CompressorSettings};
use crate::fx::drive::DriveSettings;
use crate::fx::eq::{Eq, EqBands};
use crate::fx::gate::{Gate, Pattern};
use crate::fx::pump::{Pump, PumpSettings};
use crate::fx::reverb::{Reverb, ReverbSettings};
use crate::fx::stutter::Stutter;
use crate::fx::tape::{Tape, TapeMode};
use crate::tempo::Division;

/// One sample of sound, in the parts the effects need to tell apart.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Parts {
    /// Everything but the drums: what the sidechain ducks.
    pub music: f32,
    /// Every drum, the kick included.
    pub drums: f32,
    /// The kick alone, for the sidechain to listen to. Already in `drums`.
    pub kick: f32,
}

impl Parts {
    /// Music with no drums.
    pub fn music(x: f32) -> Self {
        Self { music: x, ..Self::default() }
    }

    pub fn scaled(self, k: f32) -> Self {
        Self { music: self.music * k, drums: self.drums * k, kick: self.kick * k }
    }
}

/// A change to one of the effects: what a held key does live, or one line
/// of a scripted performance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FxChange {
    /// Distort the whole mix with these settings (`DriveSettings::OFF` for none).
    Drive(DriveSettings),
    /// EQ the mix with these bell bands (none for flat).
    Eq(EqBands),
    /// Put the mix in a room (`ReverbSettings::OFF` for none).
    Reverb(ReverbSettings),
    /// Compress the mix with these settings (`CompressorSettings::OFF` for none).
    Compressor(CompressorSettings),
    /// Duck the music by the kick drum with these settings: the sidechain.
    Sidechain(CompressorSettings),
    /// Pump the mix with these settings (`PumpSettings::OFF` for none).
    Pump(PumpSettings),
    /// Gate with this rhythm, or stop.
    Gate(Option<Pattern>),
    /// Stutter at this note length, or let go.
    Stutter(Option<Division>),
    /// Tape stop or reverse, or let go.
    Tape(Option<TapeMode>),
}

/// Every effect, in order: the kick's sidechain, then bus drive, EQ, reverb,
/// compressor, pump, gate, stutter, tape. EQ before the compressor is the
/// usual order: shape the sound, then control its level. The reverb comes
/// before the compressor and pump, so its tail breathes with them, the
/// pumping reverb of French house. The sidechain works on the music alone, before
/// the drums join it (the kick mustn't duck itself). The drive comes next so
/// it works on the whole mix as played, then the compressor and the pump, as
/// they'd sit on a mix bus. The gate chops
/// that, a stutter repeats the gated sound, and a tape stop slows down a
/// stutter too.
///
/// It also watches the notes being played, so the pump can start its count
/// on the first note after a silence.
///
/// Live play and offline renders both use this, so a scripted demo sounds
/// exactly like playing the keys.
pub struct Chain {
    sidechain: Compressor,
    drive: DriveSettings,
    eq: Eq,
    reverb: Reverb,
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
    /// How late the music comes out: the sidechain and the compressor each
    /// look ahead (see [`compressor::LOOKAHEAD_S`]). The drums skip the
    /// sidechain, so they're only one lookahead late: 2 ms ahead of the
    /// music, far too little to hear.
    pub const LATENCY_S: f32 = 2.0 * compressor::LOOKAHEAD_S;

    /// Allocates every effect's buffers, so build it before audio starts.
    pub fn new(sample_rate: f32, bpm: f32) -> Self {
        Self {
            sidechain: Compressor::new(sample_rate),
            drive: DriveSettings::OFF,
            eq: Eq::new(sample_rate),
            reverb: Reverb::new(sample_rate),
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
            FxChange::Eq(bands) => self.eq.set(bands.as_slice()),
            FxChange::Reverb(r) => self.reverb.set(r),
            FxChange::Compressor(c) => self.compressor.set(c),
            FxChange::Sidechain(c) => self.sidechain.set(c),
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

    /// The music alone (no drums) through every effect.
    pub fn process(&mut self, x: f32) -> f32 {
        self.process_parts(Parts::music(x))
    }

    /// Music and drums through every effect, the kick keying the sidechain.
    pub fn process_parts(&mut self, p: Parts) -> f32 {
        let x = self.sidechain.process_keyed(p.music, p.kick) + p.drums;
        let x = self.reverb.process(self.eq.process(self.drive.process(x)));
        let x = self.pump.process(self.compressor.process(x));
        self.tape.process(self.stutter.process(self.gate.process(x)))
    }

    /// How many dB the compressor is turning the mix down right now.
    pub fn gain_reduction_db(&self) -> f32 {
        self.compressor.gain_reduction_db()
    }

    /// How many dB the kick is ducking the music by right now.
    pub fn sidechain_reduction_db(&self) -> f32 {
        self.sidechain.gain_reduction_db()
    }

    /// The level going into the compressor, in dB (its recent peak).
    pub fn compressor_input_db(&self) -> f32 {
        self.compressor.input_level_db()
    }

    /// Whether every effect that holds sound over time is off (the drive
    /// holds none: silence in is silence out).
    pub fn is_off(&self) -> bool {
        self.reverb.is_off() && self.gate.is_off() && self.stutter.is_off() && self.tape.is_off()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn sidechain_on() -> CompressorSettings {
        CompressorSettings { threshold_db: -30.0, ratio: 10.0, attack_ms: 1.0, release_ms: 120.0, makeup_db: 0.0 }
    }

    #[test]
    fn the_kick_ducks_the_music_but_not_the_drums() {
        let mut fx = Chain::new(RATE, 120.0);
        fx.apply(FxChange::Sidechain(sidechain_on()));
        let mut run = |p: Parts, n: usize| (0..n).map(|_| fx.process_parts(p)).last().unwrap();
        let alone = run(Parts::music(0.2), 4800);
        let with_kick = run(Parts { music: 0.2, drums: 0.0, kick: 0.8 }, 4800);
        assert!((alone - 0.2).abs() < 1e-4, "no kick, no ducking");
        assert!(with_kick < 0.05, "a loud kick ducks the music: {with_kick}");
        // The drums are added after the sidechain, so they come through whole.
        let drums = run(Parts { music: 0.0, drums: 0.5, kick: 0.5 }, 4800);
        assert!((drums - 0.5).abs() < 1e-4, "the kick doesn't duck itself: {drums}");
    }

    #[test]
    fn with_the_sidechain_off_the_kick_changes_nothing() {
        let mut fx = Chain::new(RATE, 120.0);
        let out = (0..4800).map(|_| fx.process_parts(Parts { music: 0.2, drums: 0.0, kick: 0.9 })).last().unwrap();
        assert!((out - 0.2).abs() < 1e-4);
    }
}
