//! # Drums: percussion from synth parts
//!
//! The drum machines that shaped dance music, Roland's TR-808 (1980) and
//! TR-909 (1983) above all, didn't play recordings of drums. They built
//! each drum from the same parts as a synth: oscillators, noise, filters
//! and envelopes, each set to imitate (loosely!) the physics of a real drum.
//! Their slightly artificial sound became the sound of house, techno and
//! electro. Here are five, made only from parts this synth already has:
//!
//! - **Kick** ([`kick`]): a sine whose pitch dives from about 160 Hz to 48 Hz in
//!   a few dozen milliseconds. The dive is the "punch", like a drum skin
//!   that's tighter the instant it's struck; the low sine that's left is the
//!   "boom". A tiny burst of high noise on top adds the beater's click.
//! - **Snare** ([`snare`]): two layers, like the real thing. A short
//!   pitched body (the drum shell ringing) and a longer burst of bright noise
//!   (the snare wires rattling against the bottom skin).
//! - **Clap** ([`clap`]): a band of noise, struck three times in quick
//!   succession and then left to ring. Hands clapping together never all
//!   land at once, and those few milliseconds of smear are what makes it
//!   sound like a clap rather than a click.
//! - **Hi-hats** ([`closed_hat`], [`open_hat`]): noise with everything but the
//!   very top taken away by a high-pass filter. Closed is a short tick,
//!   open rings on. On a real kit they're the same two cymbals, so closing
//!   the hat cuts off an open one that's still ringing; drum machines copy
//!   this as a **choke**, and so does the [`DrumKit`].
//!
//! A drum ignores which note plays it: its pitch is part of its recipe.
//! Velocity still sets how hard it's hit.

use crate::env::adsr;
use crate::event::NoteEvent;
use crate::noise::white_noise;
use crate::osc::{sine, triangle};
use crate::output::soft_clip;
use crate::signal::{Ctx, Signal, SignalExt};

/// Output level for the whole kit: drums hit hard, and several at once
/// would go past full scale.
const KIT_GAIN: f32 = 0.6;

/// The kick: a sine with a fast pitch dive, and a click.
pub fn kick() -> Box<dyn Signal> {
    // 158 Hz diving to 48 Hz: most of the way within about 50 ms.
    let pitch = adsr(0.0, 0.25, 0.0, 0.25).scale(110.0).offset(48.0);
    let body = sine(pitch).mul(adsr(0.0, 0.45, 0.0, 0.1));
    let click = white_noise(1).highpass(2000.0).mul(adsr(0.0, 0.006, 0.0, 0.006)).scale(0.3);
    body.add(click).boxed()
}

/// The snare: a short pitched body under a longer rattle of bright noise.
pub fn snare() -> Box<dyn Signal> {
    let body = triangle(adsr(0.0, 0.03, 0.0, 0.03).scale(60.0).offset(180.0)).mul(adsr(0.0, 0.12, 0.0, 0.05));
    let wires = white_noise(2).highpass(1500.0).mul(adsr(0.0, 0.18, 0.0, 0.05));
    body.scale(0.6).add(wires.scale(0.7)).boxed()
}

/// The clap: a band of noise, struck three times then left to ring.
pub fn clap() -> Box<dyn Signal> {
    white_noise(3).highpass(900.0).ladder(2500.0, 0.2).mul(clap_bursts()).scale(1.6).boxed()
}

/// A closed hi-hat: a short tick of very high noise.
pub fn closed_hat() -> Box<dyn Signal> {
    white_noise(4).highpass(7000.0).mul(adsr(0.0, 0.05, 0.0, 0.03)).scale(0.5).boxed()
}

/// An open hi-hat: the same, ringing on. Releasing its gate (as a closed
/// hat does in the kit) cuts it short.
pub fn open_hat() -> Box<dyn Signal> {
    white_noise(5).highpass(6000.0).mul(adsr(0.0, 0.45, 0.0, 0.04)).scale(0.4).boxed()
}

/// A clap's envelope: three quick bursts 11 ms apart, then a tail.
pub fn clap_bursts() -> ClapBursts {
    ClapBursts { since: u32::MAX }
}

