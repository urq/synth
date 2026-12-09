//! # Step sequencer: patterns that play themselves
//!
//! A **step sequencer** divides a bar into equal steps (usually sixteen
//! sixteenth notes) and, for each step, says what plays: a grid you fill in
//! rather than notes you perform. It's how drum machines have always been
//! programmed, and how most dance music's basslines and riffs are written:
//! a loop, changed a step at a time until it grooves.
//!
//! A pattern here is a small TOML file with one row per drum and one row of
//! notes for the synth, each with one entry per step:
//!
//! ```toml
//! step = "1/16"                        # how long each step is
//! kick       = "X...x...X...x..."      # x a hit, X an accented (harder) hit, . nothing
//! snare      = "................"
//! clap       = "....x.......x..."
//! closed_hat = "..x...x...x...x."
//! open_hat   = "................"
//! notes      = "A1 - . A1  . . C2 .  A1 - . E2  . G1 A1 ."
//! ```
//!
//! Drum rows are one character per step (spaces are ignored, so you can
//! group them by beat). `notes` is one word per step: a note name plays it,
//! `-` holds the note before it through this step, `.` is a rest, and
//! `C3+E3+G3` plays a chord. A note stops a little before its step ends
//! (unless the next step holds it), so repeated notes are heard as separate
//! notes rather than one long one. Rows left out, or left empty, are silent.
//!
//! ## Accent and slide: the TB-303's two switches
//!
//! Roland's TB-303 bass machine (1981) was a flop as a bass guitar
//! replacement, until Chicago producers turned its resonance up and invented
//! acid house. Each of its steps had two switches, and they're most of its
//! sound. Here they're marks after a note:
//!
//! - **`!` accent**: the note plays harder. Louder, and on a patch whose
//!   filter follows velocity (`velocity_to_filter`), brighter and more
//!   squelchy: the "yow" that jumps out of an acid line.
//! - **`~` slide**: the note doesn't stop early. The next note starts before
//!   this one lets go, so they overlap, and a mono patch then **glides** up
//!   or down into it (taking its `glide_s` to get there) without restarting
//!   its envelopes: one rubbery, liquid gesture instead of two notes. A
//!   slide also works on a hold (`-~`), to slide out of a long note.
//!
//! `A1!~` is an accented note that slides into the next.
//!
//! The sequencer runs on the audio thread, so every hit lands on its exact
//! sample, and it counts steps with a fractional part (like the gate), so
//! it never drifts from the tempo however long it plays.

use crate::event::{key_from_name, NoteEvent};
use crate::tempo::{div, Division};

/// The longest pattern: two bars of sixteenths.
pub const MAX_STEPS: usize = 32;
/// The most notes in one chord.
pub const MAX_CHORD: usize = 4;
/// A note stops this far through its last step (unless the next holds it).
const NOTE_LENGTH: f64 = 0.85;
/// Velocity of a plain hit and an accented one.
const HIT: f32 = 0.75;
const ACCENT: f32 = 1.0;
/// Velocity of a plain note; accented notes play at [`ACCENT`]. Lower than a
/// drum hit, so an accent stands out the way it does on a 303.
const NOTE: f32 = 0.6;

/// The drum rows, in order, with the General MIDI key each plays (see
/// [`crate::drums::Drum::for_key`]).
pub const DRUM_ROWS: [(&str, u8); 5] =
    [("kick", 36), ("snare", 38), ("clap", 39), ("closed_hat", 42), ("open_hat", 46)];

/// What the notes row does on one step.
#[derive(Debug, Clone, Copy, PartialEq)]
enum NoteStep {
    Rest,
    /// Keep the note going; `slide` into the next note at the end.
    Hold {
        slide: bool,
    },
    /// Start these keys (the first `n` of them), accented or not, sliding
    /// into the next note or not.
    Play {
        keys: [u8; MAX_CHORD],
        n: usize,
        accent: bool,
        slide: bool,
    },
}

impl NoteStep {
    /// Whether this step slides into the next.
    fn slides(self) -> bool {
        matches!(self, NoteStep::Hold { slide: true } | NoteStep::Play { slide: true, .. })
    }
}

/// A parsed pattern. Fixed-size, so it can travel to the audio thread
/// without allocating.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pattern {
    pub steps: usize,
    pub step: Division,
    /// Per drum row, per step: 0 for nothing, else the hit's velocity.
    drums: [[f32; MAX_STEPS]; DRUM_ROWS.len()],
    notes: [NoteStep; MAX_STEPS],
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PatternFile {
    step: Option<Division>,
    #[serde(default)]
    kick: String,
    #[serde(default)]
    snare: String,
    #[serde(default)]
    clap: String,
    #[serde(default)]
    closed_hat: String,
    #[serde(default)]
    open_hat: String,
    #[serde(default)]
    notes: String,
}

