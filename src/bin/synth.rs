//! The synth command line.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context};
use clap::{Parser, Subcommand};

use synth::engine::{Engine, PreparedPatch};
use synth::event::{key_from_name, NoteEvent};
use synth::live::{
    self,
    player::SimplePlayer,
    voice::{playground_voice, Controls},
};
use synth::patch::Patch;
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
    },
    /// Render a note or chord from a patch to a WAV file.
    Render {
        /// A patch file (TOML), e.g. patches/bass.toml.
        patch: PathBuf,
        /// The note(s) to play, e.g. "C3", or "C3 E3 G3" for a chord.
        #[arg(long)]
        notes: String,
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
        Command::Play { patch: None } => {
            let controls = Arc::new(Controls::default());
            let for_voice = controls.clone();
            live::run(move |rate| SimplePlayer::new(playground_voice(for_voice), rate), controls)
        }
        Command::Play { patch: Some(path) } => {
            let patch = load_patch(&path)?;
            println!("Playing {} (one note at a time until the engine step).", path.display());
            live::run(move |rate| SimplePlayer::new(Box::new(patch.build_voice()), rate), Arc::new(Controls::default()))
        }
        Command::Render { patch, notes, dur, out, plot } => render(&patch, &notes, dur, &out, plot),
    }
}

fn load_patch(path: &Path) -> anyhow::Result<Patch> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let patch = Patch::from_toml(&text).with_context(|| format!("in {}", path.display()))?;
    Ok(patch.clamped())
}

fn render(patch_path: &Path, notes: &str, hold: f32, out: &Path, plot: bool) -> anyhow::Result<()> {
    let patch = load_patch(patch_path)?;
    let keys: Vec<u8> = notes
        .split_whitespace()
        .map(|name| key_from_name(name).with_context(|| format!("{name:?} isn't a note name like C3, F#2 or Eb4")))
        .collect::<anyhow::Result<_>>()?;
    if keys.is_empty() {
        bail!("give at least one note, e.g. --notes \"C3\" or --notes \"C3 E3 G3\"");
    }

    // Every note starts together and is released together: a chord.
    let mut events: Vec<TimedEvent> =
        keys.iter().map(|&key| TimedEvent { time_s: 0.0, event: NoteEvent::On { key, velocity: 1.0 } }).collect();
    events.extend(keys.iter().map(|&key| TimedEvent { time_s: hold, event: NoteEvent::Off { key } }));

    let mut engine = Engine::new(PreparedPatch::new(&patch), RENDER_RATE as f32);
    let samples = render_events(&mut engine, &events, patch.amp_env.release_s + 1.0);

    write_wav(out, &samples, RENDER_RATE)?;
    println!("wrote {} ({notes}, {:.2} s)", out.display(), samples.len() as f32 / RENDER_RATE as f32);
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
