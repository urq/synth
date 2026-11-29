//! # Oscillators: where sound starts
//!
//! An oscillator makes a wave that repeats at a steady rate. The number of
//! repeats per second is its **frequency** in hertz (Hz), and the ear hears
//! frequency as pitch: 440 Hz is the A above middle C, 880 Hz is the A an
//! octave higher. Doubling the frequency always raises the pitch one octave.
//!
//! ## How the analog circuit did it
//!
//! A classic analog oscillator charges a capacitor with a steady current, so
//! its voltage rises in a straight line. When the voltage hits a threshold a
//! switch dumps the charge and the ramp starts again. That rise-and-reset
//! *is* the oscillator; how fast the capacitor charges sets the pitch.
//!
//! ## How ours works: the phase accumulator
//!
//! We keep a number called the **phase** that tracks how far through one
//! cycle the wave is: 0.0 is the start, 0.5 is halfway, and at 1.0 it wraps
//! back to 0.0. It's the digital twin of that charging capacitor.
//!
//! Each sample, the phase moves forward by `freq / sample_rate`. At 440 Hz
//! and 44,100 samples per second that's about 0.00998, so it takes ~100
//! samples to complete a cycle, and 440 cycles fit into each second.
//!
//! To turn phase into sound we feed it through a shape. For a sine wave the
//! shape is `sin(2π · phase)`: one full turn of the circle per cycle. Later
//! we'll feed the same phase into other shapes (saw, square, triangle).
//!
//! A sine is the purest possible tone: a single frequency with no overtones.
//! It sounds soft and flute-like, and it's the building block every other
//! sound can be described in terms of.
//!
//! ## Harmonics: why the other shapes sound brighter
//!
//! Any repeating wave at frequency *f* is secretly a stack of sines at
//! *f*, 2*f*, 3*f*, 4*f*… called **harmonics** (or overtones, or partials).
//! The first one, *f* itself, is the **fundamental**; it's the pitch you
//! hear. The rest don't change the pitch, they change the *color*. The shape
//! of a wave and the recipe of its harmonics are the same information seen
//! two ways: the waveform plot shows one, the spectrum plot the other.
//!
//! | shape    | which harmonics | how strong is the nth | sounds like            |
//! |----------|-----------------|-----------------------|------------------------|
//! | sine     | only the 1st    | —                     | pure, soft, flute      |
//! | triangle | odd only        | 1/n²                  | mellow, a bit hollow   |
//! | square   | odd only        | 1/n                   | hollow, woody, clarinet|
//! | saw      | all of them     | 1/n                   | bright, buzzy, brassy  |
//!
//! "1/n" means the 3rd harmonic is ⅓ as strong as the fundamental, the 5th
//! is ⅕, and so on: they fade slowly, so a saw or square stays bright far up
//! the spectrum. "1/n²" fades much faster (the 3rd is 1/9, the 5th 1/25), so
//! a triangle sounds almost like a sine with a little edge. The sharper the
//! corners in a waveform, the more high harmonics it takes to draw them.
//!
//! A **pulse** wave is a square that's "up" for less than half the cycle.
//! The narrower the pulse, the thinner and more nasal it sounds; at exactly
//! half (a true square), the even harmonics cancel out, which is the source
//! of the hollow sound.
//!
//! ## Why this matters for a subtractive synth
//!
//! A filter can only remove what's there. A sine gives it nothing to work
//! with; a saw gives it a full set of harmonics to carve. That's why the
//! classic subtractive patch starts with a saw or square: bright raw
//! material, then the filter sculpts it.
//!
//! ## How the analog circuits made them
//!
//! The capacitor's charge-and-reset ramp described above *is* a sawtooth, so
//! analog oscillators produced a saw natively. A **comparator** (a circuit
//! that outputs high when its input is above a threshold, low otherwise)
//! turned the saw into a pulse, and moving that threshold changed the pulse
//! width. Folding the saw around its midpoint gave a triangle, and rounding
//! the triangle's corners with a diode network gave an approximate sine.
//!
//! ## The catch: aliasing
//!
//! The shapes above are "naive": computed exactly from the phase, with
//! perfectly sharp corners. A perfectly sharp jump would need infinitely
//! many harmonics, but digital audio can't hold anything above Nyquist (half
//! the sample rate). Harmonics that should be above it don't vanish. They
//! **fold back** down, mirrored around Nyquist: at 44.1 kHz, a harmonic that
//! should be at 25 kHz lands at 44.1 − 25 = 19.1 kHz instead, and one at
//! 50 kHz lands at 50 − 44.1 = 5.9 kHz.
//!
//! The folded tones are **aliases**, and the problem is that they aren't
//! harmonics of the note: they fall between harmonics, out of tune with
//! everything. As the note rises, real harmonics rise but aliases can move
//! *down*, which is the eerie "wrong-way" whistling under high notes. Low
//! notes hide it (their harmonics are tiny by the time they reach Nyquist);
//! high notes expose it.
//!
//! Analog oscillators never had this problem: a circuit isn't sampled, and
//! its edges are never perfectly sharp anyway.
//!
//! ## The fix: PolyBLEP
//!
//! The aliasing comes entirely from the jumps (the saw's drop, the square's
//! two edges). The straight and flat parts are harmless. So we keep the
//! naive shape and only repair the samples right next to each jump.
//!
//! A perfectly band-limited jump (one with no harmonics above Nyquist)
//! isn't a sharp step: it's a slightly smoothed one. The difference between
//! the sharp step and that smooth one is called a **BLEP** (band-limited
//! step). Adding a BLEP at each jump turns a sharp edge into a band-limited
//! one. The true BLEP shape is costly to compute, so **PolyBLEP** stands in
//! a small polynomial (two parabolas) that covers just one sample either
//! side of the jump. It's not perfect, but it removes most of the aliasing
//! for almost no work.
//!
//! The triangle stays naive: it has no jumps, only corners, and its
//! harmonics fade so fast (1/n²) that its aliasing is already quiet. The
//! sine has no harmonics at all.

