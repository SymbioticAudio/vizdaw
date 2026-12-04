//! [`GmSynth`]: the SoundFont player as an engine instrument node.

use std::sync::Arc;

use core_engine::backend::{InstrumentNode, StereoBuf};
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};

/// Messages queued for the next render (plan H5, Task 1).
const QUEUE_LEN: usize = 4096;
/// The player's own block: a note starts at the next 32-frame edge, at most
/// 0.67 ms late at 48 kHz (plan H5, Ruling 5).
const PLAYER_BLOCK: usize = 32;
/// Voices before the player takes the oldest (Ruling 5).
const VOICES: usize = 128;
/// The player's master volume (its own default is 0.5): the demo song's
/// bounce then peaks within 3 dB of the Mac's, whose system synth peaks at
/// -12.0 dBFS there (plan H5, Task 3; 0.5 peaked at -17.4 dBFS).
const MASTER_VOLUME: f32 = 0.9;
/// The rates the player accepts, in Hz.
const RATES: std::ops::RangeInclusive<f64> = 16_000.0..=192_000.0;

/// One queued message.
#[derive(Debug, Clone, Copy)]
enum Msg {
    /// A channel message for the player, data bytes masked to 7 bits.
    Channel {
        command: u8,
        channel: u8,
        d1: u8,
        d2: u8,
    },
    /// GM System On: the whole player resets.
    Reset,
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    offset: u32,
    msg: Msg,
}

/// The Built-in Synth off macOS: a General MIDI SoundFont player (16
/// channels, the kit on channel 10) as an [`InstrumentNode`]. It ignores
/// channel and poly pressure, and every SysEx but GM System On.
pub struct GmSynth {
    synth: Synthesizer,
    queue: Vec<Entry>,
    max_frames: u32,
}

impl std::fmt::Debug for GmSynth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GmSynth")
            .field("queued", &self.queue.len())
            .field("max_frames", &self.max_frames)
            .finish_non_exhaustive()
    }
}

impl GmSynth {
    /// A player of `font` at `sample_rate`, rendering at most `max_frames`
    /// frames a call. `Err` outside the player's 16–192 kHz, in words.
    pub fn new(
        font: &Arc<SoundFont>,
        sample_rate: f64,
        max_frames: u32,
    ) -> Result<GmSynth, String> {
        if !RATES.contains(&sample_rate) {
            return Err(format!(
                "The Built-in Synth plays at 16 to 192 kHz, not at {sample_rate} Hz."
            ));
        }
        // In range, so the rounded rate fits an i32.
        #[allow(clippy::cast_possible_truncation)]
        let mut settings = SynthesizerSettings::new(sample_rate.round() as i32);
        settings.block_size = PLAYER_BLOCK;
        settings.maximum_polyphony = VOICES;
        settings.enable_reverb_and_chorus = true;
        let mut synth = Synthesizer::new(font, &settings).map_err(|e| e.to_string())?;
        synth.set_master_volume(MASTER_VOLUME);
        Ok(GmSynth {
            synth,
            queue: Vec::with_capacity(QUEUE_LEN),
            max_frames,
        })
    }

    /// Plays one message now. // RT
    fn apply(&mut self, msg: Msg) {
        match msg {
            Msg::Channel {
                command,
                channel,
                d1,
                d2,
            } => self.synth.process_midi_message(
                i32::from(channel),
                i32::from(command),
                i32::from(d1),
                i32::from(d2),
            ),
            Msg::Reset => self.synth.reset(),
        }
    }

    /// Plays every queued message now, in order, and empties the queue:
    /// timing is lost, order never is (preflight F1). // RT
    fn flush(&mut self) {
        for i in 0..self.queue.len() {
            if let Some(e) = self.queue.get(i).copied() {
                self.apply(e.msg);
            }
        }
        self.queue.clear();
    }

    /// Renders frames `from..to` of `out`, the same span of both
    /// channels. // RT
    fn play(&mut self, out: &mut StereoBuf, from: usize, to: usize) {
        if let (Some(l), Some(r)) = (out.left.get_mut(from..to), out.right.get_mut(from..to)) {
            self.synth.render(l, r);
        }
    }
}

/// `msg` as the player takes it, or `None` for what it ignores or what is
/// too short for its status byte. // RT
fn parse(msg: &[u8]) -> Option<Msg> {
    match *msg {
        [0xF0, 0x7E, _, 0x09, 0x01, 0xF7] => Some(Msg::Reset),
        [status, ref data @ ..] if (0x80..0xF0).contains(&status) => {
            let command = status & 0xF0;
            let channel = status & 0x0F;
            let (d1, d2) = match (command, data) {
                // Poly and channel pressure: the player has neither.
                (0xA0 | 0xD0, _) => return None,
                (0xC0, [d1, ..]) => (*d1, 0),
                (0x80 | 0x90 | 0xB0 | 0xE0, [d1, d2, ..]) => (*d1, *d2),
                _ => return None,
            };
            Some(Msg::Channel {
                command,
                channel,
                d1: d1 & 0x7F,
                d2: d2 & 0x7F,
            })
        }
        _ => None,
    }
}

impl InstrumentNode for GmSynth {
    fn midi(&mut self, offset: u32, msg: &[u8]) {
        let Some(msg) = parse(msg) else {
            return;
        };
        if self.queue.len() >= QUEUE_LEN {
            self.flush();
            self.apply(msg);
            return;
        }
        self.queue.push(Entry { offset, msg });
    }

    fn render(&mut self, frames: u32, out: &mut StereoBuf) {
        let n = frames.min(self.max_frames).min(out.capacity()) as usize;
        let mut pos = 0;
        for i in 0..self.queue.len() {
            let Some(e) = self.queue.get(i).copied() else {
                break;
            };
            // Past the end: at the end. Behind the position: at once.
            let at = (e.offset as usize).min(n);
            if at > pos {
                self.play(out, pos, at);
                pos = at;
            }
            self.apply(e.msg);
        }
        self.queue.clear();
        if n > pos {
            self.play(out, pos, n);
        }
        let end = (frames.min(out.capacity()) as usize).max(n);
        for ch in [&mut out.left, &mut out.right] {
            if let Some(played) = ch.get_mut(..n) {
                for v in played.iter_mut().filter(|v| !v.is_finite()) {
                    *v = 0.0;
                }
            }
            // Frames past `max_frames` were not rendered: silence them.
            if let Some(rest) = ch.get_mut(n..end) {
                rest.fill(0.0);
            }
        }
    }

    fn reset(&mut self) {
        // Whatever is queued plays first, so no queued note-on outlives
        // the reset.
        self.flush();
        for ch in 0..16 {
            self.synth.process_midi_message(ch, 0xB0, 123, 0);
            self.synth.process_midi_message(ch, 0xB0, 121, 0);
        }
    }
}
