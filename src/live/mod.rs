//! # Playing live
//!
//! Two threads cooperate:
//!
//! - the **main thread** owns the window, reads the keyboard and mouse ~60
//!   times a second, and turns changes into note events and settings;
//! - the **audio thread** (see [`audio`]) receives those events and makes
//!   sound, without ever waiting on the main thread. It sends every sample
//!   back for the window's oscilloscope (see [`scope`]) and spectrum
//!   analyzer (see [`spectrum`]).

pub mod audio;
pub mod grid;
pub mod keys;
pub mod midi_in;
pub mod player;
pub mod record;
pub mod reload;
pub mod scope;
pub mod spectrum;
pub mod voice;

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use anyhow::Context;
use minifb::{Key, MouseButton, MouseMode, Window, WindowOptions};

use crate::engine::PreparedPatch;
use crate::fx::drive::DriveSettings;
use crate::fx::eq::EqBands;
use crate::fx::gate::Pattern;
use crate::fx::settings::FxSettings;
use crate::fx::tape::TapeMode;
use crate::fx::FxChange;
use crate::live::audio::{start_audio, AudioSource, Command, Queues};
use crate::live::grid::StepGrid;
use crate::live::keys::KeyTracker;
use crate::live::record::Deck;
use crate::live::reload::Versions;
use crate::live::scope::Scope;
use crate::live::spectrum::{Spectrum, FFT_SIZE};
use crate::live::voice::{Controls, LfoTarget, CUTOFF_RANGE, ENVELOPES, LFO_SHAPES, LFO_TARGETS, WAVES};
use crate::patch::Patch;
use crate::plot::spectrum_db;
use crate::quiz::score::compare;
use crate::sequencer;
use crate::tempo::{div, Division};

const WIDTH: usize = 640;
const HEIGHT: usize = 510;
/// Height of the waveform button row at the top; the piano sits below it.
const BUTTONS_H: usize = 60;
/// Where the piano ends; the oscilloscope sits below it, then the spectrum.
const PIANO_BOTTOM: usize = 220;
const SCOPE_BOTTOM: usize = 360;
/// Room for far more events than a person can produce between batches.
const EVENT_QUEUE: usize = 1024;
/// The stutter keys and the note length each holds, longest first.
const STUTTER_KEYS: [(Key, u32); 4] = [(Key::Key1, 4), (Key::Key2, 8), (Key::Key3, 16), (Key::Key4, 32)];
/// Key 8's gate rhythm, in sixteenths: the 3-3-2, a fixed reference next to
/// key 7, which plays whatever the step grid holds.
const GATE_ALT: &str = "x..x..x.x..x.x..";
/// Replaced patches on their way back to be dropped; see [`audio`].
const RETIRED_QUEUE: usize = 16;
/// About 0.7 s of samples at 48 kHz: plenty of slack for the window, which
/// empties it 60 times a second.
const SCOPE_QUEUE: usize = 32_768;

const BG: u32 = 0x1e1e1e;
const PANEL: u32 = 0x2c2c2c;
const INK: u32 = 0xd8d8d8;
const WHITE: u32 = 0xeeeeee;
const BLACK: u32 = 0x333333;
const LIT: u32 = 0x4a90e2;
const TRACE: u32 = 0x7ed321;
const GRID: u32 = 0x3a3a3a;
/// Every other beat's squares in the step grid, so the beats are easy to count.
const PANEL_ALT: u32 = 0x363636;

/// What the window is playing, which decides what it shows.
pub enum Panel {
    /// The playground voice: the window writes `Controls` (waveform buttons,
    /// 1–5, B, arrows, ...) and the voice reads them.
    Playground(Arc<Controls>),
    /// Patch files, one per zone (just one unless it's a split). Their sound
    /// is set by the files, so the window shows only the piano, and watches
    /// each file to reload it into its zone when it's saved. `title`
    /// describes the setup for the title bar.
    ///
    /// With a `target` (from `synth match`), each save of the first file is
    /// scored against the target (see [`crate::quiz::score`]), and Enter
    /// switches between hearing the target and hearing the file.
    ///
    /// With an `fx` file (see [`crate::fx::settings`]), the step grid's gate
    /// pattern is loaded from it, saved to it on every edit, and reloaded
    /// when the file is saved elsewhere.
    ///
    /// With a `pattern` file (see [`crate::sequencer`]), P starts and stops
    /// the sequencer playing it, and saving the file reloads it.
    Patches {
        files: Vec<PathBuf>,
        title: String,
        target: Option<Box<Patch>>,
        fx: Option<PathBuf>,
        pattern: Option<PathBuf>,
    },
}

