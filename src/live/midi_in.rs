//! # Playing from a MIDI keyboard
//!
//! A MIDI keyboard sends a few bytes every time something happens: press a
//! key and it sends `0x90 60 100` (note on, key 60 = middle C, velocity
//! 100 out of 127); let go and it sends `0x80 60 0` (note off). These are the
//! same messages a MIDI file stores (see [`crate::midi`]), just arriving live
//! instead of with timestamps. The first byte's high half says what kind of
//! message it is and its low half which of 16 channels it's on; we accept
//! every channel.
//!
//! macOS delivers these through CoreMIDI, on a thread of its own; the
//! `midir` crate wraps that. Each message is turned into a [`NoteEvent`]
//! right there and pushed onto a ring buffer that the audio thread drains,
//! exactly like the computer keyboard's queue. Going straight to the audio
//! thread, instead of through the window's 60-frames-a-second loop, keeps
//! the delay from key to sound down to one audio batch (about 5 ms) instead
//! of up to one frame (about 17 ms) more. Players feel the difference.
//!
//! Velocity finally does something here: the computer keyboard always sends
//! 1.0, but a MIDI keyboard reports how hard each key was struck, and patches
//! can use it (`velocity_to_filter` makes hard notes brighter).

use anyhow::bail;
use midly::live::LiveEvent;
use midly::MidiMessage;

use crate::event::NoteEvent;

/// Controller numbers that mean "silence everything": 120 is All Sound Off,
/// 123 All Notes Off. Keyboards and DAWs send these as a panic button.
const ALL_SOUND_OFF: u8 = 120;
const ALL_NOTES_OFF: u8 = 123;

/// The note event a raw MIDI message means, if it's one we act on. Pitch
/// bend, the sustain pedal and other controllers are ignored for now.
pub fn to_note_event(bytes: &[u8]) -> Option<NoteEvent> {
    let LiveEvent::Midi { message, .. } = LiveEvent::parse(bytes).ok()? else { return None };
    match message {
        MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => {
            Some(NoteEvent::On { key: key.as_int(), velocity: vel.as_int() as f32 / 127.0 })
        }
        MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => {
            Some(NoteEvent::Off { key: key.as_int() })
        }
        MidiMessage::Controller { controller, .. } if [ALL_SOUND_OFF, ALL_NOTES_OFF].contains(&controller.as_int()) => {
            Some(NoteEvent::AllOff)
        }
        _ => None,
    }
}

/// An open MIDI input: notes flow while this is alive, and stop when it's
/// dropped.
pub type Connection = midir::MidiInputConnection<rtrb::Producer<NoteEvent>>;

/// Connect to a MIDI input and send its notes into `queue`.
///
/// `wanted` picks the first input whose name contains it (ignoring case);
/// without it, the first input found. Returns `None`, after saying so, if
/// there are no MIDI inputs at all: the computer keyboard still works.
pub fn open(wanted: Option<&str>, queue: rtrb::Producer<NoteEvent>) -> anyhow::Result<Option<(Connection, String)>> {
    let input = midir::MidiInput::new("synth")?;
    let ports = input.ports();
    let names: Vec<String> = ports.iter().map(|p| input.port_name(p).unwrap_or_else(|_| "?".into())).collect();
    let chosen = match wanted {
        Some(w) => names.iter().position(|n| n.to_lowercase().contains(&w.to_lowercase())),
        None => (!ports.is_empty()).then_some(0),
    };
    let Some(i) = chosen else {
        if let Some(w) = wanted {
            bail!(
                "no MIDI input matching {w:?}; found: {}",
                if names.is_empty() { "none".into() } else { names.join(", ") }
            );
        }
        println!("No MIDI input found; playing from the computer keyboard only.");
        return Ok(None);
    };
    let connection = input
        .connect(
            &ports[i],
            "synth-in",
            // midir hands the queue back to us with every message.
            |_time, bytes, queue: &mut rtrb::Producer<NoteEvent>| {
                if let Some(ev) = to_note_event(bytes) {
                    // Only fails if the audio thread has stopped draining.
                    let _ = queue.push(ev);
                }
            },
            queue,
        )
        .map_err(|e| anyhow::anyhow!("connecting to {}: {e}", names[i]))?;
    Ok(Some((connection, names[i].clone())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_messages_become_note_events() {
        assert_eq!(to_note_event(&[0x90, 60, 127]), Some(NoteEvent::On { key: 60, velocity: 1.0 }));
        assert_eq!(
            to_note_event(&[0x93, 64, 64]),
            Some(NoteEvent::On { key: 64, velocity: 64.0 / 127.0 }),
            "any channel"
        );
        assert_eq!(to_note_event(&[0x80, 60, 40]), Some(NoteEvent::Off { key: 60 }));
        assert_eq!(
            to_note_event(&[0x90, 60, 0]),
            Some(NoteEvent::Off { key: 60 }),
            "note-on at velocity 0 is a note-off"
        );
    }

    #[test]
    fn panic_messages_release_everything() {
        assert_eq!(to_note_event(&[0xB0, 123, 0]), Some(NoteEvent::AllOff), "all notes off");
        assert_eq!(to_note_event(&[0xB0, 120, 0]), Some(NoteEvent::AllOff), "all sound off");
    }

    #[test]
    fn other_messages_are_ignored() {
        assert_eq!(to_note_event(&[0xE0, 0, 64]), None, "pitch bend (later)");
        assert_eq!(to_note_event(&[0xB0, 64, 127]), None, "sustain pedal (later)");
        assert_eq!(to_note_event(&[0xF8]), None, "clock");
        assert_eq!(to_note_event(&[]), None, "garbage");
    }
}
