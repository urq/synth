//! Step 6: mixing signals together, detuning, and noise.
//!
//! Run:  cargo run --example 06_mix
//! Look: cargo run --example gallery && open out/index.html   (section "06")
//! Live: cargo run --release --bin synth -- play   (V: detuned 2nd osc, N: noise)

use std::path::Path;

use synth::noise::white_noise;
use synth::osc::{saw, sine, transpose};
use synth::plot::{plot_spectrum, plot_waveform};
use synth::render::{render, write_wav};
use synth::signal::{Ctx, Signal, SignalExt};

const RATE: f32 = 44_100.0;

fn main() -> anyhow::Result<()> {
    let ctx = Ctx::new(RATE);

    // 1. Beating, seen clearly: two pure sines 3 Hz apart. They line up
    //    (louder), drift apart until they cancel (silent), and line up again,
    //    3 times a second. Look at the waveform: the "envelope" swells and dips.
    let beats = render(&mut sine(220.0).mix(sine(223.0), 0.5), &ctx, 3.0);
    save("1_beating_sines_220_223", &beats, 2.0)?;

    // 2. The synth version: one saw, then two saws 0.6% apart. Every
    //    harmonic beats at its own rate (the 10th harmonic beats 10× faster),
    //    which is the shimmering, "wide" sound of a detuned synth.
    let one = render(&mut saw(220.0), &ctx, 3.0);
    save("2a_one_saw", &one, 0.02)?;
    let two = render(&mut saw(220.0).mix(saw(220.0 * 1.006), 0.5), &ctx, 3.0);
    save("2b_two_saws_detuned", &two, 1.0)?;

    // 3. Three saws: one in tune, one sharp, one flat. Thicker still, the
    //    seed of the "supersaw" (seven saws) used all over trance music.
    //    `add` sums them; `scale` keeps the total from getting too loud.
    let three = render(&mut saw(220.0).add(saw(220.0 * 1.006)).add(saw(220.0 * 0.994)).scale(1.0 / 3.0), &ctx, 3.0);
    save("3_three_saws", &three, 1.0)?;

    // 4. A sub-oscillator: the same note an octave down, mixed underneath.
    //    `transpose(f, -1.0)` is f × 2^−1, i.e. half the frequency. Fills out
    //    the bass without changing the pitch you hear.
    let sub = render(&mut saw(220.0).mix(sine(transpose(220.0, -1.0)), 0.4), &ctx, 3.0);
    save("4_saw_plus_sub_octave", &sub, 0.02)?;

    // 5. White noise: no pitch, and a flat spectrum (every frequency equally).
    let noise = render(&mut white_noise(1), &ctx, 3.0);
    save("5a_white_noise", &noise, 0.01)?;

    // 6. A saw with a little noise mixed in: breathier, rougher.
    let breathy = render(&mut saw(220.0).mix(white_noise(2), 0.2), &ctx, 3.0);
    save("5b_saw_plus_noise", &breathy, 0.02)?;

    println!("wrote out/06/*.wav and *.png");
    Ok(())
}

/// Write a WAV plus waveform (the first `wave_s` seconds) and spectrum plots.
fn save(name: &str, samples: &[f32], wave_s: f32) -> anyhow::Result<()> {
    let base = format!("out/06/{name}");
    let quiet: Vec<f32> = samples.iter().map(|x| x * 0.3).collect();
    write_wav(Path::new(&format!("{base}.wav")), &quiet, RATE as u32)?;
    plot_waveform(Path::new(&format!("{base}_wave.png")), samples, RATE, 0.0, wave_s)?;
    plot_spectrum(Path::new(&format!("{base}_spectrum.png")), samples, RATE)?;
    Ok(())
}

// Not used above, but handy if you want to experiment: any signal can be
// rendered, so try your own combinations here.
#[allow(dead_code)]
fn experiment() -> impl Signal {
    saw(110.0).mix(saw(110.0 * 1.01), 0.5).mix(white_noise(3), 0.1)
}
