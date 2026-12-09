//! Build out/glossary.html: an auditory glossary of the words people use for
//! sounds, each with one or more sounds to play and the code that made them.
//!
//! Run:  cargo run --release --example glossary && open out/glossary.html
//!
//! Each sound is written once, inside `sound!`, which both builds it and
//! captures its source text with `stringify!`, so the snippet on the page is
//! always exactly the code that rendered the WAV next to it.
//!
//! Sounds within one term are **level-matched** before saving. Louder almost
//! always sounds "better" to our ears, so producers match levels before
//! comparing two versions of a sound; without it, "bright vs dark" would
//! partly be "loud vs quiet". Tone words (steady sounds) are matched by RMS,
//! the average loudness. Shape and movement words are matched by peak, so
//! both sounds start equally loud and differ in what happens next: matching
//! a decaying sound's *average* to a steady one would make its first hit
//! far louder.

use std::fmt::Write as _;
use std::path::Path;

use synth::drums::{clap, clap_bursts, kick};
use synth::env::adsr;
use synth::event::{key_from_name, key_to_freq};
use synth::filter::FilterMode;
use synth::fx::compressor::CompressorSettings;
use synth::fx::gate::Pattern;
use synth::fx::pump::PumpSettings;
use synth::fx::reverb::ReverbSettings;
use synth::fx::settings::FxSettings;
use synth::fx::tape::TapeMode;
use synth::lfo::{lfo, LfoShape};
use synth::noise::white_noise;
use synth::osc::{osc, saw, sine, square, transpose, triangle, Waveform};
use synth::patch::Patch;
use synth::plot::{plot_spectrum, plot_waveform};
use synth::render::render_pattern;
use synth::render::write_wav;
use synth::sequencer;
use synth::signal::{note, Ctx, Signal, SignalExt};
use synth::tempo::div;

const RATE: f32 = 48_000.0;
const OUT: &str = "out/glossary";
/// Tone words: every sound is scaled to this RMS level (about −20 dBFS) ...
const TARGET_RMS: f32 = 0.1;
/// ... unless that would push a peak past this.
const MAX_PEAK: f32 = 0.95;
/// Shape and movement words: every sound's peak is scaled to this, which
/// puts a steady saw at about the same loudness as the tone words.
const TARGET_PEAK: f32 = 0.25;

/// One sound: a label, the code that built it, the built signal, and how
/// to play the term's notes on it. Rhythm words are patterns instead (see
/// [`pattern_sound`]): already rendered, with the pattern file as their code.
struct Sound {
    label: &'static str,
    code: String,
    voice: Box<dyn Signal>,
    play: Play,
    rendered: Option<Vec<f32>>,
}

/// Rhythm sounds play this many bars at this tempo.
const PATTERN_BARS: u32 = 2;
const PATTERN_BPM: f32 = 120.0;

/// A sound that's a pattern played by the step sequencer on a patch and the
/// drums, rendered ahead of time. Its code on the page is the pattern file.
fn pattern_sound(label: &'static str, patch: &str, pattern: &str) -> Sound {
    let patch = Patch::from_toml(&std::fs::read_to_string(patch).expect("reading the patch")).unwrap().clamped();
    let p = sequencer::Pattern::from_toml(pattern).unwrap_or_else(|e| panic!("{label}: {e}"));
    let rendered = render_pattern(&patch, p, &FxSettings::default(), PATTERN_BPM, PATTERN_BARS, RATE);
    let code = pattern.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
    Sound { label, code, voice: Box::new(0.0f32), play: Play::Each(1.0), rendered: Some(rendered) }
}

/// How a sound plays the term's notes.
#[derive(Clone, Copy)]
enum Play {
    /// Each note starts fresh (envelopes retrigger) and is held for this
    /// fraction of its length: 1.0 runs into the next note, 0.3 is short
    /// and detached.
    Each(f32),
    /// One long held note that changes pitch: the gate stays open, so the
    /// envelopes never restart between notes.
    Legato,
}

/// Build a sound and keep its source text: `sound!("label", expr)`, or
/// `sound!("label", expr, Play::Legato)` to choose how it plays.
macro_rules! sound {
    ($label:expr, $voice:expr) => {
        sound!($label, $voice, Play::Each(1.0))
    };
    ($label:expr, $voice:expr, $play:expr) => {
        Sound { label: $label, code: chain(stringify!($voice)), voice: Box::new($voice), play: $play, rendered: None }
    };
}

/// Which picture explains a term best.
enum View {
    /// Which frequencies are in it: for tone words.
    Spectrum,
    /// Level over time: for envelope and movement words.
    Wave,
}

struct Term {
    name: &'static str,
    /// What people mean by the word.
    means: &'static str,
    /// What to listen for in the sounds below it.
    listen: &'static str,
    /// The notes each sound plays: (note name, seconds until the next one),
    /// then how long to let the last one ring.
    notes: &'static [(&'static str, f32)],
    tail_s: f32,
    view: View,
    sounds: Vec<Sound>,
}

struct Group {
    title: &'static str,
    intro: &'static str,
    terms: Vec<Term>,
}

