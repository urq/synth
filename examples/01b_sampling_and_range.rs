//! Step 1 extra: playing with the sample rate and the −1..1 range.
//!
//! Run:    cargo run --example 01b_sampling_and_range
//! Listen: afplay out/01b/<name>.wav   (each file is described as it's written)
//!
//! Everything here uses only the sine oscillator from step 1, plus a little
//! arithmetic on the samples, so you can see exactly what's being done.

use std::f32::consts::TAU;
use std::path::Path;

use synth::osc::{sine, Freq};
use synth::render::{render, write_wav};
use synth::signal::{Ctx, Signal};

fn main() -> anyhow::Result<()> {
    std::fs::create_dir_all("out/01b")?;

    println!("── SAMPLING ──────────────────────────────────────────────\n");
    same_tone_different_rates()?;
    hearing_test_sweep()?;
    folding_at_low_rate()?;
    few_samples_per_cycle();
    exactly_nyquist();

    println!("\n── RANGE ─────────────────────────────────────────────────\n");
    volume_steps()?;
    clipping()?;
    headroom()?;
    bit_depth()?;
    Ok(())
}

fn save(name: &str, samples: &[f32], rate: u32, what: &str) -> anyhow::Result<()> {
    let path = format!("out/01b/{name}.wav");
    write_wav(Path::new(&path), samples, rate)?;
    println!("  {path:<36} {what}");
    Ok(())
}

/// A sine whose frequency glides exponentially from `f0` to `f1` Hz.
/// Exponential so each octave takes the same time, which is how pitch feels.
fn sweep(f0: f32, f1: f32, seconds: f32, rate: f32) -> Vec<f32> {
    let mut osc = sine(Freq::Note);
    let mut ctx = Ctx::new(rate);
    let n = (seconds * rate) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / n as f32;
            ctx.freq = f0 * (f1 / f0).powf(t);
            osc.next(&ctx)
        })
        .collect()
}

// ── Sampling ────────────────────────────────────────────────────────────────

/// A 440 Hz sine sounds *identical* at 44.1 kHz and 8 kHz. The sample rate
/// only limits how high a frequency can go; 440 is far below either limit.
fn same_tone_different_rates() -> anyhow::Result<()> {
    println!("1. Same 440 Hz tone, different sample rates. They should sound identical:");
    for rate in [44_100, 8_000] {
        let s = render(&mut sine(Freq::Hz(440.0)), &Ctx::new(rate as f32), 2.0);
        let s: Vec<f32> = s.iter().map(|x| x * 0.3).collect();
        save(&format!("1_a440_at_{rate}"), &s, rate, &format!("{} samples for 2 s", s.len()))?;
    }
    println!();
    Ok(())
}

/// 20 Hz → 20 kHz over 15 s. Notice where the bottom becomes a flutter and
/// where the top vanishes: that's *your* hearing range. Keep the volume low.
fn hearing_test_sweep() -> anyhow::Result<()> {
    println!("2. Hearing test: 20 Hz → 20 kHz over 15 s (low volume!):");
    let s: Vec<f32> = sweep(20.0, 20_000.0, 15.0, 44_100.0).iter().map(|x| x * 0.2).collect();
    save("2_hearing_sweep", &s, 44_100, "note when it vanishes: 12 s ≈ 5 kHz, 13 s ≈ 8 kHz, 14 s ≈ 12.6 kHz")?;
    println!();
    Ok(())
}

/// The same 20 Hz → 20 kHz sweep, but at 8 kHz. Nyquist is 4 kHz, so once the
/// sweep passes 4 kHz the pitch you hear turns around and goes *down*, then up
/// again at 8 kHz, and so on. The samples simply can't tell a 5 kHz wave from
/// a 3 kHz one at this rate. That's aliasing, and step 5 is all about it.
fn folding_at_low_rate() -> anyhow::Result<()> {
    println!("3. The same sweep at 8 kHz (Nyquist = 4 kHz). Listen for the pitch turning back down:");
    let s: Vec<f32> = sweep(20.0, 20_000.0, 15.0, 8_000.0).iter().map(|x| x * 0.3).collect();
    save("3_sweep_at_8k_folds", &s, 8_000, "rises, then bounces between 0 and 4 kHz")?;
    println!();
    Ok(())
}

/// Print the actual numbers. At 11,025 Hz there are exactly 4 samples per cycle,
/// at 14,700 Hz exactly 3. As dots they look nothing like a sine, but the sound
/// card reconstructs the one smooth wave through them, so they *sound* pure.
fn few_samples_per_cycle() {
    println!("4. Very few samples per cycle (44.1 kHz):");
    for hz in [11_025.0, 14_700.0] {
        let s = render(&mut sine(Freq::Hz(hz)), &Ctx::new(44_100.0), 12.0 / 44_100.0);
        let shown: Vec<String> = s.iter().map(|x| format!("{x:+.2}")).collect();
        println!("  {hz:>6} Hz ({:.0} samples/cycle): {}", 44_100.0 / hz, shown.join(" "));
    }
    println!();
}

