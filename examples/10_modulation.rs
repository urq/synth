//! Step 10: LFOs and modulation. Plugging slow signals into the inputs we
//! already have: pitch, volume, filter cutoff.
//!
//! Run:  cargo run --example 10_modulation
//! Look: cargo run --example gallery && open out/index.html   (section "10")
//! Live: cargo run --release --bin synth -- play   (L target, O shape, , . rate)

use std::path::Path;

use synth::env::adsr;
use synth::lfo::{lfo, LfoShape};
use synth::osc::{saw, square, transpose};
use synth::plot::{plot_spectrum, plot_waveform};
use synth::render::{render_note, write_wav};
use synth::signal::{note, Ctx, Signal, SignalExt};

const RATE: f32 = 44_100.0;

fn main() -> anyhow::Result<()> {
    let a3 = Ctx { freq: 220.0, ..Ctx::new(RATE) };
    let a1 = Ctx { freq: 55.0, ..Ctx::new(RATE) };
    let organ = || adsr(0.01, 0.0, 1.0, 0.2);

    // 1. Vibrato: the pitch input moved ±0.02 octaves by a 5.5 Hz sine.
    let mut vibrato = saw(transpose(note(), lfo(LfoShape::Sine, 5.5).scale(0.02))).ladder(3000.0, 0.0).mul(organ());
    save("1_vibrato", &render_note(&mut vibrato, a3, 3.0, 0.3), 3.0)?;

    // 2. Tremolo: the volume swung between 40% and 100% by a 6 Hz sine.
    //    scale(0.3).offset(0.7) maps the LFO's −1..1 to 0.4..1.0.
    let mut tremolo = saw(note()).ladder(3000.0, 0.0).mul(lfo(LfoShape::Sine, 6.0).scale(0.3).offset(0.7)).mul(organ());
    save("2_tremolo", &render_note(&mut tremolo, a3, 3.0, 0.3), 3.0)?;

    // 3. Wub: a low saw through a resonant filter whose cutoff a 3 Hz sine
    //    swings between 400 and 2000 Hz.
    let mut wub = saw(note())
        .mix(saw(note().scale(1.005)), 0.5)
        .ladder(lfo(LfoShape::Sine, 3.0).scale(800.0).offset(1200.0), 0.6)
        .mul(organ());
    save("3_wub", &render_note(&mut wub, a1, 4.0, 0.3), 4.0)?;

    // 4. A filter envelope: a second ADSR, plugged into the cutoff instead of
    //    the volume. Each note starts bright and closes down: the classic
    //    synth pluck/bass. Cutoff = 300 Hz + 3000 Hz × envelope.
    let mut pluck = saw(note())
        .ladder(adsr(0.002, 0.25, 0.0, 0.2).scale(3000.0).offset(300.0), 0.5)
        .mul(adsr(0.002, 0.4, 0.6, 0.2));
    let notes: Vec<f32> = [55.0, 55.0, 82.4, 73.4]
        .iter()
        .flat_map(|&f| render_note(&mut pluck, Ctx { freq: f, ..Ctx::new(RATE) }, 0.3, 0.2))
        .collect();
    save("4_filter_envelope_bass", &notes, 2.0)?;

    // 5. Sample-and-hold into the cutoff: a new random cutoff 8 times a
    //    second. The "computer thinking" sound.
    let mut burble =
        square(note()).ladder(lfo(LfoShape::SampleHold, 8.0).scale(1500.0).offset(1800.0), 0.7).mul(organ());
    save("5_sample_hold_filter", &render_note(&mut burble, a3, 4.0, 0.3), 4.0)?;

    // 6. A square LFO on pitch: jumps between two notes, a trill. The LFO's
    //    −1/+1 becomes 0 or 0.25 octaves; a quarter octave is 3 semitones,
    //    a minor third.
    let mut trill = square(transpose(note(), lfo(LfoShape::Square, 7.0).scale(0.125).offset(0.125)))
        .ladder(2500.0, 0.0)
        .mul(organ());
    save("6_square_lfo_trill", &render_note(&mut trill, a3, 2.0, 0.3), 2.0)?;

    println!("wrote out/10/*.wav and *.png");
    Ok(())
}

fn save(name: &str, samples: &[f32], wave_s: f32) -> anyhow::Result<()> {
    let base = format!("out/10/{name}");
    let quiet: Vec<f32> = samples.iter().map(|x| x * 0.3).collect();
    write_wav(Path::new(&format!("{base}.wav")), &quiet, RATE as u32)?;
    plot_waveform(Path::new(&format!("{base}_wave.png")), samples, RATE, 0.0, wave_s)?;
    plot_spectrum(Path::new(&format!("{base}_spectrum.png")), samples, RATE)?;
    Ok(())
}

// Every patch above is just combinators. Try your own here and render it
// the same way.
#[allow(dead_code)]
fn experiment() -> impl Signal {
    saw(note()).ladder(lfo(LfoShape::Triangle, 0.25).scale(2000.0).offset(2500.0), 0.8)
}
