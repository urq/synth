//! # Match it: scoring how close two sounds are
//!
//! `synth match 3` hides target 3's patch and gives you a plain one to edit.
//! Each time you save, both play the same phrase offline and are compared
//! here, and you get a score out of 100 plus hints. Enter in the window
//! switches between hearing the target and hearing yours.
//!
//! Two patches can sound alike with different numbers (a darker filter and
//! more drive can land near a brighter, cleaner one), so the score compares
//! the **sounds**, not the settings. It looks at three things, the same
//! ones you listen for:
//!
//! - **Tone**: which frequencies are present, averaged over the phrase,
//!   in third-octave bands (each band a third of an octave wide, the way
//!   graphic EQs split the spectrum), plus how bright each moment is.
//!   Waveform, filter, drive and layers all show up here.
//! - **Shape**: the loudness over time, which is the amp envelope: how
//!   notes start, hold and end.
//! - **Movement**: how much the sound wavers within a note: an LFO's work.
//!
//! Both renders are level-matched first, so turning the volume up never
//! scores points.

use std::sync::Arc;

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};

use crate::patch::{Patch, VoiceMode};
use crate::quiz::parts::{self, Choice, PLAIN};
use crate::quiz::{match_level, render_phrase, Phrase, Register, Sketch, RATE};

/// The phrase both sounds play for scoring.
pub const PHRASE: Phrase = Phrase::Long;
pub const REGISTER: Register = Register::Mid;
/// A score at or above this counts as matched.
pub const MATCHED: u32 = 92;

const FFT_SIZE: usize = 2048;
/// About 11 ms between analysis frames.
const HOP: usize = 512;
/// Below these, a sound counts as steady: pitch wandering in octaves (0.006
/// is about 7 cents; a detuned pair's beating reads about 0.004, vibrato
/// 0.01), and brightness (octaves) plus loudness (doublings) wandering (a
/// steady saw reads 0.01, a wobble or a detuned pair over 0.1).
const PITCH_FLOOR: f32 = 0.006;
/// Frames each side of a frame in the running average movement is measured
/// against: about 75 ms, so 150 ms in all.
const SMOOTH: usize = 7;
const BRIGHT_FLOOR: f32 = 0.06;
/// Third-octave bands from ~31 Hz to 16 kHz, as powers of 2^(1/3) around 1 kHz.
const BANDS: std::ops::RangeInclusive<i32> = -15..=12;

/// A sound to match, built from the take-apart sections: the plain sound
/// with `differs` sections changed.
pub struct Target {
    pub number: usize,
    pub choice: Choice,
    pub sketch: Sketch,
    pub differs: usize,
}

/// The targets, as take-apart choices (see [`parts::SECTIONS`]), easiest first:
/// one section changed from the plain sound, up to all six.
///
/// They were picked by a search over random choices, keeping only targets
/// where every single wrong section still scores 86 or less. Some
/// combinations hide a part (vibrato on a pluck dies before you can hear it
/// waver), and a target you could "match" with a part wrong wouldn't teach
/// you that part.
const TARGETS: [Choice; 10] = [
    [0, 0, 0, 0, 2, 0], // wobble
    [0, 0, 0, 0, 0, 3], // bitcrush
    [0, 0, 2, 2, 0, 0], // resonant pad
    [0, 2, 2, 0, 0, 0], // resonant, with a sub
    [0, 1, 3, 0, 2, 0], // detuned, envelope sweep, wobble
    [1, 0, 0, 2, 2, 0], // square pad, wobble
    [0, 2, 1, 2, 0, 2], // dark folded pad with a sub
    [2, 1, 3, 0, 1, 0], // detuned triangles, envelope sweep, vibrato
    [1, 1, 2, 0, 2, 1], // detuned squares, resonant, wobble, soft drive
    [2, 2, 3, 2, 2, 3], // all six
];

/// The targets, numbered from 1.
pub fn targets() -> Vec<Target> {
    TARGETS
        .iter()
        .enumerate()
        .map(|(i, &choice)| Target {
            number: i + 1,
            choice,
            sketch: parts::build(choice, REGISTER, PHRASE),
            differs: choice.iter().zip(PLAIN).filter(|(c, p)| *c != p).count(),
        })
        .collect()
}

