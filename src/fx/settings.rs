//! # Effect settings from a file
//!
//! Patch files describe a voice; effects work on everything after the
//! voices are mixed, so their settings live in a file of their own, passed
//! to `synth play` with `--fx`. Like a patch file it hot-reloads, and the
//! play window's step grid writes your edits back to it, so a rhythm you
//! like is still there next time.
//!
//! ```toml
//! [drive]
//! shape = "soft"                   # bus drive: off, soft, hard or fold
//! amount = 4                       # see crate::fx::drive
//!
//! [[eq]]                           # up to 4 bell bands; see crate::fx::eq
//! freq_hz = 400
//! gain_db = -4
//! q = 1.5
//!
//! [reverb]
//! mix = 0.2                        # 0 is off; see crate::fx::reverb
//! size = 0.6
//! damping = 0.4
//! predelay_ms = 10
//!
//! [compressor]
//! threshold_db = -18               # ratio 1 is off; see crate::fx::compressor
//! ratio = 4
//! attack_ms = 10
//! release_ms = 150
//! makeup_db = 6
//!
//! [sidechain]
//! threshold_db = -30               # the kick ducks the music (synth drums only)
//! ratio = 10
//! attack_ms = 1
//! release_ms = 120
//!
//! [pump]
//! rate = "1/4"                     # sidechain pump: every beat
//! depth = 0.8                      # 0 is off; see crate::fx::pump
//! release = 0.6
//!
//! [gate]
//! step = "1/16"                    # how long each step is
//! pattern = "xxx-xxx-xxx-xxx-"     # what key 7 plays; see crate::fx::gate
//! ```

use serde::{Deserialize, Serialize};

use crate::fx::compressor::CompressorSettings;
use crate::fx::drive::DriveSettings;
use crate::fx::eq::{BellBand, EqBands, MAX_BANDS};
use crate::fx::gate::Pattern;
use crate::fx::pump::PumpSettings;
use crate::fx::reverb::ReverbSettings;
use crate::tempo::{div, Division};

#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct FxSettings {
    pub drive: DriveSettings,
    /// Bell bands on the mix bus, up to four.
    pub eq: Vec<BellBand>,
    pub reverb: ReverbSettings,
    pub compressor: CompressorSettings,
    pub sidechain: CompressorSettings,
    pub pump: PumpSettings,
    pub gate: GateSettings,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct GateSettings {
    pub step: Division,
    /// The pattern key 7 plays: `x` pulse, `-` hold, `.` rest.
    pub pattern: String,
}

impl Default for GateSettings {
    fn default() -> Self {
        Self { step: div(1, 16), pattern: "xxxxxxxxxxxxxxxx".into() }
    }
}

impl FxSettings {
    /// Read settings, checking the gate pattern too, so a typo is reported
    /// (with what's wrong) rather than played.
    pub fn from_toml(text: &str) -> Result<Self, String> {
        let s: FxSettings = toml::from_str(text).map_err(|e| e.to_string())?;
        if s.eq.len() > MAX_BANDS {
            return Err(format!("{} [[eq]] bands; the most is {MAX_BANDS}", s.eq.len()));
        }
        Pattern::parse(&s.gate.pattern, s.gate.step)?;
        Ok(s)
    }

    /// The settings as a file, with a reminder of the notation.
    pub fn to_toml(&self) -> String {
        let eq: String = self
            .eq
            .iter()
            .map(|b| format!("[[eq]]\nfreq_hz = {}\ngain_db = {}\nq = {}\n\n", b.freq_hz, b.gain_db, b.q))
            .collect();
        format!(
            "# Effect settings for `synth play --fx`. The play window's step grid saves\n\
             # here; edits to this file are picked up while it plays.\n\
             #   drive shape: off, soft, hard or fold, distorting the whole mix\n\
             #   eq: up to four bell bands, each freq_hz, gain_db (+ boost, - cut) and q (higher is narrower)\n\
             #   reverb mix: 0 is off; size 0-1 (how long it rings); damping 0-1 (how fast the highs fade)\n\
             #   compressor ratio: 1 is off, 4 firm, 20 and up a limiter\n\
             #   sidechain: a compressor on the music that listens to the kick (play with --drums)\n\
             #   pump depth: 0 (off) to 1; release: the share of each cycle it takes to recover\n\
             #   pattern: x starts a pulse, - holds it through the step, . is a rest\n\n\
             [drive]\nshape = \"{}\"\namount = {}\n\n\
             {eq}[reverb]\nmix = {}\nsize = {}\ndamping = {}\npredelay_ms = {}\n\n\
             [compressor]\nthreshold_db = {}\nratio = {}\nattack_ms = {}\nrelease_ms = {}\nmakeup_db = {}\n\n\
             [sidechain]\nthreshold_db = {}\nratio = {}\nattack_ms = {}\nrelease_ms = {}\nmakeup_db = {}\n\n\
             [pump]\nrate = \"{}\"\ndepth = {}\nrelease = {}\n\n\
             [gate]\nstep = \"{}\"\npattern = \"{}\"\n",
            crate::quiz::drive_name(self.drive.shape),
            self.drive.amount,
            self.reverb.mix,
            self.reverb.size,
            self.reverb.damping,
            self.reverb.predelay_ms,
            self.compressor.threshold_db,
            self.compressor.ratio,
            self.compressor.attack_ms,
            self.compressor.release_ms,
            self.compressor.makeup_db,
            self.sidechain.threshold_db,
            self.sidechain.ratio,
            self.sidechain.attack_ms,
            self.sidechain.release_ms,
            self.sidechain.makeup_db,
            self.pump.rate,
            self.pump.depth,
            self.pump.release,
            self.gate.step,
            self.gate.pattern
        )
    }

