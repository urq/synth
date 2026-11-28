//! # Voices
//!
//! A **voice** is one complete copy of the sound chain: oscillators, mixer,
//! filter, envelopes, all able to play one note. A polyphonic synth is just
//! several voices side by side (that's the next step); a monophonic one like
//! the Minimoog has exactly one.
//!
//! A voice is split in two: the **graph**, everything up to the amplifier,
//! and the **amp envelope**, kept separate so the engine can ask the one
//! question it needs to manage voices: *has this voice finished sounding?*
//! Once the amp envelope's release ends, the voice is idle and free to play
//! another note.

use crate::env::Adsr;
use crate::signal::{Ctx, Signal};

/// One playable copy of a patch: a sound graph and the envelope that sets
/// its volume.
pub struct Voice {
    graph: Box<dyn Signal>,
    amp_env: Adsr,
}

impl Voice {
    pub fn new(graph: Box<dyn Signal>, amp_env: Adsr) -> Self {
        Self { graph, amp_env }
    }

    /// The next sample: the graph, through the amplifier (the amp envelope),
    /// scaled by how hard the note was played.
    pub fn next(&mut self, ctx: &Ctx) -> f32 {
        self.graph.next(ctx) * self.amp_env.next(ctx) * ctx.velocity
    }

    /// True once the amp envelope has finished its release.
    pub fn is_idle(&self) -> bool {
        self.amp_env.is_idle()
    }
}

/// A voice is a signal too, so it can be rendered or played like any other.
impl Signal for Voice {
    fn next(&mut self, ctx: &Ctx) -> f32 {
        Voice::next(self, ctx)
    }
}

// ── The engine ──────────────────────────────────────────────────────────────
//
// # Polyphony: playing chords
//
// To play several notes at once, a synth simply has several voices, each a
// full copy of the patch, and hands each new note to one of them. That
// bookkeeping is **voice allocation**:
//
// - A key goes down → find a voice that's **idle** (silent, its release
//   finished) and give it the note.
// - No idle voice? → **steal** one. We take a voice that's already been
//   released (its note is just ringing out) if there is one, oldest first,
//   because cutting a fading tail is least noticeable. Only if every voice is
//   still held do we take the oldest held note.
// - A key comes up → release whichever voice is playing it. The voice keeps
//   sounding through its release and becomes idle by itself.
//
// Stealing is done gently: the stolen voice isn't reset. Its envelope starts
// the new note's attack *from its current level*, and its oscillators carry on
// from their current phase at the new pitch, so nothing jumps and nothing
// clicks.
//
// Early polyphonic synths made this very literal: the Prophet-5 (1978) had
// five complete sets of voice circuitry and a small computer doing exactly
// this allocation. Ours has 8.
//
// # Mixing and the output
//
// Each voice is scaled by `VOICE_GAIN` so a few notes together don't pile up
// far past full scale, the sum is scaled by the patch's master gain, and the
// soft clipper rounds off whatever still pokes past ±1.

use crate::event::{key_to_freq, NoteEvent};
use crate::output::soft_clip;
use crate::patch::{Patch, VoiceMode};

/// How many notes can sound at once.
pub const MAX_VOICES: usize = 8;

/// Each voice's share of the mix: three full-level notes sum to about 1.2,
/// which the soft clipper only gently rounds.
const VOICE_GAIN: f32 = 0.4;

/// A patch turned into ready-to-play voices. Building voices allocates
/// memory, so this is done before handing them to the audio thread.
pub struct PreparedPatch {
    voices: Vec<Voice>,
    // Read by mono mode in the next step.
    #[allow(dead_code)]
    mode: VoiceMode,
    #[allow(dead_code)]
    glide_s: f32,
    master_gain: f32,
}

impl PreparedPatch {
    pub fn new(patch: &Patch) -> Self {
        Self {
            voices: (0..MAX_VOICES).map(|_| patch.build_voice()).collect(),
            mode: patch.voice_mode,
            glide_s: patch.glide_s,
            master_gain: patch.master_gain,
        }
    }
}

