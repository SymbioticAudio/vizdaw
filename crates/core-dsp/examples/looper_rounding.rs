//! Renders loops pressed late and exactly, to hear how the looper
//! rounds their lengths:
//!
//! `cargo run --release -p core-dsp --example looper_rounding -- <folder>`
//!
//! A player starts and ends a loop of two bars with presses that miss the
//! beat by the same 60 ms. Each file begins with the player, then the loop
//! takes over and goes round five times. The finished loops are the same;
//! what differs is how the loop comes in. The plucked
//! line has a hit on its first beat, which every round must keep. The held pad
//! sounds before the loop and after it, so its end is joined over 100 ms; with
//! a hit on the first beat it is joined over 5 ms, as the line is.

use std::error::Error;
use std::f64::consts::TAU;
use std::fs;
use std::path::Path;

use core_dsp::looper::{
    BlockFacts, Chunk, Grid, LayerAudio, LengthSpec, LoopEngine, LoopId, LoopSource, Out, Port,
    Press, SharedChunk, Shifts, TimedPress, Unit,
};

const RATE: u32 = 48_000;
const BPM: f64 = 100.0;
/// A beat in frames.
const BEAT: u64 = 28_800;
/// The loop: two bars after a bar's rest.
const START: u64 = 4 * BEAT;
const LEN: u64 = 8 * BEAT;
const ROUNDS: u64 = 5;
/// 60 ms in frames.
const OFF: i64 = 2_880;
const BLOCK: usize = 512;
/// About -6 dBFS.
const PEAK: f32 = 0.5;

type Sound = fn(f64) -> [f64; 2];

struct Host;

impl Port for Host {
    fn chunk(&mut self) -> Option<SharedChunk> {
        Some(Chunk::silent())
    }
    fn layer(&mut self) -> Option<LayerAudio> {
        Some(LayerAudio::with_capacity(200))
    }
    fn send(&mut self, _: Out) -> Result<(), Out> {
        Ok(())
    }
}

/// The frequency of a MIDI note.
fn pitch(note: i32) -> f64 {
    440.0 * 2f64.powf(f64::from(note - 69) / 12.0)
}

/// A pad: a chord that sounds before the loop's start and goes on for half a
/// second after its end.
fn pad(t: f64) -> [f64; 2] {
    let end = LEN as f64 / f64::from(RATE);
    let level = ((t + 1.5) / 0.5).min(1.0) * ((end + 0.5 - t) / 0.4).min(1.0);
    if level <= 0.0 {
        return [0.0; 2];
    }
    let mut out = [0.0; 2];
    for (i, note) in [45, 52, 57, 60, 64].into_iter().enumerate() {
        // Two strings a little apart, one to each side.
        for (side, detune) in [(0, -0.6), (1, 0.7)] {
            let f = pitch(note) + detune * (0.3 + 0.1 * i as f64);
            for k in 1..=6 {
                let k = f64::from(k);
                // Each partial at its own place in its wave.
                let phase = 2.4 * (k + 6.0 * i as f64) + side as f64;
                let tone = (TAU * f * k * t + phase).sin() / (k * k);
                out[side] += tone * 0.75;
                out[1 - side] += tone * 0.25;
            }
        }
    }
    out.map(|s| s * level)
}

/// The pad with a soft drum hit on the loop's first beat.
fn pad_with_hit(t: f64) -> [f64; 2] {
    pad(t).map(|s| s + 0.4 * hit(t))
}

/// A hit: a click with a low thump under it, loudest in its first
/// millisecond.
fn hit(t: f64) -> f64 {
    if t < 0.0 {
        return 0.0;
    }
    let click = (TAU * 1_900.0 * t).sin() * (-t * 250.0).exp();
    let thump = (TAU * 80.0 * t).sin() * (-t * 22.0).exp();
    3.0 * click + 1.2 * thump
}

/// A plucked line in eighth notes with a hit on its first beat; the last
/// notes ring over the loop's end.
fn plucked(t: f64) -> [f64; 2] {
    let line = [
        45, 57, 60, 64, 69, 64, 60, 57, 41, 53, 57, 60, 65, 60, 57, 52,
    ];
    let mut out = [hit(t); 2];
    for (i, note) in line.into_iter().enumerate() {
        let t = t - i as f64 * 30.0 / BPM;
        if t < 0.0 {
            continue;
        }
        let pan = if i % 2 == 0 { 0.4 } else { 0.6 };
        for k in 1..=8 {
            let k = f64::from(k);
            let level = (t / 0.002).min(1.0) * (-t * (1.5 + k)).exp() / k;
            let tone = (TAU * pitch(note) * k * t).sin() * level;
            out[0] += tone * (1.0 - pan);
            out[1] += tone * pan;
        }
    }
    out
}

