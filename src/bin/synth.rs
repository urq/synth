//! The synth command line.

use clap::{Parser, Subcommand};

use synth::live::{self, player::SimplePlayer, voice::playground_voice};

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
        Command::Play => live::run(|rate| SimplePlayer::new(playground_voice(), rate)),
    }
}
