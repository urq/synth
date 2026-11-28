//! # The output stage
//!
//! The last stop before the speakers. Several voices playing a chord add up,
//! and a resonant filter can boost a peak, so the total can easily exceed
//! ±1, which the sound card would chop off flat (hard clipping: harsh and
//! buzzy). A **soft clipper** bends loud peaks smoothly toward ±1 instead,
//! the way an analog mixer or tape machine saturates: quiet signals pass
//! almost untouched, loud ones are rounded off. It's the same `tanh` curve
//! as the step 1 demo and the ladder's saturator.

/// Bend `x` smoothly into −1..=1: nearly unchanged below about ±0.3, rounded
/// off approaching ±1, never beyond it.
pub fn soft_clip(x: f32) -> f32 {
    x.tanh()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soft_clip_bounded() {
        for i in -1000..=1000 {
            let x = i as f32 / 10.0;
            assert!(soft_clip(x).abs() <= 1.0, "soft_clip({x}) = {}", soft_clip(x));
        }
        assert!((soft_clip(0.1) - 0.1).abs() < 0.001, "quiet signals pass nearly untouched");
    }
}