impl Pattern {
    /// Read a pattern file, saying what's wrong (and in which row) if it
    /// can't be played.
    pub fn from_toml(text: &str) -> Result<Pattern, String> {
        let f: PatternFile = toml::from_str(text).map_err(|e| e.to_string())?;
        let drum_text = [&f.kick, &f.snare, &f.clap, &f.closed_hat, &f.open_hat];
        let rows: Vec<Vec<char>> =
            drum_text.iter().map(|t| t.chars().filter(|c| !c.is_whitespace()).collect()).collect();
        let words: Vec<&str> = f.notes.split_whitespace().collect();

        // Every row that isn't empty must agree on the length.
        let mut lengths = rows.iter().map(Vec::len).chain([words.len()]).filter(|&n| n > 0);
        let steps = lengths.next().ok_or("the pattern is empty: give at least one row")?;
        if let Some(other) = lengths.find(|&n| n != steps) {
            return Err(format!("rows have different lengths ({steps} and {other} steps); make them all the same"));
        }
        if steps > MAX_STEPS {
            return Err(format!("{steps} steps is too long; the most is {MAX_STEPS}"));
        }

        let mut drums = [[0.0; MAX_STEPS]; DRUM_ROWS.len()];
        for (r, row) in rows.iter().enumerate() {
            for (i, &c) in row.iter().enumerate() {
                drums[r][i] = match c {
                    'x' => HIT,
                    'X' => ACCENT,
                    '.' => 0.0,
                    _ => return Err(format!("{c:?} in {}: use x (hit), X (accent) or . (nothing)", DRUM_ROWS[r].0)),
                };
            }
        }

        let mut notes = [NoteStep::Rest; MAX_STEPS];
        for (i, &word) in words.iter().enumerate() {
            // The marks after a word, in either order: ! accent, ~ slide.
            let w = word.trim_end_matches(['!', '~']);
            let marks = &word[w.len()..];
            let (accent, slide) = (marks.contains('!'), marks.contains('~'));
            notes[i] = match w {
                "." if accent || slide => {
                    return Err(format!("notes step {}: a rest can't be accented or slide", i + 1));
                }
                "." => NoteStep::Rest,
                "-" if i == 0 || notes[i - 1] == NoteStep::Rest => {
                    return Err(format!("notes step {}: a - with no note before it to hold", i + 1));
                }
                "-" if accent => {
                    return Err(format!("notes step {}: a hold can't be accented (accent the note it holds)", i + 1));
                }
                "-" => NoteStep::Hold { slide },
                chord => {
                    let mut keys = [0; MAX_CHORD];
                    let names: Vec<&str> = chord.split('+').collect();
                    if names.len() > MAX_CHORD {
                        return Err(format!("notes step {}: at most {MAX_CHORD} notes in a chord", i + 1));
                    }
                    for (k, name) in names.iter().enumerate() {
                        keys[k] = key_from_name(name).ok_or_else(|| {
                            format!("notes step {}: {name:?} isn't a note name like A1 or C#3", i + 1)
                        })?;
                    }
                    NoteStep::Play { keys, n: names.len(), accent, slide }
                }
            };
        }
        Ok(Pattern { steps, step: f.step.unwrap_or(div(1, 16)), drums, notes })
    }
}

impl Pattern {
    /// A drum cell's velocity: 0 for nothing, else the hit's strength.
    pub fn drum(&self, row: usize, step: usize) -> f32 {
        self.drums[row][step]
    }

    /// Move a drum cell on: nothing → hit → accent → nothing.
    pub fn cycle_drum(&mut self, row: usize, step: usize) {
        let cell = &mut self.drums[row][step];
        *cell = if *cell == 0.0 {
            HIT
        } else if *cell < ACCENT {
            ACCENT
        } else {
            0.0
        };
    }

    /// A drum row as pattern text, in groups of four steps when they divide
    /// evenly: `"X... x... X... x..."`.
    pub fn drum_row_text(&self, row: usize) -> String {
        let cells = self.drums[row][..self.steps].iter().map(|&v| {
            if v == 0.0 {
                '.'
            } else if v < ACCENT {
                'x'
            } else {
                'X'
            }
        });
        let mut out = String::new();
        for (i, c) in cells.enumerate() {
            if i > 0 && i.is_multiple_of(4) && self.steps.is_multiple_of(4) {
                out.push(' ');
            }
            out.push(c);
        }
        out
    }

