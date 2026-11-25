//! # Seeing sound: two views of the same samples
//!
//! **The waveform (time domain)** plots sample value against time, which is
//! what the speaker cone does moment by moment. It's good for seeing shape:
//! a sine's smooth curve, a saw's ramp, an envelope's rise and fall. Zoom in
//! far enough and you can see the individual samples.
//!
//! **The spectrum (frequency domain)** answers a different question: *which
//! frequencies is this sound made of, and how strong is each one?* A pure
//! sine is a single spike. A bright sawtooth is a spike at its pitch plus a
//! whole row of smaller spikes (overtones) above it. Filters are easiest to
//! understand here: a low-pass filter visibly pushes down the right-hand side.
//!
//! ## How we get from one to the other: the FFT
//!
//! Any repeating wave, however jagged, can be built by adding up sine waves
//! of different frequencies and strengths (Fourier's insight). The **Fourier
//! transform** runs that the other way: given the samples, it measures how
//! much of each frequency is in there. The **FFT** (fast Fourier transform)
//! is just a fast algorithm for computing it. We let the `rustfft` crate do
//! that part; it's a math tool for *looking at* sound, not part of the synth.
//!
//! Analyzing N samples gives N/2 frequency **bins**, evenly spaced from 0 Hz
//! up to Nyquist. Each bin is `sample_rate / N` Hz wide, so one second of
//! audio gives 1 Hz resolution.
//!
//! Before the FFT we multiply the samples by a **Hann window**, a smooth hump
//! that fades the start and end to zero. Without it the FFT treats the abrupt
//! cut at each end as part of the sound, and smears energy into every bin.
//!
//! Strength is shown in **decibels** (dB), a log scale where 0 dB is a
//! full-scale sine, −6 dB is half the amplitude, −20 dB a tenth, −60 dB a
//! thousandth. Hearing works on ratios, so a log scale matches what you hear
//! and lets quiet overtones show up next to loud ones.

use std::path::Path;

use plotters::prelude::*;
use rustfft::{num_complex::Complex, FftPlanner};

const SIZE: (u32, u32) = (1200, 500);

/// Anything quieter than this is drawn as this, so silence doesn't become −∞.
const FLOOR_DB: f32 = -140.0;

/// Plot `dur_s` seconds of samples starting at `start_s`.
///
/// When the window is short enough to count the samples (under ~250), each
/// sample is also drawn as a dot, so you can see that digital audio really
/// is a list of points.
pub fn plot_waveform(path: &Path, samples: &[f32], sample_rate: f32, start_s: f32, dur_s: f32) -> anyhow::Result<()> {
    let first = ((start_s * sample_rate) as usize).min(samples.len());
    let last = (((start_s + dur_s) * sample_rate) as usize).min(samples.len());
    let window = &samples[first..last];
    let ms = |i: usize| (first + i) as f32 / sample_rate * 1000.0;
    let points: Vec<(f32, f32)> = window.iter().enumerate().map(|(i, &s)| (ms(i), s)).collect();

    let peak = window.iter().fold(1.0f32, |m, s| m.max(s.abs())) * 1.1;
    let root = new_canvas(path)?;
    let mut chart = ChartBuilder::on(&root)
        .caption("Waveform", ("sans-serif", 24))
        .margin(15)
        .x_label_area_size(45)
        .y_label_area_size(60)
        .build_cartesian_2d(start_s * 1000.0..(start_s + dur_s) * 1000.0, -peak..peak)
        .map_err(plot_err)?;
    chart.configure_mesh().x_desc("time (ms)").y_desc("sample value").draw().map_err(plot_err)?;
    chart.draw_series(LineSeries::new(points.iter().copied(), BLUE.stroke_width(2))).map_err(plot_err)?;
    if points.len() < 250 {
        chart.draw_series(points.iter().map(|&p| Circle::new(p, 3, RED.filled()))).map_err(plot_err)?;
    }
    root.present().map_err(plot_err)?;
    Ok(())
}

/// Magnitude spectrum: one `(frequency Hz, level dB)` pair per FFT bin, from
/// 0 Hz up to Nyquist. A full-scale sine reads 0 dB.
pub fn spectrum_db(samples: &[f32], sample_rate: f32) -> Vec<(f32, f32)> {
    let n = samples.len();
    if n == 0 {
        return Vec::new();
    }
    // Hann window: 0 at both ends, 1 in the middle.
    let hann = |i: usize| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos();
    let mut buf: Vec<Complex<f32>> = samples.iter().enumerate().map(|(i, &s)| Complex::new(s * hann(i), 0.0)).collect();
    FftPlanner::new().plan_fft_forward(n).process(&mut buf);

    // Scale so a full-scale sine comes out at 1.0 (0 dB): the FFT splits a
    // sine's energy between a positive and a negative frequency (hence ×2),
    // and the window removes some energy (hence ÷ the window's sum, n/2).
    let scale = 2.0 / (n as f32 / 2.0);
    let bin_hz = sample_rate / n as f32;
    buf[..n / 2]
        .iter()
        .enumerate()
        .map(|(k, c)| (k as f32 * bin_hz, (20.0 * (c.norm() * scale).log10()).max(FLOOR_DB)))
        .collect()
}

/// Plot the spectrum on a log frequency axis (20 Hz to Nyquist), so each
/// octave gets the same width, the way a piano keyboard does.
pub fn plot_spectrum(path: &Path, samples: &[f32], sample_rate: f32) -> anyhow::Result<()> {
    let nyquist = sample_rate / 2.0;
    let spec = spectrum_db(samples, sample_rate);
    let root = new_canvas(path)?;
    let mut chart = ChartBuilder::on(&root)
        .caption("Spectrum", ("sans-serif", 24))
        .margin(15)
        .x_label_area_size(45)
        .y_label_area_size(60)
        .build_cartesian_2d((20.0f32..nyquist).log_scale(), FLOOR_DB..10.0f32)
        .map_err(plot_err)?;
    chart.configure_mesh().x_desc("frequency (Hz)").y_desc("level (dB)").draw().map_err(plot_err)?;
    chart
        .draw_series(LineSeries::new(spec.into_iter().filter(|&(hz, _)| hz >= 20.0), BLUE.stroke_width(1)))
        .map_err(plot_err)?;
    root.present().map_err(plot_err)?;
    Ok(())
}

fn new_canvas(path: &Path) -> anyhow::Result<DrawingArea<BitMapBackend<'_>, plotters::coord::Shift>> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let root = BitMapBackend::new(path, SIZE).into_drawing_area();
    root.fill(&WHITE).map_err(plot_err)?;
    Ok(root)
}

fn plot_err(e: impl std::fmt::Display) -> anyhow::Error {
    anyhow::anyhow!("plotting failed: {e}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::osc::{sine, Freq};
    use crate::render::render;
    use crate::signal::Ctx;

    #[test]
    fn spectrum_peak_at_sine_freq() {
        let s = render(&mut sine(Freq::Hz(1000.0)), &Ctx::new(48_000.0), 1.0);
        let spec = spectrum_db(&s, 48_000.0);
        let (peak_hz, _) = spec.iter().copied().fold((0.0, f32::MIN), |a, b| if b.1 > a.1 { b } else { a });
        assert!((peak_hz - 1000.0).abs() <= 2.0, "peak at {peak_hz} Hz");
    }
}
