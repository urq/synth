//! # Hot-reloading a patch while you play
//!
//! Edit a patch file in any editor, save, and the next notes (and the ones
//! you're holding) play the new sound: tweak, listen, tweak again, the way
//! you'd turn a knob on a hardware synth.
//!
//! Noticing the save: a background thread checks the file's modification
//! time 20 times a second. Operating systems can push change notifications
//! instead, but checking a timestamp is simple and works the same
//! everywhere. Editors often write a file in several steps (write a temp
//! file, rename it over the original), so after a change the watcher waits
//! until the timestamp has been still for 100 ms (**debouncing**), and
//! only then reports one change.
//!
//! A typo shouldn't silence the synth, so a file that doesn't parse is
//! reported and the old patch keeps playing.
//!
//! The window also remembers the version before your last save, and Tab
//! swaps between the two ([`Versions`]): the A/B compare button on plugins.
//! Hearing two versions back to back, within a second, is far easier to
//! judge than from memory.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, SystemTime};

use anyhow::Context;

use crate::patch::Patch;

/// How often the watcher checks the file.
const POLL: Duration = Duration::from_millis(50);
/// How long the file must stay unchanged before a change is reported.
const SETTLE: Duration = Duration::from_millis(100);

/// Watch `path` from a background thread; one `()` arrives on the returned
/// channel per settled change. The thread ends when the receiver is dropped.
pub fn watch(path: &Path) -> anyhow::Result<Receiver<()>> {
    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let mut seen: SystemTime = modified(path).with_context(|| format!("can't watch {}", path.display()))?;
    let path: PathBuf = path.to_owned();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(POLL);
            // Mid-save the file can briefly vanish (renamed away); just look again.
            let Some(now) = modified(&path) else { continue };
            if now == seen {
                continue;
            }
            // Changed: wait until it stops changing.
            let mut latest = now;
            loop {
                std::thread::sleep(SETTLE);
                match modified(&path) {
                    Some(t) if t == latest => break,
                    Some(t) => latest = t,
                    None => {}
                }
            }
            seen = latest;
            if tx.send(()).is_err() {
                return; // nobody is listening any more
            }
        }
    });
    Ok(rx)
}

/// Parse and tidy a patch file's text, or say what's wrong with it
/// (including the line number, so you can find the typo).
pub fn load_patch(text: &str) -> Result<Patch, String> {
    Patch::from_toml(text).map(Patch::clamped).map_err(|e| e.to_string())
}

/// The two most recent versions of a patch, for A/B comparing: Tab swaps
/// between what's playing and what was playing before the last save,
/// without touching the file.
pub struct Versions {
    playing: Patch,
    other: Option<Patch>,
    /// Whether `playing` is the older of the two (Tab has been pressed an
    /// odd number of times since the last save).
    showing_previous: bool,
}

impl Versions {
    pub fn new(patch: Patch) -> Self {
        Self { playing: patch, other: None, showing_previous: false }
    }

    /// The file was saved and parsed: play it, and keep what was playing
    /// (whichever version that was) as the one to compare against.
    pub fn loaded(&mut self, patch: Patch) {
        self.other = Some(std::mem::replace(&mut self.playing, patch));
        self.showing_previous = false;
    }

    /// Swap to the other version, returning it to send to the audio thread,
    /// or `None` if there's been no save yet to compare against.
    pub fn toggle(&mut self) -> Option<&Patch> {
        let other = self.other.as_mut()?;
        std::mem::swap(&mut self.playing, other);
        self.showing_previous = !self.showing_previous;
        Some(&self.playing)
    }

    /// The version that's playing.
    pub fn playing(&self) -> &Patch {
        &self.playing
    }

    pub fn showing_previous(&self) -> bool {
        self.showing_previous
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_swaps_between_the_last_two_versions() {
        let patch = |cutoff: f32| load_patch(&format!("[filter]\ncutoff_hz = {cutoff}")).unwrap();
        let mut v = Versions::new(patch(100.0));
        assert!(v.toggle().is_none(), "nothing to go back to before the first save");
        v.loaded(patch(200.0));
        assert_eq!(v.toggle().map(|p| p.filter.cutoff_hz), Some(100.0), "back to what was playing before");
        assert!(v.showing_previous());
        assert_eq!(v.toggle().map(|p| p.filter.cutoff_hz), Some(200.0), "and forward again");
        assert!(!v.showing_previous());
    }

    #[test]
    fn saving_compares_against_what_you_were_hearing() {
        let patch = |cutoff: f32| load_patch(&format!("[filter]\ncutoff_hz = {cutoff}")).unwrap();
        let mut v = Versions::new(patch(100.0));
        v.loaded(patch(200.0));
        v.toggle(); // now hearing 100
        v.loaded(patch(300.0));
        assert!(!v.showing_previous(), "a save always plays the new file");
        assert_eq!(v.toggle().map(|p| p.filter.cutoff_hz), Some(100.0), "Tab goes back to what was playing (100)");
    }

    #[test]
    fn bad_toml_keeps_old_patch() {
        let err = load_patch("master_gain = 0.8\n[filter]\ncutoff_hz = = 500\n").unwrap_err();
        assert!(err.contains("line 3"), "error should point at line 3: {err}");
        let ok = load_patch("[filter]\ncutoff_hz = 500\n").unwrap();
        assert_eq!(ok.filter.cutoff_hz, 500.0);
    }
}
