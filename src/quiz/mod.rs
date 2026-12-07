//! # Ear training: hearing a sound and naming what's in it
//!
//! The glossary goes from words to sounds. These games go the other way,
//! from sounds to words and settings, which is the skill for copying a sound
//! you hear in a song: listen, name what's there, then turn the knobs that
//! make it.
//!
//! Every sound in a game is made from a [`Sketch`]: a short description of
//! a patch (which waveform, how dark, how plucky, ...). A sketch writes
//! itself out as patch-file TOML, and the sound is built by parsing that
//! TOML, exactly as `synth play` would. So the game always knows the answer,
//! and the TOML it shows you afterwards is exactly what made the sound:
//! paste it into a patch file and play it.
//!
//! The four games, easiest first:
//!
//! - [`ab`]: what changed between two sounds?
//! - [`name`]: which word fits this sound?
//! - [`parts`]: take a sound apart, section by section.
//! - [`score`]: match a hidden target by editing a patch file, scored by
//!   comparing the two sounds.

pub mod ab;
pub mod name;
pub mod parts;
pub mod score;

use std::collections::HashMap;
use std::fmt::Write as _;

use crate::engine::{Engine, PreparedPatch};
use crate::event::{key_from_name, NoteEvent};
use crate::lfo::LfoShape;
use crate::patch::{DriveShape, Patch, VoiceMode, WaveKind};
use crate::render::{render_events, TimedEvent};

/// Every game sound is rendered at this rate.
pub const RATE: f32 = 48_000.0;
/// Sounds are scaled to this RMS level, so you compare character rather
/// than volume (louder almost always sounds "better")...
const TARGET_RMS: f32 = 0.1;
/// ... unless that would push a peak past this.
const MAX_PEAK: f32 = 0.95;
/// The longest a release may ring after the phrase ends.
const MAX_TAIL_S: f32 = 1.0;

/// A small, seedable random number generator (SplitMix64), so the same
/// seed always builds the same rounds.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in 0..1.
    pub fn f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f32()
    }

    /// Uniform in octaves rather than Hz, the way we hear frequencies:
    /// 200–400 Hz is as likely as 2000–4000 Hz.
    pub fn log_range(&mut self, lo: f32, hi: f32) -> f32 {
        lo * (hi / lo).powf(self.f32())
    }

    pub fn index(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }

    pub fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.index(items.len())]
    }

    pub fn chance(&mut self, p: f32) -> bool {
        self.f32() < p
    }

    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.index(i + 1));
        }
    }
}

/// Which octave a phrase plays in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Register {
    /// Around A2 (110 Hz): bass.
    Low,
    /// Around A3 (220 Hz): the middle of the keyboard.
    Mid,
}

/// The notes a sound plays. Every round uses one of these few phrases, so
/// you're comparing sounds, not melodies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phrase {
    /// Four half-second notes.
    Short,
    /// Three one-second notes: room for slow attacks and movement.
    Long,
}

impl Phrase {
    /// The phrase's note names and the seconds from each note to the next.
    fn notes(self, register: Register) -> (&'static [&'static str], f32) {
        match (self, register) {
            (Phrase::Short, Register::Mid) => (&["A3", "C4", "E4", "D4"], 0.5),
            (Phrase::Short, Register::Low) => (&["A2", "A2", "C3", "G2"], 0.5),
            (Phrase::Long, Register::Mid) => (&["A3", "C4", "E4"], 1.0),
            (Phrase::Long, Register::Low) => (&["A2", "C3", "G2"], 1.0),
        }
    }

    /// The phrase as note events. Detached notes are held for 85% of their
    /// length; `legato` notes overlap (the next key goes down just before
    /// the last comes up), which is what makes a mono patch glide.
    pub fn events(self, register: Register, legato: bool) -> Vec<TimedEvent> {
        let (names, step) = self.notes(register);
        let keys: Vec<u8> = names.iter().map(|n| key_from_name(n).expect("phrase note names are valid")).collect();
        let start = |i: usize| i as f32 * step;
        let held = if legato { step } else { step * 0.85 };
        let ons = keys.iter().enumerate().map(|(i, &key)| (start(i), NoteEvent::On { key, velocity: 1.0 }));
        let offs = keys.iter().enumerate().map(|(i, &key)| (start(i) + held, NoteEvent::Off { key }));
        let mut events: Vec<TimedEvent> = ons.chain(offs).map(|(time_s, event)| TimedEvent { time_s, event }).collect();
        // A stable sort by time keeps every On ahead of an Off at the same
        // moment, so the next key goes down before the last comes up.
        events.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
        events
    }

    /// Seconds from one note to the next.
    pub fn step_s(self) -> f32 {
        self.notes(Register::Mid).1
    }

    /// When the last key comes up.
    pub fn end_s(self, register: Register) -> f32 {
        let (names, step) = self.notes(register);
        names.len() as f32 * step
    }

    /// Each note's frequency, in Hz.
    pub fn freqs(self, register: Register) -> Vec<f32> {
        let (names, _) = self.notes(register);
        names.iter().map(|n| crate::event::key_to_freq(key_from_name(n).unwrap())).collect()
    }

    /// The lowest note's frequency, in Hz.
    pub fn lowest_hz(self, register: Register) -> f32 {
        self.freqs(register).into_iter().fold(f32::MAX, f32::min)
    }
}