/// Open the window and play `make`'s source from the computer keyboard, and
/// from a MIDI keyboard if one is connected (`midi_in` picks one by name),
/// until the window is closed or Escape is pressed. `bpm` is the tempo the
/// effects keep time by.
pub fn run<A: AudioSource>(
    make: impl FnOnce(f32) -> A,
    panel: Panel,
    midi_in: Option<&str>,
    bpm: f32,
) -> anyhow::Result<()> {
    let (mut to_audio, from_main) = rtrb::RingBuffer::new(EVENT_QUEUE);
    let (from_keyboard, to_audio_midi) = rtrb::RingBuffer::new(EVENT_QUEUE);
    // Kept alive until the window closes; dropping it disconnects.
    let _midi = match midi_in::open(midi_in, from_keyboard)? {
        Some((connection, name)) => {
            println!("MIDI keyboard: {name}");
            Some(connection)
        }
        None => None,
    };
    let (to_scope, mut from_audio) = rtrb::RingBuffer::new(SCOPE_QUEUE);
    let (to_main, mut retired) = rtrb::RingBuffer::new(RETIRED_QUEUE);
    let (tap, recorded, switch) = record::tap(record::QUEUE);
    let gain_reduction = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let comp_input = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let sidechain_reduction = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let seq_step = Arc::new(std::sync::atomic::AtomicU32::new(u32::MAX));
    let queues = Queues {
        commands: from_main,
        midi: to_audio_midi,
        scope: to_scope,
        retired: to_main,
        record: tap,
        gain_reduction: gain_reduction.clone(),
        comp_input: comp_input.clone(),
        sidechain_reduction: sidechain_reduction.clone(),
        seq_step: seq_step.clone(),
    };
    let (_stream, sample_rate) = start_audio(make, queues, bpm)?;
    let mut stutter: Option<Division> = None;
    let mut tape: Option<TapeMode> = None;
    // The gate: key 7 plays the step grid's pattern, key 8 the fixed 3-3-2.
    // `gate` is the key sounding, and `gate_started` when the gate began,
    // to place the grid's playhead.
    let fx_file = match &panel {
        Panel::Patches { fx, .. } => fx.clone(),
        Panel::Playground(_) => None,
    };
    let mut fx_settings = match &fx_file {
        Some(path) => load_or_create_fx(path)?,
        None => FxSettings::default(),
    };
    let mut grid = StepGrid::new(&fx_settings.gate.pattern, fx_settings.gate.step);
    let alt_gate = Pattern::parse(GATE_ALT, div(1, 16)).map_err(anyhow::Error::msg)?;
    let fx_changes = fx_file.as_deref().map(reload::watch).transpose()?;
    let mut gate: Option<Key> = None;
    let mut gate_started = Instant::now();
    // Bus drive comes from the effects file; holding 9 bypasses it.
    let mut drive_bypassed = false;
    let _ = to_audio.push(Command::Fx(FxChange::Drive(fx_settings.drive)));
    // The EQ too; holding [ bypasses it.
    let mut eq_bypassed = false;
    let _ = to_audio.push(Command::Fx(FxChange::Eq(fx_settings.eq_bands())));
    // The reverb too; holding ] bypasses it.
    let mut reverb_bypassed = false;
    let _ = to_audio.push(Command::Fx(FxChange::Reverb(fx_settings.reverb)));
    // The compressor too; holding - bypasses it.
    let mut comp_bypassed = false;
    let _ = to_audio.push(Command::Fx(FxChange::Compressor(fx_settings.compressor)));
    // The sequencer: its pattern file (sent now, and again on every save),
    // started and stopped with P.
    let pattern_file = match &panel {
        Panel::Patches { pattern, .. } => pattern.clone(),
        Panel::Playground(_) => None,
    };
    // The pattern as last sent, kept here too so the drum grid can show
    // and edit it.
    let mut seq_pattern: Option<sequencer::Pattern> = None;
    if let Some(path) = &pattern_file {
        let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let p = sequencer::Pattern::from_toml(&text).map_err(|e| anyhow::anyhow!("in {}: {e}", path.display()))?;
        seq_pattern = Some(p);
        let _ = to_audio.push(Command::Pattern(p));
    }
    let pattern_changes = pattern_file.as_deref().map(reload::watch).transpose()?;
    let mut sequencing = false;
    let mut p_was_down = false;
    // The kick's sidechain too; holding = bypasses it.
    let mut sidechain_bypassed = false;
    let _ = to_audio.push(Command::Fx(FxChange::Sidechain(fx_settings.sidechain)));
    // The pump too; holding 0 bypasses it.
    let mut pump_bypassed = false;
    let _ = to_audio.push(Command::Fx(FxChange::Pump(fx_settings.pump)));
    let mut deck = Deck::new(switch, recorded, sample_rate);
    let mut r_was_down = false;
    // One watcher per patch file, in zone order.
    let changes = match &panel {
        Panel::Patches { files, .. } => files.iter().map(|f| reload::watch(f)).collect::<anyhow::Result<Vec<_>>>()?,
        Panel::Playground(_) => Vec::new(),
    };
    // Whether the last save failed to parse, to flag it in the title.
    let mut patch_error = false;
    // Each zone's current and previous version, for Tab's A/B compare, and
    // which zone Tab acts on: the one saved most recently.
    let mut versions = match &panel {
        Panel::Patches { files, .. } => files
            .iter()
            .map(|f| {
                let text = std::fs::read_to_string(f)?;
                Ok(Versions::new(reload::load_patch(&text).map_err(anyhow::Error::msg)?))
            })
            .collect::<anyhow::Result<Vec<_>>>()?,
        Panel::Playground(_) => Vec::new(),
    };
    let mut ab_zone = 0;
    let mut tab_was_down = false;
    // Match mode: the target, the latest score, and whether Enter has
    // switched to hearing the target.
    let target = match &panel {
        Panel::Patches { target, .. } => target.as_deref().cloned(),
        Panel::Playground(_) => None,
    };
    let score_against = |patch: &Patch, target: &Patch| {
        let c = compare(patch, target);
        println!("{}", c.report());
        c.score
    };
    let mut score = match (&target, versions.first()) {
        (Some(t), Some(v)) => Some(score_against(v.playing(), t)),
        _ => None,
    };
    let mut hearing_target = false;
    let mut enter_was_down = false;
    let mut scope = Scope::new(sample_rate);
    let mut analyzer = Spectrum::new(SPECTRUM_W);

    let mut window = Window::new("synth", WIDTH, HEIGHT, WindowOptions::default())?;
    window.set_target_fps(60);
    let mut keys = KeyTracker::new();
    let mut pixels = vec![0u32; WIDTH * HEIGHT];
    let mut mouse_was_down = false;
    let mut toggles_down: Vec<Key> = Vec::new();
    println!("Play with A S D F G H J K (white) and W E T Y U (black). Z/X: octave. Space: all notes off. R: record. Esc: quit.");
    println!("Spectrum: 20 Hz – 20 kHz left to right, grid lines at 100 Hz, 1 kHz, 10 kHz and every 20 dB.");
    match &panel {
        Panel::Playground(_) => print_playground_help(),
        Panel::Patches { files, .. } => {
            if !files.is_empty() {
                let names: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
                println!("Edit and save {} to hear the change.", names.join(" or "));
                println!("Tab: A/B compare with the version from before your last save.");
            }
            println!("Hold 1 / 2 / 3 / 4: stutter at 1/4, 1/8, 1/16, 1/32 ({bpm} BPM). Shortest held wins.");
            println!("Hold 5: tape stop (over one beat). Hold 6: reverse the last beat.");
            if fx_settings.drive.shape != crate::patch::DriveShape::Off {
                println!("Bus drive is on (from the effects file). Hold 9 to hear without it.");
            }
            if !fx_settings.eq.is_empty() {
                println!(
                    "The EQ is on ({} band(s), from the effects file). Hold [ to hear without it.",
                    fx_settings.eq.len()
                );
            }
            if fx_settings.reverb.is_on() {
                println!("The reverb is on (from the effects file). Hold ] to hear without it.");
            }
            if fx_settings.compressor.is_on() {
                println!("The compressor is on (from the effects file); the title shows how many dB it's taking off. Hold - to hear without it.");
            }
            if let Some(path) = &pattern_file {
                println!(
                    "P: start or stop the pattern ({}). Edit and save it to change it as it plays.",
                    path.display()
                );
                println!(
                    "The drum grid (where the piano usually is): a row per drum (kick, snare, clap, closed hat, open hat)."
                );
                println!("  Click a cell to cycle it: nothing → hit → accent. It saves to the pattern file.");
            }
            if fx_settings.sidechain.is_on() {
                println!("The kick's sidechain is on (from the effects file): kicks duck the music. Hold = to hear without it.");
            }
            if fx_settings.pump.is_on() {
                println!(
                    "The pump is on (from the effects file): every {} at {bpm} BPM, counting from your first note. Hold 0 to hear without it.",
                    fx_settings.pump.rate
                );
            }
            println!("Hold 7: gate with the step grid's rhythm; click its squares (top of the window) to edit it.");
            println!("        Each click cycles a square: rest → pulse → hold. Hold 8: gate in a fixed 3-3-2.");
            match &fx_file {
                Some(path) => println!("The grid saves to {}, and picks up edits to it.", path.display()),
                None => println!("Add --fx patches/fx.toml to keep the grid's rhythm in a file."),
            }
            if target.is_some() {
                println!("Enter: switch between hearing the target and your patch. Each save is scored.");
            }
        }
    }

    while window.is_open() && !window.is_key_down(Key::Escape) {
        let down = window.get_keys();
        if let Panel::Playground(controls) = &panel {
            read_controls(&window, controls, &down, &mut mouse_was_down, &mut toggles_down);
        }

        // A window that isn't focused never sees key-ups: release everything
        // rather than leave notes stuck on.
        let events = if has_focus(&window) { keys.update(&down) } else { keys.release_all() };
        for ev in events {
            // Only fails if the queue is full, which would need >1000 key
            // changes inside one frame; dropping one is harmless.
            let _ = to_audio.push(Command::Note(ev));
        }

        // A patch file was saved: parse it here, build its voices here
        // (allocating, so not on the audio thread), and send them over for
        // its zone.
        if let Panel::Patches { files, .. } = &panel {
            for (zone, (path, changes)) in files.iter().zip(&changes).enumerate() {
                if changes.try_recv().is_err() {
                    continue;
                }
                let loaded =
                    std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|t| reload::load_patch(&t));
                match loaded {
                    Ok(patch) => {
                        let _ = to_audio.push(Command::Patch { zone, patch: PreparedPatch::new(&patch) });
                        println!("reloaded {}", path.display());
                        if let (Some(t), 0) = (&target, zone) {
                            score = Some(score_against(&patch, t));
                            hearing_target = false;
                        }
                        versions[zone].loaded(patch);
                        ab_zone = zone;
                        patch_error = false;
                    }
                    Err(e) => {
                        eprintln!("{} not reloaded, still playing the last good version:\n{e}", path.display());
                        patch_error = true;
                    }
                }
            }
        }
        // Old patches the audio thread is done with get dropped here.
        while retired.pop().is_ok() {}

        // R starts or stops recording on the press, not while held.
        // Held number keys stutter (patch mode only: the playground uses them
        // for waveforms). The shortest note length held wins, so holding 1
        // then adding 2, 3, 4 builds up.
        if let Panel::Patches { .. } = &panel {
            let wanted = STUTTER_KEYS.iter().rev().find(|(k, _)| down.contains(k)).map(|&(_, den)| div(1, den));
            if wanted != stutter {
                stutter = wanted;
                let _ = to_audio.push(Command::Fx(FxChange::Stutter(wanted)));
            }
            // 5 and 6 hold the tape effects; reverse wins if both are held.
            let wanted = if down.contains(&Key::Key6) {
                Some(TapeMode::Reverse)
            } else if down.contains(&Key::Key5) {
                Some(TapeMode::Stop)
            } else {
                None
            };
            if wanted != tape {
                tape = wanted;
                let _ = to_audio.push(Command::Fx(FxChange::Tape(wanted)));
            }
            // The effects file was saved: reload the grid from it. (Saving
            // it ourselves after a click comes back here too, unchanged.)
            if let Some(changes) = &fx_changes
                && changes.try_recv().is_ok()
                && let Some(path) = &fx_file
            {
                match std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|t| FxSettings::from_toml(&t)) {
                    Ok(s) if s == fx_settings => {}
                    Ok(s) => {
                        if !drive_bypassed {
                            let _ = to_audio.push(Command::Fx(FxChange::Drive(s.drive)));
                        }
                        let eq = if eq_bypassed { EqBands::default() } else { s.eq_bands() };
                        let _ = to_audio.push(Command::Fx(FxChange::Eq(eq)));
                        let reverb = if reverb_bypassed { s.reverb.off() } else { s.reverb };
                        let _ = to_audio.push(Command::Fx(FxChange::Reverb(reverb)));
                        let comp = if comp_bypassed { s.compressor.off() } else { s.compressor };
                        let _ = to_audio.push(Command::Fx(FxChange::Compressor(comp)));
                        let sc = if sidechain_bypassed { s.sidechain.off() } else { s.sidechain };
                        let _ = to_audio.push(Command::Fx(FxChange::Sidechain(sc)));
                        let pump = if pump_bypassed { s.pump.off() } else { s.pump };
                        let _ = to_audio.push(Command::Fx(FxChange::Pump(pump)));
                        grid = StepGrid::new(&s.gate.pattern, s.gate.step);
                        fx_settings = s;
                        let d = fx_settings.drive;
                        println!(
                            "reloaded {}: gate {}, drive {:?} ×{}",
                            path.display(),
                            grid.text(),
                            d.shape,
                            d.amount
                        );
                        if gate == Some(Key::Key7) {
                            let _ = to_audio.push(Command::Fx(FxChange::Gate(Some(grid.pattern()))));
                        }
                    }
                    Err(e) => eprintln!("{} not reloaded:\n{e}", path.display()),
                }
            }

            // A fresh click, anywhere in the window.
            let mouse_down = window.get_mouse_down(MouseButton::Left);
            let click = if mouse_down && !mouse_was_down { window.get_mouse_pos(MouseMode::Discard) } else { None }
                .filter(|&(x, y)| x >= 0.0 && y >= 0.0);
            mouse_was_down = mouse_down;

            // A click on the drum grid cycles a cell, sends the pattern (heard
            // on the sequencer's next pass) and saves it to the pattern file.
            if let Some((x, y)) = click
                && let Some(p) = &mut seq_pattern
                && let Some((row, step)) = drum_cell_at(x, y, p.steps)
                && let Some(path) = &pattern_file
            {
                p.cycle_drum(row, step);
                let _ = to_audio.push(Command::Pattern(*p));
                let saved = std::fs::read_to_string(path).and_then(|text| std::fs::write(path, p.rewrite_file(&text)));
                if let Err(e) = saved {
                    eprintln!("couldn't save {}: {e}", path.display());
                }
            }

            // A click on the gate grid edits a square, heard straight away if
            // key 7 is held, and saved to the effects file if there is one.
            if let Some((x, y)) = click
                && (0.0..GRID_H as f32).contains(&y)
            {
                let n = grid.cells().len();
                grid.click((x as usize * n / WIDTH).min(n - 1));
                fx_settings.gate.pattern = grid.text();
                if gate == Some(Key::Key7) {
                    let _ = to_audio.push(Command::Fx(FxChange::Gate(Some(grid.pattern()))));
                }
                match &fx_file {
                    Some(path) => {
                        // Only the pattern line changes; comments and the
                        // rest of the file are kept.
                        let text = std::fs::read_to_string(path).unwrap_or_default();
                        if let Err(e) = std::fs::write(path, fx_settings.rewrite_gate_pattern(&text)) {
                            eprintln!("couldn't save {}: {e}", path.display());
                        }
                    }
                    None => println!("gate pattern = \"{}\"", grid.text()),
                }
            }

            // Holding 9 bypasses the bus drive, to compare with and without.
            let bypass = down.contains(&Key::Key9);
            if bypass != drive_bypassed {
                drive_bypassed = bypass;
                let drive = if bypass { DriveSettings::OFF } else { fx_settings.drive };
                let _ = to_audio.push(Command::Fx(FxChange::Drive(drive)));
            }

            // Holding [ bypasses the EQ.
            let bypass = down.contains(&Key::LeftBracket);
            if bypass != eq_bypassed {
                eq_bypassed = bypass;
                let eq = if bypass { EqBands::default() } else { fx_settings.eq_bands() };
                let _ = to_audio.push(Command::Fx(FxChange::Eq(eq)));
            }

            // Holding ] bypasses the reverb.
            let bypass = down.contains(&Key::RightBracket);
            if bypass != reverb_bypassed {
                reverb_bypassed = bypass;
                let reverb = if bypass { fx_settings.reverb.off() } else { fx_settings.reverb };
                let _ = to_audio.push(Command::Fx(FxChange::Reverb(reverb)));
            }

            // Holding - bypasses the compressor.
            let bypass = down.contains(&Key::Minus);
            if bypass != comp_bypassed {
                comp_bypassed = bypass;
                let comp = if bypass { fx_settings.compressor.off() } else { fx_settings.compressor };
                let _ = to_audio.push(Command::Fx(FxChange::Compressor(comp)));
            }

            // The pattern file was saved: send the new one. The sequencer
            // carries on from the same step.
            if let Some(changes) = &pattern_changes
                && changes.try_recv().is_ok()
                && let Some(path) = &pattern_file
            {
                match std::fs::read_to_string(path)
                    .map_err(|e| e.to_string())
                    .and_then(|t| sequencer::Pattern::from_toml(&t))
                {
                    // Saving it ourselves after a click comes back here too, unchanged.
                    Ok(p) if Some(p) == seq_pattern => {}
                    Ok(p) => {
                        seq_pattern = Some(p);
                        let _ = to_audio.push(Command::Pattern(p));
                        println!("reloaded {}", path.display());
                    }
                    Err(e) => eprintln!("{} not reloaded, still playing the last good version:\n{e}", path.display()),
                }
            }
            // P starts and stops it, on the press.
            let p_down = down.contains(&Key::P);
            if p_down && !p_was_down && pattern_file.is_some() {
                sequencing = !sequencing;
                let _ = to_audio.push(Command::Transport(sequencing));
            }
            p_was_down = p_down;

            // Holding = bypasses the kick's sidechain.
            let bypass = down.contains(&Key::Equal);
            if bypass != sidechain_bypassed {
                sidechain_bypassed = bypass;
                let sc = if bypass { fx_settings.sidechain.off() } else { fx_settings.sidechain };
                let _ = to_audio.push(Command::Fx(FxChange::Sidechain(sc)));
            }

            // Holding 0 bypasses the pump. It keeps counting while
            // bypassed, so letting go lands back on the beat.
            let bypass = down.contains(&Key::Key0);
            if bypass != pump_bypassed {
                pump_bypassed = bypass;
                let pump = if bypass { fx_settings.pump.off() } else { fx_settings.pump };
                let _ = to_audio.push(Command::Fx(FxChange::Pump(pump)));
            }

            // 8 wins over 7 if both are held.
            let wanted = [Key::Key8, Key::Key7].into_iter().find(|k| down.contains(k));
            if wanted != gate {
                if gate.is_none() {
                    gate_started = Instant::now();
                }
                gate = wanted;
                let pattern = wanted.map(|k| if k == Key::Key8 { alt_gate } else { grid.pattern() });
                let _ = to_audio.push(Command::Fx(FxChange::Gate(pattern)));
            }
        }

        // Tab swaps to the other remembered version of the last-saved patch.
        let tab_down = down.contains(&Key::Tab);
        if tab_down
            && !tab_was_down
            && let Some(v) = versions.get_mut(ab_zone)
        {
            match v.toggle() {
                Some(patch) => {
                    let _ = to_audio.push(Command::Patch { zone: ab_zone, patch: PreparedPatch::new(patch) });
                    println!("A/B: {}", if v.showing_previous() { "previous version" } else { "latest version" });
                    hearing_target = false;
                }
                None => println!("A/B: nothing to compare yet; save the patch file once first."),
            }
        }
        tab_was_down = tab_down;

        // Enter switches between the target and the file (match mode).
        let enter_down = down.contains(&Key::Enter);
        if enter_down
            && !enter_was_down
            && let (Some(t), Some(v)) = (&target, versions.first())
        {
            hearing_target = !hearing_target;
            let patch = if hearing_target { t } else { v.playing() };
            let _ = to_audio.push(Command::Patch { zone: 0, patch: PreparedPatch::new(patch) });
            println!("{}", if hearing_target { "Hearing the TARGET" } else { "Hearing YOUR patch" });
        }
        enter_was_down = enter_down;

        let r_down = down.contains(&Key::R);
        let toggled = if r_down && !r_was_down { deck.toggle() } else { Ok(()) };
        r_was_down = r_down;
        // A recording problem (can't create the file, disk full) is reported
        // but doesn't stop you playing.
        if let Err(e) = toggled.and_then(|()| deck.drain()) {
            eprintln!("recording failed: {e:#}");
        }

        pixels.fill(BG);
        let status = match &panel {
            Panel::Playground(controls) => {
                draw_buttons(&mut pixels, controls.wave.load(Ordering::Relaxed));
                title(&keys, controls)
            }
            Panel::Patches { title, .. } => {
                let matching = match score {
                    Some(_) if hearing_target => " · HEARING TARGET (Enter)".to_string(),
                    Some(n) => format!(" · match {n}/100"),
                    None => String::new(),
                };
                let flag = if patch_error {
                    " · PATCH ERROR (see terminal)"
                } else if versions.get(ab_zone).is_some_and(Versions::showing_previous) {
                    " · PREVIOUS VERSION (Tab)"
                } else {
                    ""
                };
                format!("synth — {title} · octave {} (A = C{}){flag}{matching}", keys.octave(), keys.octave())
            }
        };
        let stuttering = stutter.map_or(String::new(), |d| format!("STUTTER {d} · "));
        let stuttering = match tape {
            Some(TapeMode::Stop) => format!("TAPE STOP · {stuttering}"),
            Some(TapeMode::Reverse) => format!("REVERSE · {stuttering}"),
            None => stuttering,
        };
        let driving = fx_settings.drive.shape != crate::patch::DriveShape::Off;
        let stuttering = match (driving, drive_bypassed) {
            (true, true) => format!("DRIVE BYPASSED (9) · {stuttering}"),
            (true, false) => format!("BUS DRIVE · {stuttering}"),
            _ => stuttering,
        };
        let stuttering = match (!fx_settings.eq.is_empty(), eq_bypassed) {
            (true, true) => format!("EQ BYPASSED ([) · {stuttering}"),
            (true, false) => format!("EQ · {stuttering}"),
            _ => stuttering,
        };
        let stuttering = match (fx_settings.reverb.is_on(), reverb_bypassed) {
            (true, true) => format!("REVERB BYPASSED (]) · {stuttering}"),
            (true, false) => format!("REVERB · {stuttering}"),
            _ => stuttering,
        };
        let stuttering = match (fx_settings.compressor.is_on(), comp_bypassed) {
            (true, true) => format!("COMP BYPASSED (-) · {stuttering}"),
            (true, false) => {
                let reduction = f32::from_bits(gain_reduction.load(Ordering::Relaxed));
                let input = f32::from_bits(comp_input.load(Ordering::Relaxed)).max(-99.0);
                let threshold = fx_settings.compressor.threshold_db;
                format!("COMP in {input:.0} dB (threshold {threshold:.0}), −{reduction:.0} dB · {stuttering}")
            }
            _ => stuttering,
        };
        let stuttering = match (pattern_file.is_some(), seq_step.load(Ordering::Relaxed)) {
            (false, _) => stuttering,
            (true, u32::MAX) => format!("■ PATTERN (P) · {stuttering}"),
            (true, step) => {
                let steps = seq_pattern.map_or(0, |p| p.steps);
                format!("▶ STEP {}/{steps} · {stuttering}", step + 1)
            }
        };
        let stuttering = match (fx_settings.sidechain.is_on(), sidechain_bypassed) {
            (true, true) => format!("SIDECHAIN BYPASSED (=) · {stuttering}"),
            (true, false) => {
                let db = f32::from_bits(sidechain_reduction.load(Ordering::Relaxed));
                format!("SIDECHAIN −{db:.0} dB · {stuttering}")
            }
            _ => stuttering,
        };
        let stuttering = match (fx_settings.pump.is_on(), pump_bypassed) {
            (true, true) => format!("PUMP BYPASSED (0) · {stuttering}"),
            (true, false) => format!("PUMP · {stuttering}"),
            _ => stuttering,
        };
        let stuttering = match gate {
            Some(Key::Key8) => format!("GATE 3-3-2 · {stuttering}"),
            Some(_) => format!("GATE {} · {stuttering}", grid.text()),
            None => stuttering,
        };
        window.set_title(&format!("{}{stuttering}{status}", if deck.is_recording() { "● REC · " } else { "" }));
        if let Panel::Patches { .. } = &panel {
            // The playhead: which step the gate is on, counted from when it
            // started at the tempo (shown while key 7 plays the grid).
            let playhead = (gate == Some(Key::Key7)).then(|| {
                let step_s = fx_settings.gate.step.seconds(bpm);
                (gate_started.elapsed().as_secs_f32() / step_s) as usize % grid.cells().len()
            });
            draw_grid(&mut pixels, grid.cells(), playhead);
        }
        // With a pattern, its drum grid takes the piano's place.
        match &seq_pattern {
            Some(p) => {
                let step = seq_step.load(Ordering::Relaxed);
                draw_drum_grid(&mut pixels, p, (step != u32::MAX).then_some(step as usize));
            }
            None => draw_keyboard(&mut pixels, &down),
        }
        scope.drain(&mut from_audio);
        draw_scope(&mut pixels, scope.sweep());
        let newest = scope.newest(FFT_SIZE);
        if newest.len() == FFT_SIZE {
            analyzer.update(&spectrum::columns(&spectrum_db(newest, sample_rate), SPECTRUM_W));
        }
        draw_spectrum(&mut pixels, analyzer.levels());
        window.update_with_buffer(&pixels, WIDTH, HEIGHT)?;
    }
    // Quitting mid-recording still leaves a finished, playable file.
    deck.stop()
}

