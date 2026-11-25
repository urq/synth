//! # Playing live
//!
//! Two threads cooperate:
//!
//! - the **main thread** owns the window, reads the keyboard ~60 times a
//!   second, and turns key changes into note events;
//! - the **audio thread** (see [`audio`]) receives those events and makes
//!   sound, without ever waiting on the main thread.

pub mod audio;
pub mod keys;
pub mod player;
pub mod voice;

use minifb::{Key, Window, WindowOptions};

use crate::live::audio::{start_audio, AudioSource};
use crate::live::keys::KeyTracker;

const WIDTH: usize = 640;
const HEIGHT: usize = 160;
/// Room for far more events than a person can produce between batches.
const EVENT_QUEUE: usize = 1024;

/// Open the window and play `make`'s source from the keyboard until the
/// window is closed or Escape is pressed.
pub fn run<A: AudioSource>(make: impl FnOnce(f32) -> A) -> anyhow::Result<()> {
    let (mut to_audio, from_main) = rtrb::RingBuffer::new(EVENT_QUEUE);
    let _stream = start_audio(make, from_main)?;

    let mut window = Window::new("synth", WIDTH, HEIGHT, WindowOptions::default())?;
    window.set_target_fps(60);
    let mut keys = KeyTracker::new();
    let mut pixels = vec![0u32; WIDTH * HEIGHT];
    println!("Play with A S D F G H J K (white) and W E T Y U (black). Z/X: octave. Space: all notes off. Esc: quit.");

    while window.is_open() && !window.is_key_down(Key::Escape) {
        // A window that isn't focused never sees key-ups: release everything
        // rather than leave notes stuck on.
        let events = if has_focus(&window) { keys.update(&window.get_keys()) } else { keys.release_all() };
        for ev in events {
            // Only fails if the queue is full, which would need >1000 key
            // changes inside one frame; dropping one is harmless.
            let _ = to_audio.push(ev);
        }
        window.set_title(&format!("synth — octave {} (A = C{})", keys.octave(), keys.octave()));
        draw_keyboard(&mut pixels, &window.get_keys());
        window.update_with_buffer(&pixels, WIDTH, HEIGHT)?;
    }
    Ok(())
}

/// Whether the window is receiving keyboard input.
///
/// On macOS, minifb 0.29's `is_active()` is unusable: it reports the opposite
/// of its internal flag, and that flag tracks "main window within our app"
/// rather than "our app is in front", so it never notices switching apps.
/// We assume focus there; a note stuck by switching apps mid-press is cleared
/// by tapping its key again or pressing Space.
fn has_focus(window: &Window) -> bool {
    if cfg!(target_os = "macos") { true } else { window.is_active() }
}

/// A tiny piano picture of the playing keys, lit while held.
fn draw_keyboard(pixels: &mut [u32], down: &[Key]) {
    const BG: u32 = 0x1e1e1e;
    const WHITE: u32 = 0xeeeeee;
    const BLACK: u32 = 0x333333;
    const LIT: u32 = 0x4a90e2;
    let whites = [Key::A, Key::S, Key::D, Key::F, Key::G, Key::H, Key::J, Key::K];
    // Each black key sits on the boundary after this many white keys.
    let blacks = [(Key::W, 1), (Key::E, 2), (Key::T, 4), (Key::Y, 5), (Key::U, 6)];
    let key_w = WIDTH / whites.len();
    let fill = |pixels: &mut [u32], x0: usize, x1: usize, y1: usize, color: u32| {
        for y in 10..y1 {
            pixels[y * WIDTH + x0..y * WIDTH + x1].fill(color);
        }
    };
    pixels.fill(BG);
    for (i, k) in whites.iter().enumerate() {
        fill(pixels, i * key_w + 2, (i + 1) * key_w - 2, HEIGHT - 10, if down.contains(k) { LIT } else { WHITE });
    }
    for (k, after) in blacks {
        let mid = after * key_w;
        fill(pixels, mid - key_w / 3, mid + key_w / 3, HEIGHT * 3 / 5, if down.contains(&k) { LIT } else { BLACK });
    }
}