    /// `text` (a pattern file) with its drum rows rewritten to this
    /// pattern's: each row's value replaced in place, keeping the rest of
    /// the line (and every comment and the notes row) as it was. A row the
    /// file doesn't have yet is added at the end, if it has any hits.
    pub fn rewrite_file(&self, text: &str) -> String {
        let mut lines: Vec<String> = text.lines().map(String::from).collect();
        for (row, &(name, _)) in DRUM_ROWS.iter().enumerate() {
            let value = self.drum_row_text(row);
            let is_row = |line: &str| {
                line.trim_start().strip_prefix(name).is_some_and(|rest| rest.trim_start().starts_with('='))
            };
            match lines.iter_mut().find(|l| is_row(l)) {
                Some(line) => {
                    // Replace what's between the quotes after the `=`.
                    let eq = line.find('=').unwrap();
                    if let Some(open) = line[eq..].find('"').map(|i| eq + i)
                        && let Some(close) = line[open + 1..].find('"').map(|i| open + 1 + i)
                    {
                        line.replace_range(open + 1..close, &value);
                    }
                }
                None if self.drums[row][..self.steps].iter().any(|&v| v > 0.0) => {
                    lines.push(format!("{name:<10} = \"{value}\""));
                }
                None => {}
            }
        }
        lines.join("\n") + "\n"
    }
}

/// Where a sequencer's events go: drum hits and synth notes separately, since
/// a low bass note and a drum can share a key number.
pub trait Player {
    fn drum(&mut self, key: u8, velocity: f32);
    fn note(&mut self, ev: NoteEvent);
}

/// Plays a [`Pattern`] in a loop. See the module docs.
#[derive(Debug, Clone)]
pub struct Sequencer {
    pattern: Option<Pattern>,
    running: bool,
    /// Steps since starting, with the fraction into the current one.
    position: f64,
    per_sample: f64,
    /// The step whose start was last played, to notice the next one.
    last_step: Option<usize>,
    /// The synth notes sounding now.
    held: [u8; MAX_CHORD],
    held_n: usize,
    sample_rate: f32,
    bpm: f32,
}

impl Sequencer {
    pub fn new(sample_rate: f32, bpm: f32) -> Self {
        Self {
            pattern: None,
            running: false,
            position: 0.0,
            per_sample: 0.0,
            last_step: None,
            held: [0; MAX_CHORD],
            held_n: 0,
            sample_rate,
            bpm,
        }
    }

