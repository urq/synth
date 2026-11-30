# Synth: a subtractive synthesizer library in Rust — design

Date: 2026-11-24
Status: approved 2026-11-24

## Intent

Build a synthesizer from first principles, as a library of small components that plug together the way modules do on an analog modular synth: oscillators, noise, mixer, ladder filter, envelopes, LFO, amplifier, and modulation between them. The reference architecture is the subtractive, Minimoog-style signal path (source → shape → volume, with modulation on top).

There are three goals, in priority order:

1. **Understand how it all works.** This is the main goal. Every component is hand-written (no DSP libraries), readably, with the math visible and explained. Claude writes the code; the user learns by reading it, running the examples, tweaking, and asking questions. So the code and its doc comments are the teaching material, not a tutorial with exercises.
2. **Make usable sounds.** Patches should sound good enough to use in music, and render cleanly to WAV.
3. **Play it live.** Play chords from the computer keyboard with low latency and no glitches.

## Goals

- A Rust library crate that provides each synth component as a separate, composable piece.
- A way to compose components into a voice in code, in a functional, pipeline-like style.
- Offline rendering to WAV, plus plots (waveform and spectrum) so you can see what each component does. Input is either notes/chords from the command line or a standard MIDI file (`.mid`), so parts composed in GarageBand or any DAW can be rendered with our synth and dragged back in.
- A live instrument: a small window that takes computer-keyboard input, plays chords (8 voices) or a single mono/legato voice, shows a live oscilloscope, and can record what you play to WAV.
- Patches described in a TOML file that hot-reloads while the live instrument runs.
- A runnable example per component that demonstrates it (e.g. a filter sweep rendered to WAV plus a plot). This is the main way to learn.

## Non-goals (for v1)

- Live MIDI input (the computer keyboard only for now; keep the event layer generic enough that MIDI can be added later). Reading `.mid` files offline *is* in scope.
- A custom text sequence format (MIDI files cover composed parts; add a text format only if tests need one).
- On-screen knobs or a GUI for editing parameters (patch-file reload instead).
- Arbitrary module graphs in the patch file (see "Patch file" below; arbitrary graphs are code-only).
- Other synthesis types: FM, wavetable, sampling.
- Effects (reverb, delay, chorus).
- Tempo sync, sequencer, arpeggiator.
- Plugin formats (VST/CLAP/AU).
- Performance work beyond what live play needs (SIMD, block-level optimization).

## Anti-goals (failure even if it works)

- **Using DSP libraries that hide the internals** (e.g. `fundsp`, `dasp` filters, `biquad` crates). Every oscillator, filter, envelope, and so on is hand-written. Libraries are fine for plumbing: audio I/O, WAV, windowing, FFT for plots, file watching, TOML parsing.
- **Cleverness that obscures the math.** If an optimization makes a component harder to understand, don't do it unless live play needs it, and then explain it in comments.
- **Glitchy live audio.** Clicks, dropouts, or stuck notes in live play mean the instrument has failed.

## Constraints

- Rust (stable, edition 2024). The user prefers a functional, ML-influenced style: enums, pattern matching, iterator-like combinators, explicit state.
- Rust isn't installed on the machine yet; setup starts with `rustup`.
- Platform: macOS (darwin) is the primary target. Don't break other platforms casually, but don't spend effort on them.
- **Real-time rules on the audio thread:** no allocation, no deallocation, no locks, no blocking I/O, no unbounded work. All communication with the audio thread goes through lock-free single-producer/single-consumer queues.
- Sample rate: whatever the output device reports (typically 44.1 or 48 kHz). Nothing may hardcode a rate.
- The project directory `~/src/synth` is empty; not yet a git repo.

## Approaches considered

1. **Python + NumPy, with Numba for per-sample loops.** Most readable, and plotting is easiest. But plain Python is too slow for recursive per-sample DSP (filters, envelopes) in real time. Numba fixes the speed but restricts the language, and Python's garbage collector can still cause glitches.
2. **Rust.** Real time is comfortable, with plenty of headroom for 8+ voices. The type system and enums suit DSP well. The cost is a steeper language for experiments and clunkier plotting.
3. **JavaScript in the browser (AudioWorklet).** Instant live play and easy UI. But the built-in Web Audio nodes hide internals, so we'd hand-write everything anyway, and the plumbing between the worklet and main threads adds friction.

**Picked: Rust.** The user finds it readable, prefers its functional, ML-influenced style, and it makes the live-play goal straightforward without a second implementation language.

## Decided design

### Core abstraction: signals

