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
//! live on the main thread instead, and send commands (notes, and new
//! patches when a patch file changes) over a **lock-free ring buffer**
//! (`rtrb`): a fixed-size queue that one thread writes and the other reads
//! without either ever blocking.
//!
//! Freeing memory is as off-limits as allocating it, which matters when a
//! new patch replaces an old one: the old patch's voices can't just be
//! dropped here. They travel back to the main thread on a second queue, and
//! are dropped there.

use anyhow::Context;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, StreamConfig, SupportedBufferSize};

use crate::drums::DrumKit;
use crate::engine::{Engine, PreparedPatch};
use crate::event::NoteEvent;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use crate::fx::{Chain, FxChange, Parts};
use crate::live::record::Tap;
use crate::sequencer::{Pattern, Player, Sequencer};
use crate::zones::Zones;

/// Frames per batch we ask the sound card for: ~5.3 ms at 48 kHz.
const BUFFER_FRAMES: u32 = 256;

/// How long the output fades out before a patch swap, and back in after.
/// Long enough that the swap can't click, short enough not to hear as a gap.
const DUCK_S: f32 = 0.005;

/// The most zones (see [`crate::zones`]) a patch reload can target: one
/// waiting-patch slot each.
const MAX_ZONES: usize = 4;

/// What the main thread can tell the audio thread.
///
/// A `Pattern` makes this about a kilobyte, so the command queue takes about
/// a megabyte. That's fine: the queue is allocated once, up front. Boxing
/// the pattern instead would mean freeing the old one on the audio thread
/// whenever a new one arrives, which is exactly what must never happen there.
#[allow(clippy::large_enum_variant)]
pub enum Command {
    Note(NoteEvent),
    /// Switch zone `zone` to this patch (already built, so no allocating on
    /// arrival). Zone 0 is the only zone when playing a single patch.
    Patch {
        zone: usize,
        patch: PreparedPatch,
    },
    /// Switch an effect on, off, or to a new setting.
    Fx(FxChange),
    /// Give the sequencer a pattern (it keeps its place if it's running).
    Pattern(Pattern),
    /// Start (`true`, from the top) or stop the sequencer.
    Transport(bool),
}

/// The audio thread's ends of every queue between it and the rest of the
/// program.
pub struct Queues {
    /// Notes, patches and effect controls from the window.
    pub commands: rtrb::Consumer<Command>,
    /// Notes from a MIDI keyboard, straight from the MIDI thread.
    pub midi: rtrb::Consumer<NoteEvent>,
    /// Every output sample, for the window's scope and spectrum.
    pub scope: rtrb::Producer<f32>,
    /// Replaced patches, going back to be dropped.
    pub retired: rtrb::Producer<PreparedPatch>,
    /// Every output sample, while recording.
    pub record: Tap,
    /// The compressor's gain reduction in dB (as `f32` bits), updated every
    /// batch for the window to show. An atomic number: either thread can
    /// read or write it at any time without a lock.
    pub gain_reduction: Arc<AtomicU32>,
    /// The level going into the compressor in dB, the same way.
    pub comp_input: Arc<AtomicU32>,
    /// How many dB the kick is ducking the music by, the same way.
    pub sidechain_reduction: Arc<AtomicU32>,
    /// The step the sequencer is on, or `u32::MAX` when it's stopped.
    pub seq_step: Arc<AtomicU32>,
}

/// Anything that can play notes in real time.
pub trait AudioSource: Send + 'static {
    fn handle(&mut self, ev: NoteEvent);
    fn next_sample(&mut self) -> f32;

    /// The next sample split into the parts the effects tell apart (see
    /// [`Parts`]). A source with no drums is all music.
    fn next_parts(&mut self) -> Parts {
        Parts::music(self.next_sample())
    }

    /// Hit a drum (from the sequencer). Sources without drums ignore it.
    fn drum(&mut self, _key: u8, _velocity: f32) {}

    /// Play a synth note (from the sequencer), whatever its key: unlike
    /// [`AudioSource::handle`], never routed to drums by a split.
    fn music(&mut self, ev: NoteEvent) {
        self.handle(ev);
    }

    /// Switch zone `zone` to a new patch, handing back whichever patch is
    /// no longer needed so the caller can send it off to be dropped. Sources
    /// that don't play patches hand back the new one, unused.
    fn swap_patch(&mut self, _zone: usize, patch: PreparedPatch) -> Option<PreparedPatch> {
        Some(patch)
    }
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

    /// A lone engine is zone 0.
    fn swap_patch(&mut self, zone: usize, patch: PreparedPatch) -> Option<PreparedPatch> {
        Some(if zone == 0 { Engine::swap_patch(self, patch) } else { patch })
    }
}

