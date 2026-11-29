//! # An oscilloscope
//!
//! A hardware oscilloscope draws a voltage against time, sweeping a dot
//! left to right over and over. If each sweep started at a random moment,
//! a steady tone would smear into a blur, because every sweep would catch
//! the wave at a different point in its cycle. So scopes **trigger**: each
//! sweep waits until the signal crosses zero going upward, then starts.
//! A periodic wave crosses upward at the same point in every cycle, so the
//! sweeps line up and the picture stands still.
//!
//! Ours does the same with samples. The audio thread copies every output
//! sample into a ring buffer; the window keeps the most recent few thousand,
//! looks back for an upward zero crossing, and draws ~20 ms from there.
//!
//! A wave with extra wiggles (a resonant filter, two detuned oscillators)
//! can cross zero upward more than once per cycle. Then the trigger hops
//! between those crossings and the picture flickers; real scopes add a
//! trigger *level* and *holdoff* controls for exactly this.

use crate::live::spectrum::FFT_SIZE;

/// How much of the signal one sweep shows.
const VIEW_S: f32 = 0.020;
/// How far back to look for a trigger: long enough to hold one full cycle
/// of the lowest wave we expect. That's lower than the lowest key suggests,
/// because a sub-oscillator plays octaves below the note (C2 with a
/// two-octaves-down square repeats only every 61 ms). A wave slower than
/// 1 / SEARCH_S (10 Hz) may have no trigger in range, and then the scope
/// just shows the newest samples untriggered (it "free-runs").
const SEARCH_S: f32 = 0.100;
/// How far below zero the signal must dip before the trigger arms, as a
/// fraction of the deepest dip in view; see [`find_trigger`]. Set this high
/// because a wave can make several big swings per cycle that differ only a
/// little: with a sub-oscillator, the saw's swing while the sub is low dips
/// deeper than its swing while the sub is high, and only the deeper one
/// marks the same point in every full cycle.
const ARM_FRACTION: f32 = 0.9;

/// The index of the first sample where the signal rises through zero (the
/// one before it is below zero and it is at or above) after first dipping
/// below `-arm`.
///
/// That dip is the **hysteresis**: ripples that wobble around zero never
/// reach `-arm`, so they can't fire the trigger; only the wave's big swing
/// down and back up can. `arm = 0.0` triggers on every upward crossing.
pub fn find_trigger(samples: &[f32], arm: f32) -> Option<usize> {
    let armed_at = samples.iter().position(|&s| s < -arm)?;
    let rest = &samples[armed_at..];
    rest.windows(2).position(|w| w[0] < 0.0 && w[1] >= 0.0).map(|i| armed_at + i + 1)
}

/// The window's side of the scope: the most recent samples, and which of
/// them to draw.
pub struct Scope {
    history: Vec<f32>,
    view: usize,
    search: usize,
}

impl Scope {
    pub fn new(sample_rate: f32) -> Self {
        let view = (VIEW_S * sample_rate) as usize;
        let search = (SEARCH_S * sample_rate) as usize;
        Self { history: Vec::with_capacity(2 * (view + search)), view, search }
    }

    /// Take every sample the audio thread has sent since last frame, keeping
    /// only as many as one search plus one sweep needs.
    pub fn drain(&mut self, from_audio: &mut rtrb::Consumer<f32>) {
        while let Ok(s) = from_audio.pop() {
            self.history.push(s);
        }
        // The spectrum analyzer reads from here too, so keep enough for it.
        let keep = (self.view + self.search).max(FFT_SIZE);
        if self.history.len() > keep {
            self.history.drain(..self.history.len() - keep);
        }
    }

    /// The newest `n` samples (fewer in the first moments), oldest first.
    pub fn newest(&self, n: usize) -> &[f32] {
        &self.history[self.history.len().saturating_sub(n)..]
    }

    /// The samples for one sweep: starting at an upward crossing if there is
    /// one, otherwise the newest. Shorter than a full sweep only in the first
    /// moments, before enough samples have arrived.
    pub fn sweep(&self) -> &[f32] {
        let h = &self.history;
        // Only crossings with a full sweep after them are usable.
        let usable = h.len().saturating_sub(self.view);
        // Arm only near the deepest dip in view, which a wave reaches once
        // per full cycle; see ARM_FRACTION.
        let deepest = h[..usable].iter().fold(0.0f32, |m, &s| m.min(s));
        let start = find_trigger(&h[..usable], -deepest * ARM_FRACTION).unwrap_or(usable);
        &h[start..h.len().min(start + self.view)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_trigger_finds_rising_crossing() {
        // A 100 Hz sine at 48 kHz (480 samples per cycle), starting 0.301 of
        // the way into a cycle, where it's falling.
        let s: Vec<f32> =
            (0..2000).map(|i| (std::f32::consts::TAU * (100.0 * i as f32 / 48_000.0 + 0.301)).sin()).collect();
        let i = find_trigger(&s, 0.0).expect("a sine has rising crossings");
        assert!(s[i - 1] < 0.0 && s[i] >= 0.0, "not a rising crossing at {i}");
        // It next rises through zero at the end of the cycle, 0.699 × 480 =
        // 335.5 samples in, so sample 336 is the first one at or above zero.
        assert_eq!(i, 336);
        assert_eq!(find_trigger(&[0.5; 100], 0.0), None, "no crossing in a constant");
    }

    #[test]
    fn trigger_waits_for_the_big_dip() {
        // Small ripples cross zero upward at 2 and 4, but only dip to −0.1;
        // the real swing goes down to −1 and comes back up at 9.
        let s = [0.3, -0.1, 0.1, -0.1, 0.1, 0.5, -0.5, -1.0, -0.4, 0.2, 0.8];
        assert_eq!(find_trigger(&s, 0.0), Some(2), "unarmed: the first ripple fires it");
        assert_eq!(find_trigger(&s, 0.9), Some(9), "armed at 0.9: only the big swing does");
    }
}