fn groups() -> Vec<Group> {
    vec![Group {
        title: "Tone and brightness",
        intro: "Words for a sound's frequency content, which you can see in its spectrum: how much \
                high-frequency energy it has, and which harmonics are present.",
        terms: vec![
            Term {
                name: "bright vs dark",
                means: "How much high-frequency content a sound has. Bright sounds are full of upper harmonics; \
                        dark ones have had them filtered away.",
                listen: "The same saw note. Open, it buzzes and cuts; with the filter at 400 Hz it turns muffled, \
                         like hearing it through a wall. In the spectrum, the dark one's harmonics fall away past 400 Hz.",
                notes: &[("A3", 1.5)],
                tail_s: 0.3,
                view: View::Spectrum,
                sounds: vec![
                    sound!("bright: filter open", saw(note()).mul(adsr(0.01, 0.0, 1.0, 0.25))),
                    sound!("dark: filter at 400 Hz", saw(note()).ladder(400.0, 0.0).mul(adsr(0.01, 0.0, 1.0, 0.25))),
                ],
            },
            Term {
                name: "warm vs cold",
                means: "Warm is the most overloaded word in audio, but it usually means rich in low mids, gently \
                        rounded highs, and a little drift or movement, like analog gear. Cold means static, exact \
                        and edgy, often called sterile or digital.",
                listen: "Warm: two saws a few cents apart (they slowly drift against each other) under a gentle filter. \
                         Cold: one unfiltered square, perfectly steady.",
                notes: &[("A3", 2.5)],
                tail_s: 0.3,
                view: View::Spectrum,
                sounds: vec![
                    sound!(
                        "warm: detuned saws, gently filtered",
                        saw(note())
                            .mix(saw(note().scale(1.004)), 0.5)
                            .ladder(1200.0, 0.1)
                            .mul(adsr(0.02, 0.0, 1.0, 0.3))
                    ),
                    sound!("cold: one static square", square(note()).mul(adsr(0.01, 0.0, 1.0, 0.25))),
                ],
            },
            Term {
                name: "harsh vs smooth",
                means: "Harsh sounds have too much energy where our ears are most sensitive, roughly 2–5 kHz, and \
                        feel piercing or tiring. Smooth ones are easy to listen to for a long time.",
                listen: "Both are the same saw. The harsh one has a resonant filter peak near 3.5 kHz pushing that \
                         range forward; the smooth one is rolled off well below it. Notice the urge to turn the \
                         harsh one down.",
                notes: &[("A4", 1.5)],
                tail_s: 0.3,
                view: View::Spectrum,
                sounds: vec![
                    sound!(
                        "harsh: resonant peak at 3.5 kHz",
                        saw(note()).ladder(3500.0, 0.9).mul(adsr(0.01, 0.0, 1.0, 0.25))
                    ),
                    sound!(
                        "smooth: rolled off at 1.5 kHz",
                        saw(note()).ladder(1500.0, 0.0).mul(adsr(0.01, 0.0, 1.0, 0.25))
                    ),
                ],
            },
            Term {
                name: "bell EQ (boost and cut)",
                means: "An equalizer band that turns one region of the spectrum up (a boost) or down (a cut), shaped \
                        like a bell around its frequency; Q sets how narrow. Engineers mostly cut to fix things (boxy \
                        around 300–500 Hz, honky near 1 kHz, harsh whistles higher up) and boost broadly to flatter. \
                        To find a problem, boost a narrow band a lot and sweep it until the problem jumps out, then \
                        cut it there.",
                listen: "A bright saw chord: flat; a broad +9 dB at 1 kHz (honky, nasal, like a megaphone); −9 dB at \
                         400 Hz (less boxy: clearer, a little thinner); a narrow +12 dB at 1 kHz (one ringing \
                         whistle); a narrow boost swept from 200 Hz up to 5 kHz. Watch the hump or dip in the spectra.",
                notes: &[("C3", 3.5)],
                tail_s: 0.3,
                view: View::Spectrum,
                sounds: vec![
                    sound!("flat", saw(note())
                            .add(saw(note().scale(1.2599)))
                            .add(saw(note().scale(1.4983)))
                            .ladder(6000.0, 0.0).mul(adsr(0.01, 0.0, 1.0, 0.3))),
                    sound!("+9 dB at 1 kHz, Q 1: honky", saw(note())
                            .add(saw(note().scale(1.2599)))
                            .add(saw(note().scale(1.4983)))
                            .ladder(6000.0, 0.0).bell(1000.0, 9.0, 1.0).mul(adsr(0.01, 0.0, 1.0, 0.3))),
                    sound!("−9 dB at 400 Hz, Q 1.5: less boxy", saw(note())
                            .add(saw(note().scale(1.2599)))
                            .add(saw(note().scale(1.4983)))
                            .ladder(6000.0, 0.0).bell(400.0, -9.0, 1.5).mul(adsr(0.01, 0.0, 1.0, 0.3))),
                    sound!("+12 dB at 1 kHz, Q 10: a whistle", saw(note())
                            .add(saw(note().scale(1.2599)))
                            .add(saw(note().scale(1.4983)))
                            .ladder(6000.0, 0.0).bell(1000.0, 12.0, 10.0).mul(adsr(0.01, 0.0, 1.0, 0.3))),
                    sound!(
                        "a narrow boost, swept",
                        saw(note())
                            .add(saw(note().scale(1.2599)))
                            .add(saw(note().scale(1.4983)))
                            .ladder(6000.0, 0.0)
                            .bell(transpose(200.0, adsr(3.5, 0.0, 1.0, 0.1).scale(4.6)), 12.0, 6.0)
                            .mul(adsr(0.01, 0.0, 1.0, 0.3)),
                        Play::Legato
                    ),
                ],
            },
            Term {
                name: "hollow",
                means: "A sound missing its even harmonics: it sounds woody, reedy or clarinet-like, as if \
                        it has a hole in the middle.",
                listen: "A square has only odd harmonics (1st, 3rd, 5th, ...). A saw has all of them. In the \
                         spectra, every other spike is missing from the square.",
                notes: &[("A3", 1.5)],
                tail_s: 0.3,
                view: View::Spectrum,
                sounds: vec![
                    sound!(
                        "hollow: square, odd harmonics only",
                        square(note()).ladder(4000.0, 0.0).mul(adsr(0.01, 0.0, 1.0, 0.25))
                    ),
                    sound!(
                        "full: saw, every harmonic",
                        saw(note()).ladder(4000.0, 0.0).mul(adsr(0.01, 0.0, 1.0, 0.25))
                    ),
                ],
            },
            Term {
                name: "thin vs fat",
                means: "Thin sounds lack low end and body, and occupy a narrow slice of the spectrum. Fat sounds \
                        are wide and heavy: several oscillators, slightly detuned, often with a sub-octave.",
                listen: "Thin: one narrow pulse, whose fundamental is weak next to its buzz. Fat: two detuned saws \
                         plus a square an octave below, through the same filter.",
                notes: &[("A2", 2.0)],
                tail_s: 0.3,
                view: View::Spectrum,
                sounds: vec![
                    sound!(
                        "thin: one narrow pulse",
                        osc(Waveform::Square { width: 0.1 }, note()).ladder(3000.0, 0.0).mul(adsr(0.01, 0.0, 1.0, 0.25))
                    ),
                    sound!(
                        "fat: detuned saws + sub-octave square",
                        saw(note())
                            .mix(saw(note().scale(1.006)), 0.5)
                            .add(square(note().scale(0.5)).scale(0.6))
                            .ladder(3000.0, 0.0)
                            .mul(adsr(0.01, 0.0, 1.0, 0.25))
                    ),
                ],
            },
            Term {
                name: "buzzy",
                means: "Lots of evenly spread harmonics with sharp edges in the waveform: the raw sound of an \
                        unfiltered synth oscillator, like a bee or an electric razor.",
                listen: "An unfiltered saw, then an unfiltered narrow pulse, which is buzzier and more nasal still. \
                         Compare with 'pure' below.",
                notes: &[("A2", 1.5)],
                tail_s: 0.3,
                view: View::Spectrum,
                sounds: vec![
                    sound!("saw", saw(note()).mul(adsr(0.01, 0.0, 1.0, 0.25))),
                    sound!("narrow pulse", osc(Waveform::Square { width: 0.1 }, note()).mul(adsr(0.01, 0.0, 1.0, 0.25))),
                ],
            },
            Term {
                name: "pure",
                means: "A single frequency with no harmonics: a sine wave. Smooth and simple, like a tuning \
                        fork or a whistle. Rare on its own in music, but the building block of everything else.",
                listen: "One spike in the spectrum and nothing else. At low volume it can be hard to tell what \
                         pitch it is, because harmonics are much of how we place a note.",
                notes: &[("A3", 1.5)],
                tail_s: 0.3,
                view: View::Spectrum,
                sounds: vec![sound!("sine", sine(note()).mul(adsr(0.01, 0.0, 1.0, 0.25)))],
            },
            Term {
                name: "breathy / airy",
                means: "A tone with some noise in it, like air escaping around a flute player's lips or a \
                        whispery voice. 'Air' also names the very top of the spectrum, above about 10 kHz.",
                listen: "A soft triangle tone with filtered noise mixed in underneath, then the same tone without it. \
                         The noise shows as a raised floor across the whole spectrum.",
                notes: &[("A4", 2.0)],
                tail_s: 0.4,
                view: View::Spectrum,
                sounds: vec![
                    sound!(
                        "breathy: tone + noise",
                        triangle(note()).mix(white_noise(7).ladder(9000.0, 0.0), 0.2).mul(adsr(0.08, 0.0, 1.0, 0.35))
                    ),
                    sound!("plain: tone alone", triangle(note()).mul(adsr(0.08, 0.0, 1.0, 0.35))),
                ],
            },
        ],
    },
    Group {
        title: "Shape over time",
        intro: "Words for how a sound changes from the moment a note starts until after it ends: its envelopes. \
                The pictures show the waveform over the whole phrase, so you can see each shape.",
        terms: vec![
            Term {
                name: "plucky",
                means: "Starts bright and dies away quickly, like a plucked string. The filter envelope does most \
                        of the work: it snaps open at the start of each note, then closes.",
                listen: "Each note pops and then darkens and fades, even though the notes are held. Compare the \
                         second sound: same notes, steady filter and level.",
                notes: &[("A2", 0.3), ("C3", 0.3), ("E3", 0.3), ("A3", 0.6)],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![
                    sound!(
                        "plucky: filter and level decay to nothing",
                        saw(note())
                            .ladder(adsr(0.002, 0.18, 0.0, 0.1).scale(4000.0).offset(200.0), 0.3)
                            .mul(adsr(0.002, 0.35, 0.0, 0.1))
                    ),
                    sound!("held: steady filter and level", saw(note()).ladder(1200.0, 0.3).mul(adsr(0.01, 0.0, 1.0, 0.1))),
                ],
            },
            Term {
                name: "punchy vs soft",
                means: "Punchy sounds hit hard at the start: an instant attack with a bright, loud first moment \
                        that quickly settles. Soft sounds fade in, with no edge at the front.",
                listen: "Four repeated notes. Punchy: each one thumps, then settles back. Soft: each one eases in \
                         over about a tenth of a second.",
                notes: &[("A2", 0.4), ("A2", 0.4), ("A2", 0.4), ("A2", 0.4)],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![
                    sound!(
                        "punchy: instant attack, bright first moment",
                        saw(note())
                            .ladder(adsr(0.001, 0.08, 0.15, 0.1).scale(5000.0).offset(300.0), 0.2)
                            .mul(adsr(0.001, 0.12, 0.6, 0.1)),
                        Play::Each(0.7)
                    ),
                    sound!(
                        "soft: slow attack, steady filter",
                        saw(note()).ladder(900.0, 0.0).mul(adsr(0.12, 0.0, 1.0, 0.2)),
                        Play::Each(0.7)
                    ),
                ],
            },
            Term {
                name: "compression",
                means: "Automatic volume control: the loud moments are turned down, so loud and quiet end up closer \
                        together, and the whole can then be turned up. It makes sounds denser, more even and louder. \
                        It only changes loudness that changes: on a steady held note it does nothing you can hear. \
                        Every finished track has been through several compressors.",
                listen: "A riff where every other note is played much more softly (a fifth of the level). Plain, the \
                         soft notes almost disappear. Compressed 10:1, they come up nearly level with the loud ones. \
                         A limiter (50:1) flattens them completely. All three are matched by their loudest moment, \
                         so you hear the quiet parts rise.",
                notes: &[
                    ("A2", 0.25),
                    ("A2", 0.25),
                    ("C3", 0.25),
                    ("A2", 0.25),
                    ("E3", 0.25),
                    ("D3", 0.25),
                    ("C3", 0.25),
                    ("G2", 0.25),
                ],
                tail_s: 0.4,
                view: View::Wave,
                sounds: vec![
                    sound!("plain: loud and soft notes", saw(note())
                            .ladder(adsr(0.002, 0.3, 0.0, 0.2).scale(3000.0).offset(300.0), 0.2)
                            .mul(adsr(0.002, 0.6, 0.0, 0.2)).mul(lfo(LfoShape::Square, 2.0).scale(0.4).offset(0.6)), Play::Each(0.9)),
                    sound!(
                        "compressed 10:1",
                        saw(note())
                            .ladder(adsr(0.002, 0.3, 0.0, 0.2).scale(3000.0).offset(300.0), 0.2)
                            .mul(adsr(0.002, 0.6, 0.0, 0.2))
                            .mul(lfo(LfoShape::Square, 2.0).scale(0.4).offset(0.6))
                            .compress(CompressorSettings { threshold_db: -24.0, ratio: 10.0, attack_ms: 1.0, release_ms: 80.0, makeup_db: 0.0 }),
                        Play::Each(0.9)
                    ),
                    sound!(
                        "limited 50:1",
                        saw(note())
                            .ladder(adsr(0.002, 0.3, 0.0, 0.2).scale(3000.0).offset(300.0), 0.2)
                            .mul(adsr(0.002, 0.6, 0.0, 0.2))
                            .mul(lfo(LfoShape::Square, 2.0).scale(0.4).offset(0.6))
                            .compress(CompressorSettings { threshold_db: -30.0, ratio: 50.0, attack_ms: 0.5, release_ms: 80.0, makeup_db: 0.0 }),
                        Play::Each(0.9)
                    ),
                ],
            },
            Term {
                name: "punch vs sustain",
                means: "Two jobs a compressor does on plucked and struck sounds, set by its attack. A fast attack \
                        clamps down at once and holds the whole note down, so its fading tail comes up toward the \
                        hit: sustain (guitarists use a compressor this way). A slow attack lets each note's first \
                        few milliseconds through before clamping, so the hit stands out from the body: punch.",
                listen: "The same riff of plucks: plain; fast attack (0.5 ms), where the notes ring on; slow attack \
                         (30 ms), where each hit jumps out and the body drops away behind it. Matched by their \
                         loudest moment.",
                notes: &[
                    ("A2", 0.25),
                    ("A2", 0.25),
                    ("C3", 0.25),
                    ("A2", 0.25),
                    ("E3", 0.25),
                    ("D3", 0.25),
                    ("C3", 0.25),
                    ("G2", 0.25),
                ],
                tail_s: 0.4,
                view: View::Wave,
                sounds: vec![
                    sound!("plain", saw(note())
                            .ladder(adsr(0.002, 0.3, 0.0, 0.2).scale(3000.0).offset(300.0), 0.2)
                            .mul(adsr(0.002, 0.6, 0.0, 0.2)), Play::Each(0.9)),
                    sound!(
                        "fast attack: sustain",
                        saw(note())
                            .ladder(adsr(0.002, 0.3, 0.0, 0.2).scale(3000.0).offset(300.0), 0.2)
                            .mul(adsr(0.002, 0.6, 0.0, 0.2))
                            .compress(CompressorSettings { threshold_db: -30.0, ratio: 8.0, attack_ms: 0.5, release_ms: 200.0, makeup_db: 0.0 }),
                        Play::Each(0.9)
                    ),
                    sound!(
                        "slow attack: punch",
                        saw(note())
                            .ladder(adsr(0.002, 0.3, 0.0, 0.2).scale(3000.0).offset(300.0), 0.2)
                            .mul(adsr(0.002, 0.6, 0.0, 0.2))
                            .compress(CompressorSettings { threshold_db: -30.0, ratio: 8.0, attack_ms: 30.0, release_ms: 200.0, makeup_db: 0.0 }),
                        Play::Each(0.9)
                    ),
                ],
            },
            Term {
                name: "snappy",
                means: "An extremely fast filter envelope: a tight 'tick' or 'blip' at the start of each note. \
                        Tight, funky basslines live here.",
                listen: "Snappy: the filter opens and shuts within 30 ms, so each note is mostly a click of \
                         brightness. Loose: the same, but the filter closes over a quarter of a second.",
                notes: &[
                    ("A2", 0.2),
                    ("A2", 0.2),
                    ("C3", 0.2),
                    ("A2", 0.2),
                    ("E3", 0.2),
                    ("A2", 0.2),
                    ("D3", 0.2),
                    ("C3", 0.2),
                ],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![
                    sound!(
                        "snappy: filter decay 30 ms",
                        saw(note())
                            .ladder(adsr(0.0005, 0.03, 0.0, 0.05).scale(6000.0).offset(150.0), 0.5)
                            .mul(adsr(0.001, 0.2, 0.3, 0.1)),
                        Play::Each(0.8)
                    ),
                    sound!(
                        "loose: filter decay 250 ms",
                        saw(note())
                            .ladder(adsr(0.0005, 0.25, 0.0, 0.05).scale(6000.0).offset(150.0), 0.5)
                            .mul(adsr(0.001, 0.2, 0.3, 0.1)),
                        Play::Each(0.8)
                    ),
                ],
            },
            Term {
                name: "percussive vs sustained",
                means: "Percussive sounds die away on their own, however long the key is held, like a drum or a \
                        piano. Sustained sounds hold steady for as long as the key is down, like an organ.",
                listen: "Both notes are held for the full 1.8 s. The percussive one has faded out well before \
                         that: its sustain level is zero.",
                notes: &[("A3", 1.8)],
                tail_s: 0.4,
                view: View::Wave,
                sounds: vec![
                    sound!("percussive: sustain 0", saw(note()).ladder(2500.0, 0.0).mul(adsr(0.002, 0.5, 0.0, 0.3))),
                    sound!("sustained: sustain 1", saw(note()).ladder(2500.0, 0.0).mul(adsr(0.01, 0.0, 1.0, 0.3))),
                ],
            },
            Term {
                name: "swell",
                means: "A sound that grows slowly into full volume: a very slow attack. Pads, strings and \
                        'reverse'-feeling builds.",
                listen: "Over a second and a half the note rises out of silence. Nothing about the tone changes, \
                         only the level.",
                notes: &[("A3", 3.0)],
                tail_s: 0.6,
                view: View::Wave,
                sounds: vec![sound!(
                    "attack 1.5 s",
                    saw(note()).mix(saw(note().scale(1.004)), 0.5).ladder(1500.0, 0.0).mul(adsr(1.5, 0.0, 1.0, 0.6))
                )],
            },
            Term {
                name: "transient / click",
                means: "The transient is the first few milliseconds of a sound, where most of its punch and \
                        character lives. An instant start or stop makes a click: the waveform jumps.",
                listen: "Pure sines, so there's nothing to hide the click behind. The first is switched on and off \
                         instantly (a square LFO used as an on/off switch, in time with the notes), and ticks at \
                         every start and stop. With 10 ms fades instead, the ticks are gone.",
                notes: &[("Bb3", 0.5), ("Bb3", 0.5), ("Bb3", 0.5)],
                tail_s: 0.2,
                view: View::Wave,
                sounds: vec![
                    sound!(
                        "switched instantly: clicks",
                        sine(note()).mul(lfo(LfoShape::Square, 2.0).offset(1.0).scale(0.5)),
                        Play::Each(0.5)
                    ),
                    sound!(
                        "10 ms attack and release: clean",
                        sine(note()).mul(adsr(0.01, 0.0, 1.0, 0.01)),
                        Play::Each(0.5)
                    ),
                ],
            },
            Term {
                name: "tail / ring-out",
                means: "What a sound does after you let go of the key: the release. A long tail rings on and \
                        blurs into what follows; a short one stops dead.",
                listen: "Both notes are held for only 0.4 s. One stops almost immediately; the other fades over \
                         one and a half seconds.",
                notes: &[("A3", 0.4)],
                tail_s: 1.8,
                view: View::Wave,
                sounds: vec![
                    sound!("short release: 50 ms", saw(note()).ladder(2000.0, 0.0).mul(adsr(0.005, 0.0, 1.0, 0.05))),
                    sound!("long release: 1.5 s", saw(note()).ladder(2000.0, 0.0).mul(adsr(0.005, 0.0, 1.0, 1.5))),
                ],
            },
            Term {
                name: "reverb (room vs hall)",
                means: "The wash of echoes off a space's walls, too dense to hear one by one, fading away: how we hear \
                        a room's size. Small rooms answer quickly and briefly; halls late and for seconds. Damping is \
                        how fast the highs fade (soft, curtained spaces sound darker); pre-delay is a gap before the \
                        reverb begins, which keeps the hit itself clear. Almost everything in a mix gets some.",
                listen: "Three claps: dry, as if in no space at all; in a small room; in a big hall; the same hall heavily \
                         damped, darker and softer; and the hall with 80 ms of pre-delay, where the clap stands clear \
                         before its echo blooms.",
                notes: &[("C3", 1.0), ("C3", 1.0), ("C3", 1.0)],
                tail_s: 2.5,
                view: View::Wave,
                sounds: vec![
                    sound!("dry", clap()),
                    sound!("small room", clap().reverb(ReverbSettings { mix: 0.35, size: 0.2, damping: 0.5, predelay_ms: 0.0 })),
                    sound!("big hall", clap().reverb(ReverbSettings { mix: 0.45, size: 0.9, damping: 0.3, predelay_ms: 25.0 })),
                    sound!("big hall, damped: darker", clap().reverb(ReverbSettings { mix: 0.45, size: 0.9, damping: 1.0, predelay_ms: 25.0 })),
                    sound!("big hall, 80 ms pre-delay", clap().reverb(ReverbSettings { mix: 0.45, size: 0.9, damping: 0.3, predelay_ms: 80.0 })),
                ],
            },
            Term {
                name: "staccato vs legato",
                means: "Staccato: short, detached notes with gaps between them. Legato: notes joined smoothly, \
                        each one flowing into the next with no gap and no fresh attack.",
                listen: "The same line and the same sound. Staccato holds each note for about a third of its time. \
                         Legato keeps the key down throughout and just changes pitch, so the envelope never restarts.",
                notes: &[("A3", 0.3), ("E4", 0.3), ("D4", 0.3), ("C4", 0.3), ("B3", 0.3), ("A3", 0.6)],
                tail_s: 0.2,
                view: View::Wave,
                sounds: vec![
                    sound!(
                        "staccato: each note short",
                        saw(note()).ladder(1800.0, 0.2).mul(adsr(0.005, 0.0, 1.0, 0.05)),
                        Play::Each(0.35)
                    ),
                    sound!(
                        "legato: joined, no retrigger",
                        saw(note()).ladder(1800.0, 0.2).mul(adsr(0.005, 0.0, 1.0, 0.05)),
                        Play::Legato
                    ),
                ],
            },
        ],
    },
    Group {
        title: "Movement",
        intro: "Words for sounds that change while a note is held, usually because an LFO (a slow oscillator) \
                is moving the pitch, the volume, or the filter.",
        terms: vec![
            Term {
                name: "static vs evolving",
                means: "A static sound stays exactly the same while held. An evolving one keeps changing, which \
                        keeps long notes interesting; pads and drones depend on it.",
                listen: "Both are the same detuned saws. In the evolving one, a slow LFO sweeps the filter between \
                         300 Hz and 2.4 kHz every five seconds.",
                notes: &[("A2", 5.0)],
                tail_s: 0.4,
                view: View::Wave,
                sounds: vec![
                    sound!(
                        "static: fixed filter",
                        saw(note()).mix(saw(note().scale(1.004)), 0.5).ladder(900.0, 0.3).mul(adsr(0.05, 0.0, 1.0, 0.4))
                    ),
                    sound!(
                        "evolving: slow LFO on the cutoff",
                        saw(note())
                            .mix(saw(note().scale(1.004)), 0.5)
                            .ladder(transpose(300.0, lfo(LfoShape::Triangle, 0.2).scale(1.5).offset(1.5)), 0.3)
                            .mul(adsr(0.05, 0.0, 1.0, 0.4))
                    ),
                ],
            },
            Term {
                name: "vibrato",
                means: "A gentle, regular wobble in pitch, the way singers and violinists add warmth to a held \
                        note.",
                listen: "The pitch swings a quarter of a semitone either way, five and a half times a second.",
                notes: &[("A4", 2.5)],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![sound!(
                    "pitch LFO, 5.5 Hz",
                    saw(transpose(note(), lfo(LfoShape::Sine, 5.5).scale(0.02))).ladder(3000.0, 0.0).mul(adsr(
                        0.01, 0.0, 1.0, 0.3
                    ))
                )],
            },
            Term {
                name: "tremolo",
                means: "A regular wobble in volume. (Guitar amps often label this 'vibrato', which adds to the \
                        confusion.)",
                listen: "The level swings between 40% and 100% six times a second; the pitch stays put. The \
                         waveform picture shows the pulsing outline.",
                notes: &[("A3", 2.5)],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![sound!(
                    "volume LFO, 6 Hz",
                    saw(note())
                        .ladder(3000.0, 0.0)
                        .mul(lfo(LfoShape::Sine, 6.0).scale(0.3).offset(0.7))
                        .mul(adsr(0.01, 0.0, 1.0, 0.3))
                )],
            },
            Term {
                name: "wobble / wub",
                means: "An LFO opening and closing a resonant filter on a bass note, in time with the music: \
                        the signature of dubstep.",
                listen: "4 wobbles a second, which is eighth notes at 120 BPM. Producers speed the rate up and \
                         down in time with the beat to make rhythms.",
                notes: &[("A1", 4.0)],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![sound!(
                    "filter LFO at 4 Hz",
                    saw(note())
                        .mix(saw(note().scale(1.005)), 0.5)
                        .ladder(transpose(150.0, lfo(LfoShape::Sine, 4.0).scale(1.5).offset(1.5)), 0.6)
                        .mul(adsr(0.01, 0.0, 1.0, 0.3))
                )],
            },
            Term {
                name: "sweep",
                means: "Moving the filter cutoff steadily across a wide range, usually upward to build tension \
                        before a drop, or downward to wind energy back.",
                listen: "The cutoff rises from 100 Hz to 6.4 kHz over four seconds: from muffled to wide open.",
                notes: &[("A2", 4.0)],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![sound!(
                    "cutoff 100 Hz to 6.4 kHz",
                    saw(note())
                        .ladder(transpose(100.0, lfo(LfoShape::Saw, 0.25).scale(3.0).offset(3.0)), 0.3)
                        .mul(adsr(0.01, 0.0, 1.0, 0.3))
                )],
            },
            Term {
                name: "beating / shimmer",
                means: "Two nearly identical pitches drifting in and out of step, which makes the sound pulse or \
                        shimmer. The basis of 'detune', chorus effects, and much of what makes analog synths \
                        sound alive.",
                listen: "One saw, then two saws 5 cents apart. The pair swells and thins about once a second, \
                         and sounds wider and livelier.",
                notes: &[("A3", 3.0)],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![
                    sound!("one saw", saw(note()).ladder(2500.0, 0.0).mul(adsr(0.01, 0.0, 1.0, 0.3))),
                    sound!(
                        "two saws, 5 cents apart",
                        saw(note()).mix(saw(note().scale(1.003)), 0.5).ladder(2500.0, 0.0).mul(adsr(0.01, 0.0, 1.0, 0.3))
                    ),
                ],
            },
            Term {
                name: "glide / portamento",
                means: "Sliding from one note's pitch to the next instead of jumping, like a trombone or a singer \
                        scooping between notes.",
                listen: "The same legato line, without and with a 150 ms glide on the pitch.",
                notes: &[("A2", 0.4), ("A3", 0.4), ("E3", 0.4), ("G3", 0.4), ("A2", 0.8)],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![
                    sound!(
                        "no glide: pitch jumps",
                        saw(note()).ladder(1500.0, 0.3).mul(adsr(0.01, 0.0, 1.0, 0.2)),
                        Play::Legato
                    ),
                    sound!(
                        "glide 150 ms: pitch slides",
                        saw(note().glide(0.15)).ladder(1500.0, 0.3).mul(adsr(0.01, 0.0, 1.0, 0.2)),
                        Play::Legato
                    ),
                ],
            },
            Term {
                name: "sample & hold",
                means: "A new random value several times a second, held steady in between, usually sent to the \
                        filter. The classic 'computer thinking' bleep sound of old sci-fi.",
                listen: "Eight random filter settings a second on one held note.",
                notes: &[("A3", 4.0)],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![sound!(
                    "random cutoff, 8 times a second",
                    square(note())
                        .ladder(lfo(LfoShape::SampleHold, 8.0).scale(1500.0).offset(1800.0), 0.7)
                        .mul(adsr(0.01, 0.0, 1.0, 0.3))
                )],
            },
        ],
    },
    Group {
        title: "Filter character",
        intro: "Words for what the filter itself adds, especially its resonance: the peak it makes at the cutoff \
                frequency.",
        terms: vec![
            Term {
                name: "low-pass vs high-pass vs band-pass",
                means: "The three things a filter can keep. A low-pass keeps what's below the cutoff: the classic \
                        synth filter, warm and dark as it closes. A high-pass keeps what's above: thin, small and \
                        tinny, and the usual way to clear the low end so a bass has room. A band-pass keeps a band \
                        around the cutoff: the telephone, radio or bullhorn sound.",
                listen: "The same saw through the same ladder at 800 Hz, three ways. In the spectra: the low-pass \
                         keeps the left (low) side, the high-pass the right, the band-pass a hump in the middle.",
                notes: &[("A2", 2.0)],
                tail_s: 0.3,
                view: View::Spectrum,
                sounds: vec![
                    sound!("low-pass", saw(note()).ladder_mode(800.0, 0.0, FilterMode::Lowpass).mul(adsr(0.01, 0.0, 1.0, 0.25))),
                    sound!("high-pass", saw(note()).ladder_mode(800.0, 0.0, FilterMode::Highpass).mul(adsr(0.01, 0.0, 1.0, 0.25))),
                    sound!("band-pass", saw(note()).ladder_mode(800.0, 0.0, FilterMode::Bandpass).mul(adsr(0.01, 0.0, 1.0, 0.25))),
                ],
            },
            Term {
                name: "wah",
                means: "A resonant band-pass whose cutoff sweeps up and down, so a narrow band of the sound moves \
                        between low and high: it sounds like a voice saying 'wah' (or 'wow'). The guitar wah pedal \
                        is exactly this, swept by foot.",
                listen: "A held saw through a resonant band-pass, its cutoff swept between about 350 Hz and 2.8 kHz by \
                         a slow LFO, then a faster one.",
                notes: &[("A2", 3.0)],
                tail_s: 0.3,
                view: View::Spectrum,
                sounds: vec![
                    sound!(
                        "slow wah",
                        saw(note())
                            .ladder_mode(transpose(1000.0, lfo(LfoShape::Sine, 0.7).scale(1.5)), 0.7, FilterMode::Bandpass)
                            .mul(adsr(0.01, 0.0, 1.0, 0.25))
                    ),
                    sound!(
                        "fast wah",
                        saw(note())
                            .ladder_mode(transpose(1000.0, lfo(LfoShape::Sine, 4.0).scale(1.5)), 0.7, FilterMode::Bandpass)
                            .mul(adsr(0.01, 0.0, 1.0, 0.25))
                    ),
                ],
            },
            Term {
                name: "high-pass build-up",
                means: "A high-pass cutoff rising slowly over several bars, draining the bass and warmth out of the \
                        music until only a thin, fizzy top is left, building tension. Then at the drop the filter \
                        snaps open and the low end crashes back in. Used in nearly every dance track.",
                listen: "A chord held for four seconds while a high-pass climbs from 60 Hz to 4 kHz: full, then \
                         thinner and thinner. Compare a low-pass falling the same way, which goes dark and muffled \
                         instead of thin.",
                notes: &[("C3", 4.0)],
                tail_s: 0.3,
                view: View::Spectrum,
                sounds: vec![
                    sound!(
                        "high-pass rising: thinner",
                        saw(note())
                            .add(saw(note().scale(1.2599)))
                            .add(saw(note().scale(1.4983)))
                            .ladder_mode(transpose(60.0, adsr(4.0, 0.0, 1.0, 0.1).scale(6.0)), 0.3, FilterMode::Highpass)
                            .mul(adsr(0.01, 0.0, 1.0, 0.25))
                    ),
                    sound!(
                        "low-pass falling: darker",
                        saw(note())
                            .add(saw(note().scale(1.2599)))
                            .add(saw(note().scale(1.4983)))
                            .ladder_mode(transpose(12000.0, adsr(4.0, 0.0, 1.0, 0.1).scale(-6.0)), 0.3, FilterMode::Lowpass)
                            .mul(adsr(0.01, 0.0, 1.0, 0.25))
                    ),
                ],
            },
            Term {
                name: "resonant vs flat",
                means: "Resonance boosts the frequencies right at the cutoff, making a vocal, whistling peak that \
                        rides along as the filter moves. With none, the filter just darkens the sound.",
                listen: "The same upward sweep, without and with resonance. The resonant one sings a rising note \
                         of its own on top of the saw.",
                notes: &[("A2", 4.0)],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![
                    sound!(
                        "flat: resonance 0",
                        saw(note())
                            .ladder(transpose(100.0, lfo(LfoShape::Saw, 0.25).scale(3.0).offset(3.0)), 0.0)
                            .mul(adsr(0.01, 0.0, 1.0, 0.3))
                    ),
                    sound!(
                        "resonant: resonance 0.85",
                        saw(note())
                            .ladder(transpose(100.0, lfo(LfoShape::Saw, 0.25).scale(3.0).offset(3.0)), 0.85)
                            .mul(adsr(0.01, 0.0, 1.0, 0.3))
                    ),
                ],
            },
            Term {
                name: "squelchy / acid",
                means: "A bassline through a strongly resonant filter with a quick envelope on each note, so every \
                        note 'squelches'. The sound of acid house, from the TB-303 bass machine.",
                listen: "A sixteenth-note line with a short slide between notes. Then the same line with the \
                         resonance off: the squelch is almost all resonance.",
                notes: &[
                    ("A1", 0.125),
                    ("A1", 0.125),
                    ("A2", 0.125),
                    ("A1", 0.125),
                    ("C2", 0.125),
                    ("A1", 0.125),
                    ("G1", 0.125),
                    ("A1", 0.125),
                    ("A1", 0.125),
                    ("A2", 0.125),
                    ("A1", 0.125),
                    ("E2", 0.125),
                    ("D2", 0.125),
                    ("A1", 0.125),
                    ("C2", 0.125),
                    ("G1", 0.125),
                ],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![
                    sound!(
                        "acid: resonance 0.85",
                        saw(note().glide(0.04))
                            .ladder(adsr(0.001, 0.15, 0.0, 0.05).scale(2500.0).offset(180.0), 0.85)
                            .mul(adsr(0.001, 0.0, 1.0, 0.03)),
                        Play::Each(0.5)
                    ),
                    sound!(
                        "same line, resonance 0",
                        saw(note().glide(0.04))
                            .ladder(adsr(0.001, 0.15, 0.0, 0.05).scale(2500.0).offset(180.0), 0.0)
                            .mul(adsr(0.001, 0.0, 1.0, 0.03)),
                        Play::Each(0.5)
                    ),
                ],
            },
            Term {
                name: "accent and slide (303)",
                means: "The two switches on each step of Roland's TB-303, and most of acid house's sound. An accent \
                        plays a note harder: louder, and with the filter snapping wider, a squelchy 'yow'. A slide \
                        holds a note into the next, and a mono synth glides between them without restarting: one \
                        rubbery gesture instead of two notes. In a pattern, ! accents a note and ~ slides it.",
                listen: "The same notes on patches/acid.toml, three ways: plain, every note alike; with accents, \
                         some notes jumping out brighter; with accents and slides, the line turning liquid. The code \
                         is the pattern file.",
                notes: &[],
                tail_s: 0.0,
                view: View::Wave,
                sounds: vec![
                    pattern_sound(
                        "plain",
                        "patches/acid.toml",
                        r#"kick       = "X... x... X... x..."
                           closed_hat = "..x. ..x. ..x. ..xx"
                           notes      = "A1 A1 A2 G2   A1 . C2 D2   A1 A2 . A1   C2 D2 A1 .""#,
                    ),
                    pattern_sound(
                        "with accents (!)",
                        "patches/acid.toml",
                        r#"kick       = "X... x... X... x..."
                           closed_hat = "..x. ..x. ..x. ..xx"
                           notes      = "A1 A1! A2 G2   A1 . C2! D2   A1 A2! . A1   C2 D2! A1 .""#,
                    ),
                    pattern_sound(
                        "with accents and slides (~)",
                        "patches/acid.toml",
                        r#"kick       = "X... x... X... x..."
                           closed_hat = "..x. ..x. ..x. ..xx"
                           notes      = "A1 A1! A2~ G2   A1 . C2!~ D2   A1 A2! . A1~   C2 D2!~ A1 .""#,
                    ),
                ],
            },
            Term {
                name: "self-oscillation",
                means: "Turn the resonance far enough and the filter rings on its own, producing a pure, whistling \
                        tone even with almost no input. Players use it as an extra oscillator.",
                listen: "Only a whisper of noise goes in; the tone you hear is the filter itself. Its pitch follows \
                         the cutoff, which here follows the note played.",
                notes: &[("A4", 0.6), ("E5", 0.6), ("A5", 1.0)],
                tail_s: 0.3,
                view: View::Spectrum,
                sounds: vec![sound!(
                    "resonance 1.05, cutoff = note",
                    white_noise(1).scale(0.01).ladder(note(), 1.05).mul(adsr(0.01, 0.0, 1.0, 0.2))
                )],
            },
        ],
    },
    Group {
        title: "Pitch, register and grit",
        intro: "Words for where a sound sits in the frequency range, how thick its pitch is, and the dirt added \
                on purpose (or by accident).",
        terms: vec![
            Term {
                name: "sub / sub-bass",
                means: "The lowest octave or so, below about 60 Hz: felt in the chest more than heard. Usually a \
                        sine an octave below the bass note.",
                listen: "Use headphones or proper speakers; laptop speakers can't play it. The second sound adds a \
                         sine an octave down, and the bass gains weight without sounding brighter.",
                notes: &[("A2", 2.0)],
                tail_s: 0.3,
                view: View::Spectrum,
                sounds: vec![
                    sound!("bass alone", saw(note()).ladder(700.0, 0.2).mul(adsr(0.01, 0.0, 1.0, 0.3))),
                    sound!(
                        "bass + sub-octave sine",
                        saw(note()).ladder(700.0, 0.2).add(sine(note().scale(0.5)).scale(0.8)).mul(adsr(
                            0.01, 0.0, 1.0, 0.3
                        ))
                    ),
                ],
            },
            Term {
                name: "detuned",
                means: "Two or more oscillators set slightly apart in pitch. A little sounds rich and wide; a lot \
                        sounds sour or out of tune, on purpose in some genres.",
                listen: "Two saws at 0, 7 and 25 cents apart (a cent is a hundredth of a semitone). At 0 they merge \
                         into one; at 7 they shimmer; at 25 they're audibly two pitches.",
                notes: &[("A3", 3.0)],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![
                    sound!(
                        "0 cents",
                        saw(note()).mix(saw(note()), 0.5).ladder(2500.0, 0.0).mul(adsr(0.01, 0.0, 1.0, 0.3))
                    ),
                    sound!(
                        "7 cents",
                        saw(note()).mix(saw(note().scale(1.00405)), 0.5).ladder(2500.0, 0.0).mul(adsr(0.01, 0.0, 1.0, 0.3))
                    ),
                    sound!(
                        "25 cents",
                        saw(note()).mix(saw(note().scale(1.01455)), 0.5).ladder(2500.0, 0.0).mul(adsr(0.01, 0.0, 1.0, 0.3))
                    ),
                ],
            },
            Term {
                name: "frequency ranges",
                means: "The names mixing engineers give to parts of the spectrum, as in 'it's muddy' (too much \
                        250–500 Hz) or 'it needs air' (more above 10 kHz).",
                listen: "A sine in the middle of each range. They are all equally loud by the numbers, but the \
                         lowest and highest sound quieter: our ears are most sensitive around 1–5 kHz.",
                notes: &[("A3", 1.2)],
                tail_s: 0.2,
                view: View::Spectrum,
                sounds: vec![
                    sound!("sub: 40 Hz", sine(40.0).mul(adsr(0.02, 0.0, 1.0, 0.2))),
                    sound!("bass: 120 Hz", sine(120.0).mul(adsr(0.02, 0.0, 1.0, 0.2))),
                    sound!("low mids, 'mud': 350 Hz", sine(350.0).mul(adsr(0.02, 0.0, 1.0, 0.2))),
                    sound!("mids: 1 kHz", sine(1000.0).mul(adsr(0.02, 0.0, 1.0, 0.2))),
                    sound!("presence: 3 kHz", sine(3000.0).mul(adsr(0.02, 0.0, 1.0, 0.2))),
                    sound!("air: 12 kHz", sine(12_000.0).mul(adsr(0.02, 0.0, 1.0, 0.2))),
                ],
            },
            Term {
                name: "aliasing / digital",
                means: "Harmonics too high for the sample rate fold back down as ghost tones that don't belong to \
                        the note: a glassy, metallic, 'cheap digital' sound. Sometimes avoided, sometimes used on \
                        purpose for lo-fi grit.",
                listen: "A saw rising six octaves. The naive one gets ghost tones sweeping downward as it climbs; \
                         the band-limited one (PolyBLEP, from step 5) stays clean.",
                notes: &[("A2", 4.0)],
                tail_s: 0.2,
                view: View::Spectrum,
                sounds: vec![
                    sound!(
                        "naive: aliases",
                        saw(transpose(note(), lfo(LfoShape::Saw, 0.25).scale(3.0).offset(3.0))).naive().mul(adsr(
                            0.01, 0.0, 1.0, 0.1
                        ))
                    ),
                    sound!(
                        "band-limited: clean",
                        saw(transpose(note(), lfo(LfoShape::Saw, 0.25).scale(3.0).offset(3.0))).mul(adsr(
                            0.01, 0.0, 1.0, 0.1
                        ))
                    ),
                ],
            },
            Term {
                name: "noisy / hiss",
                means: "Random, pitchless sound spread across the whole spectrum. On its own it's the raw material \
                        for hi-hats, snares, wind and risers; under a tone it adds grit or breath.",
                listen: "Plain noise, then a filtered saw with a little noise mixed underneath.",
                notes: &[("A3", 1.5)],
                tail_s: 0.3,
                view: View::Spectrum,
                sounds: vec![
                    sound!("noise alone", white_noise(3).mul(adsr(0.01, 0.0, 1.0, 0.3))),
                    sound!(
                        "tone + hiss",
                        saw(note()).ladder(1500.0, 0.0).mix(white_noise(3), 0.1).mul(adsr(0.01, 0.0, 1.0, 0.3))
                    ),
                ],
            },
        ],
    },
    Group {
        title: "Distortion and lo-fi",
        intro: "Words for dirt added on purpose: bending the waveform so it gains new harmonics, or making it \
                coarse. These are the first ingredients of the glitch bass we're building.",
        terms: vec![
            Term {
                name: "Reese",
                means: "Two saws slightly out of tune with each other, played low, so the bass slowly churns and \
                        phases on its own. Named after a 1988 Kevin 'Reese' Saunderson record; now the base of \
                        most drum & bass and glitch basses.",
                listen: "Two saws 20 cents apart, filtered dark. Listen for the slow sweeping motion, one every \
                         second or two, with no LFO or envelope causing it: it's just the two pitches drifting.",
                notes: &[("A1", 4.0)],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![sound!(
                    "two saws, 20 cents apart",
                    saw(note()).mix(saw(note().scale(1.0116)), 0.5).ladder(700.0, 0.2).mul(adsr(0.01, 0.0, 1.0, 0.3))
                )],
            },
            Term {
                name: "saturated / driven",
                means: "Pushed hard into something that rounds off its peaks, like an overdriven amp or tape. Adds \
                        harmonics, so the sound gets thicker, brighter and more aggressive.",
                listen: "The same dark saw, clean and then turned up 8 times into the soft clipper. The driven one \
                         is brighter even though the filter didn't move: clipping made new harmonics.",
                notes: &[("A2", 2.0)],
                tail_s: 0.3,
                view: View::Spectrum,
                sounds: vec![
                    sound!("clean", saw(note()).ladder(500.0, 0.0).mul(adsr(0.01, 0.0, 1.0, 0.3))),
                    sound!(
                        "driven: ×8 into the soft clipper",
                        saw(note()).ladder(500.0, 0.0).scale(8.0).soft_clip().mul(adsr(0.01, 0.0, 1.0, 0.3))
                    ),
                ],
            },
            Term {
                name: "bus drive / intermodulation",
                means: "Distorting several notes together, through one shaper, instead of each note on its own. \
                        The distortion then also makes new tones at the sums and differences of the notes' \
                        frequencies (intermodulation). A fifth's new tones line up with the chord; a full chord's \
                        land in between and clash, so it grinds. Distorting whole chords and whole mixes is a \
                        signature of French electro such as Justice.",
                listen: "A C major chord: clean; with each note distorted on its own (thicker, still clear); with \
                         the whole chord distorted together (gritty, grinding, rough); and a power chord, just C and \
                         G, distorted together (heavy but clean). In the spectra, the chord driven together fills in \
                         between its notes' harmonics.",
                notes: &[("C3", 2.0)],
                tail_s: 0.3,
                view: View::Spectrum,
                sounds: vec![
                    sound!(
                        "clean chord: C, E, G",
                        saw(note())
                            .add(saw(note().scale(1.2599)))
                            .add(saw(note().scale(1.4983)))
                            .ladder(1500.0, 0.0)
                            .mul(adsr(0.01, 0.0, 1.0, 0.3))
                    ),
                    sound!(
                        "each note driven alone, then mixed",
                        saw(note())
                            .ladder(1500.0, 0.0)
                            .scale(4.0)
                            .soft_clip()
                            .add(saw(note().scale(1.2599)).ladder(1500.0, 0.0).scale(4.0).soft_clip())
                            .add(saw(note().scale(1.4983)).ladder(1500.0, 0.0).scale(4.0).soft_clip())
                            .mul(adsr(0.01, 0.0, 1.0, 0.3))
                    ),
                    sound!(
                        "the whole chord driven together",
                        saw(note())
                            .add(saw(note().scale(1.2599)))
                            .add(saw(note().scale(1.4983)))
                            .ladder(1500.0, 0.0)
                            .scale(4.0)
                            .soft_clip()
                            .mul(adsr(0.01, 0.0, 1.0, 0.3))
                    ),
                    sound!(
                        "power chord (C, G) driven together",
                        saw(note())
                            .add(saw(note().scale(1.4983)))
                            .ladder(1500.0, 0.0)
                            .scale(4.0)
                            .soft_clip()
                            .mul(adsr(0.01, 0.0, 1.0, 0.3))
                    ),
                ],
            },
            Term {
                name: "soft vs hard vs fold",
                means: "Three ways to bend a wave that's been pushed past the limit. Soft clipping rounds the peaks \
                        (warm, tube-like). Hard clipping chops them flat (fuzzy, buzzy). Wavefolding reflects them \
                        back inward (hollow, vocal, metallic: the modern growl).",
                listen: "The same dark Reese, clean and then pushed 4 times into each shaper. All three add \
                         harmonics above the filter's 400 Hz cutoff; fold adds the strangest ones.",
                notes: &[("A1", 2.5)],
                tail_s: 0.3,
                view: View::Spectrum,
                sounds: vec![
                    sound!(
                        "clean",
                        saw(note()).mix(saw(note().scale(1.0116)), 0.5).ladder(400.0, 0.0).mul(adsr(0.01, 0.0, 1.0, 0.3))
                    ),
                    sound!(
                        "soft clip ×4",
                        saw(note()).mix(saw(note().scale(1.0116)), 0.5).ladder(400.0, 0.0).scale(4.0).soft_clip().mul(adsr(0.01, 0.0, 1.0, 0.3))
                    ),
                    sound!(
                        "hard clip ×4",
                        saw(note()).mix(saw(note().scale(1.0116)), 0.5).ladder(400.0, 0.0).scale(4.0).hard_clip().mul(adsr(0.01, 0.0, 1.0, 0.3))
                    ),
                    sound!(
                        "fold ×4",
                        saw(note()).mix(saw(note().scale(1.0116)), 0.5).ladder(400.0, 0.0).scale(4.0).fold().mul(adsr(0.01, 0.0, 1.0, 0.3))
                    ),
                ],
            },
            Term {
                name: "drive sweep",
                means: "Turning the drive up and down while a note plays. With a wavefolder this changes the \
                        sound's whole character, not just its loudness, which is why growl basses move the drive \
                        the way older synths moved the filter.",
                listen: "The drive into the folder rises from 1 to 11 over four seconds. At 1 it's clean; each \
                         time the peaks fold over once more, a new layer of harmonics snaps in.",
                notes: &[("A1", 4.0)],
                tail_s: 0.3,
                view: View::Spectrum,
                sounds: vec![sound!(
                    "fold, drive rising 1 → 11",
                    saw(note())
                        .mix(saw(note().scale(1.0116)), 0.5)
                        .ladder(400.0, 0.0)
                        .mul(lfo(LfoShape::Saw, 0.25).scale(5.0).offset(6.0))
                        .fold()
                        .mul(adsr(0.01, 0.0, 1.0, 0.3))
                )],
            },
            Term {
                name: "bitcrushed",
                means: "Fewer loudness steps than real audio's 65,536 (16 bits), so smooth curves become \
                        staircases. The rounding error is a fizzy, crunchy noise that follows the sound.",
                listen: "The same line at full depth, 6 bits (64 steps) and 3 bits (8 steps). The crushing comes \
                         after the envelope, so notes break up into crackle as they fade out.",
                notes: &[("A4", 0.4), ("C5", 0.4), ("E5", 0.4), ("A5", 0.8)],
                tail_s: 0.4,
                view: View::Spectrum,
                sounds: vec![
                    sound!("full depth", triangle(note()).mul(adsr(0.005, 0.3, 0.4, 0.3))),
                    sound!("6 bits", triangle(note()).mul(adsr(0.005, 0.3, 0.4, 0.3)).bitcrush(6)),
                    sound!("3 bits", triangle(note()).mul(adsr(0.005, 0.3, 0.4, 0.3)).bitcrush(3)),
                ],
            },
            Term {
                name: "downsampled",
                means: "As if the sample rate were much lower: each sample is held for a while. Harmonics fold \
                        back down as aliasing, giving a metallic, ringing, early-video-game sound.",
                listen: "The same line at the full 48 kHz, then held to 8 kHz and 2 kHz. At 2 kHz, new tones that \
                         aren't in the melody ring out against it.",
                notes: &[("A4", 0.4), ("C5", 0.4), ("E5", 0.4), ("A5", 0.8)],
                tail_s: 0.4,
                view: View::Spectrum,
                sounds: vec![
                    sound!("48 kHz", triangle(note()).mul(adsr(0.005, 0.3, 0.4, 0.3))),
                    sound!("8 kHz", triangle(note()).mul(adsr(0.005, 0.3, 0.4, 0.3)).downsample(8000.0)),
                    sound!("2 kHz", triangle(note()).mul(adsr(0.005, 0.3, 0.4, 0.3)).downsample(2000.0)),
                ],
            },
        ],
    },
    Group {
        title: "Tempo and rhythm",
        intro: "Words for sounds that keep time with the music: movement measured in note lengths instead of \
                seconds, so it stays locked to the beat at any tempo. Everything here plays at 120 BPM, where \
                a beat (a quarter note) lasts half a second.",
        terms: vec![
            Term {
                name: "tempo-synced",
                means: "An LFO (or gate, or delay) set to a note length like 1/8 instead of a rate in Hz, so it \
                        moves in time with the music. Producers write the wobble rhythm this way: quarter notes \
                        for a heavy lurch, sixteenths for chatter, triplets for a rolling swing.",
                listen: "The same bass and filter wobble at four note lengths. Each plays for one bar (four beats): \
                         4 wobbles on quarters, 8 on eighths, 16 on sixteenths, and 12 on eighth-note triplets.",
                notes: &[("A1", 2.0)],
                tail_s: 0.2,
                view: View::Wave,
                sounds: vec![
                    sound!(
                        "1/4: quarter notes",
                        saw(note())
                            .mix(saw(note().scale(1.0116)), 0.5)
                            .ladder(transpose(150.0, lfo(LfoShape::Sine, div(1, 4)).scale(1.5).offset(1.5)), 0.6)
                            .mul(adsr(0.01, 0.0, 1.0, 0.2))
                    ),
                    sound!(
                        "1/8: eighth notes",
                        saw(note())
                            .mix(saw(note().scale(1.0116)), 0.5)
                            .ladder(transpose(150.0, lfo(LfoShape::Sine, div(1, 8)).scale(1.5).offset(1.5)), 0.6)
                            .mul(adsr(0.01, 0.0, 1.0, 0.2))
                    ),
                    sound!(
                        "1/16: sixteenth notes",
                        saw(note())
                            .mix(saw(note().scale(1.0116)), 0.5)
                            .ladder(transpose(150.0, lfo(LfoShape::Sine, div(1, 16)).scale(1.5).offset(1.5)), 0.6)
                            .mul(adsr(0.01, 0.0, 1.0, 0.2))
                    ),
                    sound!(
                        "1/8t: eighth-note triplets",
                        saw(note())
                            .mix(saw(note().scale(1.0116)), 0.5)
                            .ladder(transpose(150.0, lfo(LfoShape::Sine, div(1, 8).triplet()).scale(1.5).offset(1.5)), 0.6)
                            .mul(adsr(0.01, 0.0, 1.0, 0.2))
                    ),
                ],
            },
            Term {
                name: "stutter",
                means: "A short slice of the sound grabbed and repeated in time with the music: 'b-b-b-bass'. \
                        Shortening the slice as it goes (quarter, eighth, sixteenth, thirty-second notes) makes the \
                        rising machine-gun build-up of glitch and dubstep, before everything drops back in.",
                listen: "A two-bar bass riff, then the same riff with the stutter grabbing a sixteenth on beat 3 \
                         for one beat, then a full build-up: 1/4, 1/8, 1/16, 1/32, then release for the last bar. \
                         Note that while it stutters, the riff carries on underneath and comes back in on time.",
                notes: &[
                    ("A1", 0.25),
                    ("A1", 0.25),
                    ("C2", 0.25),
                    ("A1", 0.25),
                    ("E2", 0.25),
                    ("A1", 0.25),
                    ("G1", 0.25),
                    ("A1", 0.25),
                    ("A1", 0.25),
                    ("A1", 0.25),
                    ("C2", 0.25),
                    ("A1", 0.25),
                    ("E2", 0.25),
                    ("D2", 0.25),
                    ("C2", 0.25),
                    ("G1", 0.25),
                ],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![
                    sound!(
                        "the riff, no stutter",
                        saw(note())
                            .mix(saw(note().scale(1.0116)), 0.5)
                            .ladder(adsr(0.002, 0.15, 0.0, 0.05).scale(2500.0).offset(200.0), 0.5)
                            .mul(adsr(0.002, 0.2, 0.5, 0.05)),
                        Play::Each(0.8)
                    ),
                    sound!(
                        "a 1/16 stutter for one beat",
                        saw(note())
                            .mix(saw(note().scale(1.0116)), 0.5)
                            .ladder(adsr(0.002, 0.15, 0.0, 0.05).scale(2500.0).offset(200.0), 0.5)
                            .mul(adsr(0.002, 0.2, 0.5, 0.05))
                            .stutter(&[(1.0, Some(div(1, 16))), (1.5, None)]),
                        Play::Each(0.8)
                    ),
                    sound!(
                        "build-up: 1/4, 1/8, 1/16, 1/32",
                        saw(note())
                            .mix(saw(note().scale(1.0116)), 0.5)
                            .ladder(adsr(0.002, 0.15, 0.0, 0.05).scale(2500.0).offset(200.0), 0.5)
                            .mul(adsr(0.002, 0.2, 0.5, 0.05))
                            .stutter(&[
                                (1.0, Some(div(1, 4))),
                                (1.5, Some(div(1, 8))),
                                (1.75, Some(div(1, 16))),
                                (1.875, Some(div(1, 32))),
                                (2.0, None)
                            ]),
                        Play::Each(0.8)
                    ),
                ],
            },
            Term {
                name: "tape stop",
                means: "The sound slows to a halt, like cutting the power to a tape machine or stopping a turntable \
                        by hand. Speed and pitch fall together, slowly at first and then plunging, because a \
                        recording played slower stretches every wave lower. A classic way to end a phrase or stop \
                        the music dead before a drop.",
                listen: "The riff with a tape stop on beat 4 of bar 1 (the stop takes one beat, then silence until \
                         the second bar comes back in), then a stop at the end of bar 2, holding to the end.",
                notes: &[
                    ("A1", 0.25),
                    ("A1", 0.25),
                    ("C2", 0.25),
                    ("A1", 0.25),
                    ("E2", 0.25),
                    ("A1", 0.25),
                    ("G1", 0.25),
                    ("A1", 0.25),
                    ("A1", 0.25),
                    ("A1", 0.25),
                    ("C2", 0.25),
                    ("A1", 0.25),
                    ("E2", 0.25),
                    ("D2", 0.25),
                    ("C2", 0.25),
                    ("G1", 0.25),
                ],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![
                    sound!(
                        "a tape stop on beat 4",
                        saw(note())
                            .mix(saw(note().scale(1.0116)), 0.5)
                            .ladder(adsr(0.002, 0.15, 0.0, 0.05).scale(2500.0).offset(200.0), 0.5)
                            .mul(adsr(0.002, 0.2, 0.5, 0.05))
                            .tape(&[(1.5, Some(TapeMode::Stop)), (2.0, None)]),
                        Play::Each(0.8)
                    ),
                    sound!(
                        "stopping at the end",
                        saw(note())
                            .mix(saw(note().scale(1.0116)), 0.5)
                            .ladder(adsr(0.002, 0.15, 0.0, 0.05).scale(2500.0).offset(200.0), 0.5)
                            .mul(adsr(0.002, 0.2, 0.5, 0.05))
                            .tape(&[(3.5, Some(TapeMode::Stop))]),
                        Play::Each(0.8)
                    ),
                ],
            },
            Term {
                name: "reverse",
                means: "Recorded sound played backwards. Every fade becomes a swell: a pluck's decay turns into a \
                        rising whoosh that cuts off sharply where the hit used to be. Reversing the last beat for a \
                        moment is a quick glitch fill.",
                listen: "The riff with its third beat played backwards on beat 4, then the whole second half of bar 2 \
                         reversed (the same beat twice). Each note now swells in and stops dead.",
                notes: &[
                    ("A1", 0.25),
                    ("A1", 0.25),
                    ("C2", 0.25),
                    ("A1", 0.25),
                    ("E2", 0.25),
                    ("A1", 0.25),
                    ("G1", 0.25),
                    ("A1", 0.25),
                    ("A1", 0.25),
                    ("A1", 0.25),
                    ("C2", 0.25),
                    ("A1", 0.25),
                    ("E2", 0.25),
                    ("D2", 0.25),
                    ("C2", 0.25),
                    ("G1", 0.25),
                ],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![
                    sound!(
                        "beat 3 backwards, on beat 4",
                        saw(note())
                            .mix(saw(note().scale(1.0116)), 0.5)
                            .ladder(adsr(0.002, 0.15, 0.0, 0.05).scale(2500.0).offset(200.0), 0.5)
                            .mul(adsr(0.002, 0.2, 0.5, 0.05))
                            .tape(&[(1.5, Some(TapeMode::Reverse)), (2.0, None)]),
                        Play::Each(0.8)
                    ),
                    sound!(
                        "beat 2 of bar 2, backwards twice",
                        saw(note())
                            .mix(saw(note().scale(1.0116)), 0.5)
                            .ladder(adsr(0.002, 0.15, 0.0, 0.05).scale(2500.0).offset(200.0), 0.5)
                            .mul(adsr(0.002, 0.2, 0.5, 0.05))
                            .tape(&[(3.0, Some(TapeMode::Reverse))]),
                        Play::Each(0.8)
                    ),
                ],
            },
            Term {
                name: "gate / trance gate",
                means: "The sound switched on and off in a repeating rhythm locked to the tempo, turning one long \
                        held note or chord into a rhythmic part. The chopped pads of trance, and a staple of glitch \
                        bass. Written as a pattern of steps: x starts a pulse, - holds it, . is a rest.",
                listen: "One note held for two bars at 120 BPM: plain, then chopped into straight sixteenths, then \
                         the 3-3-2 rhythm, then a pattern mixing short chops with held pulses.",
                notes: &[("A2", 4.0)],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![
                    sound!("held, no gate", saw(note())
                            .mix(saw(note().scale(1.006)), 0.5)
                            .ladder(900.0, 0.3)
                            .mul(adsr(0.01, 0.0, 1.0, 0.2))),
                    sound!(
                        "straight sixteenths",
                        saw(note())
                            .mix(saw(note().scale(1.006)), 0.5)
                            .ladder(900.0, 0.3)
                            .mul(adsr(0.01, 0.0, 1.0, 0.2))
                            .gate(&[(0.0, Pattern::parse("xxxxxxxxxxxxxxxx", div(1, 16)).ok())])
                    ),
                    sound!(
                        "3-3-2",
                        saw(note())
                            .mix(saw(note().scale(1.006)), 0.5)
                            .ladder(900.0, 0.3)
                            .mul(adsr(0.01, 0.0, 1.0, 0.2))
                            .gate(&[(0.0, Pattern::parse("x..x..x.x..x.x..", div(1, 16)).ok())])
                    ),
                    sound!(
                        "chops and held pulses",
                        saw(note())
                            .mix(saw(note().scale(1.006)), 0.5)
                            .ladder(900.0, 0.3)
                            .mul(adsr(0.01, 0.0, 1.0, 0.2))
                            .gate(&[(0.0, Pattern::parse("x-x.x--.xx.x-x.x", div(1, 16)).ok())])
                    ),
                ],
            },
            Term {
                name: "sidechain pump",
                means: "The whole mix ducking down and swelling back on every beat. In a track, a compressor on \
                        the mix is triggered by the kick drum (fed into its 'sidechain'), so each kick pushes \
                        everything else down; pushed hard, the music audibly breathes in and out. A signature of \
                        French house and electro. Depth is how far it ducks; release is how long it takes to come \
                        back.",
                listen: "A held C major chord for two bars at 120 BPM: steady; pumping on every beat; pumping \
                         twice a beat with a tight release; breathing (deep, slow to recover); and the chord \
                         distorted together, then pumped: the French electro combination.",
                notes: &[("C3", 4.0)],
                tail_s: 0.3,
                view: View::Wave,
                sounds: vec![
                    sound!("steady", saw(note())
                            .add(saw(note().scale(1.2599)))
                            .add(saw(note().scale(1.4983)))
                            .ladder(1800.0, 0.1).mul(adsr(0.01, 0.0, 1.0, 0.3))),
                    sound!(
                        "every beat: depth 0.8, release 0.6",
                        saw(note())
                            .add(saw(note().scale(1.2599)))
                            .add(saw(note().scale(1.4983)))
                            .ladder(1800.0, 0.1)
                            .mul(adsr(0.01, 0.0, 1.0, 0.3))
                            .pump(PumpSettings { rate: div(1, 4), depth: 0.8, release: 0.6 })
                    ),
                    sound!(
                        "eighths, tight: release 0.25",
                        saw(note())
                            .add(saw(note().scale(1.2599)))
                            .add(saw(note().scale(1.4983)))
                            .ladder(1800.0, 0.1)
                            .mul(adsr(0.01, 0.0, 1.0, 0.3))
                            .pump(PumpSettings { rate: div(1, 8), depth: 0.8, release: 0.25 })
                    ),
                    sound!(
                        "breathing: depth 0.9, release 0.95",
                        saw(note())
                            .add(saw(note().scale(1.2599)))
                            .add(saw(note().scale(1.4983)))
                            .ladder(1800.0, 0.1)
                            .mul(adsr(0.01, 0.0, 1.0, 0.3))
                            .pump(PumpSettings { rate: div(1, 4), depth: 0.9, release: 0.95 })
                    ),
                    sound!(
                        "driven together, then pumped",
                        saw(note())
                            .add(saw(note().scale(1.2599)))
                            .add(saw(note().scale(1.4983)))
                            .ladder(1800.0, 0.1)
                            .scale(4.0)
                            .soft_clip()
                            .mul(adsr(0.01, 0.0, 1.0, 0.3))
                            .pump(PumpSettings { rate: div(1, 4), depth: 0.8, release: 0.6 })
                    ),
                ],
            },
            Term {
                name: "sidechain compression",
                means: "A compressor on one sound that listens to another: here, on the music, listening to the kick. \
                        Every kick turns the music down for a moment, so the kick punches through clearly, and the \
                        music swells back between kicks. Pushed hard it becomes the pumping sound itself. The key \
                        signal (the kick) is only listened to; it isn't changed.",
                listen: "A held chord with a kick on every beat. Without a sidechain the chord sits on top of the kick \
                         and buries it. With one, each kick carves out its own space and the chord breathes around \
                         it. Last, the fake from the pump above, for comparison: a fixed curve, the same however \
                         hard the kick hits.",
                notes: &[("C3", 0.5), ("C3", 0.5), ("C3", 0.5), ("C3", 0.5), ("C3", 0.5), ("C3", 0.5), ("C3", 0.5), ("C3", 0.5)],
                tail_s: 0.5,
                view: View::Wave,
                sounds: vec![
                    sound!("chord and kick, no sidechain", saw(note())
                            .add(saw(note().scale(1.2599)))
                            .add(saw(note().scale(1.4983)))
                            .ladder(1800.0, 0.1)
                            .mul(adsr(0.01, 0.0, 1.0, 0.3)).add(kick())),
                    sound!(
                        "the kick ducks the chord",
                        saw(note())
                            .add(saw(note().scale(1.2599)))
                            .add(saw(note().scale(1.4983)))
                            .ladder(1800.0, 0.1)
                            .mul(adsr(0.01, 0.0, 1.0, 0.3))
                            .sidechain(kick(), CompressorSettings { threshold_db: -30.0, ratio: 10.0, attack_ms: 1.0, release_ms: 150.0, makeup_db: 0.0 })
                            .add(kick())
                    ),
                    sound!(
                        "the fake: a pump on the chord",
                        saw(note())
                            .add(saw(note().scale(1.2599)))
                            .add(saw(note().scale(1.4983)))
                            .ladder(1800.0, 0.1)
                            .mul(adsr(0.01, 0.0, 1.0, 0.3))
                            .pump(PumpSettings { rate: div(1, 4), depth: 0.8, release: 0.6 })
                            .add(kick())
                    ),
                ],
            },
            Term {
                name: "four on the floor",
                means: "A kick drum on every beat, steady as a heartbeat: the foundation of disco, house, techno and \
                        French electro. Claps or snares on beats 2 and 4 and hi-hats between the beats complete the \
                        classic groove. Written on a 16-step grid, the kick is on steps 1, 5, 9 and 13.",
                listen: "The kick alone on every beat; then with claps on 2 and 4 and hats on the off-beats; then with \
                         a bass line. Played by the step sequencer on patches/bass.toml; the code is the pattern file.",
                notes: &[],
                tail_s: 0.0,
                view: View::Wave,
                sounds: vec![
                    pattern_sound("the kick on every beat", "patches/bass.toml", r#"kick = "X... x... X... x...""#),
                    pattern_sound(
                        "with claps and hats",
                        "patches/bass.toml",
                        r#"kick       = "X... x... X... x..."
                           clap       = ".... X... .... X..."
                           closed_hat = "..x. ..x. ..x. ..x.""#,
                    ),
                    pattern_sound("with a bass line", "patches/bass.toml", include_str!("../patterns/electro.toml")),
                ],
            },
            Term {
                name: "half-time",
                means: "The same tempo, felt half as fast: the snare moves from beats 2 and 4 to beat 3 alone, and the \
                        kick thins out, so the backbeat comes once a bar instead of twice. Heavy and laid back; \
                        the feel of glitch hop, dubstep and trap, where the hi-hats often keep the full speed.",
                listen: "Both at 120 BPM with hats in sixteenths. Normal time: snare on 2 and 4. Half-time: snare on 3, \
                         kick only on 1 and before 3. The tempo hasn't changed; the feel has.",
                notes: &[],
                tail_s: 0.0,
                view: View::Wave,
                sounds: vec![
                    pattern_sound(
                        "normal time: snare on 2 and 4",
                        "patches/bass.toml",
                        r#"kick       = "X... .... X.x. ...."
                           snare      = ".... X... .... X..."
                           closed_hat = "x.x. x.x. x.x. x.x.""#,
                    ),
                    pattern_sound(
                        "half-time: snare on 3",
                        "patches/bass.toml",
                        r#"kick       = "X... .... ..x. x..."
                           snare      = ".... .... X... ...."
                           closed_hat = "x.x. x.x. x.x. x.x.""#,
                    ),
                ],
            },
            Term {
                name: "retrigger / key sync",
                means: "Whether an LFO restarts its cycle at every new note. Free-running, it carries on through \
                        the notes, so each note catches it somewhere different. Retriggered, every note starts its \
                        movement from the top, so the wobble lines up with your playing.",
                listen: "Four notes played slightly unevenly, with a quarter-note wobble. Free: the notes land at \
                         random points in the wobble, so they all start differently. Retriggered: every note opens \
                         the same way.",
                notes: &[("A1", 0.7), ("A1", 0.45), ("C2", 0.85), ("A1", 0.6)],
                tail_s: 0.2,
                view: View::Wave,
                sounds: vec![
                    sound!(
                        "free-running",
                        saw(note())
                            .ladder(transpose(150.0, lfo(LfoShape::Sine, div(1, 4)).scale(1.5).offset(1.5)), 0.6)
                            .mul(adsr(0.005, 0.0, 1.0, 0.05)),
                        Play::Each(0.9)
                    ),
                    sound!(
                        "retriggered",
                        saw(note())
                            .ladder(transpose(150.0, lfo(LfoShape::Sine, div(1, 4)).retrigger().scale(1.5).offset(1.5)), 0.6)
                            .mul(adsr(0.005, 0.0, 1.0, 0.05)),
                        Play::Each(0.9)
                    ),
                ],
            },
        ],
    },
        Group {
            title: "Drums",
            intro: "Drum machines like Roland's TR-808 and TR-909 built every drum from synth parts: oscillators, \
                    noise, filters and envelopes. These are the drums of `synth drums`, each built up from its parts.",
            terms: vec![
                Term {
                    name: "kick",
                    means: "The bass drum: a low boom with a punch at the front. Synthesized, it's a sine whose pitch \
                            dives from high to low in a few dozen milliseconds, like a drum skin that's tightest the \
                            instant it's struck. The dive is the punch; the low sine left over is the boom.",
                    listen: "A plain 48 Hz sine with a decay: a dull thud. With the pitch dive from 158 Hz: the punch \
                             appears. With a tiny burst of high noise on top: the beater's click, which helps a kick \
                             cut through on small speakers.",
                    notes: &[("C2", 0.5), ("C2", 0.5), ("C2", 0.5), ("C2", 0.5)],
                    tail_s: 0.5,
                    view: View::Wave,
                    sounds: vec![
                        sound!("a sine that decays: a thud", sine(48.0).mul(adsr(0.0, 0.45, 0.0, 0.1))),
                        sound!(
                            "with the pitch dive: punch",
                            sine(adsr(0.0, 0.25, 0.0, 0.25).scale(110.0).offset(48.0)).mul(adsr(0.0, 0.45, 0.0, 0.1))
                        ),
                        sound!(
                            "with a click on top",
                            sine(adsr(0.0, 0.25, 0.0, 0.25).scale(110.0).offset(48.0))
                                .mul(adsr(0.0, 0.45, 0.0, 0.1))
                                .add(white_noise(1).highpass(2000.0).mul(adsr(0.0, 0.006, 0.0, 0.006)).scale(0.3))
                        ),
                    ],
                },
                Term {
                    name: "snare",
                    means: "A drum with wires stretched across its bottom skin. Synthesized in two layers: a short \
                            pitched body (the shell ringing) and a longer burst of bright noise (the wires rattling).",
                    listen: "The body alone: a pitched tock. The wires alone: a hiss. Together: a snare.",
                    notes: &[("C2", 0.5), ("C2", 0.5), ("C2", 0.5), ("C2", 0.5)],
                    tail_s: 0.3,
                    view: View::Wave,
                    sounds: vec![
                        sound!(
                            "body: a falling triangle",
                            triangle(adsr(0.0, 0.03, 0.0, 0.03).scale(60.0).offset(180.0)).mul(adsr(0.0, 0.12, 0.0, 0.05))
                        ),
                        sound!("wires: bright noise", white_noise(2).highpass(1500.0).mul(adsr(0.0, 0.18, 0.0, 0.05))),
                        sound!(
                            "both: a snare",
                            triangle(adsr(0.0, 0.03, 0.0, 0.03).scale(60.0).offset(180.0))
                                .mul(adsr(0.0, 0.12, 0.0, 0.05))
                                .scale(0.6)
                                .add(white_noise(2).highpass(1500.0).mul(adsr(0.0, 0.18, 0.0, 0.05)).scale(0.7))
                        ),
                    ],
                },
                Term {
                    name: "clap",
                    means: "Hands clapping: a band of noise. Several hands never land at exactly the same moment, so \
                            a clap is a few bursts a few milliseconds apart, then a short ring. That smear is what \
                            makes it a clap and not a click.",
                    listen: "One burst of the noise band: a click. Three bursts 11 ms apart with a ringing tail: a clap.",
                    notes: &[("C2", 0.5), ("C2", 0.5), ("C2", 0.5), ("C2", 0.5)],
                    tail_s: 0.3,
                    view: View::Wave,
                    sounds: vec![
                        sound!(
                            "one burst: a click",
                            white_noise(3).highpass(900.0).ladder(2500.0, 0.2).mul(adsr(0.0, 0.06, 0.0, 0.05))
                        ),
                        sound!(
                            "three bursts: a clap",
                            white_noise(3).highpass(900.0).ladder(2500.0, 0.2).mul(clap_bursts())
                        ),
                    ],
                },
                Term {
                    name: "hi-hat (closed / open)",
                    means: "Two cymbals clamped together on a stand. Synthesized as noise with everything but the very \
                            top removed by a high-pass filter. Closed is a short tick; open rings on. On a kit, \
                            closing the hat cuts off the open ring (a choke), and drum machines copy that.",
                    listen: "Closed: short ticks. Open: a longer sizzle. In `synth drums`, play an open hat then a \
                             closed one to hear the choke.",
                    notes: &[("C2", 0.5), ("C2", 0.5), ("C2", 0.5), ("C2", 0.5)],
                    tail_s: 0.5,
                    view: View::Spectrum,
                    sounds: vec![
                        sound!("closed", white_noise(4).highpass(7000.0).mul(adsr(0.0, 0.05, 0.0, 0.03))),
                        sound!("open", white_noise(5).highpass(6000.0).mul(adsr(0.0, 0.45, 0.0, 0.04))),
                    ],
                },
            ],
        },
    ]
}

/// Lay out captured source text as a builder chain, one `.method(...)` per
/// line when it's too long for one, the way rustfmt would. `stringify!`
/// keeps the tokens but not the layout.
fn chain(src: &str) -> String {
    let flat = src.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.len() <= 70 {
        return flat;
    }
    let mut out = String::new();
    let mut depth = 0;
    for (i, c) in flat.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '.' if depth == 0 && flat[i + 1..].starts_with(char::is_alphabetic) => out.push_str("\n    "),
            _ => {}
        }
        out.push(c);
    }
    out
}

