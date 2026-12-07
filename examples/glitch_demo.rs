//! Step 7 of the glitch bass: the finished patch, performed.
//!
//! Plays eight bars of a bass riff through patches/glitch_bass.toml at 110
//! BPM, with the glitch effects scripted the way you'd play them on the
//! number keys:
//!
//! | bar | what happens                                                    |
//! |-----|-----------------------------------------------------------------|
//! | 1–2 | the riff, plain: hear the synced wobble and the bite           |
//! | 3   | gated: two chops and a held pulse on every beat (`xxx-`)       |
//! | 4   | a stutter build-up: 1/4, 1/8, 1/16, 1/32                        |
//! | 5   | the riff, with beat 3 reversed on beat 4                        |
//! | 6   | gated in straight sixteenths                                    |
//! | 7   | the riff, plain                                                 |
//! | 8   | a tape stop on beat 3, winding down to silence                  |
//!
//! Run:  cargo run --release --example glitch_demo
//! Look: cargo run --example gallery && open out/index.html   (section "glitch")
//!
//! It renders through the same effects chain the play window uses, so it
//! sounds exactly like playing the keys. Pass another patch file to hear
//! the same performance on it: `-- patches/reese.toml`.

use std::path::Path;

use synth::engine::{Engine, PreparedPatch};
use synth::event::{key_from_name, NoteEvent};
use synth::fx::gate::Pattern;
use synth::fx::tape::TapeMode;
use synth::fx::{Chain, FxChange};
use synth::patch::Patch;
use synth::plot::plot_waveform;
use synth::render::{render_with_fx, write_wav, TimedEvent};
use synth::tempo::div;

const RATE: f32 = 48_000.0;
const BPM: f32 = 110.0;
const OUT: &str = "out/glitch";

/// One bar of the riff in eighth notes: (note, eighths it lasts).
const RIFF: [(&str, u32); 7] = [("A2", 1), ("A2", 1), ("C3", 1), ("A2", 1), ("E3", 2), ("G2", 1), ("A2", 1)];

fn main() -> anyhow::Result<()> {
    let path = std::env::args().nth(1).unwrap_or_else(|| "patches/glitch_bass.toml".into());
    let patch = Patch::from_toml(&std::fs::read_to_string(&path)?)?.clamped();

    let beat = 60.0 / BPM;
    let bar = 4.0 * beat;
    let eighth = beat / 2.0;
    // At time `b` bars and `n` beats in.
    let at = |b: u32, n: f32| (b - 1) as f32 * bar + n * beat;

    // Eight bars of the riff. Each note is held for 90% of its length, so
    // the mono patch restarts each note (and its wobble) crisply.
    let mut events = Vec::new();
    for b in 1..=8 {
        let mut t = at(b, 0.0);
        for (name, eighths) in RIFF {
            let key = key_from_name(name).expect("riff notes are valid");
            let len = eighths as f32 * eighth;
            events.push(TimedEvent { time_s: t, event: NoteEvent::On { key, velocity: 1.0 } });
            events.push(TimedEvent { time_s: t + len * 0.9, event: NoteEvent::Off { key } });
            t += len;
        }
    }
    events.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));

    let pattern = |text| Pattern::parse(text, div(1, 16)).map_err(anyhow::Error::msg);
    let changes = [
        (at(3, 0.0), FxChange::Gate(Some(pattern("xxx-xxx-xxx-xxx-")?))),
        (at(4, 0.0), FxChange::Gate(None)),
        (at(4, 0.0), FxChange::Stutter(Some(div(1, 4)))),
        (at(4, 2.0), FxChange::Stutter(Some(div(1, 8)))),
        (at(4, 3.0), FxChange::Stutter(Some(div(1, 16)))),
        (at(4, 3.5), FxChange::Stutter(Some(div(1, 32)))),
        (at(5, 0.0), FxChange::Stutter(None)),
        (at(5, 3.0), FxChange::Tape(Some(TapeMode::Reverse))),
        (at(6, 0.0), FxChange::Tape(None)),
        (at(6, 0.0), FxChange::Gate(Some(pattern("xxxxxxxxxxxxxxxx")?))),
        (at(7, 0.0), FxChange::Gate(None)),
        (at(8, 2.0), FxChange::Tape(Some(TapeMode::Stop))),
        (at(9, 0.0), FxChange::Tape(None)),
    ];

    let mut engine = Engine::new(PreparedPatch::new(&patch), RATE);
    engine.set_tempo(BPM);
    let mut fx = Chain::new(RATE, BPM);
    let mut samples = render_with_fx(&mut engine, &events, &changes, &mut fx, 1.0);
    // Raise the whole thing so its loudest moment sits just under full
    // scale (−1 dB), the way a finished track is brought up to level.
    let peak = samples.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    if peak > 0.0 {
        let gain = 0.89 / peak;
        samples.iter_mut().for_each(|x| *x *= gain);
    }

    let wav = format!("{OUT}/glitch_demo.wav");
    write_wav(Path::new(&wav), &samples, RATE as u32)?;
    let dur = samples.len() as f32 / RATE;
    plot_waveform(Path::new(&format!("{OUT}/glitch_demo_wave.png")), &samples, RATE, 0.0, dur)?;
    println!("wrote {wav} ({path}, 8 bars at {BPM} BPM, {dur:.1} s) and its waveform");
    Ok(())
}