use std::f32::consts::TAU;

use crate::signal::{Ctx, Signal};

/// The shape an oscillator draws from its phase.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Waveform {
    Sine,
    Triangle,
    Saw,
    /// `width` is the fraction of each cycle spent high: 0.5 is a square,
    /// smaller values give thinner pulses. Clamped to 0.01..=0.99, since a
    /// pulse that's always high or always low is silence.
    Square {
        width: f32,
    },
}

impl Waveform {
    /// The naive shape: the exact value at this phase, sharp corners and all.
    /// Every shape starts at 0 and rises, so they line up when compared.
    pub fn naive(self, phase: f32) -> f32 {
        match self {
            Waveform::Sine => (TAU * phase).sin(),
            // Shifting the phase by ¼ makes the triangle start at 0 going up,
            // like the sine: 0 → 1 at ¼, back to 0 at ½, −1 at ¾.
            Waveform::Triangle => 1.0 - 4.0 * ((phase + 0.25).fract() - 0.5).abs(),
            // A straight ramp from −1 to +1, then a sudden drop: the capacitor.
            // Offset by ½ so it crosses 0 at the start of the cycle.
            Waveform::Saw => 2.0 * (phase + 0.5).fract() - 1.0,
            Waveform::Square { width } => {
                if phase < width.clamp(0.01, 0.99) {
                    1.0
                } else {
                    -1.0
                }
            }
        }
    }
}

