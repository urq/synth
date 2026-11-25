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

use crate::event::NoteEvent;

/// Frames per batch we ask the sound card for: ~5.3 ms at 48 kHz.
const BUFFER_FRAMES: u32 = 256;

/// Anything that can play notes in real time.
pub trait AudioSource: Send + 'static {
    fn handle(&mut self, ev: NoteEvent);
    fn next_sample(&mut self) -> f32;
}

/// Open the default output device and start pulling samples from a source.
///
/// `make` receives the device's sample rate and builds the source, so the
/// source never has to guess the rate. Audio stops when the returned stream
/// is dropped.
pub fn start_audio<A: AudioSource>(
    make: impl FnOnce(f32) -> A,
    mut events: rtrb::Consumer<NoteEvent>,
) -> anyhow::Result<cpal::Stream> {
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
    let mut source = make(config.sample_rate as f32);

    let stream = device.build_output_stream(
        config,
        move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
            while let Ok(ev) = events.pop() {
                source.handle(ev);
            }
            // Our synth is mono; copy each sample to every speaker channel.
            for frame in data.chunks_mut(channels) {
                frame.fill(source.next_sample());
            }
        },
        |err| eprintln!("audio stream error: {err}"),
        None,
    )?;
    stream.play()?;
    Ok(stream)
}
