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

use crate::fx::drive::DriveSettings;
use crate::fx::gate::Pattern;
use crate::fx::pump::PumpSettings;
use crate::tempo::{div, Division};

#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct FxSettings {
    pub drive: DriveSettings,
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
        Pattern::parse(&s.gate.pattern, s.gate.step)?;
        Ok(s)
    }

    /// The settings as a file, with a reminder of the notation.
    pub fn to_toml(&self) -> String {
        format!(
            "# Effect settings for `synth play --fx`. The play window's step grid saves\n\
             # here; edits to this file are picked up while it plays.\n\
             #   drive shape: off, soft, hard or fold, distorting the whole mix\n\
             #   pump depth: 0 (off) to 1; release: the share of each cycle it takes to recover\n\
             #   pattern: x starts a pulse, - holds it through the step, . is a rest\n\n\
             [drive]\nshape = \"{}\"\namount = {}\n\n\
             [pump]\nrate = \"{}\"\ndepth = {}\nrelease = {}\n\n\
             [gate]\nstep = \"{}\"\npattern = \"{}\"\n",
            crate::quiz::drive_name(self.drive.shape),
            self.drive.amount,
            self.pump.rate,
            self.pump.depth,
            self.pump.release,
            self.gate.step,
            self.gate.pattern
        )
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
            pump: PumpSettings { rate: div(1, 8), depth: 0.7, release: 0.4 },
            gate: GateSettings { step: div(1, 8), pattern: "x-x.".into() },
        };
        assert_eq!(FxSettings::from_toml(&s.to_toml()), Ok(s));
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
