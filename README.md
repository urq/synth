# synth

A Minimoog-style subtractive synthesizer in Rust, built from first principles to learn how synthesizers work.

It was built in small steps: a sine wave, then the other waveforms and aliasing, mixing, envelopes, filters up to a Moog ladder, modulation, a polyphonic engine with glide, patch files, MIDI, and live playing. Then came distortion, tempo sync and a stutter effect. The code is meant to be read: each module opens with an explanation of the idea it implements. A good place to start is `src/signal.rs`, then `src/osc.rs`.

It runs on macOS.

## Requirements

- macOS
- Rust 1.88 or newer (`rustup update`)

## Play it

```sh
cargo run --release --bin synth -- play                        # the playground voice
cargo run --release --bin synth -- play patches/bass.toml      # a patch file
```

A window opens with a piano, an oscilloscope and a spectrum analyzer. Keys:

| Key | Does |
|-----|------|
| A S D F G H J K | white keys, from C |
| W E T Y U | black keys |
| Z / X | octave down / up |
| Space | all notes off |
| R | start / stop recording to `out/rec-<time>.wav` |
| Esc | quit |

**Patch files** hot-reload: edit and save one while it plays and you hear the change. In patch mode you also get:

- **Tab** switches between the current version and the one from before your last save, for A/B comparing.
- **Hold 1 / 2 / 3 / 4** to stutter at 1/4, 1/8, 1/16 or 1/32 notes, at the tempo set by `--bpm` (default 120). The shortest length held wins.
- **Hold 5** for a tape stop, slowing to a halt over one beat, and **6** to play the last beat in reverse.
- **Hold 7** to gate the sound with the rhythm in the **step grid** at the top of the window. Click a square to cycle it through rest, pulse and hold; the change is heard on the gate's next pass. **Hold 8** for a fixed 3-3-2 rhythm to compare against. Add `--fx patches/fx.toml` to keep the grid's rhythm in a file: every edit is saved there, and edits to the file show up in the grid.
- **Bus drive** distorts the whole mix at once, so the notes of a chord grind against each other. Switch it on in the effects file (`[drive] shape = "soft"`, `amount = 4`), and **hold 9** to hear the sound without it.
- **Bell EQ** boosts or cuts a band of the mix: add up to four `[[eq]]` bands to the effects file (`freq_hz`, `gain_db`, and `q`, where higher is narrower), and **hold [** to hear without them.
- **Reverb** puts the mix in a room: `[reverb]` in the effects file (`mix`, where 0 is off; `size`, how long it rings; `damping`, how fast the highs fade; `predelay_ms`). **Hold ]** to hear without it.
- **The compressor** turns the mix down while it's loud, by its ratio above a threshold, then back up by its makeup gain: denser, more even, louder. Set `[compressor]` in the effects file (`ratio = 1` is off), watch the title bar for the level coming in and how many dB it's taking off, and **hold -** to hear without it. A compressor only changes loudness that changes, so try it on `patches/pluck.toml` with `patches/comp_fx.toml`, playing some notes softly.
- **The sidechain pump** ducks the whole mix on every beat and lets it swell back, the breathing sound of French house and electro. Set `[pump] depth` in the effects file (0.8 is classic) and **hold 0** to hear without it. It counts its beats from your first note after a silence. `patches/electro_fx.toml` switches on drive, EQ, reverb, compressor and pump: try it with `patches/lead.toml` and play chords.

To hear all of these performed on the glitch bass patch, render the demo: `cargo run --release --example glitch_demo`, which writes `out/glitch/glitch_demo.wav`.

**The playground voice** has its controls on the keyboard instead:

- 1–5: waveform
- ↑ / ↓: filter cutoff
- ← / →: resonance
- P: envelope
- L: LFO target
- O: LFO shape
- , and .: LFO rate
- V: a detuned second oscillator
- N: noise
- B: band-limiting on or off, to hear aliasing

The terminal prints the full list.

**A MIDI keyboard** is picked up automatically if one is connected. Choose one by name with `--midi-in "part of its name"`. A keyboard with a 5-pin DIN output needs a USB MIDI adapter.

