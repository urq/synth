//! Step 13: mono mode, legato and glide: playing the Minimoog way.
//!
//! Run:  cargo run --example 13_mono_glide
//! Look: cargo run --example gallery && open out/index.html   (section "13")

use std::path::Path;

use synth::engine::{Engine, PreparedPatch};
use synth::event::{key_from_name, NoteEvent};
use synth::patch::{Patch, VoiceMode};
use synth::plot::plot_waveform;
use synth::render::{render_events, write_wav, TimedEvent};

const RATE: f32 = 48_000.0;
const PHRASE: [&str; 8] = ["A3", "C4", "E4", "A4", "G4", "E4", "D4", "E4"];

fn main() -> anyhow::Result<()> {
    let lead = Patch::from_toml(include_str!("../patches/lead.toml"))?.clamped();

    // 1. The phrase played legato (each note overlaps the next by 50 ms), on
    //    the lead patch as written: mono, 60 ms glide. One continuous line:
    //    the envelopes start once, and the pitch swoops between notes.
    save("1_mono_legato_glide", &lead, &phrase(0.3, 0.05))?;

    // 2. The same notes with a long, lazy glide.
    save("2_mono_long_glide", &Patch { glide_s: 0.3, ..lead.clone() }, &phrase(0.3, 0.05))?;

    // 3. The same phrase detached (a gap between notes): with no key held
    //    when the next arrives, each note starts fresh with its own attack,
    //    and doesn't glide.
    save("3_mono_detached", &lead, &phrase(0.25, -0.05))?;

    // 4. The same legato phrase in poly mode: overlapping notes ring
    //    together briefly, each with its own attack. No glide.
    save("4_poly_same_notes", &Patch { voice_mode: VoiceMode::Poly, ..lead.clone() }, &phrase(0.3, 0.05))?;

    // 5. Last-note priority: hold A3 for 2 s and tap C4 eight times a second.
    //    Each tap jumps up; each release falls back to the A3 still held.
    let a3 = key_from_name("A3").unwrap();
    let c4 = key_from_name("C4").unwrap();
    let mut trill = vec![on(0.0, a3)];
    for i in 0..16 {
        let t = 0.1 + i as f32 * 0.125;
        trill.push(on(t, c4));
        trill.push(off(t + 0.06, c4));
    }
    trill.push(off(2.2, a3));
    save("5_trill_last_note_priority", &Patch { glide_s: 0.015, ..lead.clone() }, &trill)?;

    println!("wrote out/13/*.wav and *.png");
    Ok(())
}

/// The phrase with each note `len` seconds apart, held `overlap` seconds past
/// the next note's start (negative overlap leaves a gap).
fn phrase(len: f32, overlap: f32) -> Vec<TimedEvent> {
    let mut events: Vec<TimedEvent> = PHRASE
        .iter()
        .enumerate()
        .flat_map(|(i, name)| {
            let key = key_from_name(name).unwrap();
            let start = i as f32 * len;
            [on(start, key), off(start + len + overlap, key)]
        })
        .collect();
    events.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
    events
}

fn on(time_s: f32, key: u8) -> TimedEvent {
    TimedEvent { time_s, event: NoteEvent::On { key, velocity: 1.0 } }
}

fn off(time_s: f32, key: u8) -> TimedEvent {
    TimedEvent { time_s, event: NoteEvent::Off { key } }
}

fn save(name: &str, patch: &Patch, events: &[TimedEvent]) -> anyhow::Result<()> {
    let mut engine = Engine::new(PreparedPatch::new(patch), RATE);
    let samples = render_events(&mut engine, events, 2.0);
    let base = format!("out/13/{name}");
    write_wav(Path::new(&format!("{base}.wav")), &samples, RATE as u32)?;
    plot_waveform(Path::new(&format!("{base}_wave.png")), &samples, RATE, 0.0, samples.len() as f32 / RATE)?;
    Ok(())
}