fn print_playground_help() {
    println!(
        "Waveform: click a button, or press 1–5 (sine, triangle, square, thin pulse, saw). B: band-limited on/off. V: detuned 2nd oscillator. N: noise."
    );
    println!("Envelope: P cycles organ → pluck → piano-ish → brass → pad.");
    println!("Filter: hold ↑ / ↓ to sweep the cutoff, ← / → for resonance.");
    println!("LFO: L cycles off → vibrato → tremolo → filter. O cycles its shape. , / . slower / faster.");
}

/// Turn this frame's mouse and keys into playground settings.
fn read_controls(
    window: &Window,
    controls: &Controls,
    down: &[Key],
    mouse_was_down: &mut bool,
    toggles_down: &mut Vec<Key>,
) {
    // Waveform: number keys, or a fresh left click on a button.
    let number = [Key::Key1, Key::Key2, Key::Key3, Key::Key4, Key::Key5].iter().position(|k| down.contains(k));
    let mouse_down = window.get_mouse_down(MouseButton::Left);
    let clicked = match window.get_mouse_pos(MouseMode::Discard) {
        Some((x, y)) if mouse_down && !*mouse_was_down => button_at(x, y),
        _ => None,
    };
    *mouse_was_down = mouse_down;
    if let Some(i) = number.or(clicked) {
        controls.wave.store(i, Ordering::Relaxed);
    }
    // On/off switches flip on the press, not while held.
    for (key, flag) in [(Key::B, &controls.band_limited), (Key::V, &controls.detune), (Key::N, &controls.noise)] {
        if down.contains(&key) && !toggles_down.contains(&key) {
            flag.fetch_xor(true, Ordering::Relaxed);
        }
    }
    // Cycling selectors advance one step per press.
    for (key, index, len) in [
        (Key::P, &controls.envelope, ENVELOPES.len()),
        (Key::L, &controls.lfo_target, LFO_TARGETS.len()),
        (Key::O, &controls.lfo_shape, LFO_SHAPES.len()),
    ] {
        if down.contains(&key) && !toggles_down.contains(&key) {
            index.store((index.load(Ordering::Relaxed) + 1) % len, Ordering::Relaxed);
        }
    }
    *toggles_down = down.to_vec();

    // Holding an arrow sweeps the cutoff: 4% per frame is about three
    // and a half octaves per second.
    if down.contains(&Key::Up) {
        controls.set_cutoff(controls.cutoff() * 1.04);
    }
    if down.contains(&Key::Down) {
        controls.set_cutoff(controls.cutoff() / 1.04);
    }
    // Resonance: about a second to go from none to full.
    if down.contains(&Key::Right) {
        controls.set_resonance(controls.resonance() + 0.015);
    }
    if down.contains(&Key::Left) {
        controls.set_resonance(controls.resonance() - 0.015);
    }
    if down.contains(&Key::Period) {
        controls.set_lfo_rate(controls.lfo_rate.get() * 1.03);
    }
    if down.contains(&Key::Comma) {
        controls.set_lfo_rate(controls.lfo_rate.get() / 1.03);
    }
}

