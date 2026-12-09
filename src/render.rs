//! # Offline rendering
//!
//! Live audio has to keep up with a deadline; offline rendering doesn't. We
//! just call a signal's `next` as many times as we need and collect the
//! results, then save them to a WAV file you can play or inspect.

use std::path::Path;

use crate::drums::DrumKit;
use crate::engine::Engine;
use crate::engine::PreparedPatch;
use crate::event::NoteEvent;
use crate::fx::settings::FxSettings;
use crate::fx::{Chain, FxChange, Parts};
use crate::patch::Patch;
use crate::sequencer::{Pattern, Player, Sequencer};
use crate::signal::{Ctx, Signal};

/// Run `sig` for `seconds` and collect its samples.
pub fn render(sig: &mut dyn Signal, ctx: &Ctx, seconds: f32) -> Vec<f32> {
    let n = (seconds * ctx.sample_rate).round() as usize;
    (0..n).map(|_| sig.next(ctx)).collect()
}

/// Play one note through `sig`: key down for `hold_s` seconds, then key up
/// and keep rendering for `tail_s` so the release can ring out.
///
/// `ctx` supplies the sample rate and the note's frequency and velocity.
pub fn render_note(sig: &mut dyn Signal, mut ctx: Ctx, hold_s: f32, tail_s: f32) -> Vec<f32> {
    let held = (hold_s * ctx.sample_rate).round() as usize;
    let total = held + (tail_s * ctx.sample_rate).round() as usize;
    (0..total)
        .map(|i| {
            ctx.trigger = i == 0;
            ctx.gate = i < held;
            sig.next(&ctx)
        })
        .collect()
}

/// A note event at a moment in time, for scripted playing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimedEvent {
    pub time_s: f32,
    pub event: NoteEvent,
}

/// Play a list of events (sorted by time) through the engine. After the last
/// event it keeps rendering until everything has gone silent, or until
/// `max_tail_s` has passed (a note that's never released would ring forever).
pub fn render_events(engine: &mut Engine, events: &[TimedEvent], max_tail_s: f32) -> Vec<f32> {
    let rate = engine.sample_rate();
    let end_of_events = events.last().map_or(0.0, |e| e.time_s);
    let cap = ((end_of_events + max_tail_s) * rate).round() as usize;
    let mut pending = events.iter().peekable();
    let mut out = Vec::new();
    for i in 0..cap {
        let t = i as f32 / rate;
        while let Some(e) = pending.next_if(|e| e.time_s <= t) {
            engine.handle(e.event);
        }
        if pending.peek().is_none() && t >= end_of_events && engine.is_silent() {
            break;
        }
        out.push(engine.next_sample());
    }
    out
}

/// Like [`render_events`], but through the effects chain, with effect
/// changes scheduled alongside the notes as `(seconds, change)`: a scripted
/// performance of what the number keys do live. Stops once everything has
/// played, the engine is silent and every effect is off, or at the tail cap.
pub fn render_with_fx(
    engine: &mut Engine,
    events: &[TimedEvent],
    changes: &[(f32, FxChange)],
    fx: &mut Chain,
    max_tail_s: f32,
) -> Vec<f32> {
    let rate = engine.sample_rate();
    let last_event = events.last().map_or(0.0, |e| e.time_s);
    let last_change = changes.iter().map(|c| c.0).fold(0.0, f32::max);
    let end = last_event.max(last_change);
    let cap = ((end + max_tail_s) * rate).round() as usize;
    let mut pending = events.iter().peekable();
    let mut changes = changes.iter().peekable();
    let mut out = Vec::new();
    for i in 0..cap {
        let t = i as f32 / rate;
        while let Some(e) = pending.next_if(|e| e.time_s <= t) {
            engine.handle(e.event);
            fx.note(e.event);
        }
        while let Some(&(_, change)) = changes.next_if(|c| c.0 <= t) {
            fx.apply(change);
        }
        if t >= end && engine.is_silent() && fx.is_off() {
            break;
        }
        out.push(fx.process(engine.next_sample()));
    }
    out
}

