//! The synth command line.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context};
use clap::{Parser, Subcommand};

use synth::event::{key_from_name, key_to_freq};
use synth::live::{
    self,
    player::SimplePlayer,
    voice::{playground_voice, Controls},
};
use synth::output::soft_clip;
use synth::patch::Patch;
use synth::plot::{plot_spectrum, plot_waveform};
use synth::render::{render_note, write_wav};
use synth::signal::Ctx;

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
    /// Render a note from a patch to a WAV file.
    Render {
        /// A patch file (TOML), e.g. patches/bass.toml.
        patch: PathBuf,
        /// The note to play, e.g. "C3", "F#2", "Eb4".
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
    let names: Vec<&str> = notes.split_whitespace().collect();
    let [name] = names.as_slice() else {
        bail!("give exactly one note for now (chords arrive with the engine step), got {notes:?}");
    };
    let key = key_from_name(name).with_context(|| format!("{name:?} isn't a note name like C3, F#2 or Eb4"))?;

    let ctx = Ctx { freq: key_to_freq(key), ..Ctx::new(RENDER_RATE as f32) };
    let tail = patch.amp_env.release_s + 0.2;
    let samples: Vec<f32> = render_note(&mut patch.build_voice(), ctx, hold, tail)
        .into_iter()
        .map(|x| soft_clip(x * patch.master_gain))
        .collect();

    write_wav(out, &samples, RENDER_RATE)?;
    println!("wrote {} ({name}, {:.2} s)", out.display(), samples.len() as f32 / RENDER_RATE as f32);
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