/// The window title doubles as a status line, since minifb can't draw text.
fn title(keys: &KeyTracker, controls: &Controls) -> String {
    let on = |flag: &std::sync::atomic::AtomicBool| flag.load(Ordering::Relaxed);
    let mut parts = vec![format!("octave {} (A = C{})", keys.octave(), keys.octave())];
    let cutoff = controls.cutoff();
    parts.push(if cutoff >= CUTOFF_RANGE.1 { "filter open".into() } else { format!("cutoff {cutoff:.0} Hz") });
    parts.push(format!("res {:.2}", controls.resonance()));
    if controls.lfo_target() != LfoTarget::Off {
        parts.push(format!(
            "LFO {:?} {:?} {:.1} Hz",
            controls.lfo_target(),
            controls.lfo_shape(),
            controls.lfo_rate.get()
        ));
    }
    parts.push(format!("env: {}", ENVELOPES[controls.envelope.load(Ordering::Relaxed) % ENVELOPES.len()].0));
    parts.push(if on(&controls.band_limited) { "band-limited" } else { "NAIVE (aliasing)" }.into());
    if on(&controls.detune) {
        parts.push("+ detuned osc".into());
    }
    if on(&controls.noise) {
        parts.push("+ noise".into());
    }
    format!("synth — {}", parts.join(" · "))
}

