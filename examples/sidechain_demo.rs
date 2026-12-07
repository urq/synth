//! The kick ducking the music: a real sidechain compressor, before and after.
//!
//! Four bars at 120 BPM: a kick on every beat, a clap on 2 and 4, hi-hats
//! between the beats, and a held chord on patches/pad.toml. Bars 1–2 play
//! it straight; in bars 3–4 a compressor on the chord listens to the kick,
//! so every kick ducks the chord and it swells back in between. Listen for
//! the kick getting clearer and the chord starting to breathe with it.
//!
//! Run:  cargo run --release --example sidechain_demo
//! Look: cargo run --example gallery && open out/index.html   (section "sidechain")
//!
//! Pass another patch to hear it ducked instead: `-- patches/lead.toml`.

use std::path::Path;

use synth::drums::DrumKit;
use synth::engine::{Engine, PreparedPatch};
use synth::event::{key_from_name, NoteEvent};
use synth::fx::compressor::CompressorSettings;
use synth::fx::{Chain, FxChange, Parts};
use synth::patch::Patch;
use synth::plot::plot_waveform;
use synth::render::write_wav;

const RATE: f32 = 48_000.0;
const BPM: f32 = 120.0;
const OUT: &str = "out/sidechain";

/// One thing that happens at a moment in the script: a drum hit, a chord,
/// switching the sidechain on.
type Action = Box<dyn Fn(&mut Engine, &mut DrumKit, &mut Chain)>;

fn main() -> anyhow::Result<()> {
    let path = std::env::args().nth(1).unwrap_or_else(|| "patches/pad.toml".into());
    let patch = Patch::from_toml(&std::fs::read_to_string(&path)?)?.clamped();
    let sidechain =
        CompressorSettings { threshold_db: -30.0, ratio: 10.0, attack_ms: 1.0, release_ms: 150.0, makeup_db: 0.0 };

    let beat = 60.0 / BPM;
    let total = 16.0 * beat;
    let mut engine = Engine::new(PreparedPatch::new(&patch), RATE);
    engine.set_tempo(BPM);
    let mut drums = DrumKit::new(RATE);
    let mut fx = Chain::new(RATE, BPM);

    // Every drum hit and chord change, as (beat, what), in time order.
    let key = |name: &str| key_from_name(name).expect("valid note name");
    let chord = ["C3", "E3", "G3", "B3"].map(key);
    let mut script: Vec<(f32, Action)> = Vec::new();
    for b in 0..16 {
        let b = b as f32;
        script.push((b, Box::new(|_, d, _| d.handle(NoteEvent::On { key: 36, velocity: 1.0 }))));
        script.push((b + 0.5, Box::new(|_, d, _| d.handle(NoteEvent::On { key: 42, velocity: 0.6 }))));
        if b as u32 % 2 == 1 {
            script.push((b, Box::new(|_, d, _| d.handle(NoteEvent::On { key: 39, velocity: 0.8 }))));
        }
    }
    for bar in 0..4 {
        let b = 4.0 * bar as f32;
        script.push((
            b,
            Box::new(move |e, _, _| chord.iter().for_each(|&k| e.handle(NoteEvent::On { key: k, velocity: 1.0 }))),
        ));
        script
            .push((b + 3.9, Box::new(move |e, _, _| chord.iter().for_each(|&k| e.handle(NoteEvent::Off { key: k })))));
    }
    script.push((8.0, Box::new(move |_, _, f| f.apply(FxChange::Sidechain(sidechain)))));
    script.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut samples = Vec::new();
    let mut next = 0;
    for i in 0..((total + 1.0) * RATE) as usize {
        let t = i as f32 / RATE;
        while next < script.len() && script[next].0 * beat <= t {
            (script[next].1)(&mut engine, &mut drums, &mut fx);
            next += 1;
        }
        let (d, kick) = drums.next_parts();
        samples.push(fx.process_parts(Parts { music: engine.next_sample(), drums: d, kick }));
    }
    // Bring the loudest moment to just under full scale (−1 dB).
    let peak = samples.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    samples.iter_mut().for_each(|x| *x *= 0.89 / peak.max(1e-6));

    let wav = format!("{OUT}/sidechain_demo.wav");
    write_wav(Path::new(&wav), &samples, RATE as u32)?;
    let dur = samples.len() as f32 / RATE;
    plot_waveform(Path::new(&format!("{OUT}/sidechain_demo_wave.png")), &samples, RATE, 0.0, dur)?;
    println!("wrote {wav} ({path}: bars 1–2 straight, 3–4 sidechained; {dur:.1} s) and its waveform");
    Ok(())
}
