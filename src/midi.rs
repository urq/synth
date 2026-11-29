//! # MIDI files: playing music written somewhere else
//!
//! A Standard MIDI File (`.mid`) holds no sound, only instructions: press
//! key 36 this hard now, release it half a beat later. Any instrument can
//! perform them, including ours. That makes it the bridge to music apps:
//! write a part in a piano roll, export it as MIDI, render it here, drag the
//! WAV back in.
//!
//! ## What's in the file
//!
//! A header, then one or more tracks:
//!
//! - **Header:** the *format* (0: a single track; 1: several tracks played at
//!   once, usually one per instrument plus one for tempo) and the *timing*:
//!   how many **ticks** make one beat (a quarter note), commonly 480.
//! - **Tracks:** lists of events, each stamped with how many ticks passed
//!   since the previous event (a "delta"), not an absolute time. Note on /
//!   note off (with a key number and velocity 0–127), controllers, pitch
//!   bend, and **meta events** such as tempo changes.
//!
//! The `midly` crate turns the bytes into those events for us. Everything
//! after that is ours.
//!
//! ## From ticks to seconds
//!
//! Ticks count beats; how long a beat lasts comes from **tempo** events,
//! stored as microseconds per quarter note (500,000 µs = 120 BPM, the
//! default if a file never says). Tempo can change mid-song, so converting
//! a tick to seconds means walking through the tempo changes before it:
//! each stretch contributes `ticks × (µs per quarter) / ticks per quarter`.
//! In a format 1 file the tempo usually lives in track 0 and applies to
//! every track, so we gather tempo events from all tracks into one map.
//!
//! ## Quirks handled
//!
//! - A note-on with velocity 0 means note-off (a common space-saving trick).
//! - All channels and tracks play through the one patch.
//! - When a note-off and note-on land at the same moment, the off goes
//!   first, so a repeated note restarts cleanly.
//! - Files timed in SMPTE frames (film timecode) rather than beats are rare
//!   and rejected with a clear message; so is format 2.

use anyhow::bail;
use midly::{Format, MetaMessage, MidiMessage, Smf, Timing, TrackEventKind};

use crate::event::NoteEvent;
use crate::render::TimedEvent;

/// 120 BPM, in microseconds per quarter note.
const DEFAULT_TEMPO: u32 = 500_000;

/// Read a `.mid` file's notes as timed events, sorted by time.
pub fn load_midi(bytes: &[u8]) -> anyhow::Result<Vec<TimedEvent>> {
    let smf = Smf::parse(bytes)?;
    let tpq = match smf.header.timing {
        Timing::Metrical(t) => t.as_int(),
        Timing::Timecode(..) => {
            bail!("this MIDI file is timed in SMPTE frames, which isn't supported; re-export it with beat-based timing")
        }
    };
    if smf.header.format == Format::Sequential {
        bail!("format 2 MIDI files (independent sequences) aren't supported; export as format 0 or 1");
    }

    // Pass 1: every tempo change in every track, by absolute tick.
    let mut tempo_map: Vec<(u64, u32)> = Vec::new();
    for track in &smf.tracks {
        let mut tick = 0u64;
        for e in track {
            tick += e.delta.as_int() as u64;
            if let TrackEventKind::Meta(MetaMessage::Tempo(us)) = e.kind {
                tempo_map.push((tick, us.as_int()));
            }
        }
    }
    tempo_map.sort_by_key(|&(tick, _)| tick);

    // Pass 2: the notes, converted to seconds.
    let mut events = Vec::new();
    for track in &smf.tracks {
        let mut tick = 0u64;
        for e in track {
            tick += e.delta.as_int() as u64;
            let TrackEventKind::Midi { message, .. } = e.kind else { continue };
            let event = match message {
                MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => {
                    NoteEvent::On { key: key.as_int(), velocity: vel.as_int() as f32 / 127.0 }
                }
                MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => {
                    NoteEvent::Off { key: key.as_int() }
                }
                _ => continue,
            };
            events.push(TimedEvent { time_s: ticks_to_seconds(tick, &tempo_map, tpq) as f32, event });
        }
    }

    // By time; at the same moment, note-offs before note-ons.
    events.sort_by(|a, b| a.time_s.total_cmp(&b.time_s).then(is_on(&a.event).cmp(&is_on(&b.event))));
    Ok(events)
}

fn is_on(e: &NoteEvent) -> bool {
    matches!(e, NoteEvent::On { .. })
}