/// An oscillator: a phase accumulator feeding a waveform.
///
/// `F` is where the pitch comes from: any signal producing a frequency in
/// Hz. A plain number gives a fixed pitch (`sine(440.0)`), [`note`] follows
/// the keyboard (`saw(note())`), and anything built from those (a detuned
/// note, a note wobbled by an LFO, a gliding note) works the same way.
/// Modulating pitch is just plugging a moving signal into `F`.
///
/// [`note`]: crate::signal::note
#[derive(Debug, Clone)]
pub struct Osc<F> {
    /// Position within the current cycle, always in `[0, 1)`.
    phase: f32,
    freq: F,
    wave: Waveform,
    /// Whether to smooth the jumps with PolyBLEP to suppress aliasing.
    band_limited: bool,
}

/// An oscillator drawing `wave` at `freq` Hz, starting at phase 0.
pub fn osc<F: Signal>(wave: Waveform, freq: F) -> Osc<F> {
    Osc { phase: 0.0, freq, wave, band_limited: true }
}

/// A sine wave at `freq` Hz.
pub fn sine<F: Signal>(freq: F) -> Osc<F> {
    osc(Waveform::Sine, freq)
}

/// A triangle wave at `freq` Hz.
pub fn triangle<F: Signal>(freq: F) -> Osc<F> {
    osc(Waveform::Triangle, freq)
}

/// A band-limited sawtooth at `freq` Hz.
pub fn saw<F: Signal>(freq: F) -> Osc<F> {
    osc(Waveform::Saw, freq)
}

/// A band-limited square wave (pulse width 0.5) at `freq` Hz.
pub fn square<F: Signal>(freq: F) -> Osc<F> {
    osc(Waveform::Square { width: 0.5 }, freq)
}

impl<F> Osc<F> {
    /// Use the exact, sharp-cornered shape, aliasing and all. Useful for
    /// hearing what band-limiting fixes.
    pub fn naive(self) -> Self {
        Self { band_limited: false, ..self }
    }

    /// Change shape mid-flight. The phase carries on, so the switch lands
    /// at the same point in the cycle, like flipping the waveform switch on
    /// an analog oscillator.
    pub fn set_wave(&mut self, wave: Waveform) {
        self.wave = wave;
    }

    /// Switch PolyBLEP on or off mid-flight, to compare by ear.
    pub fn set_band_limited(&mut self, on: bool) {
        self.band_limited = on;
    }
}

impl<F: Signal> Signal for Osc<F> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        // Read the frequency exactly once per sample: it may be a signal
        // with its own state (an LFO, a glide) that advances when read.
        let step = self.freq.next(ctx) / ctx.sample_rate;
        // How far the phase moves per sample. Also how wide (in phase) one
        // sample is, which is how wide the PolyBLEP correction must be.
        let dt = step.abs().min(0.5);
        let p = self.phase;
        let naive = self.wave.naive(p);
        let out = if !self.band_limited {
            naive
        } else {
            match self.wave {
                Waveform::Sine | Waveform::Triangle => naive,
                // The saw drops from +1 to −1 halfway through the cycle (see
                // `Waveform::naive`), so measure phase from that drop.
                Waveform::Saw => naive - poly_blep((p + 0.5).fract(), dt),
                // A pulse jumps up at phase 0 and down at phase `width`;
                // smooth each edge in its own direction.
                Waveform::Square { width } => {
                    let w = width.clamp(0.01, 0.99);
                    naive + poly_blep(p, dt) - poly_blep((p - w + 1.0).fract(), dt)
                }
            }
        };
        // Advance, then wrap back into [0, 1). `floor` rather than `-= 1.0`
        // so a frequency above the sample rate can't leave phase out of range.
        self.phase += step;
        self.phase -= self.phase.floor();
        out
    }
}

/// The PolyBLEP correction for an upward jump of size 2 (from −1 to +1)
/// that happened at phase 0.
///
/// `t` is the current phase measured from the jump, `dt` the phase step per
/// sample. Only the sample just before the jump (`t > 1 − dt`, about to wrap)
/// and the sample just after (`t < dt`) get a correction; everywhere else
/// it's 0. Each side is a parabola that starts at 0 away from the jump and
/// reaches ±1 at the jump itself, which turns the instant step into a short
/// smooth ramp across those two samples.
fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        // Just after the jump: x runs 0 → 1 across the sample.
        let x = t / dt;
        2.0 * x - x * x - 1.0
    } else if t > 1.0 - dt {
        // Just before the jump: x runs −1 → 0 as we approach it.
        let x = (t - 1.0) / dt;
        x * x + 2.0 * x + 1.0
    } else {
        0.0
    }
}