    /// `text` (an effects file) with its gate pattern replaced by this one's,
    /// in place: every other line, comments included, stays as it was. A
    /// file with no gate pattern line gets these whole settings instead.
    pub fn rewrite_gate_pattern(&self, text: &str) -> String {
        let mut lines: Vec<String> = text.lines().map(String::from).collect();
        let mut in_gate = false;
        for line in &mut lines {
            let t = line.trim_start();
            if t.starts_with('[') {
                in_gate = t.starts_with("[gate]");
            } else if in_gate
                && t.strip_prefix("pattern").is_some_and(|rest| rest.trim_start().starts_with('='))
                && let Some(open) = line.find('"')
                && let Some(close) = line[open + 1..].find('"').map(|i| open + 1 + i)
            {
                line.replace_range(open + 1..close, &self.gate.pattern);
                return lines.join("\n") + "\n";
            }
        }
        self.to_toml()
    }

    /// The EQ bands, ready to send to the audio thread.
    pub fn eq_bands(&self) -> EqBands {
        EqBands::new(&self.eq)
    }

    /// Key 7's gate pattern.
    pub fn gate_pattern(&self) -> Pattern {
        Pattern::parse(&self.gate.pattern, self.gate.step).expect("checked when loaded")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_its_own_file() {
        let s = FxSettings {
            drive: DriveSettings { shape: crate::patch::DriveShape::Fold, amount: 2.5 },
            eq: vec![
                BellBand { freq_hz: 400.0, gain_db: -4.0, q: 1.5 },
                BellBand { freq_hz: 4000.0, gain_db: 2.5, q: 0.7 },
            ],
            reverb: ReverbSettings { mix: 0.3, size: 0.8, damping: 0.6, predelay_ms: 20.0 },
            compressor: CompressorSettings {
                threshold_db: -24.0,
                ratio: 8.0,
                attack_ms: 3.0,
                release_ms: 80.0,
                makeup_db: 9.0,
            },
            sidechain: CompressorSettings {
                threshold_db: -30.0,
                ratio: 10.0,
                attack_ms: 1.0,
                release_ms: 120.0,
                makeup_db: 0.0,
            },
            pump: PumpSettings { rate: div(1, 8), depth: 0.7, release: 0.4 },
            gate: GateSettings { step: div(1, 8), pattern: "x-x.".into() },
        };
        assert_eq!(FxSettings::from_toml(&s.to_toml()), Ok(s));
    }

    #[test]
    fn the_example_files_load() {
        for (name, text) in [
            ("fx.toml", include_str!("../../patches/fx.toml")),
            ("electro_fx.toml", include_str!("../../patches/electro_fx.toml")),
            ("comp_fx.toml", include_str!("../../patches/comp_fx.toml")),
            ("sidechain_fx.toml", include_str!("../../patches/sidechain_fx.toml")),
        ] {
            let s = FxSettings::from_toml(text).unwrap_or_else(|e| panic!("{name}: {e}"));
            if name == "electro_fx.toml" {
                assert!(s.compressor.is_on() && s.pump.is_on(), "{name}: the electro effects are on");
            }
        }
    }

    #[test]
    fn saving_the_gate_pattern_keeps_the_rest_of_the_file() {
        let text =
            "# my notes\n[pump]\npattern_like = 1\n\n[gate]\nstep = \"1/16\"\npattern = \"xxxx\"  # four chops\n";
        let mut s = FxSettings::from_toml(text).unwrap_or_default();
        s.gate.pattern = "x-x.".into();
        let out = s.rewrite_gate_pattern(text);
        assert!(out.starts_with("# my notes\n[pump]\npattern_like = 1\n"), "{out}");
        assert!(out.contains("pattern = \"x-x.\"  # four chops"), "{out}");
    }

    #[test]
    fn too_many_eq_bands_is_an_error() {
        let five = "[[eq]]\n".repeat(5);
        assert!(FxSettings::from_toml(&five).unwrap_err().contains("the most is 4"));
    }

    #[test]
    fn an_empty_file_gives_the_defaults() {
        assert_eq!(FxSettings::from_toml(""), Ok(FxSettings::default()));
    }

    #[test]
    fn a_bad_pattern_or_field_says_what_is_wrong() {
        let err = FxSettings::from_toml("[gate]\npattern = \"x.o.\"").unwrap_err();
        assert!(err.contains("'o'"), "{err}");
        let err = FxSettings::from_toml("[gate]\npatern = \"x\"").unwrap_err();
        assert!(err.contains("patern"), "{err}");
    }
}