/// Where you start: the plain sound.
pub fn starter() -> Sketch {
    parts::build(PLAIN, REGISTER, PHRASE)
}

/// How close one sound is to another. Each part is 0 (nothing alike) to 1
/// (identical).
#[derive(Debug, Clone)]
pub struct Comparison {
    /// Out of 100.
    pub score: u32,
    pub tone: f32,
    pub shape: f32,
    pub movement: f32,
    /// What to try next, biggest difference first.
    pub hints: Vec<String>,
}

impl Comparison {
    pub fn matched(&self) -> bool {
        self.score >= MATCHED
    }

    /// The score, its parts and the hints, for the terminal.
    pub fn report(&self) -> String {
        let pct = |x: f32| (x * 100.0).round() as u32;
        let mut s = format!(
            "Match: {}/100 (tone {}, shape {}, movement {})",
            self.score,
            pct(self.tone),
            pct(self.shape),
            pct(self.movement)
        );
        if self.matched() {
            s.push_str("\nMatched! Run with --reveal to see the target's patch and compare.");
        }
        for h in &self.hints {
            s.push_str("\n  · ");
            s.push_str(h);
        }
        s
    }
}

/// Compare your patch with the target's, both playing [`PHRASE`].
pub fn compare(yours: &Patch, target: &Patch) -> Comparison {
    let mut analyzer = Analyzer::new();
    let (y, t) = (analyzer.analyze(yours), analyzer.analyze(target));
    let frames = y.rms.len().max(t.rms.len());
    let at = |v: &[f32], i: usize| v.get(i).copied().unwrap_or(0.0);

    // Tone: the average spectrum's shape, then each moment's brightness.
    let (ys, ts) = (y.spectrum_shape(), t.spectrum_shape());
    let (mut diff, mut weight) = (0.0, 0.0);
    for (a, b) in ys.iter().zip(&ts) {
        // Weighted by the louder of the two, but gently (a fourth root): a
        // band 40 dB down is still easy to hear, like a bitcrusher's hiss.
        let w = a.max(*b).powf(0.25);
        diff += w * (db(*a) - db(*b)).abs().min(30.0);
        weight += w;
    }
    let spectral = 1.0 - (diff / weight.max(1e-12) / 15.0).clamp(0.0, 1.0);
    let both_loud: Vec<usize> = (0..frames).filter(|&i| at(&y.rms, i) > 0.1 && at(&t.rms, i) > 0.1).collect();
    let brightness = if both_loud.is_empty() {
        0.0
    } else {
        both_loud.iter().map(|&i| (y.centroid[i] / t.centroid[i]).log2()).sum::<f32>() / both_loud.len() as f32
    };
    let brightness_gap = if both_loud.is_empty() {
        1.0
    } else {
        both_loud.iter().map(|&i| (y.centroid[i] / t.centroid[i]).log2().abs()).sum::<f32>() / both_loud.len() as f32
    };
    let tone = 0.6 * spectral + 0.4 * (1.0 - brightness_gap.clamp(0.0, 1.0));

    // Shape: the two loudness curves, frame by frame.
    let either: Vec<usize> = (0..frames).filter(|&i| at(&y.rms, i) > 0.02 || at(&t.rms, i) > 0.02).collect();
    let gap = either.iter().map(|&i| (at(&y.rms, i) - at(&t.rms, i)).abs()).sum::<f32>() / either.len().max(1) as f32;
    let shape = 1.0 - (gap / 0.3).clamp(0.0, 1.0);

    // Movement: how much each one's pitch, and its brightness and
    // loudness, waver within notes, compared.
    let ((py, by, ly), (pt, bt, lt)) = (y.movement(), t.movement());
    let (by, bt) = (by + ly, bt + lt);
    let alike = |a: f32, b: f32, floor: f32| {
        if a.max(b) < floor {
            1.0
        } else {
            1.0 - ((a - b).abs() / a.max(b)).clamp(0.0, 1.0)
        }
    };
    let movement = alike(py, pt, PITCH_FLOOR).min(alike(by, bt, BRIGHT_FLOOR));

    let score = (100.0 * (0.45 * tone + 0.35 * shape + 0.2 * movement)).round() as u32;

    let mut hints = Vec::new();
    if score < MATCHED {
        if brightness > 0.35 {
            hints.push("Yours is brighter than the target: a lower cutoff, a softer wave, or less drive?".to_string());
        } else if brightness < -0.35 {
            hints.push("Yours is darker than the target: open the filter, or a brighter wave, or some drive?".into());
        }
        let (low_y, low_t) = (y.low_share(), t.low_share());
        // At least 5% of the power, so a pluck's click doesn't read as bass.
        if low_t > 0.05 && db(low_t) - db(low_y) > 6.0 {
            hints.push("The target has more weight below the notes: a sub oscillator (octave = -1)?".into());
        } else if low_y > 0.05 && db(low_y) - db(low_t) > 6.0 {
            hints.push("Yours has more weight below the notes than the target.".into());
        }
        let (ay, atg) = (y.attack_s(), t.attack_s());
        if atg > 2.0 * ay + 0.03 {
            hints.push("The target's notes fade in more slowly: raise [amp_env] attack_s.".into());
        } else if ay > 2.0 * atg + 0.03 {
            hints.push("The target's notes start more abruptly: lower [amp_env] attack_s.".into());
        }
        let (sy, st) = (y.held_level(), t.held_level());
        if sy - st > 0.3 {
            hints
                .push("The target's notes die away while the key is held: lower sustain, with a short decay_s.".into());
        } else if st - sy > 0.3 {
            hints.push("The target's notes hold their level while the key is held: raise sustain.".into());
        }
        let (ry, rt) = (y.release_s(), t.release_s());
        if rt - ry > 0.2 {
            hints.push("The target rings on longer after each note ends: raise release_s.".into());
        } else if ry - rt > 0.2 {
            hints.push("The target stops sooner after each note ends: lower release_s.".into());
        }
        if pt > 1.8 * py && pt > PITCH_FLOOR {
            hints.push("The target's pitch wavers and yours doesn't: vibrato, an LFO on pitch (to_pitch).".into());
        } else if py > 1.8 * pt && py > PITCH_FLOOR {
            hints.push("Your pitch wavers more than the target's.".into());
        }
        if bt > 1.8 * by && bt > BRIGHT_FLOOR {
            hints.push(
                "The target pulses or churns within each note and yours is steady. A regular pulse is an LFO \
                 on the cutoff (to_cutoff); an uneven churning is a detuned second oscillator."
                    .into(),
            );
        } else if by > 1.8 * bt && by > BRIGHT_FLOOR {
            hints.push("Yours pulses or churns within each note more than the target does.".into());
        }
        if hints.is_empty() {
            hints.push("Close on the big things. Compare the character: waveform, resonance, drive, layers.".into());
        }
    }
    Comparison { score, tone, shape, movement, hints }
}

