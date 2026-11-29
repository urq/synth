//! Step 7 extra: why envelopes curve. A linear fade versus an exponential one.
//!
//! Run:  cargo run --example 07b_fades
//! Look: cargo run --example gallery && open out/index.html   (section "07b")
//!
//! Each file: a tone held for 1 s, then faded out over 2 s. Listen for the
//! linear fade "hanging on" near full volume, then dropping away at the end,
//! while the exponential one fades at an even pace the whole way.

use std::path::Path;

use synth::osc::{saw, sine};
use synth::plot::plot_waveform;
use synth::render::{render, write_wav};
use synth::signal::{Ctx, Signal};

const RATE: f32 = 44_100.0;
const HOLD: f32 = 1.0;
const FADE: f32 = 2.0;

/// A named gain curve over the fade, from t = 0 (start) to t = 1 (end).
type Fade = (&'static str, fn(f32) -> f32);

fn main() -> anyhow::Result<()> {
    let fades: [Fade; 2] = [
        // Straight line from 1 to 0: loses the same *amount* every moment.
        ("linear", |t| 1.0 - t),
        // Loses the same *ratio* every moment: −60 dB over the fade, i.e.
        // −30 dB per second, then silence (like the envelope's release).
        ("exponential", |t| if t < 1.0 { 10f32.powf(-3.0 * t) } else { 0.0 }),
    ];

    println!("Gain during the fade (t = fraction of the fade):\n");
    println!("  {:<12} {:>10} {:>10} {:>10} {:>10} {:>10}", "", "t=0.25", "t=0.5", "t=0.75", "t=0.9", "t=0.99");
    for (name, gain) in fades {
        let cells: Vec<String> =
            [0.25, 0.5, 0.75, 0.9, 0.99].iter().map(|&t| format!("{:>7.1} dB", 20.0 * gain(t).log10())).collect();
        println!("  {name:<12} {}", cells.join(" "));

        for (tone_name, tone) in [
            ("sine", render(&mut sine(330.0), &Ctx::new(RATE), HOLD + FADE)),
            ("saw", render(&mut saw(110.0), &Ctx::new(RATE), HOLD + FADE)),
        ] {
            let faded: Vec<f32> = tone
                .iter()
                .enumerate()
                .map(|(i, x)| {
                    let t = (i as f32 / RATE - HOLD) / FADE; // <0 while holding
                    x * if t < 0.0 { 1.0 } else { gain(t) } * 0.3
                })
                .collect();
            let base = format!("out/07b/{tone_name}_{name}_fade");
            write_wav(Path::new(&format!("{base}.wav")), &faded, RATE as u32)?;
            plot_waveform(Path::new(&format!("{base}_wave.png")), &faded, RATE, 0.0, HOLD + FADE)?;
        }
    }
    println!("\nwrote out/07b/*.wav and *.png");
    Ok(())
}

// Keep the Signal import meaningful if you experiment: e.g. render your own
// tone instead of sine/saw above.
#[allow(dead_code)]
fn tone() -> impl Signal {
    saw(220.0)
}