/// What the engine knows about each voice besides its sound.
#[derive(Debug, Clone, Copy)]
struct Slot {
    /// The key holding this voice down, if any. `None` once released.
    key: Option<u8>,
    /// When this voice last started a note (a running count), for stealing
    /// the oldest.
    started: u64,
    /// The context this voice sees: its note, gate and trigger.
    ctx: Ctx,
}

/// Turns note events into sound: owns the voices and allocates them.
pub struct Engine {
    patch: PreparedPatch,
    slots: Vec<Slot>,
    /// Counts note-ons, to tell which voice is oldest.
    clock: u64,
}

impl Engine {
    pub fn new(patch: PreparedPatch, sample_rate: f32) -> Self {
        let slot = Slot { key: None, started: 0, ctx: Ctx::new(sample_rate) };
        let slots = vec![slot; patch.voices.len()];
        Self { patch, slots, clock: 0 }
    }

    pub fn handle(&mut self, ev: NoteEvent) {
        match ev {
            NoteEvent::On { key, velocity } => {
                let i = self.pick_voice();
                self.clock += 1;
                let slot = &mut self.slots[i];
                slot.key = Some(key);
                slot.started = self.clock;
                slot.ctx.freq = key_to_freq(key);
                slot.ctx.velocity = velocity;
                slot.ctx.gate = true;
                slot.ctx.trigger = true;
            }
            NoteEvent::Off { key } => {
                for slot in self.slots.iter_mut().filter(|s| s.key == Some(key)) {
                    slot.key = None;
                    slot.ctx.gate = false;
                }
            }
            NoteEvent::AllOff => {
                for slot in &mut self.slots {
                    slot.key = None;
                    slot.ctx.gate = false;
                }
            }
        }
    }

    /// Which voice gets a new note: an idle one, else the oldest released
    /// one, else the oldest of all.
    fn pick_voice(&self) -> usize {
        let indices = 0..self.slots.len();
        let oldest = |candidates: &mut dyn Iterator<Item = usize>| candidates.min_by_key(|&i| self.slots[i].started);
        indices
            .clone()
            .find(|&i| self.slots[i].key.is_none() && self.patch.voices[i].is_idle())
            .or_else(|| oldest(&mut indices.clone().filter(|&i| self.slots[i].key.is_none())))
            .or_else(|| oldest(&mut indices.clone()))
            .expect("an engine always has at least one voice")
    }

    /// Mix every sounding voice into one output sample.
    pub fn next_sample(&mut self) -> f32 {
        let mut sum = 0.0;
        for (voice, slot) in self.patch.voices.iter_mut().zip(&mut self.slots) {
            // Idle voices with no note are silent; skip them to save work.
            if slot.ctx.gate || slot.ctx.trigger || !voice.is_idle() {
                sum += voice.next(&slot.ctx);
                slot.ctx.trigger = false;
            }
        }
        soft_clip(sum * VOICE_GAIN * self.patch.master_gain)
    }

    pub fn sample_rate(&self) -> f32 {
        self.slots[0].ctx.sample_rate
    }

    /// True when nothing is held and every release has finished.
    pub fn is_silent(&self) -> bool {
        self.slots.iter().all(|s| s.key.is_none()) && self.patch.voices.iter().all(Voice::is_idle)
    }

    /// How many voices are sounding (held or still releasing).
    pub fn active_voices(&self) -> usize {
        self.patch.voices.iter().zip(&self.slots).filter(|(v, s)| s.key.is_some() || !v.is_idle()).count()
    }

    /// The keys currently held down, in order.
    pub fn held_keys(&self) -> Vec<u8> {
        let mut keys: Vec<u8> = self.slots.iter().filter_map(|s| s.key).collect();
        keys.sort_unstable();
        keys
    }