/// `freq` shifted by `octaves` octaves: `freq × 2^octaves`.
///
/// Octaves rather than Hz because pitch is heard as ratios: +1 is always an
/// octave up, +1/12 a semitone, whatever the note. Plug a slow signal into
/// `octaves` and you get vibrato that sounds equally deep on every note.
pub fn transpose<F: Signal, O: Signal>(freq: F, octaves: O) -> Transpose<F, O> {
    Transpose { freq, octaves }
}

/// See [`transpose`].
#[derive(Debug, Clone)]
pub struct Transpose<F, O> {
    freq: F,
    octaves: O,
}

impl<F: Signal, O: Signal> Signal for Transpose<F, O> {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        self.freq.next(ctx) * self.octaves.next(ctx).exp2()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::render;
    use crate::signal::{note, testutil::zero_crossings, Ctx, SignalExt};

    fn crossings_at(sample_rate: f32) -> usize {
        let out = render(&mut sine(440.0), &Ctx::new(sample_rate), 1.0);
        zero_crossings(&out)
    }

    #[test]
    fn sine_has_correct_pitch_44k() {
        let n = crossings_at(44_100.0);
        assert!((878..=882).contains(&n), "got {n} crossings");
    }

    #[test]
    fn sine_has_correct_pitch_48k() {
        let n = crossings_at(48_000.0);
        assert!((878..=882).contains(&n), "got {n} crossings");
    }

    fn one_second(wave: Waveform, hz: f32) -> Vec<f32> {
        render(&mut osc(wave, hz).naive(), &Ctx::new(48_000.0), 1.0)
    }

    #[test]
    fn saw_ramps_up_and_resets() {
        let s = one_second(Waveform::Saw, 100.0);
        let resets = s.windows(2).filter(|w| w[1] < w[0]).count();
        assert!((99..=101).contains(&resets), "{resets} resets, expected one per cycle (100)");
    }

    #[test]
    fn square_duty_cycle() {
        let s = one_second(Waveform::Square { width: 0.25 }, 100.0);
        let high = s.iter().filter(|&&x| x > 0.0).count() as f32 / s.len() as f32;
        assert!((0.24..=0.26).contains(&high), "high {:.1}% of the time", high * 100.0);
    }

    #[test]
    fn triangle_peaks_at_unit() {
        let s = one_second(Waveform::Triangle, 100.0);
        let peak = s.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!((0.99..=1.0).contains(&peak), "peak {peak}");
    }

    #[test]
    fn waveforms_have_correct_pitch() {
        use crate::plot::spectrum_db;
        for wave in [Waveform::Sine, Waveform::Triangle, Waveform::Saw, Waveform::Square { width: 0.5 }] {
            let spec = spectrum_db(&one_second(wave, 440.0), 48_000.0);
            let (hz, _) = spec.into_iter().fold((0.0, f32::MIN), |a, b| if b.1 > a.1 { b } else { a });
            assert!((hz - 440.0).abs() <= 2.0, "{wave:?}: loudest at {hz} Hz");
        }
    }

    #[test]
    fn set_wave_switches_shape_without_resetting_phase() {
        let ctx = Ctx::new(48_000.0);
        let mut o = osc(Waveform::Sine, 100.0).naive();
        for _ in 0..120 {
            o.next(&ctx); // a quarter cycle in: phase 0.25
        }
        o.set_wave(Waveform::Square { width: 0.5 });
        assert_eq!(o.next(&ctx), 1.0, "square is high in the first half of the cycle");
        assert!((o.phase - 0.25).abs() < 0.01, "phase carried on: {}", o.phase);
    }