fn db(power: f32) -> f32 {
    10.0 * power.max(1e-12).log10()
}

/// One sound, measured frame by frame.
struct Analysis {
    /// Loudness per frame, scaled so the loudest frame is 1.
    rms: Vec<f32>,
    /// Spectral centroid (the spectrum's "center of mass") per frame, Hz.
    centroid: Vec<f32>,
    /// Power per third-octave band per frame.
    bands: Vec<Vec<f32>>,
    /// The fundamental's frequency per frame, in Hz, or 0 between notes.
    pitch: Vec<f32>,
    /// Whether each frame is well inside a held note, away from the note
    /// changes, where wavering means movement rather than a new note.
    steady: Vec<bool>,
    /// When the last key came up, in frames.
    last_off: usize,
    /// The phrase's lowest note, Hz.
    lowest_hz: f32,
}

struct Analyzer {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
}

impl Analyzer {
    fn new() -> Self {
        let window =
            (0..FFT_SIZE).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT_SIZE as f32).cos()).collect();
        Self { fft: FftPlanner::new().plan_fft_forward(FFT_SIZE), window }
    }

    fn analyze(&mut self, patch: &Patch) -> Analysis {
        let mut samples = render_phrase(patch, PHRASE, REGISTER);
        match_level(&mut samples);
        let legato = patch.voice_mode == VoiceMode::Mono;
        let last_off_s = PHRASE.events(REGISTER, legato).last().map_or(0.0, |e| e.time_s);

        let bin_hz = RATE / FFT_SIZE as f32;
        let edges: Vec<(usize, usize)> = BANDS
            .map(|k| {
                let center = 1000.0 * 2f32.powf(k as f32 / 3.0);
                let bin = |hz: f32| ((hz / bin_hz).round() as usize).clamp(1, FFT_SIZE / 2);
                (bin(center * 2f32.powf(-1.0 / 6.0)), bin(center * 2f32.powf(1.0 / 6.0)).max(bin(center) + 1))
            })
            .collect();
        let notes = PHRASE.freqs(REGISTER);
        let step = PHRASE.step_s();
        let (mut rms, mut centroid, mut bands) = (Vec::new(), Vec::new(), Vec::new());
        let (mut pitch, mut note_of) = (Vec::new(), Vec::new());
        let mut buf = vec![Complex::new(0.0, 0.0); FFT_SIZE];
        let mut start = 0;
        while start < samples.len() {
            let frame = &samples[start..(start + FFT_SIZE).min(samples.len())];
            rms.push((frame.iter().map(|x| x * x).sum::<f32>() / FFT_SIZE as f32).sqrt());
            // Remove any offset from zero (DC) first: it's silent, but the
            // window would smear it into the bottom bands and read as bass.
            let mean = frame.iter().sum::<f32>() / frame.len() as f32;
            for (i, b) in buf.iter_mut().enumerate() {
                *b = Complex::new(frame.get(i).map_or(0.0, |x| x - mean) * self.window[i], 0.0);
            }
            self.fft.process(&mut buf);
            let power: Vec<f32> = buf[..FFT_SIZE / 2].iter().map(|c| c.norm_sqr()).collect();
            let (num, den) =
                power.iter().enumerate().fold((0.0, 0.0), |(n, d), (k, &p)| (n + k as f32 * bin_hz * p, d + p));
            centroid.push(if den > 0.0 { (num / den).max(20.0) } else { 20.0 });
            bands.push(edges.iter().map(|&(lo, hi)| power[lo..hi].iter().sum::<f32>()).collect());

            // Pitch: the strongest bin near the note being played, refined
            // between bins by fitting a parabola through it and its two
            // neighbors (in log magnitude, which suits the Hann window).
            let center_s = (start + FFT_SIZE / 2) as f32 / RATE;
            // Which note's key is down, if any.
            let held_s = if legato { step } else { step * 0.85 };
            let note = Some((center_s / step) as usize).filter(|&k| k < notes.len() && center_s % step < held_s);
            note_of.push(note);
            let hz = note.map(|k| notes[k]);
            pitch.push(hz.map_or(0.0, |hz| {
                let lo = ((hz * 0.94 / bin_hz) as usize).max(1);
                let hi = ((hz * 1.06 / bin_hz).ceil() as usize).min(FFT_SIZE / 2 - 2);
                let m = (lo..=hi).max_by(|&a, &b| power[a].total_cmp(&power[b])).unwrap_or(lo);
                let [a, b, c] = [power[m - 1], power[m], power[m + 1]].map(|p| 0.5 * p.max(1e-20).ln());
                let curve = a - 2.0 * b + c;
                let delta = if curve < 0.0 { (0.5 * (a - c) / curve).clamp(-0.5, 0.5) } else { 0.0 };
                (m as f32 + delta) * bin_hz
            }));
            start += HOP;
        }
        let peak = rms.iter().fold(0.0f32, |m, &x| m.max(x));
        if peak > 0.0 {
            rms.iter_mut().for_each(|x| *x /= peak);
        }
        let last_off = (last_off_s * RATE / HOP as f32) as usize;
        // Steady: the frame and its whole smoothing window (see `movement`)
        // sit inside one held note, at least 50 ms after it starts.
        let settle = (0.05 * RATE / HOP as f32) as usize;
        let steady = (0..note_of.len())
            .map(|i| {
                let window = i.checked_sub(SMOOTH + settle).and_then(|lo| note_of.get(lo..=i + SMOOTH));
                note_of[i].is_some() && window.is_some_and(|w| w.iter().all(|&n| n == note_of[i]))
            })
            .collect();
        Analysis { rms, centroid, bands, pitch, steady, last_off, lowest_hz: PHRASE.lowest_hz(REGISTER) }
    }
}

