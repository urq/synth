//! The synth command line.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context};
use clap::{Parser, Subcommand};

use synth::drums::DrumKit;
use synth::engine::{Engine, PreparedPatch, MAX_VOICES};
use synth::event::{key_from_name, NoteEvent};
use synth::fx::settings::FxSettings;
use synth::live::{
    self,
    audio::WithDrums,
    player::SimplePlayer,
    voice::{playground_voice, Controls},
    Panel,
};
use synth::midi::load_midi;
use synth::patch::{Patch, VoiceMode};
use synth::plot::{plot_spectrum, plot_waveform};
use synth::quiz::score;
use synth::render::{render_events, render_pattern, write_wav, TimedEvent};
use synth::sequencer::Pattern;
use synth::zones::Zones;

const RENDER_RATE: u32 = 48_000;
/// With --drums, keys below this (C3) play the drum kit.
const DRUM_SPLIT: u8 = 48;

#[derive(Parser)]
#[command(about = "A subtractive synthesizer built from first principles")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Play live from the computer keyboard: a patch file if given,
    /// otherwise the playground voice. With --upper, a split: the patch
    /// plays below the split key and the --upper patch from it upward.
    Play {
        /// A patch file (TOML), e.g. patches/bass.toml.
        patch: Option<PathBuf>,
        /// Split the keyboard: this patch plays from the split key up.
        #[arg(long, requires = "patch")]
        upper: Option<PathBuf>,
        /// Where the split falls; the key itself starts the upper patch.
        #[arg(long, default_value = "C4", requires = "upper")]
        split: String,
        /// Shift the lower patch by this many octaves, e.g. -1.
        #[arg(long, default_value_t = 0, allow_negative_numbers = true, requires = "upper")]
        lower_octave: i8,
        /// Shift the upper patch by this many octaves, e.g. 1.
        #[arg(long, default_value_t = 0, allow_negative_numbers = true, requires = "upper")]
        upper_octave: i8,
        /// Which MIDI input to play from: part of its name, e.g. "C2MIDI".
        /// Without it, the first one found is used, if any.
        #[arg(long)]
        midi_in: Option<String>,
        /// Tempo in beats per minute, for anything synced to note lengths
        /// (e.g. an LFO with sync = "1/8").
        #[arg(long, default_value_t = 120.0)]
        bpm: f32,
        /// An effects file (TOML) holding the gate's step-grid rhythm: loaded,
        /// saved on every grid edit, and created if it doesn't exist.
        #[arg(long, requires = "patch")]
        fx: Option<PathBuf>,
        /// Add the drum kit below C3 (the patch plays from C3 up), so the
        /// kick can drive the sidechain.
        #[arg(long, requires = "patch", conflicts_with = "upper")]
        drums: bool,
        /// A pattern file (TOML) for the step sequencer to play on the patch
        /// and the drums (it adds --drums); P starts and stops it.
        #[arg(long, requires = "patch", conflicts_with = "upper")]
        pattern: Option<PathBuf>,
    },
    /// Play the drum kit: every key is a drum, in any octave (C kick, D
    /// snare, D# clap, F# closed hat, A# open hat; on the computer keys
    /// A, S, E, T, U). The effects keys and --fx work as with `play`.
    Drums {
        /// Which MIDI input to play from: part of its name, e.g. "C2MIDI".
        #[arg(long)]
        midi_in: Option<String>,
        /// Tempo in beats per minute, for the tempo-synced effects.
        #[arg(long, default_value_t = 120.0)]
        bpm: f32,
        /// An effects file (TOML): drive, compressor, pump, gate.
        #[arg(long)]
        fx: Option<PathBuf>,
        /// A pattern file (TOML) to play on the drums; P starts and stops it.
        #[arg(long)]
        pattern: Option<PathBuf>,
    },
    /// Ear training: edit a patch file until it sounds like a hidden target.
    /// Each save is scored out of 100 with hints; Enter in the window
    /// switches between hearing the target and your patch. Hear the targets
    /// and play the other games in out/quiz.html.
    Match {
        /// Which target, 1 (one part to find) to 10 (all six).
        #[arg(default_value_t = 1)]
        number: usize,
        /// The patch file you edit; created from the plain starting sound if
        /// it doesn't exist.
        #[arg(long, default_value = "patches/match.toml")]
        file: PathBuf,
        /// Start the file over from the plain sound.
        #[arg(long)]
        reset: bool,
        /// Print the target's patch instead of playing (a spoiler!).
        #[arg(long)]
        reveal: bool,
        /// Which MIDI input to play from: part of its name, e.g. "C2MIDI".
        #[arg(long)]
        midi_in: Option<String>,
    },
    /// Render a note, a chord, a MIDI file, or a pattern (with the drums)
    /// through a patch to a WAV file.
    Render {
        /// A patch file (TOML), e.g. patches/bass.toml.
        patch: PathBuf,
        /// The note(s) to play, e.g. "C3", or "C3 E3 G3" for a chord.
        #[arg(long, required_unless_present_any = ["midi", "pattern"], conflicts_with_all = ["midi", "pattern"])]
        notes: Option<String>,
        /// Play a pattern file (TOML) on the patch and the drums instead.
        #[arg(long, conflicts_with = "midi")]
        pattern: Option<PathBuf>,
        /// With --pattern: how many bars of 4/4 to play.
        #[arg(long, default_value_t = 4)]
        bars: u32,
        /// With --pattern: an effects file (drive, compressor, sidechain, pump).
        #[arg(long)]
        fx: Option<PathBuf>,
        /// Play a Standard MIDI File (.mid) instead of --notes.
        #[arg(long)]
        midi: Option<PathBuf>,
        /// How long to hold the note, in seconds (the release rings on after).
        #[arg(long, default_value_t = 1.0)]
        dur: f32,
        /// Output WAV path.
        #[arg(short, long)]
        out: PathBuf,
        /// Also write waveform and spectrum PNGs next to the WAV.
        #[arg(long)]
        plot: bool,
        /// Tempo in beats per minute, for anything synced to note lengths
        /// (e.g. an LFO with sync = "1/8").
        #[arg(long, default_value_t = 120.0)]
        bpm: f32,
    },
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Play { patch: None, midi_in, bpm, .. } => {
            let controls = Arc::new(Controls::default());
            let for_voice = controls.clone();
            live::run(
                move |rate| SimplePlayer::new(playground_voice(for_voice), rate),
                Panel::Playground(controls),
                midi_in.as_deref(),
                bpm,
            )
        }
        Command::Play { patch: Some(path), upper: None, midi_in, bpm, fx, drums, pattern, .. }
            if drums || pattern.is_some() =>
        {
            let patch = load_patch(&path)?;
            println!("Playing {} ({}) from C3 up, and the drums below C3:", path.display(), mode(&patch));
            println!(
                "  C kick, D snare, D# clap, F# closed hat, A# open hat (Z twice for the drums on the computer keys)."
            );
            let title = format!("drums | C3 | {} · {bpm} BPM", file_name(&path));
            live::run(
                move |rate| {
                    let mut engine = Engine::new(PreparedPatch::new(&patch), rate);
                    engine.set_tempo(bpm);
                    WithDrums { source: engine, drums: DrumKit::new(rate), split: DRUM_SPLIT }
                },
                Panel::Patches { files: vec![path], title, target: None, fx, pattern },
                midi_in.as_deref(),
                bpm,
            )
        }
        Command::Play { patch: Some(path), upper: None, midi_in, bpm, fx, .. } => {
            let patch = load_patch(&path)?;
            println!("Playing {} ({}).", path.display(), mode(&patch));
            let title = format!("{} · {bpm} BPM", file_name(&path));
            // `make` runs before the stream starts, so building every voice
            // (allocating) here stays off the audio thread.
            live::run(
                move |rate| {
                    let mut engine = Engine::new(PreparedPatch::new(&patch), rate);
                    engine.set_tempo(bpm);
                    engine
                },
                Panel::Patches { files: vec![path], title, target: None, fx, pattern: None },
                midi_in.as_deref(),
                bpm,
            )
        }
        Command::Play {
            patch: Some(lower_path),
            upper: Some(upper_path),
            split,
            lower_octave,
            upper_octave,
            midi_in,
            bpm,
            fx,
            ..
        } => {
            let split_key =
                key_from_name(&split).with_context(|| format!("--split {split:?} isn't a note name like C4 or F#3"))?;
            let (lower, upper) = (load_patch(&lower_path)?, load_patch(&upper_path)?);
            let shifted =
                |octave: i8| if octave == 0 { String::new() } else { format!(", shifted {octave:+} octave(s)") };
            println!("Split at {split}:");
            println!("  below: {} ({}{})", lower_path.display(), mode(&lower), shifted(lower_octave));
            println!("  {split} and up: {} ({}{})", upper_path.display(), mode(&upper), shifted(upper_octave));
            let title = format!("{} | {split} | {} · {bpm} BPM", file_name(&lower_path), file_name(&upper_path));
            live::run(
                move |rate| {
                    let (lower, upper) = (PreparedPatch::new(&lower), PreparedPatch::new(&upper));
                    let mut zones = Zones::split(lower, upper, split_key, lower_octave, upper_octave, rate);
                    zones.set_tempo(bpm);
                    zones
                },
                Panel::Patches { files: vec![lower_path, upper_path], title, target: None, fx, pattern: None },
                midi_in.as_deref(),
                bpm,
            )
        }
        Command::Drums { midi_in, bpm, fx, pattern } => {
            println!("Drums: C kick, D snare, D# clap, F# closed hat, A# open hat, in every octave.");
            println!("On the computer keys: A kick, S snare, E clap, T closed hat, U open hat.");
            live::run(
                DrumKit::new,
                Panel::Patches {
                    files: Vec::new(), title: format!("drum kit · {bpm} BPM"), target: None, fx, pattern
                },
                midi_in.as_deref(),
                bpm,
            )
        }
        Command::Match { number, file, reset, reveal, midi_in } => play_match(number, &file, reset, reveal, midi_in),
        Command::Render { patch, pattern: Some(pattern_path), bars, fx, out, plot, bpm, .. } => {
            let patch = load_patch(&patch)?;
            let text = std::fs::read_to_string(&pattern_path)
                .with_context(|| format!("reading {}", pattern_path.display()))?;
            let pattern =
                Pattern::from_toml(&text).map_err(|e| anyhow::anyhow!("in {}: {e}", pattern_path.display()))?;
            let fx = match &fx {
                Some(path) => FxSettings::from_toml(&std::fs::read_to_string(path)?)
                    .map_err(|e| anyhow::anyhow!("in {}: {e}", path.display()))?,
                None => FxSettings::default(),
            };
            let samples = render_pattern(&patch, pattern, &fx, bpm, bars, RENDER_RATE as f32);
            save_render(&samples, &format!("{}, {bars} bars", pattern_path.display()), &out, plot)
        }
        Command::Render { patch, notes, midi, dur, out, plot, bpm, .. } => {
            let patch = load_patch(&patch)?;
            let (events, what) = match (notes, midi) {
                (Some(notes), _) => (chord_events(&notes, dur)?, notes),
                (None, Some(path)) => {
                    let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
                    let events = load_midi(&bytes).with_context(|| format!("in {}", path.display()))?;
                    let what = format!(
                        "{}, {} notes",
                        path.display(),
                        events.iter().filter(|e| matches!(e.event, NoteEvent::On { .. })).count()
                    );
                    (events, what)
                }
                (None, None) => unreachable!("clap requires --notes, --midi or --pattern"),
            };
            render(&patch, &events, &what, &out, plot, bpm)
        }
    }
}