/// Where the LFO goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LfoTo {
    Pitch,
    Cutoff,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LfoSketch {
    pub to: LfoTo,
    pub shape: LfoShape,
    pub rate_hz: f32,
    /// Octaves for pitch, Hz for cutoff.
    pub depth: f32,
}

/// A short description of a patch, plus the phrase it plays. See the module
/// docs: the sound is always built from [`Sketch::toml`].
#[derive(Debug, Clone, PartialEq)]
pub struct Sketch {
    pub register: Register,
    pub phrase: Phrase,
    pub wave: WaveKind,
    /// A second oscillator, the same wave this many cents sharp (0 for an
    /// exact copy), or none.
    pub detune: Option<f32>,
    /// A sine an octave below, at this level (0 for none).
    pub sub: f32,
    pub noise: f32,
    /// Mono with this glide time in seconds; `None` is poly.
    pub glide_s: Option<f32>,
    pub cutoff_hz: f32,
    pub resonance: f32,
    /// How far the filter envelope pushes the cutoff up at each note's start.
    pub env_amount_hz: f32,
    pub filter_decay_s: f32,
    pub attack_s: f32,
    pub decay_s: f32,
    pub sustain: f32,
    pub release_s: f32,
    pub lfo: Option<LfoSketch>,
    pub drive: DriveShape,
    pub drive_amount: f32,
    pub bits: u32,
    pub downsample_hz: f32,
}

impl Default for Sketch {
    /// One saw, filter fairly open, held notes: the plainest sound.
    fn default() -> Self {
        Self {
            register: Register::Mid,
            phrase: Phrase::Short,
            wave: WaveKind::Saw,
            detune: None,
            sub: 0.0,
            noise: 0.0,
            glide_s: None,
            cutoff_hz: 2000.0,
            resonance: 0.1,
            env_amount_hz: 0.0,
            filter_decay_s: 0.3,
            attack_s: 0.005,
            decay_s: 0.2,
            sustain: 0.8,
            release_s: 0.15,
            lfo: None,
            drive: DriveShape::Off,
            drive_amount: 1.0,
            bits: 0,
            downsample_hz: 0.0,
        }
    }
}

impl Sketch {
    /// The sketch as a patch file. Only what's switched on is written, and
    /// the layout never changes otherwise, so two sketches can be compared
    /// line by line (see [`toml_diff`]).
    pub fn toml(&self) -> String {
        let mut t = String::new();
        if let Some(g) = self.glide_s {
            writeln!(t, "voice_mode = \"mono\"\nglide_s = {}", num(g)).unwrap();
        }
        if self.noise > 0.0 {
            writeln!(t, "noise_level = {}", num(self.noise)).unwrap();
        }
        t.push_str("master_gain = 0.5\n");

        let wave = wave_name(self.wave);
        write!(t, "\n[[oscs]]\nwave = \"{wave}\"\n").unwrap();
        if let Some(cents) = self.detune {
            write!(t, "\n[[oscs]]\nwave = \"{wave}\"\ndetune_cents = {}\n", num(cents)).unwrap();
        }
        if self.sub > 0.0 {
            write!(t, "\n[[oscs]]\nwave = \"sine\"\noctave = -1\nlevel = {}\n", num(self.sub)).unwrap();
        }

        write!(t, "\n[filter]\ncutoff_hz = {}\nresonance = {}\n", num(self.cutoff_hz), num(self.resonance)).unwrap();
        if self.env_amount_hz != 0.0 {
            writeln!(t, "env_amount_hz = {}", num(self.env_amount_hz)).unwrap();
            write!(
                t,
                "\n[filter_env]\nattack_s = 0.002\ndecay_s = {}\nsustain = 0\nrelease_s = 0.2\n",
                num(self.filter_decay_s)
            )
            .unwrap();
        }
        write!(
            t,
            "\n[amp_env]\nattack_s = {}\ndecay_s = {}\nsustain = {}\nrelease_s = {}\n",
            num(self.attack_s),
            num(self.decay_s),
            num(self.sustain),
            num(self.release_s)
        )
        .unwrap();

        if let Some(l) = &self.lfo {
            write!(t, "\n[lfo]\nshape = \"{}\"\nrate_hz = {}\n", lfo_shape_name(l.shape), num(l.rate_hz)).unwrap();
            let (key, depth) = match l.to {
                LfoTo::Pitch => ("to_pitch", l.depth),
                LfoTo::Cutoff => ("to_cutoff", l.depth),
            };
            write!(t, "\n[modulation]\nsource = \"lfo\"\n{key} = {}\n", num(depth)).unwrap();
        }

        if self.drive != DriveShape::Off || self.bits > 0 || self.downsample_hz > 0.0 {
            t.push_str("\n[drive]\n");
            if self.drive != DriveShape::Off {
                write!(t, "shape = \"{}\"\namount = {}\n", drive_name(self.drive), num(self.drive_amount)).unwrap();
            }
            if self.bits > 0 {
                writeln!(t, "bits = {}", self.bits).unwrap();
            }
            if self.downsample_hz > 0.0 {
                writeln!(t, "downsample_hz = {}", num(self.downsample_hz)).unwrap();
            }
        }
        t
    }