/// Play a term's notes through a sound, one after another.
fn render(term: &Term, sound: &mut Sound) -> Vec<f32> {
    if let Some(samples) = &sound.rendered {
        return samples.clone();
    }
    let mut ctx = Ctx::new(RATE);
    let mut out = Vec::new();
    for (i, &(name, length_s)) in term.notes.iter().enumerate() {
        ctx.freq = key_to_freq(key_from_name(name).unwrap_or_else(|| panic!("bad note name {name}")));
        let (held_s, retrigger) = match sound.play {
            Play::Each(fraction) => (length_s * fraction, true),
            Play::Legato => (length_s, i == 0),
        };
        let (length, held) = ((length_s * RATE).round() as usize, (held_s * RATE).round() as usize);
        for j in 0..length {
            ctx.trigger = retrigger && j == 0;
            ctx.gate = j < held;
            out.push(sound.voice.next(&ctx));
        }
    }
    ctx.gate = false;
    out.extend((0..(term.tail_s * RATE).round() as usize).map(|_| sound.voice.next(&ctx)));
    out
}

/// "A3 for 1.5 s", or a summary for longer lines.
fn describe(notes: &[(&str, f32)]) -> String {
    if notes.len() <= 3 {
        notes.iter().map(|(n, s)| format!("{n} for {s} s")).collect::<Vec<_>>().join(", then ")
    } else {
        let total: f32 = notes.iter().map(|(_, s)| s).sum();
        format!("a {}-note line over {total:.1} s", notes.len())
    }
}

