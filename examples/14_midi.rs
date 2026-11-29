//! Step 14: rendering MIDI files.
//!
//! Writes a short demo bassline and lead as a MIDI file, then renders it
//! through the bass and lead patches.
//!
//! Run:  cargo run --example 14_midi
//! Then: cargo run --release --bin synth -- render patches/bass.toml --midi out/14/demo_bassline.mid -o out/14/my_render.wav
//! Look: cargo run --example gallery && open out/index.html   (section "14")
//!
//! out/14/demo_bassline.mid can also be dragged into a music app to see the
//! notes on a piano roll.

use std::path::Path;

use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};
use synth::engine::{Engine, PreparedPatch};
use synth::event::key_from_name;
use synth::midi::load_midi;
use synth::patch::Patch;
use synth::plot::plot_waveform;
use synth::render::{render_events, write_wav};

const TPQ: u16 = 480;
const RATE: f32 = 48_000.0;

fn main() -> anyhow::Result<()> {
    // A two-bar bassline in sixteenth notes, 110 BPM, with accents (louder
    // notes) on the beat.
    let line = ["A1", "A1", "A2", "A1", "G1", "A1", "C2", "A1", "A1", "A1", "E2", "A1", "D2", "C2", "G1", "E1"];
    let mut bass = vec![tempo(0, 60_000_000 / 110), ev_name(0, "Bassline")];
    for (i, name) in line.iter().cycle().take(32).enumerate() {
        let key = key_from_name(name).unwrap();
        let vel = if i % 4 == 0 { 120 } else { 80 };
        bass.push(note(0, key, vel, true));
        bass.push(note(TPQ as u32 / 4 - 30, key, 0, false)); // slightly short of a 16th
        bass.push(rest(30));
    }
    let bytes = write_smf(vec![bass])?;
    std::fs::create_dir_all("out/14")?;
    std::fs::write("out/14/demo_bassline.mid", &bytes)?;

    // Read it back with our loader and render it through two patches.
    let events = load_midi(&bytes)?;
    println!("demo_bassline.mid: {} events, last at {:.2} s", events.len(), events.last().unwrap().time_s);
    for (name, toml) in [("bass", include_str!("../patches/bass.toml")), ("lead", include_str!("../patches/lead.toml"))]
    {
        let patch = Patch::from_toml(toml)?.clamped();
        let mut engine = Engine::new(PreparedPatch::new(&patch), RATE);
        let samples = render_events(&mut engine, &events, 5.0);
        let base = format!("out/14/demo_bassline_{name}");
        write_wav(Path::new(&format!("{base}.wav")), &samples, RATE as u32)?;
        plot_waveform(Path::new(&format!("{base}_wave.png")), &samples, RATE, 0.0, samples.len() as f32 / RATE)?;
        println!("wrote {base}.wav");
    }
    Ok(())
}

fn write_smf(tracks: Vec<Vec<TrackEvent<'static>>>) -> anyhow::Result<Vec<u8>> {
    let mut smf = Smf::new(Header::new(Format::SingleTrack, Timing::Metrical(TPQ.into())));
    for mut t in tracks {
        t.push(TrackEvent { delta: 0.into(), kind: TrackEventKind::Meta(MetaMessage::EndOfTrack) });
        smf.tracks.push(t);
    }
    let mut bytes = Vec::new();
    smf.write_std(&mut bytes)?;
    Ok(bytes)
}

fn note(delta: u32, key: u8, vel: u8, on: bool) -> TrackEvent<'static> {
    let message = if on {
        MidiMessage::NoteOn { key: key.into(), vel: vel.into() }
    } else {
        MidiMessage::NoteOff { key: key.into(), vel: 0.into() }
    };
    TrackEvent { delta: delta.into(), kind: TrackEventKind::Midi { channel: 0.into(), message } }
}

/// Nothing happens for `delta` ticks (an empty marker event carries the time).
fn rest(delta: u32) -> TrackEvent<'static> {
    TrackEvent { delta: delta.into(), kind: TrackEventKind::Meta(MetaMessage::Marker(b"")) }
}

fn tempo(delta: u32, us_per_quarter: u32) -> TrackEvent<'static> {
    TrackEvent { delta: delta.into(), kind: TrackEventKind::Meta(MetaMessage::Tempo(us_per_quarter.into())) }
}

fn ev_name(delta: u32, name: &'static str) -> TrackEvent<'static> {
    TrackEvent { delta: delta.into(), kind: TrackEventKind::Meta(MetaMessage::TrackName(name.as_bytes())) }
}