impl Analysis {
    /// The average spectrum over the loud frames, as each band's share of
    /// the total power.
    fn spectrum_shape(&self) -> Vec<f32> {
        let n = self.bands.first().map_or(0, Vec::len);
        let mut avg = vec![0.0; n];
        for (frame, &r) in self.bands.iter().zip(&self.rms) {
            if r > 0.1 {
                avg.iter_mut().zip(frame).for_each(|(a, p)| *a += p);
            }
        }
        let total: f32 = avg.iter().sum::<f32>().max(1e-12);
        avg.iter().map(|a| a / total).collect()
    }

    /// The share of power below the phrase's lowest note: sub weight.
    fn low_share(&self) -> f32 {
        let shape = self.spectrum_shape();
        BANDS
            .zip(&shape)
            .filter(|(k, _)| 1000.0 * 2f32.powf(*k as f32 / 3.0) < self.lowest_hz * 0.75)
            .map(|(_, s)| s)
            .sum()
    }

    /// Frames per note in the scoring phrase.
    fn note_frames(&self) -> usize {
        (PHRASE.step_s() * RATE / HOP as f32) as usize
    }

    /// How long the first note takes to reach 70% of its peak.
    fn attack_s(&self) -> f32 {
        let note = &self.rms[..self.note_frames().min(self.rms.len())];
        let peak = note.iter().fold(0.0f32, |m, &x| m.max(x));
        let i = note.iter().position(|&x| x >= 0.7 * peak).unwrap_or(0);
        i as f32 * HOP as f32 / RATE
    }