    /// Total power (in dB) of everything that *isn't* a true harmonic of `f0`:
    /// every bin more than 20 Hz from a multiple of `f0`. A perfect
    /// band-limited wave has nothing there; aliasing is exactly what lands there.
    fn alias_power_db(samples: &[f32], f0: f32, rate: f32) -> f32 {
        let power: f32 = crate::plot::spectrum_db(samples, rate)
            .into_iter()
            .filter(|&(hz, _)| {
                let off = hz % f0;
                off.min(f0 - off) > 20.0
            })
            .map(|(_, db)| 10f32.powf(db / 10.0))
            .sum();
        10.0 * power.log10()
    }

    fn naive_vs_band_limited(wave: Waveform) -> (f32, f32) {
        let ctx = Ctx::new(44_100.0);
        let naive = render(&mut osc(wave, 3000.0).naive(), &ctx, 1.0);
        let bl = render(&mut osc(wave, 3000.0), &ctx, 1.0);
        (alias_power_db(&naive, 3000.0, 44_100.0), alias_power_db(&bl, 3000.0, 44_100.0))
    }

    #[test]
    fn polyblep_saw_aliases_less() {
        let (naive, bl) = naive_vs_band_limited(Waveform::Saw);
        assert!(bl <= naive - 10.0, "alias power: naive {naive:.1} dB, band-limited {bl:.1} dB");
    }

    #[test]
    fn polyblep_square_aliases_less() {
        let (naive, bl) = naive_vs_band_limited(Waveform::Square { width: 0.5 });
        assert!(bl <= naive - 10.0, "alias power: naive {naive:.1} dB, band-limited {bl:.1} dB");
    }

    #[test]
    fn polyblep_pulse_aliases_less() {
        let (naive, bl) = naive_vs_band_limited(Waveform::Square { width: 0.2 });
        assert!(bl <= naive - 10.0, "alias power: naive {naive:.1} dB, band-limited {bl:.1} dB");
    }

    #[test]
    fn band_limited_keeps_pitch_and_level() {
        for wave in [Waveform::Saw, Waveform::Square { width: 0.5 }] {
            let s = render(&mut osc(wave, 440.0), &Ctx::new(48_000.0), 1.0);
            let n = zero_crossings(&s);
            assert!((878..=882).contains(&n), "{wave:?}: {n} crossings");
            let peak = s.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!((0.95..=1.05).contains(&peak), "{wave:?}: peak {peak}");
        }
    }

    fn loudest_hz(s: &[f32], rate: f32) -> f32 {
        crate::plot::spectrum_db(s, rate).into_iter().fold((0.0, f32::MIN), |a, b| if b.1 > a.1 { b } else { a }).0
    }

    #[test]
    fn note_follows_ctx() {
        let ctx = Ctx { freq: 330.0, ..Ctx::new(48_000.0) };
        let s = render(&mut saw(note()), &ctx, 1.0);
        assert!((loudest_hz(&s, 48_000.0) - 330.0).abs() <= 2.0);
    }

    #[test]
    fn transpose_one_octave_doubles() {
        let s = render(&mut sine(transpose(440.0, 1.0)), &Ctx::new(48_000.0), 1.0);
        assert!((loudest_hz(&s, 48_000.0) - 880.0).abs() <= 2.0);
    }

    #[test]
    fn frequency_can_be_any_signal() {
        let ctx = Ctx { freq: 200.0, ..Ctx::new(48_000.0) };
        let s = render(&mut sine(note().scale(1.5)), &ctx, 1.0);
        assert!((loudest_hz(&s, 48_000.0) - 300.0).abs() <= 2.0);
    }

    #[test]
    fn sine_amplitude_is_unit() {
        let out = render(&mut sine(440.0), &Ctx::new(48_000.0), 1.0);
        let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!((0.99..=1.0).contains(&peak), "peak {peak}");
    }
}