/// `synth match`: set up the file, then play it with the target hidden.
fn play_match(number: usize, file: &Path, reset: bool, reveal: bool, midi_in: Option<String>) -> anyhow::Result<()> {
    let targets = score::targets();
    let Some(target) = number.checked_sub(1).and_then(|i| targets.get(i)) else {
        bail!("there are targets 1 to {}", targets.len());
    };
    if reveal {
        println!("# Target {number}\n{}", target.sketch.toml());
        return Ok(());
    }
    if reset || !file.exists() {
        let starter = format!(
            "# Match it: edit this patch until it sounds like the target, and save.\n\
             # Each save prints a score out of 100 and hints in the terminal; Enter in\n\
             # the window switches between the target and this patch.\n\
             # Start over: synth match {number} --reset\n\n{}",
            score::starter().toml()
        );
        std::fs::write(file, starter).with_context(|| format!("writing {}", file.display()))?;
        println!("Wrote {} (the plain starting sound).", file.display());
    }
    println!(
        "Target {number} of {}: {} of the 6 parts (waveform, layer, filter, envelope, movement, drive) differ from the plain sound.",
        targets.len(),
        target.differs
    );
    println!("Match it by editing {}. {} or more counts as matched.", file.display(), score::MATCHED);
    let patch = load_patch(file)?;
    let title = format!("match target {number} · {}", file_name(file));
    live::run(
        move |rate| Engine::new(PreparedPatch::new(&patch), rate),
        Panel::Patches {
            files: vec![file.to_owned()],
            title,
            target: Some(Box::new(target.sketch.patch())),
            fx: None,
            pattern: None,
        },
        midi_in.as_deref(),
        120.0,
    )
}