/// Color a snippet for the page: functions (where signals come from),
/// methods (the patch cables between them), numbers, and type names. A
/// tiny hand-rolled highlighter is enough, since snippets are single
/// expressions.
fn highlight(code: &str) -> String {
    let chars: Vec<char> = code.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let start = i;
        let c = chars[i];
        let class = if c.is_ascii_digit() {
            // 20_000.0, 1.004: digits, underscores, and a dot followed by a digit.
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric()
                    || chars[i] == '_'
                    || (chars[i] == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit)))
            {
                i += 1;
            }
            Some("n")
        } else if c.is_alphabetic() || c == '_' {
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            if c.is_uppercase() {
                Some("t")
            } else if chars.get(i) == Some(&'(') {
                Some(if start > 0 && chars[start - 1] == '.' { "m" } else { "f" })
            } else {
                None
            }
        } else {
            i += 1;
            None
        };
        let text = escape(&chars[start..i].iter().collect::<String>());
        match class {
            Some(class) => write!(out, "<span class={class}>{text}</span>").unwrap(),
            None => out.push_str(&text),
        }
    }
    out
}

/// Scale to the target level for the term's kind (see the module docs).
///
/// RMS is measured around the average, not around zero: a narrow pulse
/// spends most of its time at −1, so it sits off-center (a **DC offset**).
/// That offset is silent, and counting it would make the pulse quieter than
/// everything it's compared with.
fn match_level(samples: &mut [f32], view: &View) {
    let n = samples.len() as f32;
    let mean = samples.iter().sum::<f32>() / n;
    let rms = (samples.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / n).sqrt();
    let peak = samples.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    if peak > 0.0 {
        let gain = match view {
            View::Spectrum => (TARGET_RMS / rms).min(MAX_PEAK / peak),
            View::Wave => TARGET_PEAK / peak,
        };
        samples.iter_mut().for_each(|x| *x *= gain);
    }
}