    /// The first note's level late in its hold, relative to its peak: 1 for
    /// an organ, near 0 for a pluck.
    fn held_level(&self) -> f32 {
        let n = self.note_frames();
        let note = &self.rms[..n.min(self.rms.len())];
        let peak = note.iter().fold(0.0f32, |m, &x| m.max(x));
        let late = (n as f32 * 0.75) as usize;
        if peak > 0.0 {
            self.rms.get(late).copied().unwrap_or(0.0) / peak
        } else {
            0.0
        }
    }

    /// How long the sound rings after the last key comes up, to 5% level.
    fn release_s(&self) -> f32 {
        let tail = self.rms.get(self.last_off..).unwrap_or(&[]);
        let i = tail.iter().position(|&x| x < 0.05).unwrap_or(tail.len());
        i as f32 * HOP as f32 / RATE
    }

    /// How much the sound wavers within notes, as (pitch, brightness,
    /// loudness): how far each strays from its own ~150 ms running average
    /// over the steady, audible frames. Pitch and brightness are in octaves,
    /// loudness in doublings.
    fn movement(&self) -> (f32, f32, f32) {
        let smooth = |v: &[f32], i: usize| {
            let (lo, hi) = (i.saturating_sub(SMOOTH), (i + SMOOTH + 1).min(v.len()));
            v[lo..hi].iter().sum::<f32>() / (hi - lo) as f32
        };
        let octaves = |v: &[f32]| v.iter().map(|x| x.max(1.0).log2()).collect::<Vec<f32>>();
        let (pitch, bright) = (octaves(&self.pitch), octaves(&self.centroid));
        // Loudness in doublings (6 dB steps), where a decaying note falls in a
        // nearly straight line that its running average follows closely.
        let level: Vec<f32> = self.rms.iter().map(|x| x.max(1e-6).log2()).collect();
        // Steady frames whose whole window is clearly audible: near silence,
        // brightness and loudness are meaningless.
        let audible = |i: usize| {
            self.rms[i.saturating_sub(SMOOTH)..(i + SMOOTH + 1).min(self.rms.len())].iter().all(|&x| x > 0.1)
        };
        let frames: Vec<usize> = (0..self.rms.len()).filter(|&i| self.steady[i] && audible(i)).collect();
        if frames.is_empty() {
            return (0.0, 0.0, 0.0);
        }
        let wander = |f: &dyn Fn(usize) -> f32| frames.iter().map(|&i| f(i)).sum::<f32>() / frames.len() as f32;
        (
            wander(&|i| (pitch[i] - smooth(&pitch, i)).abs()),
            wander(&|i| (bright[i] - smooth(&bright, i)).abs()),
            wander(&|i| (level[i] - smooth(&level, i)).abs()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sound_matches_itself_perfectly() {
        let t = &targets()[4];
        let c = compare(&t.sketch.patch(), &t.sketch.patch());
        assert_eq!(c.score, 100, "{c:?}");
        assert!(c.hints.is_empty());
    }

    #[test]
    fn targets_are_fixed_and_get_harder() {
        let t = targets();
        assert_eq!(t.len(), 10);
        assert_eq!((t[0].differs, t[9].differs), (1, 6));
        assert!(t.windows(2).all(|w| w[0].differs <= w[1].differs));
    }

    #[test]
    fn one_wrong_section_never_counts_as_matched() {
        // Spot-check the search's promise on the first target (checking all
        // ten takes a while): every other movement choice falls short.
        let t = &targets()[0];
        for o in [0, 1] {
            let mut choice = t.choice;
            choice[4] = o;
            let c = compare(&parts::build(choice, REGISTER, PHRASE).patch(), &t.sketch.patch());
            assert!(!c.matched(), "movement option {o}: {}", c.report());
        }
    }

    #[test]
    fn the_starter_is_far_from_a_hard_target() {
        let t = targets().pop().unwrap();
        let c = compare(&starter().patch(), &t.sketch.patch());
        assert!(c.score < 75, "{}", c.report());
    }

    #[test]
    fn hints_point_the_right_way() {
        let plain = starter();
        let with = |f: fn(&mut Sketch)| {
            let mut s = plain.clone();
            f(&mut s);
            s
        };
        let cases: [(Sketch, &str); 6] = [
            (with(|s| (s.cutoff_hz, s.resonance) = (380.0, 0.0)), "brighter than the target"),
            (with(|s| s.sub = 0.7), "more weight below"),
            (with(|s| s.attack_s = 0.45), "fade in more slowly"),
            (with(|s| (s.decay_s, s.sustain) = (0.3, 0.0)), "die away"),
            (
                with(|s| {
                    s.lfo = Some(crate::quiz::LfoSketch {
                        to: crate::quiz::LfoTo::Cutoff,
                        shape: crate::lfo::LfoShape::Sine,
                        rate_hz: 3.0,
                        depth: 1500.0,
                    });
                    s.cutoff_hz = 2000.0;
                }),
                "pulses or churns",
            ),
            (
                with(|s| {
                    s.lfo = Some(crate::quiz::LfoSketch {
                        to: crate::quiz::LfoTo::Pitch,
                        shape: crate::lfo::LfoShape::Sine,
                        rate_hz: 5.5,
                        depth: 0.02,
                    })
                }),
                "pitch wavers",
            ),
        ];
        for (target, expected) in cases {
            let c = compare(&plain.patch(), &target.patch());
            assert!(c.hints.iter().any(|h| h.contains(expected)), "expected {expected:?} in:\n{}", c.report());
        }
    }

    #[test]
    fn getting_closer_scores_higher() {
        // The target: dark and plucky. One part right beats neither.
        let plain = starter();
        let target = Sketch { cutoff_hz: 380.0, resonance: 0.0, decay_s: 0.3, sustain: 0.0, ..plain.clone() };
        let half = Sketch { cutoff_hz: 380.0, resonance: 0.0, ..plain.clone() };
        let (far, near) = (compare(&plain.patch(), &target.patch()), compare(&half.patch(), &target.patch()));
        assert!(near.score > far.score + 10, "plain {} vs half-right {}", far.score, near.score);
    }
}
