//! # Recording what you play
//!
//! Press R to start recording, R again to stop: everything you hear is
//! saved to `out/rec-YYYYMMDD-HHMMSS.wav`, ready to drop into a DAW.
//!
//! Writing a file means waiting on the disk, which the audio thread must
//! never do. So recording is split the usual way:
//!
//! - the **audio thread** pushes each sample into a big ring buffer, but
//!   only while a shared on/off switch (an atomic bool) is on. If the buffer
//!   is ever full it doesn't wait; it drops the sample and adds one to a
//!   shared count, so you learn about the gap instead of hearing a dropout.
//! - the **main thread** empties the buffer into the WAV file every frame.
//!
//! The buffer holds over 5 s of audio at 48 kHz, so the window would have to
//! freeze for that long before anything was lost.

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

/// Samples the recording buffer holds: 5.5 s at 48 kHz.
pub const QUEUE: usize = 1 << 18;

/// What both threads share: whether to record, and how many samples didn't
/// fit in the buffer.
#[derive(Default)]
pub struct Switch {
    pub recording: AtomicBool,
    pub dropped: AtomicU64,
}

/// The audio thread's end: offers each sample for recording.
pub struct Tap {
    switch: Arc<Switch>,
    queue: rtrb::Producer<f32>,
}

impl Tap {
    pub fn push(&mut self, s: f32) {
        if self.switch.recording.load(Ordering::Relaxed) && self.queue.push(s).is_err() {
            self.switch.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// A recording buffer holding `capacity` samples: the audio thread's tap,
/// the main thread's end of the queue, and the switch they share.
pub fn tap(capacity: usize) -> (Tap, rtrb::Consumer<f32>, Arc<Switch>) {
    let (queue, from_audio) = rtrb::RingBuffer::new(capacity);
    let switch = Arc::new(Switch::default());
    (Tap { switch: switch.clone(), queue }, from_audio, switch)
}

/// Writes samples to a WAV file as they arrive: the same format as
/// rendered files (mono, 32-bit float), so recordings and renders mix freely.
pub struct Recorder {
    writer: hound::WavWriter<BufWriter<File>>,
    samples: u64,
    sample_rate: u32,
}

impl Recorder {
    pub fn create(path: &Path, sample_rate: u32) -> anyhow::Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Stereo, the same in both channels: see `render::write_wav`.
        let spec =
            hound::WavSpec { channels: 2, sample_rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
        Ok(Self { writer: hound::WavWriter::create(path, spec)?, samples: 0, sample_rate })
    }

    pub fn write(&mut self, samples: &[f32]) -> anyhow::Result<()> {
        for &s in samples {
            self.writer.write_sample(s)?;
            self.writer.write_sample(s)?;
        }
        self.samples += samples.len() as u64;
        Ok(())
    }

    /// Close the file (a WAV header records the length, so it's only valid
    /// once finished), returning how many seconds were recorded.
    pub fn finish(self) -> anyhow::Result<f32> {
        self.writer.finalize()?;
        Ok(self.samples as f32 / self.sample_rate as f32)
    }
}

/// Where the next recording goes: named by the local date and time.
pub fn new_path() -> PathBuf {
    PathBuf::from(format!("out/rec-{}.wav", chrono::Local::now().format("%Y%m%d-%H%M%S")))
}

/// The main thread's record button, like a tape deck's: owns the queue from
/// the audio thread and the file being written, if any.
pub struct Deck {
    switch: Arc<Switch>,
    from_audio: rtrb::Consumer<f32>,
    sample_rate: u32,
    current: Option<(Recorder, PathBuf)>,
}

impl Deck {
    pub fn new(switch: Arc<Switch>, from_audio: rtrb::Consumer<f32>, sample_rate: f32) -> Self {
        Self { switch, from_audio, sample_rate: sample_rate as u32, current: None }
    }

    pub fn is_recording(&self) -> bool {
        self.current.is_some()
    }

    /// R was pressed: start a new recording, or finish the current one.
    pub fn toggle(&mut self) -> anyhow::Result<()> {
        if self.current.is_some() {
            return self.stop();
        }
        let path = new_path();
        let recorder = Recorder::create(&path, self.sample_rate)?;
        // Samples from the end of the last recording may still be queued
        // (the audio thread can push a few after the switch goes off).
        while self.from_audio.pop().is_ok() {}
        self.switch.dropped.store(0, Ordering::Relaxed);
        self.switch.recording.store(true, Ordering::Relaxed);
        println!("● recording to {} (R to stop)", path.display());
        self.current = Some((recorder, path));
        Ok(())
    }

    /// Write everything queued since last frame. Call once per frame. If
    /// the write fails (a full disk, say), recording stops there.
    pub fn drain(&mut self) -> anyhow::Result<()> {
        let Some((recorder, _)) = &mut self.current else { return Ok(()) };
        // Read the queue in place: a ring buffer's contents can wrap past
        // its end, so it comes as up to two slices.
        let Ok(chunk) = self.from_audio.read_chunk(self.from_audio.slots()) else { return Ok(()) };
        let (a, b) = chunk.as_slices();
        let written = recorder.write(a).and_then(|()| recorder.write(b));
        chunk.commit_all();
        if written.is_err() {
            self.switch.recording.store(false, Ordering::Relaxed);
            self.current = None;
        }
        written
    }

    /// Stop recording: write what's left, close the file, and report.
    pub fn stop(&mut self) -> anyhow::Result<()> {
        self.switch.recording.store(false, Ordering::Relaxed);
        self.drain()?;
        let Some((recorder, path)) = self.current.take() else { return Ok(()) };
        let seconds = recorder.finish()?;
        println!("■ saved {} ({seconds:.1} s)", path.display());
        let dropped = self.switch.dropped.load(Ordering::Relaxed);
        if dropped > 0 {
            eprintln!("  warning: {dropped} samples didn't fit in the buffer, so the recording has gaps");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorder_writes_drained_samples() {
        let path = std::env::temp_dir().join(format!("synth-rec-test-{}.wav", std::process::id()));
        let mut rec = Recorder::create(&path, 48_000).unwrap();
        // Fed in frame-sized chunks, the way the window drains the queue.
        let second: Vec<f32> = (0..48_000).map(|i| (i as f32 * 0.01).sin() * 0.5).collect();
        for chunk in second.chunks(800) {
            rec.write(chunk).unwrap();
        }
        assert_eq!(rec.finish().unwrap(), 1.0);

        let reader = hound::WavReader::open(&path).unwrap();
        assert_eq!(reader.spec().sample_rate, 48_000);
        assert_eq!(reader.spec().channels, 2, "stereo, so it plays in both ears everywhere");
        assert_eq!(reader.duration(), 48_000, "1.0 s at 48 kHz");
        let back: Vec<f32> = reader.into_samples().map(Result::unwrap).collect();
        let (left, right): (Vec<f32>, Vec<f32>) = back.chunks(2).map(|f| (f[0], f[1])).unzip();
        assert_eq!(left, second, "samples come back exactly");
        assert_eq!(right, second, "and the same in both channels");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn tap_only_records_while_on_and_counts_overflow() {
        let (mut tap, mut from_audio, switch) = tap(4);
        tap.push(0.1);
        assert!(from_audio.pop().is_err(), "nothing recorded while off");
        switch.recording.store(true, Ordering::Relaxed);
        for i in 0..6 {
            tap.push(i as f32);
        }
        assert_eq!(from_audio.slots(), 4, "the queue holds 4");
        assert_eq!(switch.dropped.load(Ordering::Relaxed), 2, "the 2 that didn't fit are counted");
    }
}