/// Whether the window is receiving keyboard input.
///
/// On macOS, minifb 0.29's `is_active()` is unusable: it reports the opposite
/// of its internal flag, and that flag tracks "main window within our app"
/// rather than "our app is in front", so it never notices switching apps.
/// We assume focus there; a note stuck by switching apps mid-press is cleared
/// by tapping its key again or pressing Space.
fn has_focus(window: &Window) -> bool {
    if cfg!(target_os = "macos") {
        true
    } else {
        window.is_active()
    }
}

/// Which waveform button, if any, is at window position (x, y).
fn button_at(x: f32, y: f32) -> Option<usize> {
    if x < 0.0 || y < 0.0 || y >= BUTTONS_H as f32 {
        return None;
    }
    let i = (x / (WIDTH as f32 / WAVES.len() as f32)) as usize;
    (i < WAVES.len()).then_some(i)
}

/// Read the effects file, or create it with the defaults if it's missing.
fn load_or_create_fx(path: &Path) -> anyhow::Result<FxSettings> {
    if !path.exists() {
        let defaults = FxSettings::default();
        std::fs::write(path, defaults.to_toml())?;
        println!("Wrote {} (default effect settings).", path.display());
        return Ok(defaults);
    }
    let text = std::fs::read_to_string(path)?;
    FxSettings::from_toml(&text).map_err(|e| anyhow::anyhow!("in {}: {e}", path.display()))
}