- A component is a **signal**: something that produces one sample per tick and may hold state (an oscillator's phase, a filter's stages). It's processed **one sample at a time**, because that's the clearest way to see recursive DSP. Block processing is a non-goal.
- Each tick receives an explicit **context**: sample rate, the voice's note frequency, and gate state (key held or not). Components read what they need from it instead of hidden globals. Voice events (note on/off) reach components through this context, so envelopes see gate edges.
- **Modulation sources are signals too.** An LFO or envelope is just a signal used as a parameter of another signal (e.g. filter cutoff = base + envelope × amount). That mirrors analog control voltage: one common currency for audio and control.
- **Composition is combinator-style**, like Rust iterators:
  ```rust
  let voice = saw(freq)
      .mix(square(freq * 1.005), 0.5)
      .ladder(cutoff.modulated_by(env), resonance)
      .amp(adsr(gate));
  ```
  The exact API shape (trait design, generics vs. trait objects, parameter types) is left to the builder, with these requirements: it reads like the snippet above, and it must also support building a voice at runtime from a patch file (so trait objects / boxed signals must work; dynamic dispatch per sample is cheap enough at this scale).

### Components (v1)

Each component is a separate module with doc comments explaining the concept and how the analog circuit did it.

- **Oscillators:** sine, triangle, sawtooth, square/pulse (with pulse width). Each in two versions: *naive* (to show aliasing) and *band-limited* (PolyBLEP or equivalent). The examples should make the aliasing difference audible and visible on a spectrum plot.
- **Noise:** white noise (pink is optional).
- **Mixer:** weighted sum of inputs.
- **Ladder filter:** a 4-pole (24 dB/oct) low-pass modeled on the Moog transistor ladder, with tanh saturation, resonance feedback, and self-oscillation at full resonance. The specific discrete-time model (e.g. Huovilainen, or a zero-delay-feedback formulation) is left to the builder; pick one that's explainable, and say which in the module docs. Oversampling the filter is allowed if needed for stability or sound.
- **Envelope:** ADSR with exponential (RC-like) segments, like analog envelopes. Must handle retrigger and release-from-any-stage without clicks.
- **LFO:** sine, triangle, saw, square, sample-and-hold; rate in Hz; depth.
- **Amplifier (VCA):** gain controlled by a signal.
- **Glide (portamento):** smooths a voice's frequency changes. Required (the mono/legato lead depends on it). Glide state lives with the voice allocator, not inside a component, because it needs the previous note's pitch; the glided frequency reaches components through the per-tick context.
- **Output stage:** master gain and a soft clipper/limiter so chords never hard-clip.

### Minimoog-style voice and the patch file