/// See [`clap_bursts`].
#[derive(Debug, Clone)]
pub struct ClapBursts {
    /// Samples since the last trigger.
    since: u32,
}

impl Signal for ClapBursts {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        if ctx.trigger {
            self.since = 0;
        }
        let t = self.since as f32 / ctx.sample_rate;
        self.since = self.since.saturating_add(1);
        // Each burst jumps up and dies within a few milliseconds; the last
        // one rings on as the tail.
        let burst = |start: f32, decay_s: f32| if t >= start { (-(t - start) / decay_s).exp() } else { 0.0 };
        burst(0.0, 0.004) + burst(0.011, 0.004) + burst(0.022, 0.06)
    }
}

/// The drums in the kit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drum {
    Kick,
    Snare,
    Clap,
    ClosedHat,
    OpenHat,
}

impl Drum {
    pub const ALL: [Drum; 5] = [Drum::Kick, Drum::Snare, Drum::Clap, Drum::ClosedHat, Drum::OpenHat];

    /// Which drum a key plays, by its note name, in any octave. The layout
    /// follows General MIDI's drum map (C kick, D snare, D# clap, F# closed
    /// hat, A# open hat), so other software's drum parts play the right
    /// drums too.
    pub fn for_key(key: u8) -> Option<Drum> {
        match key % 12 {
            0 => Some(Drum::Kick),
            2 => Some(Drum::Snare),
            3 => Some(Drum::Clap),
            6 => Some(Drum::ClosedHat),
            10 => Some(Drum::OpenHat),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Drum::Kick => "kick",
            Drum::Snare => "snare",
            Drum::Clap => "clap",
            Drum::ClosedHat => "closed hat",
            Drum::OpenHat => "open hat",
        }
    }

    fn build(self) -> Box<dyn Signal> {
        match self {
            Drum::Kick => kick(),
            Drum::Snare => snare(),
            Drum::Clap => clap(),
            Drum::ClosedHat => closed_hat(),
            Drum::OpenHat => open_hat(),
        }
    }
}

/// One drum and the context it plays in: its gate stays open after a hit,
/// so each drum plays out its whole envelope however briefly the key is
/// pressed (drums are **one-shots**).
struct DrumVoice {
    drum: Drum,
    signal: Box<dyn Signal>,
    ctx: Ctx,
}

/// The five drums, played from notes. Each drum is one voice: hitting it
/// again restarts it, as on a drum machine.
pub struct DrumKit {
    voices: Vec<DrumVoice>,
}

impl DrumKit {
    /// Builds (allocates) every drum, so make it before audio starts.
    pub fn new(sample_rate: f32) -> Self {
        let voices = Drum::ALL
            .iter()
            .map(|&drum| DrumVoice { drum, signal: drum.build(), ctx: Ctx::new(sample_rate) })
            .collect();
        Self { voices }
    }

    pub fn handle(&mut self, ev: NoteEvent) {
        // Key-ups don't matter to one-shots, nor does releasing everything.
        let NoteEvent::On { key, velocity } = ev else { return };
        let Some(drum) = Drum::for_key(key) else { return };
        for v in &mut self.voices {
            if v.drum == drum {
                v.ctx.trigger = true;
                v.ctx.gate = true;
                v.ctx.velocity = velocity;
            } else if drum == Drum::ClosedHat && v.drum == Drum::OpenHat {
                v.ctx.gate = false; // the choke: closing the hat silences an open one
            }
        }
    }

    pub fn next_sample(&mut self) -> f32 {
        self.next_parts().0
    }

