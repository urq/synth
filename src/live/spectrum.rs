//! # A live spectrum analyzer
//!
//! The same picture as the spectrum PNGs (see [`crate::plot`]), redrawn 60
//! times a second from the newest samples, so you can watch a filter sweep
//! push the right-hand side down, or resonance raise a peak that slides
//! along with the cutoff.
//!
//! **How many samples to analyze is a trade-off.** An FFT of N samples
//! splits the frequencies into bins `sample_rate / N` Hz wide, so more
//! samples tell neighbouring frequencies apart better. But those samples
//! span N / sample_rate seconds, and the picture can only show what
//! happened somewhere in that stretch. 4096 samples at 48 kHz gives
//! 11.7 Hz bins over 85 ms: fine enough to separate the harmonics of a low
//! bass note, quick enough to follow a pluck. Analyzers in DAWs let you pick
//! this number for exactly this reason.
//!
//! **The axes.** Frequency runs left to right on a log scale from 20 Hz to
//! 20 kHz, so every octave gets the same width, like a piano. Level runs
//! from −90 dB at the bottom to 0 dB at the top. minifb can't draw text, so
//! instead of labels there are grid lines: vertical at 100 Hz, 1 kHz and
//! 10 kHz, horizontal every 20 dB.
//!
//! **Ballistics.** Raw FFT frames flicker, because every frame catches the
//! sound at a slightly different moment. So each bar jumps straight up to a
//! louder reading but falls back slowly, like the needle of a level meter.
//! Peaks stay visible long enough to read.

/// Samples per analysis; see the module docs for the trade-off.
pub const FFT_SIZE: usize = 4096;
/// The frequency range shown, left edge to right edge.
const LOW_HZ: f32 = 20.0;
const HIGH_HZ: f32 = 20_000.0;
/// The quietest level shown; the bottom of the picture.
pub const FLOOR_DB: f32 = -90.0;
/// How fast a bar falls once the sound under it gets quieter: 1.5 dB per
/// frame is 90 dB per second at 60 frames a second, so a bar falls the full
/// height in about a second.
const FALL_DB_PER_FRAME: f32 = 1.5;

/// The pixel column (out of `width`) where `hz` sits on the log axis.
pub fn column_of(hz: f32, width: usize) -> usize {
    (width as f32 * (hz / LOW_HZ).ln() / (HIGH_HZ / LOW_HZ).ln()) as usize
}

/// The frequency at the left edge of pixel column `x`: the inverse of
/// [`column_of`].
fn hz_at(x: usize, width: usize) -> f32 {
    LOW_HZ * (HIGH_HZ / LOW_HZ).powf(x as f32 / width as f32)
}

/// Squeeze an FFT spectrum (`(Hz, dB)` per bin, evenly spaced, as
/// [`crate::plot::spectrum_db`] returns) into `width` columns on the log
/// axis.
///
/// Evenly spaced bins and a log axis don't line up. At the high end one
/// column covers many bins, so it shows the loudest of them (a harmonic
/// must not vanish between pixels). At the low end one bin covers several
/// columns, so each shows the bin nearest its middle.
pub fn columns(spectrum: &[(f32, f32)], width: usize) -> Vec<f32> {
    let Some(&(bin_hz, _)) = spectrum.get(1) else { return vec![FLOOR_DB; width] };
    let level = |k: usize| spectrum.get(k).map_or(FLOOR_DB, |&(_, db)| db.max(FLOOR_DB));
    (0..width)
        .map(|x| {
            let (lo, hi) = (hz_at(x, width), hz_at(x + 1, width));
            let (first, end) = ((lo / bin_hz).ceil() as usize, (hi / bin_hz).ceil() as usize);
            if first < end {
                (first..end).map(level).fold(FLOOR_DB, f32::max)
            } else {
                level(((lo * hi).sqrt() / bin_hz).round() as usize)
            }
        })
        .collect()
}

/// The bars as drawn: one level per column, with meter-like fall.
pub struct Spectrum {
    levels: Vec<f32>,
}

impl Spectrum {
    pub fn new(width: usize) -> Self {
        Self { levels: vec![FLOOR_DB; width] }
    }

    /// Take a new reading per column: louder jumps up, quieter falls slowly.
    pub fn update(&mut self, reading: &[f32]) {
        for (level, &new) in self.levels.iter_mut().zip(reading) {
            *level = new.max(*level - FALL_DB_PER_FRAME).max(FLOOR_DB);
        }
    }

    pub fn levels(&self) -> &[f32] {
        &self.levels
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plot::spectrum_db;

    const RATE: f32 = 48_000.0;

    #[test]
    fn peak_column_matches_frequency() {
        let sine: Vec<f32> = (0..FFT_SIZE).map(|i| (std::f32::consts::TAU * 1000.0 * i as f32 / RATE).sin()).collect();
        let cols = columns(&spectrum_db(&sine, RATE), 600);
        let peak = (0..cols.len()).max_by(|&a, &b| cols[a].total_cmp(&cols[b])).unwrap();
        let expected = column_of(1000.0, 600);
        assert!(peak.abs_diff(expected) <= 1, "peak at column {peak}, 1 kHz is column {expected}");
        assert!(cols[peak] > -3.0, "a full-scale sine should read near 0 dB, got {}", cols[peak]);
    }

    #[test]
    fn every_column_gets_a_level() {
        // Low columns are narrower than one FFT bin; they must still show
        // the bin under them rather than staying at the floor.
        let spec: Vec<(f32, f32)> = (0..FFT_SIZE / 2).map(|k| (k as f32 * RATE / FFT_SIZE as f32, -30.0)).collect();
        assert!(columns(&spec, 600).iter().all(|&db| db == -30.0));
    }

    #[test]
    fn bars_fall_slowly() {
        let mut s = Spectrum::new(4);
        s.update(&[0.0; 4]);
        s.update(&[FLOOR_DB; 4]);
        assert_eq!(s.levels()[0], -FALL_DB_PER_FRAME, "one frame later it has fallen one step, not to the floor");
        s.update(&[-10.0; 4]);
        assert_eq!(s.levels()[0], -2.0 * FALL_DB_PER_FRAME, "a quieter reading doesn't pull it down faster");
        s.update(&[0.0; 4]);
        assert_eq!(s.levels()[0], 0.0, "a louder reading jumps straight up");
    }
}