fn slug(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn main() -> anyhow::Result<()> {
    std::fs::create_dir_all(OUT)?;
    let mut html = String::from(HEAD);
    let mut count = 0;
    let mut groups = groups();

    // Table of contents.
    html.push_str("<nav>");
    for g in &groups {
        let links: Vec<String> =
            g.terms.iter().map(|t| format!("<a href=\"#{}\">{}</a>", slug(t.name), escape(t.name))).collect();
        writeln!(html, "<p><b>{}</b> · {}</p>", escape(g.title), links.join(" · "))?;
    }
    html.push_str("</nav>\n");

    for group in &mut groups {
        writeln!(html, "<h2>{}</h2><p class=intro>{}</p>", escape(group.title), escape(group.intro))?;
        for term in &mut group.terms {
            writeln!(
                html,
                "<section class=term id=\"{}\"><h3>{}</h3><p>{}</p><p class=listen><b>Listen:</b> {}</p>\
                 <p class=notes>Each plays {}.</p><div class=sounds>",
                slug(term.name),
                escape(term.name),
                escape(term.means),
                escape(term.listen),
                if term.notes.is_empty() {
                    format!("{PATTERN_BARS} bars at {PATTERN_BPM} BPM")
                } else {
                    describe(term.notes)
                }
            )?;
            let mut sounds = std::mem::take(&mut term.sounds);
            for sound in &mut sounds {
                let mut samples = render(term, sound);
                match_level(&mut samples, &term.view);
                let base = format!("{}__{}", slug(term.name), slug(sound.label));
                write_wav(Path::new(&format!("{OUT}/{base}.wav")), &samples, RATE as u32)?;
                let png = format!("{OUT}/{base}.png");
                match term.view {
                    View::Spectrum => plot_spectrum(Path::new(&png), &samples, RATE)?,
                    View::Wave => plot_waveform(Path::new(&png), &samples, RATE, 0.0, samples.len() as f32 / RATE)?,
                }
                writeln!(
                    html,
                    "<div class=sound><h4>{}</h4><audio controls preload=none src=\"glossary/{base}.wav\"></audio>\
                     <pre><code>{}</code></pre><a href=\"glossary/{base}.png\"><img loading=lazy \
                     src=\"glossary/{base}.png\" alt=\"{} of {}\"></a></div>",
                    escape(sound.label),
                    if sound.rendered.is_some() { escape(&sound.code) } else { highlight(&sound.code) },
                    match term.view {
                        View::Spectrum => "spectrum",
                        View::Wave => "waveform",
                    },
                    escape(sound.label)
                )?;
                count += 1;
            }
            html.push_str("</div></section>\n");
        }
    }
    html.push_str("</body></html>\n");
    std::fs::write("out/glossary.html", html)?;
    println!("wrote out/glossary.html ({count} sounds)");
    Ok(())
}

const HEAD: &str = r#"<!doctype html>
<html lang=en><head><meta charset=utf-8>
<meta name=viewport content="width=device-width, initial-scale=1">
<title>Sound Glossary</title>
<style>
:root { --bg: #fafaf8; --fg: #1d1d1b; --muted: #6b6b66; --card: #ffffff; --line: #e4e4df; --code: #f3f3ef; }
@media (prefers-color-scheme: dark) {
  :root { --bg: #161615; --fg: #ececea; --muted: #9a9a94; --card: #1f1f1e; --line: #33332f; --code: #262624; }
  img { filter: invert(0.92) hue-rotate(180deg); }
}
* { box-sizing: border-box; }
body { margin: 0 auto; max-width: 1200px; padding: 24px 16px 64px; background: var(--bg); color: var(--fg);
       font: 15px/1.5 -apple-system, system-ui, sans-serif; }
h1 { margin: 0 0 4px; font-size: 22px; }
.sub, .intro, .notes { color: var(--muted); }
.sub { margin: 0 0 16px; }
nav { border: 1px solid var(--line); border-radius: 8px; padding: 4px 14px; margin-bottom: 8px; }
nav p { margin: 8px 0; }
a { color: inherit; }
h2 { margin: 36px 0 4px; font-size: 18px; border-bottom: 1px solid var(--line); padding-bottom: 6px; }
.intro { margin: 0 0 16px; }
.term { background: var(--card); border: 1px solid var(--line); border-radius: 8px; padding: 14px 16px; margin-bottom: 16px; }
.term h3 { margin: 0 0 6px; font-size: 17px; }
.term p { margin: 0 0 6px; max-width: 75ch; }
.notes { font-size: 13px; }
.sounds { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 420px), 1fr)); gap: 14px; margin-top: 10px; }
.sound h4 { margin: 0 0 6px; font-size: 14px; }
audio { width: 100%; height: 36px; }
pre { background: var(--code); border-radius: 6px; padding: 8px 10px; margin: 6px 0; overflow-x: auto; font-size: 12.5px; line-height: 1.45; }
img { width: 100%; display: block; border-radius: 4px; }
/* Snippet colors: functions, methods, numbers, types. */
:root { --f: #0b5cad; --m: #7a3e9d; --n: #a85400; --t: #127a6a; }
@media (prefers-color-scheme: dark) { :root { --f: #6cb2ff; --m: #d29bf0; --n: #f0a45d; --t: #5fd0bd; } }
.f { color: var(--f); } .m { color: var(--m); } .n { color: var(--n); } .t { color: var(--t); }
</style></head><body>
<h1>Sound glossary</h1>
<p class=sub>Words people use for sounds, each with sounds from this synth and the code that made them.
Sounds under one word are matched in level, so you compare character, not volume: by average loudness
for tone words, and by peak for shape and movement words, so both start equally loud.
Regenerate with <code>cargo run --release --example glossary</code>. <a href="index.html">Gallery</a> ·
<a href="quiz.html">Ear-training games</a></p>
"#;