/// The time in seconds of `tick`, given the tempo changes (sorted by tick;
/// 120 BPM until the first one) and the file's ticks per quarter note.
pub(crate) fn ticks_to_seconds(tick: u64, tempo_map: &[(u64, u32)], ticks_per_quarter: u16) -> f64 {
    let seconds_per_tick = |us_per_quarter: u32| us_per_quarter as f64 / 1_000_000.0 / ticks_per_quarter as f64;
    let (mut seconds, mut from, mut tempo) = (0.0, 0u64, DEFAULT_TEMPO);
    for &(at, us) in tempo_map.iter().take_while(|&&(at, _)| at < tick) {
        seconds += (at - from) as f64 * seconds_per_tick(tempo);
        from = at;
        tempo = us;
    }
    seconds + (tick - from) as f64 * seconds_per_tick(tempo)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Engine, PreparedPatch};
    use crate::event::NoteEvent;
    use crate::patch::Patch;
    use crate::render::render_events;
    use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};

    const TPQ: u16 = 480;

    /// A track event `delta` ticks after the previous one.
    fn ev(delta: u32, kind: TrackEventKind<'static>) -> TrackEvent<'static> {
        TrackEvent { delta: delta.into(), kind }
    }
    fn note_on(delta: u32, key: u8, vel: u8) -> TrackEvent<'static> {
        ev(
            delta,
            TrackEventKind::Midi {
                channel: 0.into(),
                message: MidiMessage::NoteOn { key: key.into(), vel: vel.into() },
            },
        )
    }
    fn note_off(delta: u32, key: u8) -> TrackEvent<'static> {
        ev(
            delta,
            TrackEventKind::Midi {
                channel: 0.into(),
                message: MidiMessage::NoteOff { key: key.into(), vel: 0.into() },
            },
        )
    }
    fn tempo(delta: u32, us_per_quarter: u32) -> TrackEvent<'static> {
        ev(delta, TrackEventKind::Meta(MetaMessage::Tempo(us_per_quarter.into())))
    }

    /// Write tracks into the bytes of a .mid file.
    fn smf(format: Format, timing: Timing, tracks: Vec<Vec<TrackEvent<'static>>>) -> Vec<u8> {
        let mut smf = Smf::new(Header::new(format, timing));
        for mut t in tracks {
            t.push(ev(0, TrackEventKind::Meta(MetaMessage::EndOfTrack)));
            smf.tracks.push(t);
        }
        let mut bytes = Vec::new();
        smf.write_std(&mut bytes).unwrap();
        bytes
    }

    fn metrical(tracks: Vec<Vec<TrackEvent<'static>>>) -> Vec<u8> {
        let format = if tracks.len() == 1 { Format::SingleTrack } else { Format::Parallel };
        smf(format, Timing::Metrical(TPQ.into()), tracks)
    }

    #[test]
    fn default_tempo_is_120bpm() {
        assert!((ticks_to_seconds(480, &[], TPQ) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn tempo_change_mid_song() {
        // 120 BPM for the first quarter note, then 60 BPM.
        let map = [(0, 500_000), (480, 1_000_000)];
        assert!((ticks_to_seconds(960, &map, TPQ) - 1.5).abs() < 1e-9);
    }

    #[test]
    fn notes_get_times_and_velocities() {
        let events = load_midi(&metrical(vec![vec![note_on(0, 60, 127), note_off(480, 60)]])).unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].time_s, 0.0);
        assert_eq!(events[0].event, NoteEvent::On { key: 60, velocity: 1.0 });
        assert!((events[1].time_s - 0.5).abs() < 1e-6);
        assert_eq!(events[1].event, NoteEvent::Off { key: 60 });
    }

    #[test]
    fn note_on_zero_velocity_is_off() {
        let events = load_midi(&metrical(vec![vec![note_on(0, 60, 100), note_on(480, 60, 0)]])).unwrap();
        assert_eq!(events[1].event, NoteEvent::Off { key: 60 });
    }

    #[test]
    fn format1_merges_tracks() {
        // Track 0 holds the tempo (60 BPM); track 1 the notes.
        let bytes = metrical(vec![
            vec![tempo(0, 1_000_000)],
            vec![note_on(0, 60, 64), note_off(480, 60), note_on(0, 64, 64), note_off(480, 64)],
        ]);
        let events = load_midi(&bytes).unwrap();
        let times: Vec<f32> = events.iter().map(|e| e.time_s).collect();
        assert_eq!(times, vec![0.0, 1.0, 1.0, 2.0], "tempo from track 0 applies to track 1");
        assert_eq!(events[1].event, NoteEvent::Off { key: 60 }, "at the same moment, offs come before ons");
    }

    #[test]
    fn smpte_is_rejected() {
        let bytes = smf(Format::SingleTrack, Timing::Timecode(midly::Fps::Fps25, 40), vec![vec![note_on(0, 60, 64)]]);
        let err = load_midi(&bytes).unwrap_err().to_string();
        assert!(err.contains("SMPTE"), "{err}");
    }

    #[test]
    fn missing_note_off_render_ends() {
        let events = load_midi(&metrical(vec![vec![note_on(0, 60, 64)]])).unwrap();
        let mut engine = Engine::new(PreparedPatch::new(&Patch::default()), 1000.0);
        assert_eq!(render_events(&mut engine, &events, 3.0).len(), 3000, "stops at the tail cap");
    }
}