    /// The patch, built by parsing [`Sketch::toml`].
    pub fn patch(&self) -> Patch {
        Patch::from_toml(&self.toml()).expect("a sketch always writes valid TOML").clamped()
    }

    /// Play the sketch's phrase through its patch, level-matched.
    pub fn render(&self) -> Vec<f32> {
        let mut out = render_phrase(&self.patch(), self.phrase, self.register);
        match_level(&mut out);
        out
    }
}

/// Play a phrase through a patch at [`RATE`]: legato if the patch is mono,
/// so its glide is heard. Not level-matched.
pub fn render_phrase(patch: &Patch, phrase: Phrase, register: Register) -> Vec<f32> {
    let mut engine = Engine::new(PreparedPatch::new(patch), RATE);
    engine.set_tempo(120.0);
    let events = phrase.events(register, patch.voice_mode == VoiceMode::Mono);
    render_events(&mut engine, &events, MAX_TAIL_S)
}

/// Scale to [`TARGET_RMS`], capped by [`MAX_PEAK`]. RMS is measured around
/// the average, since an offset from zero (DC) is silent.
pub fn match_level(samples: &mut [f32]) {
    if samples.is_empty() {
        return;
    }
    let n = samples.len() as f32;
    let mean = samples.iter().sum::<f32>() / n;
    let rms = (samples.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / n).sqrt();
    let peak = samples.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    if rms > 0.0 && peak > 0.0 {
        let gain = (TARGET_RMS / rms).min(MAX_PEAK / peak);
        samples.iter_mut().for_each(|x| *x *= gain);
    }
}

/// What differs between two patch files, one line per setting:
/// `[filter] cutoff_hz: 800 → 3200`, `+ [lfo] rate_hz = 4` for a setting
/// only `b` has, `− ...` for one only `a` has. Repeated `[[oscs]]` tables
/// are numbered (`[oscs 2]`).
pub fn toml_diff(a: &str, b: &str) -> Vec<String> {
    let (a, b) = (settings(a), settings(b));
    let mut out = Vec::new();
    for (key, vb) in &b {
        match a.iter().find(|(k, _)| k == key) {
            Some((_, va)) if va != vb => out.push(format!("{key}: {va} → {vb}")),
            Some(_) => {}
            None => out.push(format!("+ {key} = {vb}")),
        }
    }
    for (key, va) in &a {
        if !b.iter().any(|(k, _)| k == key) {
            out.push(format!("− {key} = {va}"));
        }
    }
    out
}

/// A patch file's settings in order, as (`"[table] key"`, value).
fn settings(toml: &str) -> Vec<(String, String)> {
    let mut table = String::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();
    for line in toml.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if let Some(name) = line.strip_prefix("[[").and_then(|l| l.strip_suffix("]]")) {
            let n = counts.entry(name.to_string()).or_insert(0);
            *n += 1;
            table = format!("[{name} {n}] ");
        } else if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            table = format!("[{name}] ");
        } else if let Some((key, value)) = line.split_once('=') {
            out.push((format!("{table}{}", key.trim()), value.trim().to_string()));
        }
    }
    out
}

