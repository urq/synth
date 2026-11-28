//! # A one-note player
//!
//! The simplest possible way to play a voice live: one copy of it, and the
//! newest key wins. The player only tells the voice which note is playing
//! and whether the key is held (the gate); the voice's envelope decides what
//! that sounds like. (Until step 7 the player switched the sound on and off
//! itself, which is what made the clicks.)
//!
//! This is scaffolding. The full engine (chords, voice stealing, mono glide)
//! replaces it later.

use crate::event::{key_to_freq, NoteEvent};
use crate::live::audio::AudioSource;
use crate::signal::{Ctx, Signal};

/// Keeps one note from being painfully loud through speakers.
const LEVEL: f32 = 0.3;

pub struct SimplePlayer {
    voice: Box<dyn Signal>,
    ctx: Ctx,
    /// The key currently sounding, if any.
    key: Option<u8>,
}

impl SimplePlayer {
    pub fn new(voice: Box<dyn Signal>, sample_rate: f32) -> Self {
        Self { voice, ctx: Ctx::new(sample_rate), key: None }
    }
}

impl AudioSource for SimplePlayer {
    fn handle(&mut self, ev: NoteEvent) {
        match ev {
            NoteEvent::On { key, velocity } => {
                self.key = Some(key);
                self.ctx.freq = key_to_freq(key);
                self.ctx.velocity = velocity;
                self.ctx.gate = true;
                self.ctx.trigger = true;
            }
            // Only releasing the key that's sounding stops the note.
            NoteEvent::Off { key } if self.key == Some(key) => {
                self.key = None;
                self.ctx.gate = false;
            }
            NoteEvent::Off { .. } => {}
            NoteEvent::AllOff => {
                self.key = None;
                self.ctx.gate = false;
            }
        }
    }

    fn next_sample(&mut self) -> f32 {
        let out = self.voice.next(&self.ctx);
        self.ctx.trigger = false;
        out * LEVEL
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::adsr;
    use crate::osc::sine;
    use crate::plot::spectrum_db;
    use crate::signal::{note, SignalExt};

    const RATE: f32 = 48_000.0;

    fn player() -> SimplePlayer {
        // A sine with a quick envelope, so notes really stop.
        SimplePlayer::new(sine(note()).mul(adsr(0.002, 0.01, 1.0, 0.01)).boxed(), RATE)
    }

    fn run(p: &mut SimplePlayer, seconds: f32) -> Vec<f32> {
        (0..(seconds * RATE) as usize).map(|_| p.next_sample()).collect()
    }

    fn peak_hz(s: &[f32]) -> f32 {
        spectrum_db(s, RATE).into_iter().fold((0.0, f32::MIN), |a, b| if b.1 > a.1 { b } else { a }).0
    }

    #[test]
    fn player_gates_on_and_off() {
        let mut p = player();
        assert!(run(&mut p, 0.1).iter().all(|&x| x == 0.0), "silent before any note");
        p.handle(NoteEvent::On { key: 69, velocity: 1.0 });
        assert!(run(&mut p, 0.1).iter().any(|&x| x.abs() > 0.1), "sounds while held");
        p.handle(NoteEvent::Off { key: 69 });
        run(&mut p, 0.05); // the release
        assert!(run(&mut p, 0.1).iter().all(|&x| x == 0.0), "silent after release");
    }

    #[test]
    fn player_leaves_gating_to_the_voice() {
        // A voice with no envelope keeps sounding after release: the player
        // only passes the gate along, it doesn't cut the sound itself.
        let mut p = SimplePlayer::new(Box::new(1.0f32), RATE);
        p.handle(NoteEvent::On { key: 69, velocity: 1.0 });
        p.handle(NoteEvent::Off { key: 69 });
        assert_eq!(p.next_sample(), LEVEL);
    }

    #[test]
    fn newest_note_wins() {
        let mut p = player();
        p.handle(NoteEvent::On { key: 60, velocity: 1.0 });
        p.handle(NoteEvent::On { key: 64, velocity: 1.0 });
        let e4 = crate::event::key_to_freq(64);
        assert!((peak_hz(&run(&mut p, 1.0)) - e4).abs() <= 2.0);

        p.handle(NoteEvent::Off { key: 60 });
        assert!((peak_hz(&run(&mut p, 1.0)) - e4).abs() <= 2.0, "releasing an old key changes nothing");

        p.handle(NoteEvent::Off { key: 64 });
        run(&mut p, 0.05);
        assert!(run(&mut p, 0.1).iter().all(|&x| x == 0.0));
    }
}
