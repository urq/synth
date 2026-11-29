//! # Talking to the sound card in real time
//!
//! The sound card asks for audio in small batches: here, about 256 samples
//! at a time, roughly every 5 ms. It asks from a special high-priority
//! **audio thread**, and if our code doesn't hand the batch back in time, the
//! card plays silence for that slot: you hear a click or dropout.
//!
//! So the audio thread must never wait on anything. It can't take a lock the
//! keyboard thread might be holding, can't allocate memory (the allocator can
//! take locks), and can't touch files or the screen. The window and keyboard
//! live on the main thread instead, and send note events over a
//! **lock-free ring buffer** (`rtrb`): a fixed-size queue that one thread
//! writes and the other reads without either ever blocking.

use anyhow::Context;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, StreamConfig, SupportedBufferSize};

use crate::engine::Engine;
use crate::event::NoteEvent;

/// Frames per batch we ask the sound card for: ~5.3 ms at 48 kHz.
const BUFFER_FRAMES: u32 = 256;

/// Anything that can play notes in real time.
pub trait AudioSource: Send + 'static {
    fn handle(&mut self, ev: NoteEvent);
    fn next_sample(&mut self) -> f32;
}

/// The full engine plays live as-is. Its voices were all built (allocated)
/// in `PreparedPatch::new` before the stream started, and handling a note
/// only flips fields on an existing voice, so nothing here allocates.
impl AudioSource for Engine {
    fn handle(&mut self, ev: NoteEvent) {
        Engine::handle(self, ev);
    }

    fn next_sample(&mut self) -> f32 {
        Engine::next_sample(self)
    }
}

/// Open the default output device and start pulling samples from a source.
///
/// `make` receives the device's sample rate and builds the source, so the
/// source never has to guess the rate. Every output sample is also copied
/// into `scope` for the window to draw. Returns the stream and its sample
/// rate; audio stops when the stream is dropped.
pub fn start_audio<A: AudioSource>(
    make: impl FnOnce(f32) -> A,
    mut events: rtrb::Consumer<NoteEvent>,
    mut scope: rtrb::Producer<f32>,
) -> anyhow::Result<(cpal::Stream, f32)> {
    let device = cpal::default_host().default_output_device().context("no audio output device")?;
    let supported = device.default_output_config()?;
    anyhow::ensure!(
        supported.sample_format() == SampleFormat::F32,
        "output device wants {} samples; only f32 is supported",
        supported.sample_format()
    );

    let buffer_size = match supported.buffer_size() {
        SupportedBufferSize::Range { min, max } if (*min..=*max).contains(&BUFFER_FRAMES) => {
            BufferSize::Fixed(BUFFER_FRAMES)
        }
        _ => BufferSize::Default,
    };
    let config = StreamConfig { buffer_size, ..supported.into() };
    let channels = config.channels as usize;
    let sample_rate = config.sample_rate as f32;
    let mut source = make(sample_rate);

    let stream = device.build_output_stream(
        config,
        move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
            while let Ok(ev) = events.pop() {
                source.handle(ev);
            }
            // Our synth is mono; copy each sample to every speaker channel.
            for frame in data.chunks_mut(channels) {
                let s = source.next_sample();
                frame.fill(s);
                // If the window has fallen behind and the scope queue is
                // full, drop the sample: a gap in the picture is harmless,
                // waiting for the window would make a gap in the sound.
                let _ = scope.push(s);
            }
        },
        |err| eprintln!("audio stream error: {err}"),
        None,
    )?;
    stream.play()?;
    Ok((stream, sample_rate))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::PreparedPatch;
    use crate::patch::Patch;

    #[test]
    fn engine_as_audio_source_plays_chord() {
        // Drive the engine only through the trait, as the audio thread does.
        fn play(source: &mut impl AudioSource) -> Vec<f32> {
            for key in [60, 64, 67] {
                source.handle(NoteEvent::On { key, velocity: 1.0 });
            }
            (0..48_000).map(|_| source.next_sample()).collect()
        }
        let mut engine = Engine::new(PreparedPatch::new(&Patch::default()), 48_000.0);
        let out = play(&mut engine);
        assert_eq!(engine.active_voices(), 3);
        assert!(out.iter().any(|x| x.abs() > 0.01), "chord is silent");
        assert!(out.iter().all(|x| x.abs() <= 1.0), "chord exceeds ±1");
    }
}