**A keyboard split** plays one patch below a key and another from it up:

```sh
cargo run --release --bin synth -- play patches/bass.toml --upper patches/lead.toml --split C4 --lower-octave -1
```

**Drums.** `cargo run --release --bin synth -- drums` turns the whole keyboard into a drum kit, in every octave: C kick, D snare, D# clap, F# closed hat, A# open hat (on the computer keys: A, S, E, T, U). The drums are synthesized from the same parts as the synth, the way the TR-808 and TR-909 did it. The effects keys and `--fx` work here too.

**Drums and synth together.** `synth play patches/pad.toml --drums` puts the drum kit below C3 and the patch from C3 up: drums with your left hand, chords with your right. With `--fx patches/sidechain_fx.toml`, a **sidechain compressor** on the synth listens to the kick, so every kick ducks the chords and they swell back in between; **hold =** to hear it without. `cargo run --release --example sidechain_demo` renders four bars of it, before and after.

**Patterns.** The step sequencer plays a pattern file on a patch and the drums by itself, in time, while you play along:

```sh
cargo run --release --bin synth -- play patches/bass.toml --pattern patterns/electro.toml --fx patches/sidechain_fx.toml
```

Press **P** to start and stop. With a pattern loaded, the window shows a **drum grid** where the piano usually is: a row per drum (kick, snare, clap, closed hat, open hat, marked by colour), a column per step. Click a cell to cycle it through nothing, hit and accent; you hear it on the next pass, and it's saved to the pattern file (comments and the notes row are kept). A pattern has one row per drum and one row of notes, one entry per step (see `patterns/` and `src/sequencer.rs`). After a note, `!` accents it and `~` slides it into the next, the TB-303's two switches: try `patches/acid.toml` with `patterns/acid.toml` at `--bpm 124`; edit and save it while it plays and it carries on from the same step. Render one to a file with `synth render patches/bass.toml --pattern patterns/electro.toml --bars 4 -o out/electro.wav` (add `--fx` for the effects).

## Patches

Patches are TOML files laid out like the Minimoog's front panel: oscillators, mixer, filter, the two envelopes, modulation, plus a drive section the Minimoog didn't have. Every field is optional. `src/patch.rs` documents them all, and the files in `patches/` are commented examples:

- `bass.toml`, `lead.toml`: the basics
- `sample_hold.toml`: random stepping filter, the "computer thinking" sound
- `reese.toml`: two detuned saws churning against each other
- `glitch_bass.toml`: a tempo-synced, wavefolded wobble bass

## Render to a file

```sh
cargo run --release --bin synth -- render patches/lead.toml --notes "C4 E4 G4" --dur 2 -o out/chord.wav --plot
cargo run --release --bin synth -- render patches/bass.toml --midi song.mid -o out/song.wav
```

## Pages to explore

These are generated into `out/`, which isn't checked in:

```sh
cargo run --release --example glossary && open out/glossary.html   # sound words, each with sounds and the code behind them
cargo run --release --example quiz && open out/quiz.html           # ear-training games
cargo run --example gallery && open out/index.html                 # every rendered example
```

The numbered examples (`examples/01_sine.rs` onward) are the build steps, and each writes its sounds and plots into `out/`.

## Ear training

`out/quiz.html` has three listening games:

- **What changed?** Two versions of a sound; say which setting was turned, and which way.
- **Name it.** One sound, four words; pick the one that fits.
- **Take it apart.** Name each of a sound's six parts: waveform, layer, filter, envelope, movement, drive.

After each answer you see the patch settings that made the sound, and you can hear your guess next to the right answer.

The fourth game, **Match it**, is played live. Edit a patch file until it sounds like a hidden target:

```sh
cargo run --release --bin synth -- match 1    # targets 1 (one part differs) to 10 (all six)
```

Each save prints a score out of 100, with hints. Enter in the window switches between hearing the target and your patch.

## Tests

```sh
cargo test
```

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option.