/// Exactly at Nyquist (22,050 Hz) there are 2 samples per cycle, and what you
/// get depends on where they land. Starting at phase 0, every sample hits a
/// zero crossing: the tone vanishes. Shift the start by a quarter cycle and
/// every sample hits a peak instead. Same frequency, opposite results. That
/// ambiguity is why the practical limit sits a little below Nyquist.
fn exactly_nyquist() {
    println!("5. Exactly Nyquist (22,050 Hz at 44.1 kHz), 2 samples per cycle:");
    for (label, start) in [("starting at phase 0   ", 0.0), ("starting at phase 0.25", 0.25)] {
        let s: Vec<String> = (0..10)
            .map(|i| (TAU * (start + 0.5 * i as f32)).sin())
            .map(|x| format!("{:+.2}", if x.abs() < 1e-4 { 0.0 } else { x }))
            .collect();
        println!("  {label}: {}", s.join(" "));
    }
}

// ── Range ───────────────────────────────────────────────────────────────────

/// Amplitude 1.0, 0.5, 0.25, 0.125, 0.0625. Each step halves the amplitude
/// (−6 dB), but it sounds like "a bit quieter," not "half as loud." Hearing
/// works on ratios, which is why audio uses decibels (a log scale).
fn volume_steps() -> anyhow::Result<()> {
    println!("6. Halving the amplitude five times (each step −6 dB):");
    let mut out = Vec::new();
    for amp in [1.0, 0.5, 0.25, 0.125, 0.0625] {
        let s = render(&mut sine(Freq::Hz(440.0)), &Ctx::new(44_100.0), 0.8);
        out.extend(s.iter().map(|x| x * amp * 0.5));
        out.extend(std::iter::repeat_n(0.0, 8_820)); // 0.2 s gap
    }
    save("6_volume_steps", &out, 44_100, "five tones, each half the amplitude of the last")?;
    println!();
    Ok(())
}

/// Turn a sine up 4×, then force it back into −1..1:
///  - hard clip: anything past ±1 is chopped flat. The tops become plateaus,
///    the sine becomes nearly square, and new harsh overtones appear.
///  - soft clip (tanh): bends smoothly toward ±1 instead of chopping. Still
///    distorted, but rounder and warmer. Tube amps and tape behave like this.
fn clipping() -> anyhow::Result<()> {
    println!("7. Clipping: a 220 Hz sine turned up 4×, then forced back into ±1:");
    let s = render(&mut sine(Freq::Hz(220.0)), &Ctx::new(44_100.0), 2.0);
    let clean: Vec<f32> = s.iter().map(|x| x * 0.3).collect();
    let hard: Vec<f32> = s.iter().map(|x| (x * 4.0).clamp(-1.0, 1.0) * 0.3).collect();
    let soft: Vec<f32> = s.iter().map(|x| (x * 4.0).tanh() * 0.3).collect();
    save("7a_clean", &clean, 44_100, "the plain sine, for comparison")?;
    save("7b_hard_clip", &hard, 44_100, "chopped flat at ±1: buzzy, almost a square wave")?;
    save("7c_soft_clip", &soft, 44_100, "tanh: bent, not chopped: warmer")?;
    let shown = |v: &[f32]| v[..12].iter().map(|x| format!("{:+.2}", x / 0.3)).collect::<Vec<_>>().join(" ");
    println!("  first 12 samples, hard: {}", shown(&hard));
    println!("  first 12 samples, soft: {}", shown(&soft));
    println!();
    Ok(())
}

/// Inside the synth, going past ±1 is harmless: floats have huge range.
/// Turn up 4× and back down 4× → exactly the original. The damage only
/// happens if you clip in between, which is what a real output does.
fn headroom() -> anyhow::Result<()> {
    println!("8. Headroom: inside the synth, values past ±1 are fine as long as they come back down:");
    let s = render(&mut sine(Freq::Hz(220.0)), &Ctx::new(44_100.0), 2.0);
    let up_down: Vec<f32> = s.iter().map(|x| (x * 4.0) * 0.25).collect();
    let up_clip_down: Vec<f32> = s.iter().map(|x| (x * 4.0).clamp(-1.0, 1.0) * 0.25).collect();
    let max_err = s.iter().zip(&up_down).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    println!("  ×4 then ×¼: largest difference from the original = {max_err:.1e} (i.e. none)");
    save("8_clipped_then_turned_down", &up_clip_down.iter().map(|x| x * 1.2).collect::<Vec<_>>(), 44_100,
         "clipped in the middle: turning down afterwards doesn't undo it")?;
    println!();
    Ok(())
}

/// The range is −1..1, but how many distinct steps fit inside it? That's bit
/// depth. CDs use 16 bits (65,536 levels). Fewer bits means each sample gets
/// rounded to a coarser grid, and the rounding error is heard as hiss and grit.
fn bit_depth() -> anyhow::Result<()> {
    println!("9. Bit depth: rounding each sample to fewer levels inside −1..1:");
    let s = render(&mut sine(Freq::Hz(220.0)), &Ctx::new(44_100.0), 2.0);
    for bits in [16, 8, 4, 2] {
        // Round to a grid with `steps` levels on each side of zero (plus zero
        // itself). Real 16-bit audio has 65,536 levels; this is close enough.
        let steps = (1u32 << (bits - 1)) as f32;
        let q: Vec<f32> = s.iter().map(|x| (x * steps).round() / steps * 0.3).collect();
        save(&format!("9_{bits}bit"), &q, 44_100, &format!("{} levels", 2 * steps as u32 + 1))?;
    }
    Ok(())
}
