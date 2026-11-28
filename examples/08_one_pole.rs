//! Step 8: the first filter, a one-pole low-pass.
//!
//! Run:  cargo run --example 08_one_pole
//! Look: cargo run --example gallery && open out/index.html   (section "08")
//! Live: cargo run --release --bin synth -- play   (hold ↑ / ↓ to sweep the cutoff)

use std::path::Path;

use synth::filter::one_pole;
use synth::noise::white_noise;
use synth::osc::{saw, sine};
use synth::plot::{plot_spectrum, plot_waveform};
use synth::render::{render, write_wav};
use synth::signal::{Ctx, Signal};

const RATE: f32 = 44_100.0;

fn main() -> anyhow::Result<()> {
    let ctx = Ctx::new(RATE);

    // 1. A 110 Hz saw, unfiltered and through the filter at two cutoffs.
    //    In the spectra, harmonics left of the cutoff are untouched and those
    //    right of it slope away at 6 dB per octave.
    save("1a_saw_unfiltered", &render(&mut saw(110.0), &ctx, 2.0))?;
    save("1b_saw_cutoff_2000", &render(&mut one_pole(saw(110.0), 2000.0), &ctx, 2.0))?;
    save("1c_saw_cutoff_500", &render(&mut one_pole(saw(110.0), 500.0), &ctx, 2.0))?;

    // 2. The cutoff swept 100 Hz → 10 kHz → 100 Hz over 6 s: the saw opens
    //    up and closes again. The cutoff is just another signal.
    save("2_saw_sweep", &render(&mut one_pole(saw(110.0), Sweep::new(100.0, 10_000.0, 6.0)), &ctx, 6.0))?;

    // 3. Noise: open, then filtered to a rumble. Same raw material, very
    //    different sounds: wind, surf, a distant roar.
    save("3a_noise_open", &render(&mut white_noise(1), &ctx, 2.0))?;
    save("3b_noise_cutoff_300", &render(&mut one_pole(white_noise(1), 300.0), &ctx, 2.0))?;

    // 4. The filter's response, measured with sine waves.
    println!("One-pole low-pass at 1 kHz, measured gain:\n");
    for hz in [125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0] {
        let out = render(&mut one_pole(sine(hz), 1000.0), &ctx, 1.0);
        let rms = (out[(0.2 * RATE) as usize..].iter().map(|x| x * x).sum::<f32>() / (0.8 * RATE)).sqrt();
        let db = 20.0 * (rms / std::f32::consts::FRAC_1_SQRT_2).log10();
        let bar = "█".repeat(((db + 30.0).max(0.0) * 1.5) as usize);
        println!("  {hz:>7.0} Hz  {db:>6.1} dB  {bar}");
    }
    println!("\n  −3 dB at the cutoff, then about −6 dB for each doubling.");
    println!("wrote out/08/*.wav and *.png");
    Ok(())
}

fn save(name: &str, samples: &[f32]) -> anyhow::Result<()> {
    let base = format!("out/08/{name}");
    let quiet: Vec<f32> = samples.iter().map(|x| x * 0.3).collect();
    write_wav(Path::new(&format!("{base}.wav")), &quiet, RATE as u32)?;
    plot_waveform(Path::new(&format!("{base}_wave.png")), samples, RATE, 0.0, 0.03)?;
    plot_spectrum(Path::new(&format!("{base}_spectrum.png")), samples, RATE)?;
    Ok(())
}

/// A frequency that glides exponentially from `lo` up to `hi` and back down
/// over `seconds`. (Step 10's LFO will make this kind of thing a standard part.)
struct Sweep {
    lo: f32,
    hi: f32,
    seconds: f32,
    t: f32,
}

impl Sweep {
    fn new(lo: f32, hi: f32, seconds: f32) -> Self {
        Self { lo, hi, seconds, t: 0.0 }
    }
}

impl Signal for Sweep {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        // 0 → 1 → 0 over the sweep, then mapped exponentially lo → hi.
        let x = 1.0 - (2.0 * self.t / self.seconds - 1.0).abs();
        self.t += 1.0 / ctx.sample_rate;
        self.lo * (self.hi / self.lo).powf(x.clamp(0.0, 1.0))
    }
}