/// A synth and the drums, which a sequencer plays into: the offline
/// version of `synth play --pattern`.
struct Band {
    engine: Engine,
    drums: DrumKit,
    fx: Chain,
}

impl Player for Band {
    fn drum(&mut self, key: u8, velocity: f32) {
        self.drums.handle(NoteEvent::On { key, velocity });
        self.fx.note(NoteEvent::On { key, velocity });
    }

    fn note(&mut self, ev: NoteEvent) {
        self.engine.handle(ev);
        self.fx.note(ev);
    }
}

/// Play a pattern on a patch and the drum kit for `bars` bars of 4/4,
/// through the effects in `fx` (drive, compressor, sidechain and pump; the
/// gate and the glitches are played live), then let it ring out.
pub fn render_pattern(patch: &Patch, pattern: Pattern, fx: &FxSettings, bpm: f32, bars: u32, rate: f32) -> Vec<f32> {
    let mut engine = Engine::new(PreparedPatch::new(patch), rate);
    engine.set_tempo(bpm);
    let mut band = Band { engine, drums: DrumKit::new(rate), fx: Chain::new(rate, bpm) };
    for change in [
        FxChange::Drive(fx.drive),
        FxChange::Eq(fx.eq_bands()),
        FxChange::Reverb(fx.reverb),
        FxChange::Compressor(fx.compressor),
        FxChange::Sidechain(fx.sidechain),
        FxChange::Pump(fx.pump),
    ] {
        band.fx.apply(change);
    }
    let mut seq = Sequencer::new(rate, bpm);
    seq.set_pattern(pattern);
    seq.start();
    let playing = (bars as f32 * 4.0 * 60.0 / bpm * rate) as usize;
    let tail = rate as usize; // a second to ring out
    let mut out = Vec::with_capacity(playing + tail);
    for i in 0..playing + tail {
        if i == playing {
            seq.stop(&mut band);
        }
        seq.tick(&mut band);
        let (drums, kick) = band.drums.next_parts();
        let music = band.engine.next_sample();
        out.push(band.fx.process_parts(Parts { music, drums, kick }));
    }
    out
}

/// Write mono samples to a 32-bit float WAV file, creating parent folders.
///
/// Float WAV stores our −1.0..1.0 numbers exactly, with no conversion to
/// integers and no rounding.
///
/// The file is stereo, with the same samples in both channels: some players
/// send a one-channel file only to the left ear.
pub fn write_wav(path: &Path, samples: &[f32], sample_rate: u32) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let spec =
        hound::WavSpec { channels: 2, sample_rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut writer = hound::WavWriter::create(path, spec)?;
    for &s in samples {
        // A stereo file interleaves its channels: left, right, left, right.
        writer.write_sample(s)?;
        writer.write_sample(s)?;
    }
    writer.finalize()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::adsr;

    #[test]
    fn render_note_holds_then_releases() {
        let s = render_note(&mut adsr(0.001, 0.001, 1.0, 0.05), Ctx::new(1000.0), 0.1, 0.2);
        assert_eq!(s.len(), 300);
        assert_eq!(s[50], 1.0, "held at sustain");
        assert_eq!(s[299], 0.0, "silent by the end of the tail");
    }
}

#[cfg(test)]
mod event_tests {
    use super::*;
    use crate::engine::{Engine, PreparedPatch};
    use crate::event::NoteEvent;
    use crate::patch::Patch;

    #[test]
    fn render_events_plays_then_rings_out() {
        let p = Patch::default();
        let mut e = Engine::new(PreparedPatch::new(&p), 1000.0);
        let events = [
            TimedEvent { time_s: 0.0, event: NoteEvent::On { key: 60, velocity: 1.0 } },
            TimedEvent { time_s: 0.5, event: NoteEvent::Off { key: 60 } },
        ];
        let out = render_events(&mut e, &events, 10.0);
        assert!(out.len() > 500, "keeps going after the last event for the release");
        assert!(out.len() < 1500, "stops once silent, long before the 10 s cap");
        assert!(e.is_silent());
    }

