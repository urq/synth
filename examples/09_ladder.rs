//! Step 9: the Moog ladder filter.
//!
//! Run:  cargo run --example 09_ladder
//! Look: cargo run --example gallery && open out/index.html   (section "09")
//! Live: cargo run --release --bin synth -- play   (↑/↓ cutoff, ←/→ resonance)

use std::path::Path;

use synth::filter::one_pole;
use synth::noise::white_noise;
use synth::osc::{saw, sine};
use synth::plot::{plot_spectrum, plot_waveform};
use synth::render::{render, write_wav};
use synth::signal::{Ctx, Signal, SignalExt};

const RATE: f32 = 44_100.0;

fn main() -> anyhow::Result<()> {
    let ctx = Ctx::new(RATE);

    // 1. Same cutoff, two filters. One pole: a gentle 6 dB/octave slope.
    //    Ladder: 24 dB/octave, a cliff. Compare the right-hand side of the
    //    spectra.
    save("1a_saw_one_pole_800", &render(&mut one_pole(saw(110.0), 800.0), &ctx, 2.0))?;
    save("1b_saw_ladder_800", &render(&mut saw(110.0).ladder(800.0, 0.0), &ctx, 2.0))?;

    // 2. Resonance, seen on noise (which has every frequency, so the filter's
    //    shape shows clearly): a peak grows at the 1 kHz cutoff.
    for (name, res) in [("2a_noise_res_0", 0.0), ("2b_noise_res_0.5", 0.5), ("2c_noise_res_0.9", 0.9)] {
        save(name, &render(&mut white_noise(1).ladder(1000.0, res), &ctx, 2.0))?;
    }

    // 3. The classic: a saw with strong resonance, cutoff swept up and down.
    save("3_classic_sweep", &render(&mut saw(110.0).ladder(Sweep::new(100.0, 8000.0, 4.0), 0.7), &ctx, 4.0))?;

    // 4. Self-oscillation: no input at all except one click to start it.
    //    Past full resonance the filter rings forever as a pure sine at the
    //    cutoff, so sweeping the cutoff plays a whistle.
    save(
        "4_self_oscillation_whistle",
        &render(&mut Impulse(true).ladder(Sweep::new(300.0, 1500.0, 4.0), 1.05), &ctx, 4.0),
    )?;

    // 5. The Moog bass loss: turning up resonance thins the low end, because
    //    the feedback subtracts lows too. Same note, res 0 vs 0.9.
    save("5a_bass_res_0", &render(&mut saw(55.0).ladder(500.0, 0.0), &ctx, 2.0))?;
    save("5b_bass_res_0.9", &render(&mut saw(55.0).ladder(500.0, 0.9), &ctx, 2.0))?;

    // 6. Measured response at a 1 kHz cutoff.
    println!("Ladder at 1 kHz, measured gain:\n");
    println!("  {:>8}   {:>12}   {:>12}   {:>12}", "", "one-pole", "ladder r=0", "ladder r=0.8");
    for hz in [125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0] {
        let g1 = gain(&mut one_pole(sine(hz), 1000.0));
        let g2 = gain(&mut sine(hz).ladder(1000.0, 0.0));
        let g3 = gain(&mut sine(hz).ladder(1000.0, 0.8));
        println!("  {hz:>5.0} Hz   {g1:>9.1} dB   {g2:>9.1} dB   {g3:>9.1} dB");
    }
    println!("\nwrote out/09/*.wav and *.png");
    Ok(())
}

/// Gain in dB of a filter fed a full-scale sine (after it settles).
fn gain(sig: &mut dyn Signal) -> f32 {
    let out = render(sig, &Ctx::new(RATE), 1.0);
    let tail = &out[(0.2 * RATE) as usize..];
    let rms = (tail.iter().map(|x| x * x).sum::<f32>() / tail.len() as f32).sqrt();
    20.0 * (rms / std::f32::consts::FRAC_1_SQRT_2).log10()
}

fn save(name: &str, samples: &[f32]) -> anyhow::Result<()> {
    let base = format!("out/09/{name}");
    let quiet: Vec<f32> = samples.iter().map(|x| x * 0.3).collect();
    write_wav(Path::new(&format!("{base}.wav")), &quiet, RATE as u32)?;
    plot_waveform(Path::new(&format!("{base}_wave.png")), samples, RATE, 0.0, 0.03)?;
    plot_spectrum(Path::new(&format!("{base}_spectrum.png")), samples, RATE)?;
    Ok(())
}

/// 1.0 on the first sample, silence after: a single click.
struct Impulse(bool);

impl Signal for Impulse {
    fn next(&mut self, _ctx: &Ctx) -> f32 {
        if std::mem::replace(&mut self.0, false) {
            1.0
        } else {
            0.0
        }
    }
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
        let x = 1.0 - (2.0 * self.t / self.seconds - 1.0).abs();
        self.t += 1.0 / ctx.sample_rate;
        self.lo * (self.hi / self.lo).powf(x.clamp(0.0, 1.0))
    }
}
