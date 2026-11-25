//! The synth command line.

use std::sync::Arc;

use clap::{Parser, Subcommand};

use synth::live::{
    self,
    player::SimplePlayer,
    voice::{playground_voice, Controls},
};

#[derive(Parser)]
#[command(about = "A subtractive synthesizer built from first principles")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Play the playground voice live from the computer keyboard.
    Play,
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Play => {
            let controls = Arc::new(Controls::default());
            let for_voice = controls.clone();
            live::run(move |rate| SimplePlayer::new(playground_voice(for_voice), rate), controls)
        }
    }
}
