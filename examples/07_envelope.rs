//! Step 7: envelopes and the amplifier (VCA).
//!
//! Run:  cargo run --example 07_envelope
//! Look: cargo run --example gallery && open out/index.html   (section "07")
//! Live: cargo run --release --bin synth -- play   (P cycles envelopes)

use std::path::Path;

use synth::env::adsr;
use synth::live::voice::ENVELOPES;
use synth::osc::{saw, sine};
use synth::plot::{plot_spectrum, plot_waveform};
use synth::render::{render_note, write_wav};
use synth::signal::{note, Ctx, Signal, SignalExt};

const RATE: f32 = 44_100.0;

fn main() -> anyhow::Result<()> {
    // 1. The clicks, and the fix. Four short low sine notes, switched on and
    //    off instantly, then with 5 ms / 30 ms fades. The plots zoom in on
    //    the end of the first note: a cliff versus a slope.
    //    109 Hz, not 110: at 110 Hz a 0.25 s note is exactly 27.5 cycles and
    //    happens to end on a zero crossing, the one spot with no click.
    let ctx = Ctx { freq: 109.0, ..Ctx::new(RATE) };
    let hard = notes(&mut sine(note()).mul(HardGate), ctx);
    let soft = notes(&mut sine(note()).mul(adsr(0.005, 0.0, 1.0, 0.03)), ctx);
    for (name, s) in [("1a_clicks_hard_gate", &hard), ("1b_smooth_5ms_attack_30ms_release", &soft)] {
        let base = format!("out/07/{name}");
        write_wav(Path::new(&format!("{base}.wav")), &quiet(s), RATE as u32)?;
        plot_waveform(Path::new(&format!("{base}_wave.png")), s, RATE, 0.235, 0.05)?;
        // The click's burst of high frequencies shows up in the spectrum too.
        plot_spectrum(Path::new(&format!("{base}_spectrum.png")), s, RATE)?;
    }

    // 2. The presets from the live playground, each on a saw: one note held
    //    1 s, then released. The waveform's outline is the envelope.
    for (name, [a, d, s, r]) in ENVELOPES {
        let ctx = Ctx { freq: 220.0, ..Ctx::new(RATE) };
        let samples = render_note(&mut saw(note()).mul(adsr(a, d, s, r)), ctx, 1.0, 1.8);
        let base = format!("out/07/2_{}", name.replace('-', "_"));
        write_wav(Path::new(&format!("{base}.wav")), &quiet(&samples), RATE as u32)?;
        plot_waveform(Path::new(&format!("{base}_wave.png")), &samples, RATE, 0.0, 2.8)?;
        println!("  {name:<10} A {a:>5.3} s  D {d:>5.3} s  S {s:.1}  R {r:>5.3} s");
    }
    println!("wrote out/07/*.wav and *.png");
    Ok(())
}

/// Four notes, each held 0.25 s with 0.25 s of silence after.
fn notes(sig: &mut dyn Signal, ctx: Ctx) -> Vec<f32> {
    (0..4).flat_map(|_| render_note(sig, ctx, 0.25, 0.25)).collect()
}

fn quiet(s: &[f32]) -> Vec<f32> {
    s.iter().map(|x| x * 0.3).collect()
}

/// What step 4 did: full volume while the key is held, nothing otherwise.
struct HardGate;

impl Signal for HardGate {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        if ctx.gate {
            1.0
        } else {
            0.0
        }
    }
}