    #[test]
    fn effects_render_matches_plain_until_an_effect_engages() {
        use crate::fx::{Chain, FxChange};
        use crate::tempo::div;
        let events = [
            TimedEvent { time_s: 0.0, event: NoteEvent::On { key: 48, velocity: 1.0 } },
            TimedEvent { time_s: 1.0, event: NoteEvent::Off { key: 48 } },
        ];
        let plain = render_events(&mut Engine::new(PreparedPatch::new(&Patch::default()), 1000.0), &events, 2.0);
        let mut fx = Chain::new(1000.0, 120.0);
        let changes = [(0.5, FxChange::Stutter(Some(div(1, 16)))), (0.8, FxChange::Stutter(None))];
        let mut e = Engine::new(PreparedPatch::new(&Patch::default()), 1000.0);
        let with_fx = render_with_fx(&mut e, &events, &changes, &mut fx, 2.0);
        // The lookaheads delay the music by a few samples.
        let d = (Chain::LATENCY_S * 1000.0).round() as usize;
        assert_eq!(with_fx[d..500], plain[..500 - d], "untouched before the stutter, just delayed");
        assert_ne!(with_fx[625..750], plain[625..750], "repeating the captured slice after it");
        assert!(fx.is_off(), "let go by the end");
    }

    #[test]
    fn a_rendered_pattern_hits_on_the_beat() {
        use crate::fx::settings::FxSettings;
        use crate::sequencer::Pattern;
        let rate = 48_000.0;
        let pattern = Pattern::from_toml(r#"kick = "x...""#).unwrap(); // a kick every beat
        let out = render_pattern(&Patch::default(), pattern, &FxSettings::default(), 120.0, 1, rate);
        let beat = 24_000;
        for b in 0..4 {
            let start = out[b * beat..].iter().position(|x| x.abs() > 0.05).unwrap() + b * beat;
            // The drums come out one lookahead late: 2 ms, 96 samples.
            assert!((b * beat..b * beat + 200).contains(&start), "beat {b}: the kick starts at {start}");
        }
    }

    #[test]
    fn a_slide_glides_without_a_gap_on_a_mono_patch() {
        use crate::fx::settings::FxSettings;
        use crate::sequencer::Pattern;
        let rate = 48_000.0;
        let acid = Patch::from_toml(include_str!("../patches/acid.toml")).unwrap().clamped();
        let render = |notes: &str| {
            let p = Pattern::from_toml(&format!("notes = \"{notes}\"")).unwrap();
            render_pattern(&acid, p, &FxSettings::default(), 120.0, 1, rate)
        };
        // The quietest moment around the boundary between the two notes
        // (a sixteenth is 6000 samples; the effects add a few ms of delay).
        let dip = |s: &[f32]| {
            let window = &s[5000..7000];
            let rms = |w: &[f32]| (w.iter().map(|x| x * x).sum::<f32>() / w.len() as f32).sqrt();
            window.chunks(240).map(rms).fold(f32::MAX, f32::min)
        };
        let (separate, slid) =
            (dip(&render("A2 C3 . . . . . . . . . . . . . .")), dip(&render("A2~ C3 . . . . . . . . . . . . . .")));
        assert!(slid > separate * 3.0, "with a slide the sound carries on: {slid:.4} vs {separate:.4}");
    }

    #[test]
    fn render_events_stops_at_the_tail_cap() {
        let mut e = Engine::new(PreparedPatch::new(&Patch::default()), 1000.0);
        let events = [TimedEvent { time_s: 0.0, event: NoteEvent::On { key: 60, velocity: 1.0 } }];
        assert_eq!(render_events(&mut e, &events, 2.0).len(), 2000, "a note never released ends at the cap");
    }
}
