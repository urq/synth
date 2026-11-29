//! Step 5: aliasing, and fixing it with PolyBLEP.
//!
//! Run:    cargo run --example 05_aliasing
//! Look:   cargo run --example gallery && open out/index.html   (section "05")
//! Live:   cargo run --release --bin synth -- play   (B toggles band-limiting)

use std::path::Path;

use synth::osc::{osc, Osc, Waveform};
use synth::plot::{plot_spectrum, plot_waveform, spectrum_db};
use synth::render::{render, write_wav};
use synth::signal::{note, Ctx, Note, Signal};

const RATE: f32 = 44_100.0;

fn main() -> anyhow::Result<()> {
    // 1. One high note, both ways: A7 = 3520 Hz. Only 6 harmonics fit below
    //    Nyquist (22,050 Hz); everything above folds back as aliases.
    for (label, o) in [("naive", osc(Waveform::Saw, 3520.0).naive()), ("polyblep", osc(Waveform::Saw, 3520.0))] {
        let mut o = o;
        let s = render(&mut o, &Ctx::new(RATE), 1.0);
        let name = format!("out/05/saw_3520hz_{label}");
        write_wav(Path::new(&format!("{name}.wav")), &quiet(&s), RATE as u32)?;
        // 1 ms ≈ 3.5 cycles, ~44 samples: see what PolyBLEP does to the edges.
        plot_waveform(Path::new(&format!("{name}_wave.png")), &s, RATE, 0.0, 0.001)?;
        plot_spectrum(Path::new(&format!("{name}_spectrum.png")), &s, RATE)?;
    }

    // 2. A slow sweep up, both ways. On the naive one, listen for tones that
    //    slide *down* while the note goes up.
    for (label, band_limited) in [("naive", false), ("polyblep", true)] {
        let mut o = osc(Waveform::Saw, note());
        o.set_band_limited(band_limited);
        let s = sweep(&mut o, 100.0, 8000.0, 10.0);
        write_wav(Path::new(&format!("out/05/sweep_saw_{label}.wav")), &quiet(&s), RATE as u32)?;
    }

    // 3. How much aliasing, measured: total power between the true harmonics.
    println!("Alias power (dB, lower is better), naive → PolyBLEP:\n");
    println!("  {:<14} {:>22} {:>22} {:>22}", "", "A3 220 Hz", "A5 880 Hz", "A7 3520 Hz");
    for (name, wave) in [
        ("saw", Waveform::Saw),
        ("square", Waveform::Square { width: 0.5 }),
        ("pulse 15%", Waveform::Square { width: 0.15 }),
    ] {
        let cells: Vec<String> = [220.0, 880.0, 3520.0]
            .iter()
            .map(|&hz| {
                let naive = alias_db(&mut osc(wave, hz).naive(), hz);
                let bl = alias_db(&mut osc(wave, hz), hz);
                format!("{naive:>6.1} → {bl:>6.1} ({:>+5.1})", bl - naive)
            })
            .collect();
        println!("  {name:<14} {}", cells.join(" "));
    }
    println!("\n  0 dB would be as loud as a full-scale sine; −60 dB is a thousandth of that.");
    println!("wrote out/05/*.wav and *.png");
    Ok(())
}

/// Saw-type waves are loud; keep the files comfortable.
fn quiet(s: &[f32]) -> Vec<f32> {
    s.iter().map(|x| x * 0.25).collect()
}

/// Glide exponentially from `f0` to `f1` Hz over `seconds`.
fn sweep(o: &mut Osc<Note>, f0: f32, f1: f32, seconds: f32) -> Vec<f32> {
    let mut ctx = Ctx::new(RATE);
    let n = (seconds * RATE) as usize;
    (0..n)
        .map(|i| {
            ctx.freq = f0 * (f1 / f0).powf(i as f32 / n as f32);
            o.next(&ctx)
        })
        .collect()
}

/// Total power of everything more than 20 Hz away from a harmonic of `f0`.
fn alias_db(o: &mut impl Signal, f0: f32) -> f32 {
    let s = render(o, &Ctx::new(RATE), 1.0);
    let power: f32 = spectrum_db(&s, RATE)
        .into_iter()
        .filter(|&(hz, _)| {
            let off = hz % f0;
            off.min(f0 - off) > 20.0
        })
        .map(|(_, db)| 10f32.powf(db / 10.0))
        .sum();
    10.0 * power.log10()
}