/// Height of the step grid at the top of the window in patch mode (where
/// the playground has its waveform buttons).
const GRID_H: usize = BUTTONS_H;

/// The gate's step grid: one square per step. A pulse is a lit bar that
/// stops a quarter of a step early, as the sound does, with a tick at its
/// start; a held step joins the bar before it; a rest is empty. Beats
/// alternate in shade, and the playhead's square is highlighted.
fn draw_grid(pixels: &mut [u32], cells: &[char], playhead: Option<usize>) {
    let n = cells.len();
    let (top, bottom) = (8, GRID_H - 4);
    for (i, &c) in cells.iter().enumerate() {
        let (x0, x1) = (i * WIDTH / n + 2, (i + 1) * WIDTH / n);
        let here = playhead == Some(i);
        let slot = if here {
            GRID
        } else if (i / 4) % 2 == 0 {
            PANEL
        } else {
            PANEL_ALT
        };
        fill(pixels, x0, x1 - 2, top, bottom, slot);
        if c == '.' {
            continue;
        }
        let ink = if here { WHITE } else { LIT };
        // Held into the next square: run right through the gap to it.
        let right = if cells.get(i + 1) == Some(&'-') { x1 + 2 } else { x1 - 2 - (x1 - x0) / 4 };
        let left = if c == '-' { x0 - 2 } else { x0 };
        fill(pixels, left, right, top + 12, bottom - 12, ink);
        if c == 'x' {
            fill(pixels, x0, x0 + 3, top, bottom, ink);
        }
    }
}