/// The drum kit plays live as-is: its drums were built in `DrumKit::new`.
impl AudioSource for DrumKit {
    fn handle(&mut self, ev: NoteEvent) {
        DrumKit::handle(self, ev);
    }

    fn next_sample(&mut self) -> f32 {
        DrumKit::next_sample(self)
    }

    fn next_parts(&mut self) -> Parts {
        let (drums, kick) = DrumKit::next_parts(self);
        Parts { music: 0.0, drums, kick }
    }

    fn drum(&mut self, key: u8, velocity: f32) {
        DrumKit::handle(self, NoteEvent::On { key, velocity });
    }

    /// A kit has no synth to play notes on.
    fn music(&mut self, _ev: NoteEvent) {}
}

/// A source with the drum kit below a split key: drums with the left hand,
/// the source (a patch, or a split of patches) with the right. Keys below
/// `split` play drums; the rest go to the source.
pub struct WithDrums<A> {
    pub source: A,
    pub drums: DrumKit,
    pub split: u8,
}

impl<A: AudioSource> AudioSource for WithDrums<A> {
    fn handle(&mut self, ev: NoteEvent) {
        match ev {
            NoteEvent::On { key, .. } | NoteEvent::Off { key } if key < self.split => self.drums.handle(ev),
            NoteEvent::AllOff => {
                self.drums.handle(ev);
                self.source.handle(ev);
            }
            _ => self.source.handle(ev),
        }
    }

    fn next_sample(&mut self) -> f32 {
        let p = self.next_parts();
        p.music + p.drums
    }

    fn next_parts(&mut self) -> Parts {
        let (drums, kick) = self.drums.next_parts();
        Parts { music: self.source.next_sample(), drums, kick }
    }

    fn swap_patch(&mut self, zone: usize, patch: PreparedPatch) -> Option<PreparedPatch> {
        self.source.swap_patch(zone, patch)
    }

    fn drum(&mut self, key: u8, velocity: f32) {
        self.drums.handle(NoteEvent::On { key, velocity });
    }

    fn music(&mut self, ev: NoteEvent) {
        self.source.handle(ev);
    }
}

/// Where the sequencer's events go on the audio thread: to the source, and
/// to the effects (so the pump can count from the first note).
struct Out<'a, A> {
    source: &'a mut A,
    fx: &'a mut Chain,
}

impl<A: AudioSource> Player for Out<'_, A> {
    fn drum(&mut self, key: u8, velocity: f32) {
        self.source.drum(key, velocity);
        self.fx.note(NoteEvent::On { key, velocity });
    }

    fn note(&mut self, ev: NoteEvent) {
        self.source.music(ev);
        self.fx.note(ev);
    }
}

/// Splits and layers play live the same way: each zone is an engine.
impl AudioSource for Zones {
    fn handle(&mut self, ev: NoteEvent) {
        Zones::handle(self, ev);
    }

    fn next_sample(&mut self) -> f32 {
        Zones::next_sample(self)
    }

    fn swap_patch(&mut self, zone: usize, patch: PreparedPatch) -> Option<PreparedPatch> {
        Zones::swap_patch(self, zone, patch)
    }
}

