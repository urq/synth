//! The synth command line.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context};
use clap::{Parser, Subcommand};

use synth::engine::{Engine, PreparedPatch, MAX_VOICES};
use synth::event::{key_from_name, NoteEvent};
use synth::live::{
    self,
    player::SimplePlayer,
    voice::{playground_voice, Controls},
    Panel,
};
use synth::midi::load_midi;
use synth::patch::{Patch, VoiceMode};
use synth::plot::{plot_spectrum, plot_waveform};
use synth::render::{render_events, write_wav, TimedEvent};

const RENDER_RATE: u32 = 48_000;

#[derive(Parser)]
#[command(about = "A subtractive synthesizer built from first principles")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Play live from the computer keyboard: a patch file if given,
    /// otherwise the playground voice.
    Play {
        /// A patch file (TOML), e.g. patches/bass.toml.
        patch: Option<PathBuf>,
        /// Which MIDI input to play from: part of its name, e.g. "C2MIDI".
        /// Without it, the first one found is used, if any.
        #[arg(long)]
        midi_in: Option<String>,
    },
    /// Render a note, a chord, or a MIDI file through a patch to a WAV file.
    Render {
        /// A patch file (TOML), e.g. patches/bass.toml.
        patch: PathBuf,
        /// The note(s) to play, e.g. "C3", or "C3 E3 G3" for a chord.
        #[arg(long, required_unless_present = "midi", conflicts_with = "midi")]
        notes: Option<String>,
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
    },
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Play { patch: None, midi_in } => {
            let controls = Arc::new(Controls::default());
            let for_voice = controls.clone();
            live::run(
                move |rate| SimplePlayer::new(playground_voice(for_voice), rate),
                Panel::Playground(controls),
                midi_in.as_deref(),
            )
        }
        Command::Play { patch: Some(path), midi_in } => {
            let patch = load_patch(&path)?;
            let mode = match patch.voice_mode {
                VoiceMode::Poly => format!("poly, up to {MAX_VOICES} notes at once"),
                VoiceMode::Mono => "mono: one note, legato with glide".into(),
            };
            println!("Playing {} ({mode}).", path.display());
            // `make` runs before the stream starts, so building every voice
            // (allocating) here stays off the audio thread.
            live::run(move |rate| Engine::new(PreparedPatch::new(&patch), rate), Panel::Patch(path), midi_in.as_deref())
        }
        Command::Render { patch, notes, midi, dur, out, plot } => {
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
                (None, None) => unreachable!("clap requires --notes or --midi"),
            };
            render(&patch, &events, &what, &out, plot)
        }
    }
}

fn load_patch(path: &Path) -> anyhow::Result<Patch> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let patch = Patch::from_toml(&text).with_context(|| format!("in {}", path.display()))?;
    Ok(patch.clamped())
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

fn render(patch: &Patch, events: &[TimedEvent], what: &str, out: &Path, plot: bool) -> anyhow::Result<()> {
    let mut engine = Engine::new(PreparedPatch::new(patch), RENDER_RATE as f32);
    let samples = render_events(&mut engine, events, TAIL_CAP_S);

    write_wav(out, &samples, RENDER_RATE)?;
    println!("wrote {} ({what}, {:.2} s)", out.display(), samples.len() as f32 / RENDER_RATE as f32);
    if plot {
        let stem = out.with_extension("");
        let wave = PathBuf::from(format!("{}_wave.png", stem.display()));
        let spectrum = PathBuf::from(format!("{}_spectrum.png", stem.display()));
        plot_waveform(&wave, &samples, RENDER_RATE as f32, 0.0, 0.05)?;
        plot_spectrum(&spectrum, &samples, RENDER_RATE as f32)?;
        println!("wrote {} and {}", wave.display(), spectrum.display());
    }
    Ok(())
}
