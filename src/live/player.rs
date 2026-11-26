//! # A one-note player
//!
//! The simplest possible way to play a voice live: one copy of it, and the
//! newest key wins. A note is switched fully on when the key goes down and
//! fully off when it comes up. Switching instantly is what makes the
//! **click** you'll hear at the start and end of every note: the wave jumps
//! from wherever it was to zero in a single sample, and a jump that sudden
//! contains a burst of every frequency at once. Step 7's envelope fixes this
//! by fading notes in and out.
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
        // The voice keeps running even when silent, so its phase carries on
        // smoothly; we just don't let it through.
        let out = self.voice.next(&self.ctx);
        self.ctx.trigger = false;
        if self.ctx.gate { out * LEVEL } else { 0.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::osc::sine;
    use crate::signal::note;
    use crate::plot::spectrum_db;

    const RATE: f32 = 48_000.0;

    fn player() -> SimplePlayer {
        SimplePlayer::new(Box::new(sine(note())), RATE)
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
        assert!(run(&mut p, 0.1).iter().all(|&x| x == 0.0), "silent after release");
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
        assert!(run(&mut p, 0.1).iter().all(|&x| x == 0.0));
    }
}
