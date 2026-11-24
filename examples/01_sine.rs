//! Step 1: the first sound. Two seconds of A440 as a sine wave.
//!
//! Run:    cargo run --example 01_sine
//! Listen: afplay out/01_sine.wav

use std::path::Path;

use synth::osc::{sine, Freq};
use synth::render::{render, write_wav};
use synth::signal::Ctx;

fn main() -> anyhow::Result<()> {
    let sample_rate = 44_100;
    let ctx = Ctx::new(sample_rate as f32);

    let mut osc = sine(Freq::Hz(440.0));
    let samples = render(&mut osc, &ctx, 2.0);

    // Full scale is loud in headphones; halve it.
    let samples: Vec<f32> = samples.iter().map(|s| s * 0.5).collect();

    let path = Path::new("out/01_sine.wav");
    write_wav(path, &samples, sample_rate)?;
    println!("wrote {} samples to {}", samples.len(), path.display());
    Ok(())
}
