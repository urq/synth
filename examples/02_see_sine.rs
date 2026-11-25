//! Step 2: seeing sound. The A440 sine from step 1, as a waveform and a spectrum.
//!
//! Run:  cargo run --example 02_see_sine
//! Look: open out/02_*.png

use std::path::Path;

use synth::osc::{sine, Freq};
use synth::plot::{plot_spectrum, plot_waveform, spectrum_db};
use synth::render::render;
use synth::signal::Ctx;

fn main() -> anyhow::Result<()> {
    let rate = 44_100.0;
    let samples = render(&mut sine(Freq::Hz(440.0)), &Ctx::new(rate), 1.0);

    // 10 ms is 4.4 cycles at 440 Hz: enough to see the shape.
    plot_waveform(Path::new("out/02_sine_wave.png"), &samples, rate, 0.0, 0.010)?;
    // 2 ms is under one cycle and only ~88 samples: the individual points show.
    plot_waveform(Path::new("out/02_sine_samples.png"), &samples, rate, 0.0, 0.002)?;
    // One spike at 440 Hz, and nothing else, because a sine has no overtones.
    plot_spectrum(Path::new("out/02_sine_spectrum.png"), &samples, rate)?;

    let (hz, db) = spectrum_db(&samples, rate).into_iter().fold((0.0, f32::MIN), |a, b| if b.1 > a.1 { b } else { a });
    println!("loudest frequency: {hz:.0} Hz at {db:.1} dB");
    println!("wrote out/02_sine_wave.png, out/02_sine_samples.png, out/02_sine_spectrum.png");
    Ok(())
}