/// Fill a rectangle, clipped to the window.
fn fill(pixels: &mut [u32], x0: usize, x1: usize, y0: usize, y1: usize, color: u32) {
    for y in y0..y1.min(HEIGHT) {
        pixels[y * WIDTH + x0.min(WIDTH)..y * WIDTH + x1.min(WIDTH)].fill(color);
    }
}

/// One button per waveform, each showing two cycles of its own shape
/// (minifb can't draw text, so the picture is the label).
fn draw_buttons(pixels: &mut [u32], selected: usize) {
    let w = WIDTH / WAVES.len();
    for (i, wave) in WAVES.iter().enumerate() {
        let (x0, x1) = (i * w + 4, (i + 1) * w - 4);
        let (bg, ink) = if i == selected { (LIT, WHITE) } else { (PANEL, INK) };
        fill(pixels, x0, x1, 8, BUTTONS_H - 4, bg);

        // Trace the wave, joining each column to the last with a vertical
        // run so jumps (square, saw) draw as edges rather than gaps.
        let (gx0, gx1) = (x0 + 14, x1 - 14);
        let (mid, amp) = ((8 + BUTTONS_H - 4) as f32 / 2.0, 14.0);
        let mut prev: Option<usize> = None;
        for x in gx0..gx1 {
            let phase = 2.0 * (x - gx0) as f32 / (gx1 - gx0) as f32;
            let y = (mid - wave.naive(phase.fract()) * amp).round() as usize;
            let (a, b) = match prev {
                Some(p) => (p.min(y), p.max(y)),
                None => (y, y),
            };
            fill(pixels, x, x + 2, a, b + 2, ink);
            prev = Some(y);
        }
    }
}

/// Where the drum grid sits: in the piano's place.
const DRUMS_TOP: usize = BUTTONS_H + 8;
const DRUMS_BOTTOM: usize = PIANO_BOTTOM;
/// Each drum row's colour (kick, snare, clap, closed hat, open hat), shown
/// as a mark at the row's left end and in its hits.
const DRUM_COLORS: [u32; 5] = [0xe85d5d, 0xf0a04b, 0xf2d15c, 0x6fcf6f, 0x4fc1c9];
/// The mark's width, left of the first step.
const DRUM_LABEL_W: usize = 10;

/// The drum cell (row, step) at window position (x, y), if any.
fn drum_cell_at(x: f32, y: f32, steps: usize) -> Option<(usize, usize)> {
    let (x, y) = (x as usize, y as usize);
    if !(DRUMS_TOP..DRUMS_BOTTOM).contains(&y) || !(DRUM_LABEL_W..WIDTH).contains(&x) || steps == 0 {
        return None;
    }
    let row = (y - DRUMS_TOP) * DRUM_COLORS.len() / (DRUMS_BOTTOM - DRUMS_TOP);
    let step = (x - DRUM_LABEL_W) * steps / (WIDTH - DRUM_LABEL_W);
    Some((row, step.min(steps - 1)))
}

/// A colour scaled toward black: `amount` 1 is the colour, 0 black.
fn dim(color: u32, amount: f32) -> u32 {
    let channel = |shift: u32| ((((color >> shift) & 0xff) as f32 * amount) as u32) << shift;
    channel(16) | channel(8) | channel(0)
}