/// Plays `sound` into a loop with presses `off` frames from the beat, and
/// gives what is heard: the player, then the loop.
fn render(sound: Sound, off: i64) -> [Vec<f32>; 2] {
    let mut engine = LoopEngine::new(f64::from(RATE), BLOCK);
    let auto = LengthSpec {
        unit: Unit::Beats,
        count: 0,
    };
    engine.set_length(LoopId::One, auto);
    let presses = [START, START + LEN].map(|at| at.saturating_add_signed(off));
    let to = START + (1 + ROUNDS) * LEN;
    let mut out = [Vec::new(), Vec::new()];
    let mut run = 0;
    while run < to {
        let end = run + BLOCK as u64;
        for at in presses.into_iter().filter(|at| (run..end).contains(at)) {
            let press = Press::Loop(LoopId::One);
            engine.press(TimedPress {
                press,
                run: at,
                source: LoopSource::LiveAudio,
            });
        }
        let played: Vec<[f64; 2]> = (run..end)
            .map(|at| sound((at as f64 - START as f64) / f64::from(RATE)))
            .collect();
        let [mut l, mut r] = [0, 1].map(|c| played.iter().map(|s| s[c] as f32).collect::<Vec<_>>());
        let beats = run as f64 / BEAT as f64;
        let facts = BlockFacts {
            run,
            playing: true,
            beats,
            bar_start_beats: (beats / 4.0).floor() * 4.0,
            grid: Grid {
                bpm: BPM,
                sample_rate: f64::from(RATE),
                quarters_per_beat: 1.0,
                beats_per_bar: 4,
            },
            jumped: false,
            song_started: false,
            song_stopped: false,
            shift: Shifts {
                audio: 0,
                instrument: 0,
            },
            arrival: 0,
        };
        engine.process(&mut l, &mut r, &facts, &mut Host);
        for (out, heard) in out.iter_mut().zip([l, r]) {
            let heard = (run..end).zip(heard);
            out.extend(
                heard
                    .filter(|(at, _)| (START..to).contains(at))
                    .map(|(_, s)| s),
            );
        }
        run = end;
    }
    let view = engine.view(LoopId::One);
    assert_eq!((view.frames, view.len_beats), (LEN, Some(8)));
    out
}

/// A stereo WAV of 24-bit samples.
fn wav([left, right]: &[Vec<f32>; 2]) -> Vec<u8> {
    let data = left.len() as u32 * 6;
    let mut w = Vec::new();
    w.extend(b"RIFF");
    w.extend((36 + data).to_le_bytes());
    w.extend(b"WAVEfmt ");
    w.extend(16u32.to_le_bytes());
    // PCM, two channels.
    w.extend(1u16.to_le_bytes());
    w.extend(2u16.to_le_bytes());
    w.extend(RATE.to_le_bytes());
    w.extend((RATE * 6).to_le_bytes());
    w.extend(6u16.to_le_bytes());
    w.extend(24u16.to_le_bytes());
    w.extend(b"data");
    w.extend(data.to_le_bytes());
    for s in left.iter().zip(right).flat_map(|(l, r)| [*l, *r]) {
        let s = (f64::from(s) * 8_388_607.0).round() as i32;
        w.extend(s.to_le_bytes().iter().take(3));
    }
    w
}

fn main() -> Result<(), Box<dyn Error>> {
    let folder = std::env::args().nth(1).ok_or("give a folder to write to")?;
    fs::create_dir_all(&folder)?;
    let sounds: [(&str, Sound); 3] = [
        ("held pad", pad),
        ("plucked line", plucked),
        ("held pad with a hit", pad_with_hit),
    ];
    for (name, sound) in sounds {
        for (pressed, off) in [("exactly", 0), ("late", OFF)] {
            let mut audio = render(sound, off);
            assert!(audio.iter().flatten().all(|s| s.is_finite()));
            let peak = audio.iter().flatten().fold(0.0f32, |p, s| p.max(s.abs()));
            assert!(peak > 0.1, "{name} is silent");
            for s in audio.iter_mut().flatten() {
                *s *= PEAK / peak;
            }
            let path = Path::new(&folder).join(format!("{name} - pressed {pressed}.wav"));
            fs::write(&path, wav(&audio))?;
            println!("{} (peak {peak:.3} before levelling)", path.display());
        }
    }
    Ok(())
}