/// Everything the audio callback owns, and the work it does per batch.
///
/// A patch swap restarts held notes on fresh voices, and cutting from the
/// old voices' sound straight to new voices starting at silence would click.
/// So a new patch waits in `pending` while the output **ducks**: the gain
/// fades to zero over [`DUCK_S`], the swap happens in the silence, and the
/// gain fades back up.
///
/// After the source come the effects (see [`crate::fx`]): every sample
/// passes through them on its way to the speakers, the scope and the
/// recorder.
struct Callback<A> {
    source: A,
    q: Queues,
    fx: Chain,
    sequencer: Sequencer,
    /// Patches waiting for the next swap, one slot per zone, so saving two
    /// patch files at once doesn't lose either.
    pending: [Option<PreparedPatch>; MAX_ZONES],
    /// Output level, 0..1: 1 except around a swap.
    gain: f32,
    /// How much `gain` moves per sample while fading.
    duck_step: f32,
}

impl<A: AudioSource> Callback<A> {
    fn new(source: A, q: Queues, sample_rate: f32, bpm: f32) -> Self {
        let duck_step = 1.0 / (DUCK_S * sample_rate);
        let pending = std::array::from_fn(|_| None);
        let (fx, sequencer) = (Chain::new(sample_rate, bpm), Sequencer::new(sample_rate, bpm));
        Self { source, q, fx, sequencer, pending, gain: 1.0, duck_step }
    }

    /// Send a patch we're done with to the main thread to be dropped.
    fn retire(&mut self, patch: PreparedPatch) {
        // The main thread empties this queue every frame and patches arrive
        // at most every 100 ms, so it's never full in practice. If it were,
        // the patch would be dropped here: a rare risk of a dropout, never
        // a crash.
        let _ = self.q.retired.push(patch);
    }

    /// Fill one batch from the sound card: `data` holds `channels`
    /// interleaved samples per frame.
    fn fill(&mut self, data: &mut [f32], channels: usize) {
        while let Ok(command) = self.q.commands.pop() {
            match command {
                Command::Note(ev) => {
                    self.source.handle(ev);
                    self.fx.note(ev);
                }
                // A newer patch replaces one still waiting for the same zone.
                Command::Patch { zone, patch } => match self.pending.get_mut(zone) {
                    Some(slot) => {
                        if let Some(stale) = slot.replace(patch) {
                            self.retire(stale);
                        }
                    }
                    None => self.retire(patch),
                },
                Command::Fx(change) => self.fx.apply(change),
                Command::Pattern(p) => self.sequencer.set_pattern(p),
                Command::Transport(true) => self.sequencer.start(),
                Command::Transport(false) => {
                    self.sequencer.stop(&mut Out { source: &mut self.source, fx: &mut self.fx });
                }
            }
        }
        while let Ok(ev) = self.q.midi.pop() {
            self.source.handle(ev);
            self.fx.note(ev);
        }
        for frame in data.chunks_mut(channels) {
            if self.pending.iter().any(Option::is_some) {
                self.gain -= self.duck_step;
                if self.gain <= 0.0 {
                    self.gain = 0.0;
                    // Every waiting patch swaps in the same silence.
                    for zone in 0..MAX_ZONES {
                        if let Some(patch) = self.pending[zone].take()
                            && let Some(done) = self.source.swap_patch(zone, patch)
                        {
                            self.retire(done);
                        }
                    }
                }
            } else {
                self.gain = (self.gain + self.duck_step).min(1.0);
            }
            self.sequencer.tick(&mut Out { source: &mut self.source, fx: &mut self.fx });
            let s = self.fx.process_parts(self.source.next_parts().scaled(self.gain));
            // Our synth is mono; copy each sample to every speaker channel.
            frame.fill(s);
            // If the window has fallen behind and the scope queue is
            // full, drop the sample: a gap in the picture is harmless,
            // waiting for the window would make a gap in the sound.
            let _ = self.q.scope.push(s);
            self.q.record.push(s);
        }
        self.q.gain_reduction.store(self.fx.gain_reduction_db().to_bits(), Ordering::Relaxed);
        self.q.comp_input.store(self.fx.compressor_input_db().to_bits(), Ordering::Relaxed);
        self.q.sidechain_reduction.store(self.fx.sidechain_reduction_db().to_bits(), Ordering::Relaxed);
        self.q.seq_step.store(self.sequencer.step().map_or(u32::MAX, |s| s as u32), Ordering::Relaxed);
    }
}

