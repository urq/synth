//! # Offline rendering
//!
//! Live audio has to keep up with a deadline; offline rendering doesn't. We
//! just call a signal's `next` as many times as we need and collect the
//! results, then save them to a WAV file you can play or inspect.

use std::path::Path;

use crate::signal::{Ctx, Signal};

/// Run `sig` for `seconds` and collect its samples.
pub fn render(sig: &mut dyn Signal, ctx: &Ctx, seconds: f32) -> Vec<f32> {
    let n = (seconds * ctx.sample_rate).round() as usize;
    (0..n).map(|_| sig.next(ctx)).collect()
}

/// Play one note through `sig`: key down for `hold_s` seconds, then key up
/// and keep rendering for `tail_s` so the release can ring out.
///
/// `ctx` supplies the sample rate and the note's frequency and velocity.
pub fn render_note(sig: &mut dyn Signal, mut ctx: Ctx, hold_s: f32, tail_s: f32) -> Vec<f32> {
    let held = (hold_s * ctx.sample_rate).round() as usize;
    let total = held + (tail_s * ctx.sample_rate).round() as usize;
    (0..total)
        .map(|i| {
            ctx.trigger = i == 0;
            ctx.gate = i < held;
            sig.next(&ctx)
        })
        .collect()
}

/// Write mono samples to a 32-bit float WAV file, creating parent folders.
///
/// Float WAV stores our −1.0..1.0 numbers exactly, with no conversion to
/// integers and no rounding.
pub fn write_wav(path: &Path, samples: &[f32], sample_rate: u32) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::create(path, spec)?;
    for &s in samples {
        writer.write_sample(s)?;
    }
    writer.finalize()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::adsr;

    #[test]
    fn render_note_holds_then_releases() {
        let s = render_note(&mut adsr(0.001, 0.001, 1.0, 0.05), Ctx::new(1000.0), 0.1, 0.2);
        assert_eq!(s.len(), 300);
        assert_eq!(s[50], 1.0, "held at sustain");
        assert_eq!(s[299], 0.0, "silent by the end of the tail");
    }
}