- The patch file (TOML) configures a **fixed, Minimoog-shaped voice built from the components**: 3 oscillators (waveform, octave/range, detune, level; oscillator 3 can switch to low-frequency mode as an LFO), noise level, ladder filter (cutoff, resonance, envelope amount, keyboard tracking), filter envelope and amp envelope (ADSR), LFO, and mod routing (osc 3/LFO/noise → pitch and/or cutoff, with amounts).
- Arbitrary module graphs are built in Rust code only, through the combinator API. (Builder's call how the patch's voice is assembled internally, but it must use the same public components and combinators, not a separate implementation.)
- **Voice mode** is a patch field: `poly` (8 voices, see Polyphony) or `mono`. Mono (Claude's call, to make the Minimoog test possible): one voice, last-note priority (releasing the top note returns to a still-held earlier note), legato (a new note while another is held changes pitch and glides without retriggering envelopes), and glide from the previous pitch.
- **Velocity** (Claude's call): the computer keyboard sends a fixed velocity. MIDI-file velocity scales amp level by default, with an optional patch amount for filter-envelope depth.
- Recreating a classic Minimoog bass and lead from the patch file is the completeness test for the component set. "Passing" is a by-ear judgment: a fat, resonant bass and a gliding mono lead that sound recognizably in that family. There's no reference recording to match.

### Offline rendering

- One shared **engine** (voice allocation, mono/poly modes, glide, mixing, output stage) is used by both rendering and live play, so a render sounds exactly like playing. The renderer feeds it a timed event list; live play feeds it keyboard events.
- A CLI renders to WAV from either:
  - notes/chords on the command line (e.g. `synth render patch.toml --notes "C3 E3 G3" --dur 2 -o out.wav`), or
  - a Standard MIDI File (e.g. `synth render patch.toml --midi bassline.mid -o out.wav`). Support formats 0 and 1, ticks-per-quarter-note timing (reject SMPTE timing with a clear error), the tempo map (tempo changes anywhere, conventionally track 0), note on/off (note-on with velocity 0 is a note-off), and velocity. All tracks and channels play through the one patch. Pitch bend, mod wheel (CC1), and sustain pedal (CC64) are optional extras. Use the `midly` crate for byte-level parsing; tick→seconds conversion and event scheduling are ours. The render continues after the last note-off until release tails finish (with a cap).
- `--plot` writes PNGs: a waveform (zoomable time range) and a magnitude spectrum.
- Crates: `hound` (WAV), `plotters` (PNG plots), `rustfft` (spectrum for plots only), `midly` (MIDI parsing). The exact CLI flags are the builder's call.

### Live instrument

- **Window:** a small window via `minifb` (or `winit` if `minifb` falls short). A terminal app is ruled out because terminals don't reliably report key releases. The window shows a live oscilloscope of the output.
- **Key layout (tracker/DAW style):** `A S D F G H J K` = white keys, `W E T Y U` = black keys, `Z`/`X` = octave down/up. Ignore OS key repeat.
- **Polyphony:** a fixed pool of 8 voices. A key press takes a free voice; if none is free, steal the oldest. Key release starts the voice's release stage; a voice frees itself when its amp envelope finishes.
- **Threads:**
  - Audio thread (`cpal` output callback): runs voices, mixes, writes to the device. Obeys the real-time rules above.
  - Main/UI thread: window, keyboard, scope drawing, patch-file watching and parsing.
  - Main → audio: note events and new patches through an SPSC ring buffer (e.g. `rtrb`).
  - Audio → main: scope samples through another SPSC ring buffer; also retired voice objects, so their deallocation happens off the audio thread.
- **Patch hot-reload:** watch the TOML (e.g. `notify`). On change, parse and build new voice templates on the main thread, then send them to the audio thread. A bad parse keeps the old patch and prints the error. Whether held notes switch over immediately or only new notes pick up the change is the builder's call; it must not click or glitch.
- **Latency:** aim for a buffer of ≤ 256 frames (≈ 5–6 ms at 44.1/48 kHz).
- **Recording:** a key (e.g. `R`) toggles recording. The audio thread pushes output samples into an SPSC ring buffer (it can share the scope's), and the main thread writes them to a timestamped WAV. A full buffer drops recorded samples and reports it; it must never block audio.

### Learning materials

- Assume the user is comfortable reading Rust and functional code but new to DSP: explain signal-processing ideas (sample rate, aliasing, filter poles, feedback) from scratch, but not Rust basics.
- Every component module opens with a doc comment: what it is, what it sounds like, how the analog circuit did it, and the math of our version.
- `examples/` holds one runnable example per component (and a few combined ones: filter sweep with resonance, envelope shapes, LFO vibrato/tremolo/wub, naive vs. band-limited saw). Each renders WAV and plots.
- The build order should follow the signal path so each step is audible: oscillator → amp/envelope → filter → modulation → voice → polyphony → live.
- **Build one step at a time, starting from the basics.** After each step, stop: show what was built, let the user run it and ask questions, and only start the next step when the user says to. Never build several steps at once; doing so ruins the teaching. Each step should be small enough to understand in one sitting and end with something audible or visible.

### Testing

- Unit tests for DSP behavior, not just "it runs": oscillator frequency (via zero-crossings or FFT peak), band-limited oscillators have much less energy above Nyquist-folded harmonics than naive ones, filter attenuation near −24 dB/oct above cutoff, resonance produces a peak, envelope stage timings, glitch-free release from any stage, voice allocation and stealing logic, output never exceeds ±1.
- Live audio is verified by playing it; there's no automated test for it.

## Phase 2 (after v1)

Agreed 2026-11-27, to pick from once v1 is done. Each is "just another signal", so it bolts onto the existing architecture. Same rules: hand-written DSP, one step at a time, each step playable. Grouped by what they unlock:

1. **Small voice additions**
   - Pitch envelope (envelope → pitch): 808 kicks and toms, zaps, bass "drops".
   - High-pass and band-pass filters: hi-hats, risers, thin plucks; a band-pass pair as a formant ("vowel") filter.
   - Bell (peaking) EQ, added 2026-11-29: boost or cut a band around a frequency, with gain and width; the same filter math as the above, used for gentle tone shaping and making room in a mix rather than for sound design. A natural companion to the high-pass and band-pass step.
   - Pulse-width modulation: Juno-style moving pads and strings.
   - Unison (several detuned oscillators per voice): the trance supersaw.
   - Oscillator sync: the 80s sync lead.
   - Distortion / waveshaping, bitcrusher (bit depth) and downsampler (sample-rate reduction): Reese basses, growls, gritty 808s, lo-fi crunch.
2. **Effects:** delay, chorus, reverb, compression / sidechain ducking.
3. **Sequencing:** a step sequencer and arpeggiator, with per-step accent and slide (acid, Berlin school, techno).
4. **FM synthesis:** DX7-style electric pianos, bells, basses, modern growls.
5. **Glitch effects** (added for the Glitch Mob-style sound): buffer repeat / stutter at tempo divisions, tape stop, reverse, tempo-synced gate.

6. **Live MIDI keyboard input** (added 2026-11-29; the user's keyboard is 5-pin DIN, so it waits on a USB-MIDI interface): `midir` for CoreMIDI, `midly::live` to parse, a second SPSC ring buffer straight from the MIDI thread to the audio thread for low latency, with the computer keyboard still working. Then sustain pedal (CC 64), pitch bend, mod wheel (CC 1).

Also noted: drums (synthesized via pitch envelopes and filtered noise) and sampling sit around the synth and come after the above.

## Left to the builder

- Exact trait/API design for signals and combinators (within the requirements above).
- The specific ladder filter model and whether to oversample.
- Crate layout (single crate with `bin`s and `examples`, or a small workspace).
- CLI flag names; TOML schema details.
- How held notes respond to a patch reload (glitch-free either way).
- Envelope curve constants, parameter ranges, and default patch values.