    /// Switch to a new patch, returning the old one (so it can be dropped
    /// somewhere other than the audio thread). Held notes restart on the new
    /// voices; notes that were only ringing out are cut.
    pub fn swap_patch(&mut self, patch: PreparedPatch) -> PreparedPatch {
        let old = std::mem::replace(&mut self.patch, patch);
        let rate = self.sample_rate();
        let held: Vec<(u8, f32)> = self.slots.iter().filter_map(|s| s.key.map(|k| (k, s.ctx.velocity))).collect();
        self.slots = vec![Slot { key: None, started: 0, ctx: Ctx::new(rate) }; self.patch.voices.len()];
        for (key, velocity) in held {
            self.handle(NoteEvent::On { key, velocity });
        }
        old
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::NoteEvent::{Off, On};
    use crate::patch::{EnvParams, OscParams, Patch, WaveKind};

    const RATE: f32 = 48_000.0;

    /// A plain sine through an open filter, quick envelope.
    fn sine_patch() -> Patch {
        Patch {
            oscs: vec![OscParams { wave: WaveKind::Sine, ..OscParams::default() }],
            amp_env: EnvParams { attack_s: 0.005, decay_s: 0.0, sustain: 1.0, release_s: 0.05 },
            ..Patch::default()
        }
    }

    fn engine(p: &Patch) -> Engine {
        Engine::new(PreparedPatch::new(p), RATE)
    }

    fn run(e: &mut Engine, seconds: f32) -> Vec<f32> {
        (0..(seconds * RATE) as usize).map(|_| e.next_sample()).collect()
    }

    fn on(key: u8) -> NoteEvent {
        On { key, velocity: 1.0 }
    }

    #[test]
    fn chord_uses_three_voices() {
        let mut e = engine(&sine_patch());
        for k in [60, 64, 67] {
            e.handle(on(k));
        }
        run(&mut e, 0.05);
        assert_eq!(e.active_voices(), 3);
        assert_eq!(e.held_keys(), vec![60, 64, 67]);
    }

    #[test]
    fn ninth_note_steals_oldest() {
        let mut e = engine(&sine_patch());
        for k in 60..69 {
            e.handle(on(k));
            run(&mut e, 0.01);
        }
        assert_eq!(e.active_voices(), MAX_VOICES);
        assert_eq!(e.held_keys(), (61..69).collect::<Vec<u8>>(), "key 60, the oldest, was stolen");
    }

    #[test]
    fn released_voices_are_stolen_before_held_ones() {
        let mut e = engine(&Patch { amp_env: EnvParams { release_s: 5.0, ..sine_patch().amp_env }, ..sine_patch() });
        for k in 60..68 {
            e.handle(on(k));
        }
        run(&mut e, 0.01);
        e.handle(Off { key: 65 }); // releasing, still sounding
        e.handle(on(70));
        assert_eq!(e.held_keys(), vec![60, 61, 62, 63, 64, 66, 67, 70]);
    }

    #[test]
    fn note_off_releases_only_that_key() {
        let mut e = engine(&sine_patch());
        for k in [60, 64, 67] {
            e.handle(on(k));
        }
        e.handle(Off { key: 64 });
        assert_eq!(e.held_keys(), vec![60, 67]);
    }

    #[test]
    fn voices_free_after_release() {
        let mut e = engine(&sine_patch());
        e.handle(on(60));
        run(&mut e, 0.1);
        assert!(!e.is_silent());
        e.handle(Off { key: 60 });
        run(&mut e, 0.1);
        assert!(e.is_silent());
        assert_eq!(e.active_voices(), 0);
    }

    #[test]
    fn stealing_does_not_click() {
        let mut e = engine(&sine_patch());
        let mut out = Vec::new();
        for k in 48..64 {
            e.handle(on(k));
            out.extend(run(&mut e, 0.02));
        }
        let step = out.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(step < 0.2, "largest sample-to-sample jump {step}");
    }

    #[test]
    fn output_bounded() {
        let mut e = engine(&Patch { master_gain: 2.0, ..Patch::default() });
        for k in [36, 40, 43, 48, 52, 55, 60, 64] {
            e.handle(on(k));
        }
        assert!(run(&mut e, 0.5).iter().all(|x| x.abs() <= 1.0));
    }

    #[test]
    fn all_off_releases_everything() {
        let mut e = engine(&sine_patch());
        for k in [60, 64] {
            e.handle(on(k));
        }
        e.handle(NoteEvent::AllOff);
        assert!(e.held_keys().is_empty());
    }
}