/// How a patch plays, for the startup message.
fn mode(patch: &Patch) -> String {
    match patch.voice_mode {
        VoiceMode::Poly => format!("poly, up to {MAX_VOICES} notes at once"),
        VoiceMode::Mono => "mono: one note, legato with glide".into(),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

fn load_patch(path: &Path) -> anyhow::Result<Patch> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    match Patch::from_toml(&text) {
        Ok(patch) => Ok(patch.clamped()),
        // Effects files and patterns are TOML too; say so rather than
        // complain about their fields.
        Err(_) if FxSettings::from_toml(&text).is_ok() => bail!(
            "{} is an effects file, not a patch: pass it with --fx, after a patch, e.g.\n  \
             synth play patches/bass.toml --fx {}",
            path.display(),
            path.display()
        ),
        Err(_) if Pattern::from_toml(&text).is_ok() => bail!(
            "{} is a pattern, not a patch: pass it with --pattern, after a patch, e.g.\n  \
             synth play patches/bass.toml --pattern {}",
            path.display(),
            path.display()
        ),
        Err(e) => Err(anyhow::Error::new(e).context(format!("in {}", path.display()))),
    }
}

/// Events for a chord: every note starts at 0 and is released at `hold`.
fn chord_events(notes: &str, hold: f32) -> anyhow::Result<Vec<TimedEvent>> {
    let keys: Vec<u8> = notes
        .split_whitespace()
        .map(|name| key_from_name(name).with_context(|| format!("{name:?} isn't a note name like C3, F#2 or Eb4")))
        .collect::<anyhow::Result<_>>()?;
    if keys.is_empty() {
        bail!("give at least one note, e.g. --notes \"C3\" or --notes \"C3 E3 G3\"");
    }
    let mut events: Vec<TimedEvent> =
        keys.iter().map(|&key| TimedEvent { time_s: 0.0, event: NoteEvent::On { key, velocity: 1.0 } }).collect();
    events.extend(keys.iter().map(|&key| TimedEvent { time_s: hold, event: NoteEvent::Off { key } }));
    Ok(events)
}

/// How long to keep rendering after the last event for releases to ring out.
const TAIL_CAP_S: f32 = 10.0;

fn render(patch: &Patch, events: &[TimedEvent], what: &str, out: &Path, plot: bool, bpm: f32) -> anyhow::Result<()> {
    let mut engine = Engine::new(PreparedPatch::new(patch), RENDER_RATE as f32);
    engine.set_tempo(bpm);
    let samples = render_events(&mut engine, events, TAIL_CAP_S);
    save_render(&samples, what, out, plot)
}

/// Write a render to a WAV file, and its waveform and spectrum if asked.
fn save_render(samples: &[f32], what: &str, out: &Path, plot: bool) -> anyhow::Result<()> {
    write_wav(out, samples, RENDER_RATE)?;
    println!("wrote {} ({what}, {:.2} s)", out.display(), samples.len() as f32 / RENDER_RATE as f32);
    if plot {
        let stem = out.with_extension("");
        let wave = PathBuf::from(format!("{}_wave.png", stem.display()));
        let spectrum = PathBuf::from(format!("{}_spectrum.png", stem.display()));
        plot_waveform(&wave, samples, RENDER_RATE as f32, 0.0, 0.05)?;
        plot_spectrum(&spectrum, samples, RENDER_RATE as f32)?;
        println!("wrote {} and {}", wave.display(), spectrum.display());
    }
    Ok(())
}