/// The pattern's drums: a row per drum, a column per step. A hit is a
/// smaller, dimmer block; an accent fills its cell in the row's full colour.
/// Beats alternate in shade, and the step playing now is highlighted.
fn draw_drum_grid(pixels: &mut [u32], pattern: &crate::sequencer::Pattern, playing: Option<usize>) {
    let rows = DRUM_COLORS.len();
    let row_h = (DRUMS_BOTTOM - DRUMS_TOP) / rows;
    let cell_x = |i: usize| (i * (WIDTH - DRUM_LABEL_W)) / pattern.steps + DRUM_LABEL_W;
    for (row, &color) in DRUM_COLORS.iter().enumerate() {
        let (top, bottom) = (DRUMS_TOP + row * row_h + 1, DRUMS_TOP + (row + 1) * row_h - 1);
        fill(pixels, 2, DRUM_LABEL_W - 2, top, bottom, color);
        for step in 0..pattern.steps {
            let (x0, x1) = (cell_x(step) + 1, cell_x(step + 1) - 1);
            let here = playing == Some(step);
            let slot = if here {
                GRID
            } else if (step / 4) % 2 == 0 {
                PANEL
            } else {
                PANEL_ALT
            };
            fill(pixels, x0, x1, top, bottom, slot);
            let v = pattern.drum(row, step);
            if v > 0.0 {
                let ink = if here { WHITE } else { color };
                // An accent fills the cell; a plain hit is an inset, dimmer block.
                let (inset, shade) = if v >= 1.0 { (0, ink) } else { ((bottom - top) / 5, dim(ink, 0.7)) };
                fill(pixels, x0 + inset, x1 - inset, top + inset, bottom - inset, shade);
            }
        }
    }
}

/// A tiny piano picture of the playing keys, lit while held.
fn draw_keyboard(pixels: &mut [u32], down: &[Key]) {
    let whites = [Key::A, Key::S, Key::D, Key::F, Key::G, Key::H, Key::J, Key::K];
    // Each black key sits on the boundary after this many white keys.
    let blacks = [(Key::W, 1), (Key::E, 2), (Key::T, 4), (Key::Y, 5), (Key::U, 6)];
    let key_w = WIDTH / whites.len();
    let (top, bottom) = (BUTTONS_H + 8, PIANO_BOTTOM);
    let black_bottom = top + (bottom - top) * 3 / 5;
    for (i, k) in whites.iter().enumerate() {
        let color = if down.contains(k) { LIT } else { WHITE };
        fill(pixels, i * key_w + 2, (i + 1) * key_w - 2, top, bottom, color);
    }
    for (k, after) in blacks {
        let mid = after * key_w;
        let color = if down.contains(&k) { LIT } else { BLACK };
        fill(pixels, mid - key_w / 3, mid + key_w / 3, top, black_bottom, color);
    }
}

/// The oscilloscope: one sweep of samples across the window's full width,
/// +1 at the top of the panel and −1 at the bottom, with a line at zero.
fn draw_scope(pixels: &mut [u32], sweep: &[f32]) {
    let (top, bottom) = (PIANO_BOTTOM + 10, SCOPE_BOTTOM);
    fill(pixels, 4, WIDTH - 4, top, bottom, PANEL);
    let (mid, amp) = ((top + bottom) as f32 / 2.0, (bottom - top) as f32 / 2.0 - 2.0);
    fill(pixels, 4, WIDTH - 4, mid as usize, mid as usize + 1, BLACK);
    // Same trace as the waveform buttons: one sample per column (stretched
    // or squeezed to fit), each joined to the last with a vertical run.
    let mut prev: Option<usize> = None;
    for x in 4..WIDTH - 4 {
        let Some(&s) = sweep.get((x - 4) * sweep.len() / (WIDTH - 8)) else { break };
        let y = (mid - s.clamp(-1.0, 1.0) * amp).round() as usize;
        let (a, b) = match prev {
            Some(p) => (p.min(y), p.max(y)),
            None => (y, y),
        };
        fill(pixels, x, x + 1, a, b + 1, TRACE);
        prev = Some(y);
    }
}

/// The spectrum panel's left edge and width: the full window minus margins.
const SPECTRUM_X: usize = 4;
const SPECTRUM_W: usize = WIDTH - 8;

/// The spectrum analyzer: one bar per column, 0 dB at the top of the panel
/// and the floor at the bottom, over a grid (see [`spectrum`]).
fn draw_spectrum(pixels: &mut [u32], levels: &[f32]) {
    let (top, bottom) = (SCOPE_BOTTOM + 10, HEIGHT - 10);
    fill(pixels, SPECTRUM_X, SPECTRUM_X + SPECTRUM_W, top, bottom, PANEL);
    let y_of = |db: f32| top + ((db / spectrum::FLOOR_DB).clamp(0.0, 1.0) * (bottom - top) as f32) as usize;
    for db in [-20.0, -40.0, -60.0, -80.0] {
        fill(pixels, SPECTRUM_X, SPECTRUM_X + SPECTRUM_W, y_of(db), y_of(db) + 1, GRID);
    }
    for hz in [100.0, 1000.0, 10_000.0] {
        let x = SPECTRUM_X + spectrum::column_of(hz, SPECTRUM_W);
        fill(pixels, x, x + 1, top, bottom, GRID);
    }
    for (i, &db) in levels.iter().enumerate() {
        fill(pixels, SPECTRUM_X + i, SPECTRUM_X + i + 1, y_of(db), bottom, LIT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_map_to_drum_cells() {
        let row_h = (DRUMS_BOTTOM - DRUMS_TOP) as f32 / 5.0;
        let step_w = (WIDTH - DRUM_LABEL_W) as f32 / 16.0;
        let at =
            |row: f32, step: f32| drum_cell_at(DRUM_LABEL_W as f32 + step * step_w, DRUMS_TOP as f32 + row * row_h, 16);
        assert_eq!(at(0.5, 0.5), Some((0, 0)), "the kick's first step");
        assert_eq!(at(4.5, 15.5), Some((4, 15)), "the open hat's last step");
        assert_eq!(at(2.5, 4.5), Some((2, 4)));
        assert_eq!(drum_cell_at(5.0, DRUMS_TOP as f32 + 3.0, 16), None, "the colour mark isn't a cell");
        assert_eq!(drum_cell_at(100.0, DRUMS_BOTTOM as f32 + 1.0, 16), None, "below the grid is the scope");
    }

    #[test]
    fn clicks_map_to_buttons() {
        let w = WIDTH as f32 / WAVES.len() as f32;
        assert_eq!(button_at(w * 0.5, 20.0), Some(0));
        assert_eq!(button_at(w * 2.5, 20.0), Some(2));
        assert_eq!(button_at(w * 4.5, 20.0), Some(4));
        assert_eq!(button_at(w * 0.5, BUTTONS_H as f32 + 5.0), None, "below the buttons is the piano");
        assert_eq!(button_at(-1.0, 20.0), None);
    }
}
