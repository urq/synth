//! Step 3: the classic waveforms and their harmonics.
//!
//! Run:    cargo run --example 03_waveforms
//! Listen: afplay out/03/all_in_a_row.wav   (sine, triangle, square, pulse, saw)
//! Look:   open out/03/*.png
//!
//! All at 220 Hz (the A below middle-C's A). Low enough that aliasing, the
//! flaw in these naive shapes, stays quiet. Step 5 turns the pitch up.

use std::path::Path;

use synth::osc::{osc, Waveform};
use synth::plot::{plot_spectrum, plot_waveform, spectrum_db};
use synth::render::{render, write_wav};
use synth::signal::Ctx;

const RATE: f32 = 44_100.0;
const HZ: f32 = 220.0;

fn main() -> anyhow::Result<()> {
    let shapes = [
        ("sine", Waveform::Sine),
        ("triangle", Waveform::Triangle),
        ("square", Waveform::Square { width: 0.5 }),
        ("pulse_10pct", Waveform::Square { width: 0.1 }),
        ("saw", Waveform::Saw),
    ];

    println!("Harmonic levels (dB relative to the fundamental) at 220 Hz:\n");
    println!(
        "  {:<12} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6}",
        "", "1st", "2nd", "3rd", "4th", "5th", "6th", "7th", "8th"
    );

    let mut all = Vec::new();
    for (name, wave) in shapes {
        let samples = render(&mut osc(wave, HZ).naive(), &Ctx::new(RATE), 1.0);

        write_wav(Path::new(&format!("out/03/{name}.wav")), &scaled(&samples), RATE as u32)?;
        // 10 ms ≈ 2.2 cycles at 220 Hz.
        plot_waveform(Path::new(&format!("out/03/{name}_wave.png")), &samples, RATE, 0.0, 0.010)?;
        plot_spectrum(Path::new(&format!("out/03/{name}_spectrum.png")), &samples, RATE)?;

        let levels = harmonic_levels(&samples, 8);
        let cells: Vec<String> =
            levels.iter().map(|db| if *db < -60.0 { format!("{:>6}", "–") } else { format!("{db:>6.1}") }).collect();
        println!("  {name:<12} {}", cells.join(" "));

        all.extend(scaled(&samples));
        all.extend(std::iter::repeat_n(0.0, (0.3 * RATE) as usize));
    }
    write_wav(Path::new("out/03/all_in_a_row.wav"), &all, RATE as u32)?;

    println!("\n  –  means quieter than −60 dB (effectively absent)");
    println!("  for 1/n:  −6.0 (½)  −9.5 (⅓)  −12.0 (¼)  −14.0 (⅕) …");
    println!("  for 1/n²: 3rd −19.1 (1/9), 5th −28.0 (1/25), 7th −33.8 (1/49)");
    println!("\nwrote out/03/*.wav and out/03/*.png");
    Ok(())
}

/// Bright waves carry more energy than a sine at the same peak, so they
/// sound much louder. Scale everything down to a comfortable level.
fn scaled(samples: &[f32]) -> Vec<f32> {
    samples.iter().map(|s| s * 0.25).collect()
}

/// Level of each of the first `count` harmonics, in dB relative to the first.
fn harmonic_levels(samples: &[f32], count: usize) -> Vec<f32> {
    let spec = spectrum_db(samples, RATE);
    let level_near =
        |hz: f32| spec.iter().filter(|(f, _)| (f - hz).abs() <= 3.0).map(|&(_, db)| db).fold(f32::MIN, f32::max);
    let fundamental = level_near(HZ);
    (1..=count).map(|n| level_near(HZ * n as f32) - fundamental).collect()
}