/// A number the way a person would write it in a patch file: whole Hz for
/// big values, up to three decimals for small ones.
fn num(x: f32) -> String {
    if x.abs() >= 100.0 {
        format!("{x:.0}")
    } else {
        let s = format!("{x:.3}");
        let s = s.trim_end_matches('0').trim_end_matches('.');
        if s.is_empty() || s == "-" {
            "0".into()
        } else {
            s.into()
        }
    }
}

fn wave_name(w: WaveKind) -> &'static str {
    match w {
        WaveKind::Sine => "sine",
        WaveKind::Triangle => "triangle",
        WaveKind::Saw => "saw",
        WaveKind::Square => "square",
    }
}

fn lfo_shape_name(s: LfoShape) -> &'static str {
    match s {
        LfoShape::Sine => "sine",
        LfoShape::Triangle => "triangle",
        LfoShape::Saw => "saw",
        LfoShape::Square => "square",
        LfoShape::SampleHold => "sample_hold",
    }
}

pub(crate) fn drive_name(d: DriveShape) -> &'static str {
    match d {
        DriveShape::Off => "off",
        DriveShape::Soft => "soft",
        DriveShape::Hard => "hard",
        DriveShape::Fold => "fold",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_seed_gives_the_same_numbers() {
        let (mut a, mut b) = (Rng::new(7), Rng::new(7));
        assert!((0..100).all(|_| a.next_u64() == b.next_u64()));
        let mut r = Rng::new(1);
        assert!((0..1000).map(|_| r.f32()).all(|x| (0.0..1.0).contains(&x)));
    }

    #[test]
    fn a_full_sketch_writes_a_patch_with_everything_switched_on() {
        let s = Sketch {
            detune: Some(12.0),
            sub: 0.5,
            noise: 0.2,
            glide_s: Some(0.1),
            env_amount_hz: 2000.0,
            lfo: Some(LfoSketch { to: LfoTo::Cutoff, shape: LfoShape::SampleHold, rate_hz: 6.0, depth: 900.0 }),
            drive: DriveShape::Fold,
            drive_amount: 3.0,
            bits: 5,
            downsample_hz: 4000.0,
            ..Sketch::default()
        };
        let p = s.patch();
        assert_eq!(p.voice_mode, VoiceMode::Mono);
        assert_eq!(p.oscs.len(), 3);
        assert_eq!(p.oscs[1].detune_cents, 12.0);
        assert_eq!((p.oscs[2].octave, p.oscs[2].level), (-1, 0.5));
        assert_eq!(p.filter.env_amount_hz, 2000.0);
        assert_eq!(p.lfo.shape, LfoShape::SampleHold);
        assert_eq!(p.modulation.to_cutoff, 900.0);
        assert_eq!((p.drive.shape, p.drive.bits, p.drive.downsample_hz), (DriveShape::Fold, 5, 4000.0));
    }

    #[test]
    fn renders_are_level_matched_and_finite() {
        let quiet = Sketch { cutoff_hz: 200.0, ..Sketch::default() }.render();
        let loud = Sketch { drive: DriveShape::Hard, drive_amount: 10.0, ..Sketch::default() }.render();
        let rms = |s: &[f32]| (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt();
        assert!((rms(&quiet) - rms(&loud)).abs() < 0.01, "{} vs {}", rms(&quiet), rms(&loud));
        assert!(loud.iter().all(|x| x.is_finite() && x.abs() <= MAX_PEAK + 1e-6));
    }

    #[test]
    fn legato_phrases_overlap_their_notes() {
        let events = Phrase::Short.events(Register::Mid, true);
        // At 0.5 s: the second note goes down before the first comes up.
        let at_half: Vec<_> = events.iter().filter(|e| e.time_s == 0.5).map(|e| e.event).collect();
        assert!(matches!(at_half[..], [NoteEvent::On { .. }, NoteEvent::Off { .. }]), "{at_half:?}");
    }

    #[test]
    fn diff_names_each_changed_setting() {
        let a = Sketch::default();
        let b = Sketch { cutoff_hz: 800.0, sub: 0.4, ..a.clone() };
        let diff = toml_diff(&a.toml(), &b.toml());
        assert!(diff.contains(&"[filter] cutoff_hz: 2000 → 800".to_string()), "{diff:?}");
        assert!(diff.contains(&"+ [oscs 2] octave = -1".to_string()), "{diff:?}");
        assert!(toml_diff(&a.toml(), &a.toml()).is_empty());
    }

    #[test]
    fn numbers_read_like_a_person_wrote_them() {
        assert_eq!(num(2000.4), "2000");
        assert_eq!(num(0.25), "0.25");
        assert_eq!(num(0.0), "0");
        assert_eq!(num(-1.0), "-1");
        assert_eq!(num(12.0), "12");
    }
}
