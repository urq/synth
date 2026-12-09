//! # Patches: a Minimoog-shaped voice, configured by a file
//!
//! A **patch** is a complete set of settings for a synth: on a modular, the
//! literal patch cables plus every knob; on a Minimoog, the positions of
//! every knob and switch on its front panel. This module describes one
//! voice laid out like the Minimoog Model D's panel, read from a TOML file,
//! and builds it from the parts of the previous steps.
//!
//! The panel, left to right, as the sound flows, and the fields it maps to:
//!
//! | Minimoog section | here                                   | built from          |
//! |------------------|----------------------------------------|---------------------|
//! | Controllers      | `glide_s`, `voice_mode` (used from the engine step) | –      |
//! | Oscillator bank  | `[[oscs]]` ×3: `wave`, `octave`, `detune_cents`, `pulse_width`, `low_freq_mode` | [`osc`] |
//! | Mixer            | each osc's `level`, `noise_level`      | sums                |
//! | Filter           | `[filter]`: `cutoff_hz`, `resonance` ("emphasis"), `env_amount_hz` ("amount of contour"), `key_tracking` ("keyboard control"), and `mode` (`lowpass`, `highpass` or `bandpass`; the Minimoog only had low-pass) | [`ladder`] |
//! | Filter contour   | `[filter_env]`                          | [`adsr`]            |
//! | Loudness contour | `[amp_env]`                             | [`adsr`]            |
//! | Modulation       | `[modulation]`: `source` (LFO, osc 3, or noise) into `to_pitch` and/or `to_cutoff`; `[lfo]` | [`lfo`] |
//! | *(not on a Minimoog)* | `[drive]`: `shape` (off, soft, hard, fold), `amount`, `bits`, `downsample_hz`, between filter and amplifier | [`crate::distort`] |
//! | Output           | `master_gain`                           | soft clip           |
//!
//! A few Minimoog ideas worth knowing:
//!
//! - **Oscillator 3 as an LFO.** The Minimoog has no separate LFO: you flip
//!   oscillator 3 into its low range, take it off the keyboard, and use it
//!   as the modulation source. `low_freq_mode = true` does that here: the
//!   oscillator ignores the keys and runs at `2^octave` Hz (octave 2 is
//!   4 Hz), detuned by `detune_cents`. Set its `level` to 0 so you don't
//!   hear it, and set `[modulation] source = "osc3"`.
//! - **Keyboard tracking.** With `key_tracking = 1` the cutoff follows the
//!   note exactly (play an octave higher, the cutoff doubles), so every note
//!   has the same brightness. At 0 the cutoff stays put, so high notes come
//!   out darker than low ones. Tracking is relative to middle C.
//! - **The filter envelope adds Hz.** Cutoff during a note is
//!   `cutoff_hz × tracking + env_amount_hz × filter_env + modulation`.
//!
//! Every field has a default, so a patch file only needs what it changes,
//! and a misspelled field is an error rather than silently ignored.
//!
//! [`osc`]: crate::osc::osc
//! [`ladder`]: crate::filter::ladder
//! [`adsr`]: crate::env::adsr
//! [`lfo`]: crate::lfo::lfo

use serde::{Deserialize, Serialize};

use crate::engine::Voice;
use crate::env::{adsr, Adsr};
use crate::filter::{ladder_mode, FilterMode, Ladder};
use crate::lfo::{lfo, Lfo, LfoShape, Rate};
use crate::noise::{white_noise, WhiteNoise};
use crate::osc::{osc, transpose, Osc, Waveform};
use crate::signal::{note, Ctx, Knob, Signal, SignalExt};
use crate::tempo::Division;

/// Middle C: the pivot for keyboard tracking.
const MIDDLE_C_HZ: f32 = 261.63;