    /// Play this pattern from now on. If it's running, it carries on from
    /// the same step, so editing a pattern while it plays stays in time.
    pub fn set_pattern(&mut self, pattern: Pattern) {
        self.per_sample = 1.0 / (pattern.step.seconds(self.bpm) as f64 * self.sample_rate as f64);
        self.pattern = Some(pattern);
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    /// The step playing now, counting from 0.
    pub fn step(&self) -> Option<usize> {
        let p = self.pattern.as_ref()?;
        self.running.then(|| self.position as usize % p.steps)
    }

    /// Start from the top of the pattern.
    pub fn start(&mut self) {
        self.running = true;
        self.position = 0.0;
        self.last_step = None;
    }

    /// Stop, letting go of any notes still sounding.
    pub fn stop(&mut self, out: &mut impl Player) {
        self.running = false;
        self.release(out);
    }

    fn release(&mut self, out: &mut impl Player) {
        for &key in &self.held[..self.held_n] {
            out.note(NoteEvent::Off { key });
        }
        self.held_n = 0;
    }

    /// Move one sample on, sending whatever starts or stops now.
    pub fn tick(&mut self, out: &mut impl Player) {
        let Some(p) = self.pattern else { return };
        if !self.running {
            return;
        }
        // Adding up 1/6000s never lands exactly on 2.0 (binary can't store
        // 1/6000 exactly), so being within a billionth of a step counts as
        // being there; otherwise a hit could slip a sample late.
        let position = self.position + 1e-9;
        let count = position as usize;
        let (step, frac) = (count % p.steps, position.fract());
        if self.last_step != Some(count) {
            self.last_step = Some(count);
            for (row, &(_, key)) in DRUM_ROWS.iter().enumerate() {
                let velocity = p.drums[row][step];
                if velocity > 0.0 {
                    out.drum(key, velocity);
                }
            }
            match p.notes[step] {
                NoteStep::Play { keys, n, accent, .. } => {
                    // Notes still sounding here (slid into from the step
                    // before) come up after the new ones go down, so the two
                    // overlap: a mono patch glides instead of restarting.
                    let velocity = if accent { ACCENT } else { NOTE };
                    for &key in &keys[..n] {
                        out.note(NoteEvent::On { key, velocity });
                    }
                    let old = (self.held, self.held_n);
                    self.held = keys;
                    self.held_n = n;
                    for &key in &old.0[..old.1] {
                        if !keys[..n].contains(&key) {
                            out.note(NoteEvent::Off { key });
                        }
                    }
                }
                NoteStep::Rest => self.release(out),
                NoteStep::Hold { .. } => {}
            }
        }
        // Let go a little before the step ends, unless the next step holds
        // the note, or this step slides into the next.
        let next_holds = matches!(p.notes[(step + 1) % p.steps], NoteStep::Hold { .. });
        if self.held_n > 0 && !next_holds && !p.notes[step].slides() && frac >= NOTE_LENGTH {
            self.release(out);
        }
        self.position += self.per_sample;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;
    /// A sixteenth at 120 BPM.
    const STEP: usize = 6_000;

    /// Everything played, with the sample it happened on.
    #[derive(Default)]
    struct Log(Vec<(usize, String)>, usize);

    impl Player for Log {
        fn drum(&mut self, key: u8, velocity: f32) {
            self.0.push((self.1, format!("drum {key} {velocity}")));
        }
        fn note(&mut self, ev: NoteEvent) {
            let s = match ev {
                NoteEvent::On { key, .. } => format!("on {key}"),
                NoteEvent::Off { key } => format!("off {key}"),
                NoteEvent::AllOff => "all off".into(),
            };
            self.0.push((self.1, s));
        }
    }

    fn run(text: &str, samples: usize) -> Vec<(usize, String)> {
        let mut seq = Sequencer::new(RATE, 120.0);
        seq.set_pattern(Pattern::from_toml(text).unwrap());
        seq.start();
        let mut log = Log::default();
        for i in 0..samples {
            log.1 = i;
            seq.tick(&mut log);
        }
        log.0
    }

    #[test]
    fn drums_hit_on_their_steps_with_accents() {
        let log = run(r#"kick = "X.x.""#, 4 * STEP);
        assert_eq!(log, vec![(0, "drum 36 1".to_string()), (2 * STEP, "drum 36 0.75".to_string())]);
    }

    #[test]
    fn it_loops_and_stays_on_time() {
        let log = run(r#"clap = "x...""#, 4 * 4 * STEP + 10);
        let hits: Vec<usize> = log.iter().map(|(i, _)| *i).collect();
        assert_eq!(hits, vec![0, 4 * STEP, 8 * STEP, 12 * STEP, 16 * STEP]);
    }

    #[test]
    fn notes_stop_early_unless_held() {
        let log = run(r#"notes = "A2 - . C3""#, 4 * STEP);
        let a2 = key_from_name("A2").unwrap();
        let c3 = key_from_name("C3").unwrap();
        let off_a2 = log.iter().find(|(_, s)| *s == format!("off {a2}")).unwrap().0;
        assert!(
            (STEP + STEP * 85 / 100..STEP + STEP * 86 / 100).contains(&off_a2),
            "held through step 2, off at {off_a2}"
        );
        assert!(log.contains(&(3 * STEP, format!("on {c3}"))));
    }

    #[test]
    fn chords_start_together() {
        let log = run(r#"notes = "C3+E3+G3 .""#, STEP);
        let ons = log.iter().filter(|(i, s)| *i == 0 && s.starts_with("on")).count();
        assert_eq!(ons, 3);
    }

    #[test]
    fn back_to_back_notes_are_separate() {
        // A2 then C3: A2 stops before its step ends, leaving a small gap.
        let log = run(r#"notes = "A2 C3""#, 2 * STEP);
        let a2 = key_from_name("A2").unwrap();
        let off = log.iter().find(|(_, s)| *s == format!("off {a2}")).unwrap().0;
        assert!(off < STEP, "A2 lets go at {off}, before C3 starts at {STEP}");
    }

    #[test]
    fn a_slide_overlaps_the_next_note() {
        let log = run(r#"notes = "A2~ C3 . .""#, 4 * STEP);
        let (a2, c3) = (key_from_name("A2").unwrap(), key_from_name("C3").unwrap());
        let off_a2 = log.iter().position(|(_, s)| *s == format!("off {a2}")).unwrap();
        let on_c3 = log.iter().position(|(_, s)| *s == format!("on {c3}")).unwrap();
        assert_eq!(log[off_a2].0, STEP, "A2 is held right up to C3, not let go early");
        assert!(on_c3 < off_a2, "C3 goes down before A2 comes up: they overlap");
    }

    #[test]
    fn a_slide_from_a_hold_overlaps_too() {
        let log = run(r#"notes = "A2 -~ C3 .""#, 4 * STEP);
        let a2 = key_from_name("A2").unwrap();
        let off = log.iter().find(|(_, s)| *s == format!("off {a2}")).unwrap().0;
        assert_eq!(off, 2 * STEP);
    }

    #[test]
    fn accents_play_harder() {
        let mut seq = Sequencer::new(RATE, 120.0);
        seq.set_pattern(Pattern::from_toml(r#"notes = "A2 A2! . .""#).unwrap());
        seq.start();
        struct Velocities(Vec<f32>);
        impl Player for Velocities {
            fn drum(&mut self, _: u8, _: f32) {}
            fn note(&mut self, ev: NoteEvent) {
                if let NoteEvent::On { velocity, .. } = ev {
                    self.0.push(velocity);
                }
            }
        }
        let mut v = Velocities(Vec::new());
        for _ in 0..2 * STEP {
            seq.tick(&mut v);
        }
        assert_eq!(v.0, vec![NOTE, ACCENT]);
    }

    #[test]
    fn marks_in_the_wrong_place_say_why() {
        assert!(Pattern::from_toml(r#"notes = "A2 .~""#).unwrap_err().contains("rest"));
        assert!(Pattern::from_toml(r#"notes = "A2 -!""#).unwrap_err().contains("hold can't be accented"));
        assert!(Pattern::from_toml(r#"notes = "A2~! C3""#).is_ok(), "marks in either order");
    }

    #[test]
    fn stopping_lets_go_of_held_notes() {
        let mut seq = Sequencer::new(RATE, 120.0);
        seq.set_pattern(Pattern::from_toml(r#"notes = "A2 - - -""#).unwrap());
        seq.start();
        let mut log = Log::default();
        for _ in 0..100 {
            seq.tick(&mut log);
        }
        seq.stop(&mut log);
        assert!(log.0.last().unwrap().1.starts_with("off"));
        assert_eq!(seq.step(), None);
    }

    #[test]
    fn bad_patterns_say_what_is_wrong() {
        let err = |t: &str| Pattern::from_toml(t).unwrap_err();
        assert!(err(r#"kick = "x..."
clap = "x.""#)
        .contains("different lengths"));
        assert!(err(r#"kick = "x.o.""#).contains("kick"));
        assert!(err(r#"notes = "- A2""#).contains("no note before it"));
        assert!(err(r#"notes = "A2 Q9""#).contains("\"Q9\""));
        assert!(err("").contains("empty"));
        assert!(err(r#"kik = "x""#).contains("kik"));
    }

    #[test]
    fn clicking_a_cell_cycles_hit_accent_nothing() {
        let mut p = Pattern::from_toml(r#"kick = "x...""#).unwrap();
        p.cycle_drum(0, 1);
        assert_eq!(p.drum(0, 1), HIT);
        p.cycle_drum(0, 1);
        assert_eq!(p.drum(0, 1), ACCENT);
        p.cycle_drum(0, 1);
        assert_eq!(p.drum(0, 1), 0.0);
        assert_eq!(p.drum_row_text(0), "x...");
    }

    #[test]
    fn rewriting_keeps_comments_notes_and_layout() {
        let text = "# my groove\nkick  = \"X... x...\"  # four on the floor\nnotes = \"A1 - . . . . . .\"\n";
        let mut p = Pattern::from_toml(text).unwrap();
        p.cycle_drum(0, 2); // a kick on step 3
        p.cycle_drum(2, 4); // and a clap, a row the file didn't have
        let out = p.rewrite_file(text);
        assert!(out.starts_with("# my groove\nkick  = \"X.x. x...\"  # four on the floor\nnotes"), "{out}");
        assert!(out.contains("clap       = \".... x...\""), "{out}");
        assert_eq!(Pattern::from_toml(&out).unwrap(), p, "it reads back as the same pattern");
    }

    #[test]
    fn the_example_patterns_load() {
        for (name, text) in [
            ("electro.toml", include_str!("../patterns/electro.toml")),
            ("glitch.toml", include_str!("../patterns/glitch.toml")),
            ("acid.toml", include_str!("../patterns/acid.toml")),
        ] {
            Pattern::from_toml(text).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }
}