/// Open the default output device and start pulling samples from a source.
///
/// `make` receives the device's sample rate and builds the source, so the
/// source never has to guess the rate. `queues` connect the audio thread to
/// the window, the MIDI keyboard and the recorder; `bpm` is the tempo the
/// effects keep time by. Returns the stream and its sample rate; audio stops
/// when the stream is dropped.
pub fn start_audio<A: AudioSource>(
    make: impl FnOnce(f32) -> A,
    queues: Queues,
    bpm: f32,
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
    let mut callback = Callback::new(make(sample_rate), queues, sample_rate, bpm);

    let stream = device.build_output_stream(
        config,
        move |data: &mut [f32], _: &cpal::OutputCallbackInfo| callback.fill(data, channels),
        |err| eprintln!("audio stream error: {err}"),
        None,
    )?;
    stream.play()?;
    Ok((stream, sample_rate))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patch::Patch;

    #[test]
    fn patch_swap_does_not_click() {
        use crate::patch::{EnvParams, OscParams, WaveKind};
        let sine = Patch {
            oscs: vec![OscParams { wave: WaveKind::Sine, ..OscParams::default() }],
            amp_env: EnvParams { attack_s: 0.002, decay_s: 0.0, sustain: 1.0, release_s: 0.05 },
            ..Patch::default()
        };
        let (mut to_audio, commands) = rtrb::RingBuffer::new(8);
        let (to_scope, _from_audio) = rtrb::RingBuffer::new(1 << 16);
        let (to_main, mut retired) = rtrb::RingBuffer::new(4);
        let engine = Engine::new(PreparedPatch::new(&sine), 48_000.0);
        let (tap, _recorded, _switch) = crate::live::record::tap(16);
        let (_to_audio_midi, midi) = rtrb::RingBuffer::new(8);
        let gain_reduction = Arc::new(AtomicU32::new(0));
        let (comp_input, sidechain_reduction) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
        let queues = Queues {
            commands,
            midi,
            scope: to_scope,
            retired: to_main,
            record: tap,
            gain_reduction,
            comp_input,
            sidechain_reduction,
            seq_step: Arc::new(AtomicU32::new(u32::MAX)),
        };
        let mut callback = Callback::new(engine, queues, 48_000.0, 120.0);

        // Hold a note, let it settle, then swap patches mid-note.
        to_audio.push(Command::Note(NoteEvent::On { key: 69, velocity: 1.0 })).unwrap();
        let mut out = vec![0.0f32; 9600];
        callback.fill(&mut out[..4800], 1);
        to_audio.push(Command::Patch { zone: 0, patch: PreparedPatch::new(&sine) }).unwrap();
        callback.fill(&mut out[4800..], 1);

        // A 440 Hz sine at this level moves at most ~0.025 per sample; an
        // abrupt restart would jump by the whole amplitude.
        let max_step = out.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(max_step < 0.05, "click: a jump of {max_step}");
        assert!(out[9000..].iter().any(|x| x.abs() > 0.1), "the held note keeps sounding after the swap");
        assert!(retired.pop().is_ok(), "the old patch goes back to the main thread to be dropped");
    }

    #[test]
    fn with_drums_sends_low_keys_to_the_kit() {
        let engine = Engine::new(PreparedPatch::new(&Patch::default()), 48_000.0);
        let mut band = WithDrums { source: engine, drums: DrumKit::new(48_000.0), split: 48 };
        band.handle(NoteEvent::On { key: 36, velocity: 1.0 }); // C2: the kick
        let p: Vec<Parts> = (0..2400).map(|_| band.next_parts()).collect();
        assert!(p.iter().any(|p| p.kick.abs() > 0.1), "the kick sounds, and keys the sidechain");
        assert!(p.iter().all(|p| p.music == 0.0), "and the patch stays silent");
        band.handle(NoteEvent::On { key: 60, velocity: 1.0 }); // C4: the patch
        assert!(
            (0..2400).map(|_| band.next_parts()).any(|p| p.music.abs() > 0.01),
            "the patch plays from the split up"
        );
    }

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
