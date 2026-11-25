//! The synth command line.

use clap::{Parser, Subcommand};

use synth::live::{
    self,
    player::SimplePlayer,
    voice::{playground_voice, WaveChoice},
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
            let wave = WaveChoice::new(4.into()); // start on the saw
            let for_voice = wave.clone();
            live::run(move |rate| SimplePlayer::new(playground_voice(for_voice), rate), wave)
        }
    }
}
