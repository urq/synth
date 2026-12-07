//! # Tempo: lengths in beats instead of seconds
//!
//! Music is measured in **beats**, and **tempo** says how many beats fit in
//! a minute: at 120 BPM (beats per minute) each beat lasts half a second.
//! Most dance music sits between 120 and 175 BPM; glitch hop usually around
//! 100–110.
//!
//! Note lengths are fractions of a **whole note**, which is four beats in
//! the usual 4/4 time: a quarter note (1/4) is one beat, an eighth (1/8)
//! half a beat, a sixteenth (1/16) a quarter of a beat. Two variations:
//!
//! - **triplets** (`1/8t`) squeeze three notes into the space of two, so
//!   each lasts two thirds as long: a rolling, swung feel.
//! - **dotted** notes (`1/8d`) last half again as long: three sixteenths.
//!
//! Anything that repeats (an LFO, a gate, a stutter) can be given a note
//! length instead of a rate in Hz. Then it stays locked to the music at any
//! tempo: a wobble on eighths is 4 Hz at 120 BPM and 3 Hz at 90.

use std::fmt;
use std::str::FromStr;

/// A note length such as `1/8`, `1/16t` or `1/4d`.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct Division {
    num: u32,
    den: u32,
    feel: Feel,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Feel {
    Straight,
    Triplet,
    Dotted,
}

/// The note length `num/den` of a whole note: `div(1, 8)` is an eighth.
pub fn div(num: u32, den: u32) -> Division {
    Division { num: num.max(1), den: den.max(1), feel: Feel::Straight }
}

impl Division {
    /// A quarter note: one beat.
    pub const QUARTER: Division = Division { num: 1, den: 4, feel: Feel::Straight };

    /// The triplet version: two thirds as long.
    pub fn triplet(self) -> Self {
        Self { feel: Feel::Triplet, ..self }
    }

    /// The dotted version: half again as long.
    pub fn dotted(self) -> Self {
        Self { feel: Feel::Dotted, ..self }
    }

    /// Length in quarter-note beats.
    pub fn beats(self) -> f32 {
        let straight = 4.0 * self.num as f32 / self.den as f32;
        match self.feel {
            Feel::Straight => straight,
            Feel::Triplet => straight * 2.0 / 3.0,
            Feel::Dotted => straight * 1.5,
        }
    }

    /// Length in seconds at `bpm`.
    pub fn seconds(self, bpm: f32) -> f32 {
        self.beats() * 60.0 / bpm
    }

    /// How many fit in a second at `bpm`: the rate for something repeating
    /// once per note length.
    pub fn hz(self, bpm: f32) -> f32 {
        1.0 / self.seconds(bpm)
    }
}

impl FromStr for Division {
    type Err = String;

    /// `"1/8"`, `"1/8t"` (triplet), `"1/8d"` (dotted).
    fn from_str(s: &str) -> Result<Self, String> {
        let bad = || format!("{s:?} isn't a note length like 1/4, 1/8, 1/16t (triplet) or 1/8d (dotted)");
        let (body, feel) = match s.as_bytes().last() {
            Some(b't') => (&s[..s.len() - 1], Feel::Triplet),
            Some(b'd') => (&s[..s.len() - 1], Feel::Dotted),
            _ => (s, Feel::Straight),
        };
        let (num, den) = body.split_once('/').ok_or_else(bad)?;
        let (num, den): (u32, u32) = (num.parse().map_err(|_| bad())?, den.parse().map_err(|_| bad())?);
        if num == 0 || den == 0 {
            return Err(bad());
        }
        Ok(Division { num, den, feel })
    }
}

impl fmt::Display for Division {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let suffix = match self.feel {
            Feel::Straight => "",
            Feel::Triplet => "t",
            Feel::Dotted => "d",
        };
        write!(f, "{}/{}{suffix}", self.num, self.den)
    }
}

impl TryFrom<String> for Division {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        s.parse()
    }
}

impl From<Division> for String {
    fn from(d: Division) -> String {
        d.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_lengths_in_beats() {
        let beats = |s: &str| s.parse::<Division>().unwrap().beats();
        assert_eq!(beats("1/1"), 4.0, "a whole note is four quarter-note beats");
        assert_eq!(beats("1/4"), 1.0);
        assert_eq!(beats("1/8"), 0.5);
        assert_eq!(beats("1/16"), 0.25);
        assert!((beats("1/8t") - 1.0 / 3.0).abs() < 1e-6, "three triplet eighths fit in one beat");
        assert_eq!(beats("1/4d"), 1.5, "dotted adds half again");
        assert_eq!(beats("3/16"), 0.75);
    }

    #[test]
    fn bad_note_lengths_say_why() {
        for bad in ["1/0", "x", "1/8q", "/8", "0/4"] {
            let err = bad.parse::<Division>().unwrap_err();
            assert!(err.contains(bad), "error for {bad:?} should quote it: {err}");
        }
    }

    #[test]
    fn rates_follow_the_tempo() {
        assert_eq!(div(1, 8).hz(120.0), 4.0, "eighths at 120 BPM: 4 a second");
        assert_eq!(div(1, 8).triplet().hz(120.0), 6.0);
        assert_eq!(div(1, 4).hz(90.0), 1.5);
        assert_eq!(div(1, 16).seconds(120.0), 0.125);
    }
}