    /// The whole kit, and the kick on its own (for a sidechain to follow).
    pub fn next_parts(&mut self) -> (f32, f32) {
        let (mut sum, mut kick) = (0.0, 0.0);
        for v in &mut self.voices {
            let x = v.signal.next(&v.ctx) * v.ctx.velocity;
            if v.drum == Drum::Kick {
                kick = x * KIT_GAIN;
            }
            sum += x;
            v.ctx.trigger = false;
        }
        (soft_clip(sum * KIT_GAIN), kick)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plot::spectrum_db;

    const RATE: f32 = 48_000.0;

    /// Hit a drum once and collect `seconds` of it.
    fn hit(drum: Drum, seconds: f32) -> Vec<f32> {
        let mut kit = DrumKit::new(RATE);
        let key = [36, 38, 39, 42, 46][Drum::ALL.iter().position(|&d| d == drum).unwrap()];
        kit.handle(NoteEvent::On { key, velocity: 1.0 });
        (0..(seconds * RATE) as usize).map(|_| kit.next_sample()).collect()
    }

    fn peak(s: &[f32]) -> f32 {
        s.iter().fold(0.0, |m, x| m.max(x.abs()))
    }

    #[test]
    fn keys_map_to_drums_in_every_octave() {
        assert_eq!(Drum::for_key(36), Some(Drum::Kick));
        assert_eq!(Drum::for_key(60), Some(Drum::Kick));
        assert_eq!(Drum::for_key(38), Some(Drum::Snare));
        assert_eq!(Drum::for_key(42), Some(Drum::ClosedHat));
        assert_eq!(Drum::for_key(46), Some(Drum::OpenHat));
        assert_eq!(Drum::for_key(40), None);
    }

    #[test]
    fn every_drum_sounds_then_dies_away() {
        for drum in Drum::ALL {
            let s = hit(drum, 1.5);
            assert!(peak(&s[..4800]) > 0.05, "{drum:?} is audible");
            assert!(peak(&s[s.len() - 4800..]) < 0.001, "{drum:?} has died away after 1.5 s");
            assert!(s.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
        }
    }

    #[test]
    fn the_kick_dives_in_pitch() {
        // Pitch from upward zero crossings, which works on short windows.
        let hz =
            |s: &[f32]| s.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f32 / (s.len() as f32 / RATE);
        let s = hit(Drum::Kick, 0.5);
        let (early, late) = (hz(&s[..1440]), hz(&s[9600..19_200]));
        assert!(early > 100.0 && late < 60.0, "starts high ({early:.0} Hz), settles low ({late:.0} Hz)");
    }

    #[test]
    fn hats_are_bright_and_the_kick_is_low() {
        let centroid = |s: &[f32]| {
            let (n, d) = spectrum_db(s, RATE).into_iter().fold((0.0, 0.0), |(n, d), (f, db)| {
                let p = 10f32.powf(db / 10.0);
                (n + f * p, d + p)
            });
            n / d
        };
        assert!(centroid(&hit(Drum::ClosedHat, 0.1)) > 6000.0);
        assert!(centroid(&hit(Drum::Kick, 0.3)) < 500.0);
    }

    #[test]
    fn the_clap_has_three_bursts() {
        let s = hit(Drum::Clap, 0.05);
        let level = |ms: f32| peak(&s[(ms * 48.0) as usize..(ms * 48.0) as usize + 48]);
        // Each burst's start is louder than the gap just before it.
        assert!(level(11.0) > level(9.5) * 2.0, "second burst");
        assert!(level(22.0) > level(20.5) * 2.0, "third burst");
    }

    #[test]
    fn a_closed_hat_chokes_an_open_one() {
        let mut kit = DrumKit::new(RATE);
        kit.handle(NoteEvent::On { key: 46, velocity: 1.0 });
        for _ in 0..4800 {
            kit.next_sample();
        }
        kit.handle(NoteEvent::On { key: 42, velocity: 1.0 });
        let after: Vec<f32> = (0..9600).map(|_| kit.next_sample()).collect();
        assert!(peak(&after[7200..]) < 0.005, "both silent 150 ms after the closed hat");
    }

    #[test]
    fn velocity_sets_how_hard_it_hits() {
        let mut kit = DrumKit::new(RATE);
        kit.handle(NoteEvent::On { key: 38, velocity: 0.25 });
        let soft = peak(&(0..4800).map(|_| kit.next_sample()).collect::<Vec<_>>());
        let loud = peak(&hit(Drum::Snare, 0.1));
        assert!(soft < loud * 0.4);
    }
}