/// A whole patch. See the module docs for what each part does.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Patch {
    pub voice_mode: VoiceMode,
    /// Portamento time in seconds (mono mode).
    pub glide_s: f32,
    /// Up to three oscillators; extras are ignored.
    pub oscs: Vec<OscParams>,
    pub noise_level: f32,
    pub filter: FilterParams,
    pub filter_env: EnvParams,
    pub amp_env: EnvParams,
    pub lfo: LfoParams,
    pub modulation: ModParams,
    pub drive: DriveParams,
    /// How much playing harder opens the filter envelope, 0 to 1.
    pub velocity_to_filter: f32,
    /// Output level before the soft clipper.
    pub master_gain: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceMode {
    /// Up to 8 notes at once.
    Poly,
    /// One note at a time, Minimoog style, with legato and glide.
    Mono,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WaveKind {
    Sine,
    Triangle,
    Saw,
    /// A pulse; `pulse_width` sets its width (0.5 is a square).
    Square,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct OscParams {
    pub wave: WaveKind,
    /// Octaves above (+) or below (−) the played note.
    pub octave: i32,
    /// Fine tuning in cents (hundredths of a semitone).
    pub detune_cents: f32,
    pub pulse_width: f32,
    /// Mixer level, 0 to 1.
    pub level: f32,
    /// Ignore the keyboard and run at 2^octave Hz, as a modulation source.
    pub low_freq_mode: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct FilterParams {
    /// Low-pass (the Minimoog's only mode), high-pass or band-pass.
    pub mode: FilterMode,
    pub cutoff_hz: f32,
    /// 0 to 1 (1 = the edge of self-oscillation).
    pub resonance: f32,
    /// Hz added to the cutoff at the filter envelope's peak (can be negative).
    pub env_amount_hz: f32,
    /// 0 = cutoff fixed, 1 = cutoff follows the note exactly.
    pub key_tracking: f32,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct EnvParams {
    pub attack_s: f32,
    pub decay_s: f32,
    pub sustain: f32,
    pub release_s: f32,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct LfoParams {
    pub shape: LfoShape,
    pub rate_hz: f32,
    /// A note length such as "1/8" or "1/16t": cycle once per note at the
    /// current tempo, instead of at `rate_hz`.
    pub sync: Option<Division>,
    /// Restart the cycle at every new note.
    pub retrigger: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModSource {
    Lfo,
    /// Oscillator 3's output (usually with `low_freq_mode` on).
    Osc3,
    Noise,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModParams {
    pub source: ModSource,
    /// Pitch depth in octaves (0.02 is a gentle vibrato).
    pub to_pitch: f32,
    /// Cutoff depth in Hz.
    pub to_cutoff: f32,
}

impl Default for Patch {
    /// A single saw through an open-ish filter, organ-like envelopes.
    fn default() -> Self {
        Self {
            voice_mode: VoiceMode::Poly,
            glide_s: 0.0,
            oscs: vec![
                OscParams::default(),
                OscParams { detune_cents: 7.0, level: 0.0, ..OscParams::default() },
                OscParams { octave: -1, level: 0.0, ..OscParams::default() },
            ],
            noise_level: 0.0,
            filter: FilterParams::default(),
            filter_env: EnvParams { attack_s: 0.005, decay_s: 0.3, sustain: 0.0, release_s: 0.2 },
            amp_env: EnvParams::default(),
            lfo: LfoParams::default(),
            modulation: ModParams::default(),
            drive: DriveParams::default(),
            velocity_to_filter: 0.0,
            master_gain: 0.8,
        }
    }
}

/// Distortion after the filter: first a waveshaper (pushed by `amount`),
/// then optionally fewer bits and a lower sample rate. See [`crate::distort`].
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct DriveParams {
    pub shape: DriveShape,
    /// Gain into the shaper: 1 barely touches it, 4 is gritty, 20 is wrecked.
    pub amount: f32,
    /// Bit depth, 1–16; 0 leaves it alone.
    pub bits: u32,
    /// Lower sample rate in Hz; 0 leaves it alone.
    pub downsample_hz: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DriveShape {
    Off,
    Soft,
    Hard,
    Fold,
}

impl DriveParams {
    /// Put the drive stages that are switched on after `input`, in order:
    /// shaper, then bitcrush, then downsample.
    fn apply(&self, input: Box<dyn Signal>) -> Box<dyn Signal> {
        let a = self.amount;
        let shaped = match self.shape {
            DriveShape::Off => input,
            DriveShape::Soft => input.scale(a).soft_clip().boxed(),
            DriveShape::Hard => input.scale(a).hard_clip().boxed(),
            DriveShape::Fold => input.scale(a).fold().boxed(),
        };
        let crushed = if self.bits > 0 { shaped.bitcrush(self.bits).boxed() } else { shaped };
        if self.downsample_hz > 0.0 {
            crushed.downsample(self.downsample_hz).boxed()
        } else {
            crushed
        }
    }
}

impl Default for DriveParams {
    fn default() -> Self {
        Self { shape: DriveShape::Off, amount: 1.0, bits: 0, downsample_hz: 0.0 }
    }
}

impl Default for OscParams {
    fn default() -> Self {
        Self { wave: WaveKind::Saw, octave: 0, detune_cents: 0.0, pulse_width: 0.5, level: 1.0, low_freq_mode: false }
    }
}

impl Default for FilterParams {
    fn default() -> Self {
        Self { mode: FilterMode::Lowpass, cutoff_hz: 5000.0, resonance: 0.0, env_amount_hz: 0.0, key_tracking: 0.0 }
    }
}

impl Default for EnvParams {
    fn default() -> Self {
        Self { attack_s: 0.005, decay_s: 0.1, sustain: 1.0, release_s: 0.1 }
    }
}

impl LfoParams {
    fn build(&self) -> Lfo {
        let rate = self.sync.map_or(Rate::Hz(self.rate_hz), Rate::Sync);
        let l = lfo(self.shape, rate);
        if self.retrigger {
            l.retrigger()
        } else {
            l
        }
    }
}

impl Default for LfoParams {
    fn default() -> Self {
        Self { shape: LfoShape::Sine, rate_hz: 5.0, sync: None, retrigger: false }
    }
}

impl Default for ModParams {
    fn default() -> Self {
        Self { source: ModSource::Lfo, to_pitch: 0.0, to_cutoff: 0.0 }
    }
}

impl EnvParams {
    fn build(&self) -> Adsr {
        adsr(self.attack_s, self.decay_s, self.sustain, self.release_s)
    }

    fn clamped(self) -> Self {
        Self {
            attack_s: self.attack_s.clamp(0.0, 30.0),
            decay_s: self.decay_s.clamp(0.0, 30.0),
            sustain: self.sustain.clamp(0.0, 1.0),
            release_s: self.release_s.clamp(0.0, 30.0),
        }
    }
}

impl OscParams {
    fn waveform(&self) -> Waveform {
        match self.wave {
            WaveKind::Sine => Waveform::Sine,
            WaveKind::Triangle => Waveform::Triangle,
            WaveKind::Saw => Waveform::Saw,
            WaveKind::Square => Waveform::Square { width: self.pulse_width },
        }
    }

    /// The frequency ratio from octave and detune: 2^(octave + cents/1200).
    fn ratio(&self) -> f32 {
        (self.octave as f32 + self.detune_cents / 1200.0).exp2()
    }
}

impl Patch {
    /// Read a patch from TOML. Missing fields take their defaults; unknown
    /// fields are an error.
    pub fn from_toml(s: &str) -> Result<Patch, toml::de::Error> {
        toml::from_str(s)
    }

    /// Every value pulled into a range where it's safe and makes sense, so a
    /// typo like `cutoff_hz = 1e6` can't produce silence or a blast.
    pub fn clamped(mut self) -> Patch {
        self.glide_s = self.glide_s.clamp(0.0, 10.0);
        self.oscs.truncate(3);
        for o in &mut self.oscs {
            o.octave = o.octave.clamp(-4, 4);
            o.detune_cents = o.detune_cents.clamp(-1200.0, 1200.0);
            o.pulse_width = o.pulse_width.clamp(0.01, 0.99);
            o.level = o.level.clamp(0.0, 1.0);
        }
        self.noise_level = self.noise_level.clamp(0.0, 1.0);
        self.filter.cutoff_hz = self.filter.cutoff_hz.clamp(20.0, 20_000.0);
        self.filter.resonance = self.filter.resonance.clamp(0.0, 1.05);
        self.filter.env_amount_hz = self.filter.env_amount_hz.clamp(-20_000.0, 20_000.0);
        self.filter.key_tracking = self.filter.key_tracking.clamp(0.0, 1.0);
        self.filter_env = self.filter_env.clamped();
        self.amp_env = self.amp_env.clamped();
        self.lfo.rate_hz = self.lfo.rate_hz.clamp(0.01, 50.0);
        self.modulation.to_pitch = self.modulation.to_pitch.clamp(-2.0, 2.0);
        self.modulation.to_cutoff = self.modulation.to_cutoff.clamp(-20_000.0, 20_000.0);
        self.drive.amount = self.drive.amount.clamp(0.0, 50.0);
        self.drive.bits = self.drive.bits.min(16);
        if self.drive.downsample_hz != 0.0 {
            self.drive.downsample_hz = self.drive.downsample_hz.clamp(100.0, 48_000.0);
        }
        self.velocity_to_filter = self.velocity_to_filter.clamp(0.0, 1.0);
        self.master_gain = self.master_gain.clamp(0.0, 2.0);
        self
    }

    /// Build one playable voice from this patch.
    pub fn build_voice(&self) -> Voice {
        let pitch_mod = Knob::new(0.0);
        let cutoff = Knob::new(self.filter.cutoff_hz);
        let osc3_out = Knob::new(0.0);
        let noise_out = Knob::new(0.0);

        let oscs = self
            .oscs
            .iter()
            .map(|o| {
                // Keyboard oscillators follow the note (and pitch modulation);
                // a low-frequency one runs at a fixed rate of its own.
                let freq = if o.low_freq_mode {
                    o.ratio().boxed()
                } else {
                    transpose(note().scale(o.ratio()), pitch_mod.clone()).boxed()
                };
                (osc(o.waveform(), freq), o.level)
            })
            .collect();
        let mixer = Mixer {
            oscs,
            noise: white_noise(0xC0FFEE),
            noise_level: self.noise_level,
            osc3_out: osc3_out.clone(),
            noise_out: noise_out.clone(),
        };
        let graph = MoogVoice {
            filter: ladder_mode(mixer, cutoff.clone(), self.filter.resonance, self.filter.mode),
            filter_env: self.filter_env.build(),
            lfo: self.lfo.build(),
            pitch_mod,
            cutoff,
            osc3_out,
            noise_out,
            filter_params: self.filter.clone(),
            modulation: self.modulation.clone(),
            velocity_to_filter: self.velocity_to_filter,
        };
        Voice::new(self.drive.apply(graph.boxed()), self.amp_env.build())
    }
}

/// The oscillator bank and noise, summed: the Minimoog's mixer section.
struct Mixer {
    oscs: Vec<(Osc<Box<dyn Signal>>, f32)>,
    noise: WhiteNoise,
    noise_level: f32,
    /// Where oscillator 3's and the noise's latest samples are published,
    /// for use as modulation sources.
    osc3_out: Knob,
    noise_out: Knob,
}

impl Signal for Mixer {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        let mut sum = 0.0;
        for (i, (o, level)) in self.oscs.iter_mut().enumerate() {
            let y = o.next(ctx);
            if i == 2 {
                self.osc3_out.set(y);
            }
            sum += y * *level;
        }
        let n = self.noise.next(ctx);
        self.noise_out.set(n);
        sum + n * self.noise_level
    }
}

/// Everything up to the amplifier. Each sample it works out the modulation,
/// turns the internal patch points (pitch, cutoff), then pulls the audio
/// through the mixer and filter.
struct MoogVoice {
    filter: Ladder<Mixer, Knob, f32>,
    filter_env: Adsr,
    lfo: Lfo,
    pitch_mod: Knob,
    cutoff: Knob,
    osc3_out: Knob,
    noise_out: Knob,
    filter_params: FilterParams,
    modulation: ModParams,
    velocity_to_filter: f32,
}

impl Signal for MoogVoice {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        // The modulation source. Osc 3 and noise are read as of the previous
        // sample (they're computed inside the mixer, below); one sample's
        // delay is far too short to hear in a modulation signal.
        let lfo = self.lfo.next(ctx);
        let m = match self.modulation.source {
            ModSource::Lfo => lfo,
            ModSource::Osc3 => self.osc3_out.get(),
            ModSource::Noise => self.noise_out.get(),
        };
        self.pitch_mod.set(m * self.modulation.to_pitch);

        let f = &self.filter_params;
        let tracking = (ctx.freq / MIDDLE_C_HZ).powf(f.key_tracking);
        let velocity = 1.0 - self.velocity_to_filter + self.velocity_to_filter * ctx.velocity;
        let env = self.filter_env.next(ctx);
        let cutoff = f.cutoff_hz * tracking + env * f.env_amount_hz * velocity + m * self.modulation.to_cutoff;
        self.cutoff.set(cutoff.max(20.0));

        self.filter.next(ctx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::soft_clip;
    use crate::render::render_note;
    use crate::signal::Ctx;

    #[test]
    fn lfo_sync_parses() {
        let p = Patch::from_toml("[lfo]\nsync = \"1/8t\"\nretrigger = true").unwrap();
        assert_eq!(p.lfo.sync, Some("1/8t".parse().unwrap()));
        assert!(p.lfo.retrigger);
        let err = Patch::from_toml("[lfo]\nsync = \"1/7x\"").unwrap_err();
        assert!(err.to_string().contains("1/7x"), "{err}");
    }

    #[test]
    fn filter_mode_parses_and_defaults_to_lowpass() {
        assert_eq!(Patch::from_toml("[filter]\nmode = \"bandpass\"").unwrap().filter.mode, FilterMode::Bandpass);
        assert_eq!(Patch::default().filter.mode, FilterMode::Lowpass, "existing patches sound the same");
        assert!(Patch::from_toml("[filter]\nmode = \"notch\"").is_err());
    }

    #[test]
    fn drive_section_parses_and_defaults_off() {
        let p = Patch::from_toml("[drive]\nshape = \"fold\"\namount = 4\nbits = 6\ndownsample_hz = 8000").unwrap();
        assert_eq!(p.drive, DriveParams { shape: DriveShape::Fold, amount: 4.0, bits: 6, downsample_hz: 8000.0 });
        let d = Patch::default().drive;
        assert_eq!((d.shape, d.bits, d.downsample_hz), (DriveShape::Off, 0, 0.0), "existing patches sound the same");
    }

    #[test]
    fn drive_adds_harmonics() {
        use crate::plot::spectrum_db;
        let sine = |drive: &str| {
            let toml = format!("[[oscs]]\nwave = \"sine\"\n[filter]\ncutoff_hz = 20000\n{drive}");
            let mut voice = Patch::from_toml(&toml).unwrap().clamped().build_voice();
            render_note(&mut voice, Ctx { freq: 200.0, ..Ctx::new(48_000.0) }, 1.0, 0.0)
        };
        let third = |s: &[f32]| {
            spectrum_db(s, 48_000.0)
                .into_iter()
                .filter(|(f, _)| (f - 600.0).abs() < 5.0)
                .map(|(_, db)| db)
                .fold(-200.0, f32::max)
        };
        let clean = third(&sine(""));
        let driven = third(&sine("[drive]\nshape = \"soft\"\namount = 8"));
        assert!(driven > clean + 30.0, "3rd harmonic: clean {clean:.0} dB, driven {driven:.0} dB");
    }

    #[test]
    fn extreme_drive_is_clamped_and_safe() {
        let p = Patch::from_toml("[drive]\nshape = \"hard\"\namount = 1e6\nbits = 99\ndownsample_hz = 1e9")
            .unwrap()
            .clamped();
        assert!(p.drive.amount <= 50.0 && p.drive.bits <= 16 && p.drive.downsample_hz <= 48_000.0);
        let mut voice = p.build_voice();
        let out = render_note(&mut voice, Ctx { freq: 110.0, ..Ctx::new(48_000.0) }, 0.5, 0.2);
        assert!(out.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
    }

    #[test]
    fn partial_toml_uses_defaults() {
        let p = Patch::from_toml("[filter]\ncutoff_hz = 500").unwrap();
        assert_eq!(p.filter.cutoff_hz, 500.0);
        assert_eq!(p.filter.resonance, Patch::default().filter.resonance);
        assert_eq!(p.oscs.len(), 3);
    }

    #[test]
    fn unknown_field_is_an_error() {
        let err = Patch::from_toml("[filter]\ncutof_hz = 500").unwrap_err();
        assert!(err.to_string().contains("cutof_hz"), "{err}");
    }

    #[test]
    fn extreme_patch_is_safe() {
        let p = Patch::from_toml(
            "[filter]\ncutoff_hz = 1e6\nresonance = 5\nenv_amount_hz = 1e6\n\
             [filter_env]\nattack_s = 0\ndecay_s = 0\nrelease_s = 0\n\
             [amp_env]\nattack_s = 0\ndecay_s = 0\nrelease_s = 0\n\
             [modulation]\nsource = \"noise\"\nto_pitch = 50\nto_cutoff = 1e6",
        )
        .unwrap()
        .clamped();
        let mut voice = p.build_voice();
        let out = render_note(&mut voice, Ctx { freq: 220.0, ..Ctx::new(48_000.0) }, 1.0, 0.5);
        for x in out {
            assert!(x.is_finite(), "non-finite sample");
            assert!(soft_clip(x * p.master_gain).abs() <= 1.0);
        }
    }

    #[test]
    fn bass_patch_renders() {
        let p = Patch::from_toml(include_str!("../patches/bass.toml")).unwrap().clamped();
        let out = render_note(&mut p.build_voice(), Ctx { freq: 55.0, ..Ctx::new(48_000.0) }, 1.0, 0.3);
        let rms = (out.iter().map(|x| x * x).sum::<f32>() / out.len() as f32).sqrt();
        assert!(rms > 0.05, "rms {rms}");
    }

    #[test]
    fn lead_patch_renders() {
        let p = Patch::from_toml(include_str!("../patches/lead.toml")).unwrap().clamped();
        let out = render_note(&mut p.build_voice(), Ctx { freq: 440.0, ..Ctx::new(48_000.0) }, 1.0, 0.3);
        let rms = (out.iter().map(|x| x * x).sum::<f32>() / out.len() as f32).sqrt();
        assert!(rms > 0.05, "rms {rms}");
    }

    #[test]
    fn glitch_bass_patch_renders() {
        let p = Patch::from_toml(include_str!("../patches/glitch_bass.toml")).unwrap().clamped();
        let out = render_note(&mut p.build_voice(), Ctx { freq: 110.0, ..Ctx::new(48_000.0) }, 1.0, 0.3);
        let rms = (out.iter().map(|x| x * x).sum::<f32>() / out.len() as f32).sqrt();
        assert!(rms > 0.05, "rms {rms}");
        assert!(out.iter().all(|x| x.is_finite()));
    }

    #[test]
    fn pluck_patch_dies_away_while_held() {
        let p = Patch::from_toml(include_str!("../patches/pluck.toml")).unwrap().clamped();
        let out = render_note(&mut p.build_voice(), Ctx { freq: 220.0, ..Ctx::new(48_000.0) }, 2.0, 0.3);
        let peak = |s: &[f32]| s.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak(&out[..4800]) > 0.1, "it sounds");
        assert!(peak(&out[90_000..96_000]) < peak(&out[..4800]) * 0.01, "nearly silent by the end of a 2 s hold");
    }

    #[test]
    fn voice_goes_idle_after_release() {
        let p = Patch::default();
        let mut voice = p.build_voice();
        render_note(&mut voice, Ctx::new(48_000.0), 0.1, p.amp_env.release_s + 0.1);
        assert!(voice.is_idle());
    }
}
