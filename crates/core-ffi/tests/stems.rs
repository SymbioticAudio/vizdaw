//! Import Stems Folder from the app: what the sheet is told of a folder, and
//! the import job. Every folder is made here: 16-bit WAVs with a click on
//! each beat, and MIDI files with the tempo map the clicks follow.
// `im` maps nest deeply; sending a `Session` to a thread needs more depth.
#![recursion_limit = "256"]

#[path = "../../core-media/tests/common/mod.rs"]
mod audio_files;
mod common;

use common::dawproject::{idle_until, listing, serial, text, wait_job};
use core_engine::midi1::Midi1Msg;
use core_io::limits::Limits;
use core_io::midi_in::{ImportOptions, parse_file};
use core_io::smf::{Division, SmfEvent, SmfFile, SmfTrack, write};
use core_io::stems::{GRID_LIMIT, max_error};
use core_media::export::{Container, ExportFormat, PcmWriter};
use core_model::document::Document;
use core_model::event::{EventBody, EventSpec};
use core_model::format::BitDepth;
use core_model::ids::EventId;
use core_model::lane::Lane;
use core_model::midi_region::{ownable, wrap_groups};
use core_model::sequence::Sequence;
use core_model::time::{PPQ, Tick};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use vizdaw_ffi::media::set_scratch_dir;
use vizdaw_ffi::record::LOW_DISK_STOP;
use vizdaw_ffi::stems::{DOWNBEAT_RANGE, NO_TRACKS, NOT_NEW_STEMS, TEMPO_GIVEN, TEMPO_NEEDED};
use vizdaw_ffi::{
    BitDepthRow, EditCommand, JobKindRow, JobRow, JobStateRow, ProjectFormatRow, ReportKindRow,
    ReportRow, SequenceEdit, Session, StemTrackRow, StemsImportRequestRow, StemsInfoRow,
    TrackKindRow, VizError, stems_info,
};

// ------------------------------------------------------ the folder generator

/// Ticks per quarter note in the MIDI files.
const TPQ: u64 = 480;
/// The song every folder holds.
const SONG: &str = "Test Song";

/// A folder of stems. Every track's WAV has a click on each beat, and every
/// track's MIDI file has the same tempo map.
#[derive(Debug, Clone)]
struct StemsSpec {
    /// The tracks, named `Test Song (‹name›)`.
    names: Vec<&'static str>,
    /// The WAVs' sample rate.
    rate: u32,
    /// The WAVs' length; `None`: to the end of the last beat.
    frames: Option<u32>,
    /// The tempo of each beat in BPM; empty: the MIDI gives none.
    tempo: Vec<f64>,
    /// The first downbeat: where the drums and the bass come in.
    downbeat: u32,
    /// The quarter notes of a bar, when the MIDI says.
    meter: Option<u8>,
    /// Tracks with no WAV.
    no_wav: Vec<&'static str>,
    /// Tracks with no MIDI file.
    no_midi: Vec<&'static str>,
}

/// A beat's length in the microseconds a MIDI file holds.
fn micros(bpm: f64) -> u32 {
    (60_000_000.0 / bpm).round() as u32
}

/// Seconds of each beat of `tempo`, and of its end.
fn beat_times(tempo: &[f64]) -> Vec<f64> {
    let mut t = vec![0.0];
    for bpm in tempo {
        t.push(t.last().unwrap() + f64::from(micros(*bpm)) / 1e6);
    }
    t
}

fn wav_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{SONG} ({name}).wav"))
}

fn mid_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{SONG} ({name}).mid"))
}

/// The header of a 16-bit WAV whose data chunk says it holds `data` bytes.
fn wav_header(rate: u32, channels: u16, data: u32) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&data.saturating_add(36).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&channels.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
    b.extend_from_slice(&(channels * 2).to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    b
}

/// A 16-bit WAV of `frames` frames with a click at each of `clicks`, in
/// seconds.
fn write_wav(path: &Path, rate: u32, channels: u16, frames: u32, clicks: &[f64]) {
    let frame = usize::from(channels) * 2;
    let data = frames as usize * frame;
    let mut b = wav_header(rate, channels, u32::try_from(data).unwrap());
    let start = b.len();
    b.resize(start + data, 0);
    for c in clicks {
        let at = (c * f64::from(rate)).round() as usize;
        for f in at..(at + 48).min(frames as usize) {
            let sample = if (f - at) % 8 < 4 { 12_000i16 } else { -12_000 };
            for ch in 0..usize::from(channels) {
                let i = start + f * frame + ch * 2;
                b[i..i + 2].copy_from_slice(&sample.to_le_bytes());
            }
        }
    }
    std::fs::write(path, b).unwrap();
}

/// A meta event.
fn meta(kind: u8, data: &[u8]) -> SmfEvent {
    let data = data.to_vec();
    SmfEvent::Meta { kind, data }
}

/// A tempo change at each beat of `tempo`.
fn tempo_events(tempo: &[f64]) -> Vec<(u64, SmfEvent)> {
    let at = |(i, bpm): (usize, &f64)| {
        let us = micros(*bpm).to_be_bytes();
        (i as u64 * TPQ, meta(0x51, &us[1..]))
    };
    tempo.iter().enumerate().map(at).collect()
}

/// A note of `pitch`, from and to these ticks.
fn note(channel: u8, pitch: u8, from: u64, to: u64) -> [(u64, SmfEvent); 2] {
    let on = Midi1Msg::three(0x90 | channel, pitch, 100);
    let off = Midi1Msg::three(0x80 | channel, pitch, 0);
    [(from, SmfEvent::Channel(on)), (to, SmfEvent::Channel(off))]
}

/// A one-track MIDI file of these events, which need not be in order.
fn write_mid(path: &Path, mut events: Vec<(u64, SmfEvent)>) {
    events.sort_by_key(|(t, _)| *t);
    let end = events.last().map_or(0, |(t, _)| *t);
    events.push((end, meta(0x2F, &[])));
    let f = SmfFile {
        format: 1,
        division: Division::Ppq(u16::try_from(TPQ).unwrap()),
        tracks: vec![SmfTrack { events }],
    };
    std::fs::write(path, write(&f).unwrap()).unwrap();
}

/// The notes of track `name` over `beats` beats, from the first downbeat: a
/// groove in four for the drums, a new bass note on each bar's first beat,
/// and a long note per bar for anything else.
fn notes(name: &str, beats: u32, downbeat: u32) -> Vec<(u64, SmfEvent)> {
    let mut out = Vec::new();
    for b in downbeat..beats {
        let (at, in_bar) = (u64::from(b) * TPQ, (b - downbeat) % 4);
        let bar = u8::try_from((b - downbeat) / 4 % 5).unwrap();
        match name {
            "Drums" => {
                let pitch = if in_bar % 2 == 0 { 36 } else { 38 };
                out.extend(note(9, pitch, at, at + 60));
                out.extend(note(9, 42, at + TPQ / 2, at + TPQ / 2 + 60));
            }
            "Bass" if in_bar == 0 => out.extend(note(0, 33 + bar, at, at + 4 * TPQ - 20)),
            _ if in_bar == 0 => out.extend(note(0, 60 + bar, at, at + 3 * TPQ)),
            _ => {}
        }
    }
    // A last bar that is cut short still ends with the song.
    for (t, _) in &mut out {
        *t = (*t).min(u64::from(beats) * TPQ);
    }
    out
}

/// Makes the folder of `spec` in `dir`.
fn stems_folder(dir: &Path, spec: &StemsSpec) {
    let times = if spec.tempo.is_empty() {
        beat_times(&[120.0; 64])
    } else {
        beat_times(&spec.tempo)
    };
    let (clicks, last) = times.split_at(times.len() - 1);
    let beats = u32::try_from(clicks.len()).unwrap();
    let whole = (last[0] * f64::from(spec.rate)) as u32;
    for name in &spec.names {
        if !spec.no_wav.contains(name) {
            let frames = spec.frames.unwrap_or(whole);
            write_wav(&wav_path(dir, name), spec.rate, 2, frames, clicks);
        }
        if !spec.no_midi.contains(name) {
            let mut events = tempo_events(&spec.tempo);
            events.extend(spec.meter.map(|n| (0, meta(0x58, &[n, 2, 24, 8]))));
            events.extend(notes(name, beats, spec.downbeat));
            write_mid(&mid_path(dir, name), events);
        }
    }
}

/// The standard song: four pairs at 48 kHz, 64 beats with a tempo each, the
/// first of them an outlier, and the first downbeat at beat 1.
fn test_spec() -> StemsSpec {
    let mut tempo = vec![151.3];
    tempo.extend((1..64).map(|i| 133.0 + f64::from(i) / 64.0 + f64::from(i % 2) * 0.4));
    StemsSpec {
        names: vec!["Vocals", "Drums", "Bass", "Guitar"],
        rate: 48_000,
        frames: None,
        tempo,
        downbeat: 1,
        meter: None,
        no_wav: Vec::new(),
        no_midi: Vec::new(),
    }
}

fn test_song(dir: &Path) -> StemsSpec {
    let spec = test_spec();
    stems_folder(dir, &spec);
    spec
}

/// [`test_song`] with a second of audio, which is sooner converted.
fn short_song(dir: &Path) -> StemsSpec {
    let spec = StemsSpec {
        frames: Some(48_000),
        ..test_spec()
    };
    stems_folder(dir, &spec);
    spec
}

// ------------------------------------------------------------------- helpers

fn info(dir: &Path) -> StemsInfoRow {
    stems_info(dir.to_str().unwrap().to_string()).unwrap()
}

fn names(i: &StemsInfoRow) -> Vec<&str> {
    i.tracks.iter().map(|t| t.name.as_str()).collect()
}

fn track<'a>(i: &'a StemsInfoRow, name: &str) -> &'a StemTrackRow {
    i.tracks.iter().find(|t| t.name == name).unwrap()
}

/// The refusal of `path`, which must be a `Model` error.
fn refusal(path: &str) -> String {
    match stems_info(path.to_string()) {
        Err(VizError::Model { message }) => message,
        other => panic!("{path:?}: {other:?}"),
    }
}

/// Every entry under `dir`, with its content and when it was changed.
fn contents(dir: &Path) -> BTreeMap<PathBuf, (Vec<u8>, std::time::SystemTime)> {
    let mut out = BTreeMap::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        let changed = std::fs::metadata(&p).unwrap().modified().unwrap();
        if p.is_dir() {
            out.extend(contents(&p));
            out.insert(p, (Vec::new(), changed));
        } else {
            let bytes = std::fs::read(&p).unwrap();
            out.insert(p, (bytes, changed));
        }
    }
    out
}

// --------------------------------------------------------- what the sheet is told

#[test]
fn a_paired_folder_is_described() {
    let d = tempfile::tempdir().unwrap();
    let spec = test_song(d.path());
    let i = info(d.path());
    assert_eq!(
        (i.song.as_str(), i.sample_rate, i.downbeat),
        (SONG, 48_000, 1)
    );
    assert_eq!(names(&i), ["Vocals", "Drums", "Bass", "Guitar"]);
    for t in &i.tracks {
        assert!(t.audio && t.midi && t.problem.is_none(), "{t:?}");
    }
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    // The outlier first beat is not in the range shown.
    let (low, high) = (i.tempo_low.unwrap(), i.tempo_high.unwrap());
    assert!(
        133.0 < low && low <= high && high < 134.5,
        "{low} to {high}"
    );
    let beats = beat_times(&spec.tempo);
    assert_eq!(i.beat_seconds.len(), beats.len());
    assert_eq!(i.beat_seconds[0], 0.0);
    for (b, (got, want)) in i.beat_seconds.iter().zip(&beats).enumerate() {
        assert!((got - want).abs() < 0.001, "beat {b}: {got}, not {want}");
    }
}

#[test]
fn the_guess_follows_the_drums_and_the_bass() {
    for downbeat in [0, 2, 3, 5] {
        let d = tempfile::tempdir().unwrap();
        let spec = StemsSpec {
            downbeat,
            names: vec!["Percussion", "Bass"],
            ..test_spec()
        };
        stems_folder(d.path(), &spec);
        assert_eq!(info(d.path()).downbeat, downbeat);
    }
}

/// The sheet shows the time of the guessed beat, so there is always one.
#[test]
fn the_guess_is_a_beat_of_the_song() {
    let d = tempfile::tempdir().unwrap();
    let drums = mid_path(d.path(), "Drums");
    // The only hit is after the last beat that is read: the same beat of an
    // earlier bar.
    let mut events = tempo_events(&[120.0]);
    events.extend(note(9, 36, 100_001 * TPQ, 100_001 * TPQ + 60));
    write_mid(&drums, events);
    let i = info(d.path());
    assert_eq!((i.downbeat, i.beat_seconds.len()), (99_997, 100_001));
    // A short first bar, and no notes after it.
    let mut events = tempo_events(&[120.0]);
    events.push((0, meta(0x58, &[1, 2, 24, 8])));
    events.push((TPQ, meta(0x58, &[4, 2, 24, 8])));
    write_mid(&drums, events);
    let i = info(d.path());
    assert_eq!((i.downbeat, i.beat_seconds.len()), (0, 1));
}

#[test]
fn no_midi_asks_for_a_tempo() {
    let d = tempfile::tempdir().unwrap();
    let mut spec = test_spec();
    spec.no_midi = spec.names.clone();
    stems_folder(d.path(), &spec);
    let i = info(d.path());
    assert_eq!((i.tempo_low, i.tempo_high), (None, None));
    assert!(i.beat_seconds.is_empty());
    assert_eq!(i.downbeat, 0);
    assert_eq!(names(&i), ["Vocals", "Drums", "Bass", "Guitar"]);
    for t in &i.tracks {
        assert!(t.audio && !t.midi && t.problem.is_none(), "{t:?}");
    }
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
}

#[test]
fn midi_without_a_tempo_asks_for_one() {
    let d = tempfile::tempdir().unwrap();
    let spec = StemsSpec {
        tempo: Vec::new(),
        ..test_spec()
    };
    stems_folder(d.path(), &spec);
    let i = info(d.path());
    assert_eq!((i.tempo_low, i.tempo_high), (None, None));
    assert!(i.beat_seconds.is_empty());
    // The drums come in at beat 1, but there is no beat to choose.
    assert_eq!(i.downbeat, 0);
    assert_eq!(i.tracks.len(), 4);
    assert!(i.tracks.iter().all(|t| t.audio && t.midi));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
}

#[test]
fn midi_alone_is_described() {
    let d = tempfile::tempdir().unwrap();
    let mut spec = test_spec();
    spec.no_wav = spec.names.clone();
    stems_folder(d.path(), &spec);
    let i = info(d.path());
    assert_eq!((i.sample_rate, i.downbeat), (48_000, 1));
    assert!(i.tracks.iter().all(|t| !t.audio && t.midi));
    assert!(i.tracks.iter().all(|t| t.problem.is_none()));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(i.beat_seconds.len(), 65);
}

#[test]
fn the_song_lasts_as_long_as_its_longest_audio() {
    let d = tempfile::tempdir().unwrap();
    let spec = test_song(d.path());
    // One more second than the 64 beats, at about 134 BPM: 3 more beats.
    let end = *beat_times(&spec.tempo).last().unwrap();
    let frames = ((end + 1.0) * 48_000.0) as u32;
    write_wav(&wav_path(d.path(), "Guitar"), 48_000, 2, frames, &[]);
    let i = info(d.path());
    assert_eq!(i.beat_seconds.len(), 65 + 3);
}

#[test]
fn mismatched_lengths_and_maps_warn() {
    let d = tempfile::tempdir().unwrap();
    let spec = StemsSpec {
        frames: Some(48_000 * 28),
        ..test_spec()
    };
    stems_folder(d.path(), &spec);
    let long = 48_000 * 61 + 24_000;
    write_wav(&wav_path(d.path(), "Vocals"), 48_000, 2, long, &[]);
    let mut other = tempo_events(&[140.0]);
    other.extend(notes("Bass", 64, 1));
    write_mid(&mid_path(d.path(), "Bass"), other);
    // No tempo, when the others have one, is another map.
    write_mid(&mid_path(d.path(), "Guitar"), notes("Guitar", 64, 1));
    let i = info(d.path());
    assert_eq!(
        i.warnings,
        [
            "The audio files differ in length, from 0:28 to 1:01.",
            "Bass: its MIDI has another tempo map, so its notes may not line up.",
            "Guitar: its MIDI has another tempo map, so its notes may not line up.",
        ]
    );
    assert!(i.tracks.iter().all(|t| t.problem.is_none()));
    // The drums' map is used.
    let (low, high) = (i.tempo_low.unwrap(), i.tempo_high.unwrap());
    assert!(133.0 < low && high < 134.5, "{low} to {high}");
}

/// Exports pad their files unevenly: up to a tenth of a second is no news.
#[test]
fn a_difference_in_length_over_a_tenth_of_a_second_warns() {
    let d = tempfile::tempdir().unwrap();
    let spec = StemsSpec {
        frames: Some(48_000 * 28),
        ..test_spec()
    };
    stems_folder(d.path(), &spec);
    let bass = wav_path(d.path(), "Bass");
    write_wav(&bass, 48_000, 2, 48_000 * 28 + 4_800, &[]);
    let none: [&str; 0] = [];
    assert_eq!(info(d.path()).warnings, none);
    write_wav(&bass, 48_000, 2, 48_000 * 28 + 4_801, &[]);
    assert_eq!(
        info(d.path()).warnings,
        ["The audio files differ in length by less than a second, at 0:28."]
    );
}

#[test]
fn another_rate_warns_that_it_converts() {
    let d = tempfile::tempdir().unwrap();
    let spec = StemsSpec {
        frames: Some(48_000 * 28),
        ..test_spec()
    };
    stems_folder(d.path(), &spec);
    write_wav(&wav_path(d.path(), "Bass"), 44_100, 2, 44_100 * 28, &[]);
    let i = info(d.path());
    assert_eq!(i.sample_rate, 48_000);
    let bass = track(&i, "Bass");
    // As long as the others, at one rate: no warning of that.
    assert_eq!(
        i.warnings,
        ["Test Song (Bass).wav is at 44.1 kHz and will be converted to 48 kHz."]
    );
    assert_eq!(bass.problem, None);
    let others = i.tracks.iter().filter(|t| t.name != "Bass");
    assert!(others.map(|t| &t.problem).all(Option::is_none));
}

#[test]
fn the_project_takes_the_stems_rate() {
    let d = tempfile::tempdir().unwrap();
    let spec = StemsSpec {
        rate: 44_100,
        ..test_spec()
    };
    stems_folder(d.path(), &spec);
    let i = info(d.path());
    assert_eq!(i.sample_rate, 44_100);
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert!(i.tracks.iter().all(|t| t.problem.is_none()));
}

#[test]
fn a_bad_midi_file_is_a_warning() {
    let d = tempfile::tempdir().unwrap();
    test_song(d.path());
    std::fs::write(mid_path(d.path(), "Guitar"), b"not music").unwrap();
    std::fs::write(mid_path(d.path(), "Keys"), b"").unwrap();
    let i = info(d.path());
    assert_eq!(names(&i), ["Vocals", "Drums", "Bass", "Guitar", "Keys"]);
    assert_eq!(
        i.warnings,
        ["The MIDI file Test Song (Guitar).mid could not be read: This isn't a MIDI file."]
    );
    let guitar = track(&i, "Guitar");
    assert!(guitar.audio && !guitar.midi && guitar.problem.is_none());
    // Nothing is left of this one, so it can't be imported; it is said once.
    let keys = track(&i, "Keys");
    assert!(!keys.audio && !keys.midi);
    assert_eq!(
        keys.problem.as_deref(),
        Some("The MIDI file Test Song (Keys).mid could not be read: This isn't a MIDI file.")
    );
    assert_eq!(i.downbeat, 1);
}

#[test]
fn audio_that_cannot_be_imported_is_a_problem() {
    let d = tempfile::tempdir().unwrap();
    let spec = StemsSpec {
        names: vec!["Vocals", "Drums", "Bass", "Guitar", "Keys"],
        ..test_spec()
    };
    stems_folder(d.path(), &spec);
    std::fs::write(wav_path(d.path(), "Vocals"), b"<html>not audio</html>").unwrap();
    // Neither of these has a say in the rate, the length or the warnings.
    write_wav(&wav_path(d.path(), "Drums"), 96_000, 2, 0, &[]);
    write_wav(&wav_path(d.path(), "Bass"), 96_000, 3, 480, &[]);
    std::fs::write(wav_path(d.path(), "Guitar"), b"").unwrap();
    let i = info(d.path());
    let problem = |n: &str| track(&i, n).problem.clone().unwrap_or_default();
    assert_eq!(
        problem("Vocals"),
        "The audio file Test Song (Vocals).wav could not be read: not a WAV file."
    );
    assert_eq!(problem("Drums"), "Test Song (Drums).wav holds no audio.");
    assert_eq!(
        problem("Bass"),
        "Test Song (Bass).wav has 3 channels. A stem must be mono or stereo."
    );
    assert_eq!(
        problem("Guitar"),
        "The audio file Test Song (Guitar).wav could not be read: not a WAV file."
    );
    assert_eq!(track(&i, "Keys").problem, None);
    assert!(i.tracks.iter().all(|t| t.audio && t.midi));
    assert_eq!(i.sample_rate, 48_000);
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
}

/// A bar of 1/4 before 4/4: not read as a pickup, but it says where the first
/// downbeat is, whatever the notes say.
#[test]
fn a_short_first_bar_says_where_the_downbeat_is() {
    let d = tempfile::tempdir().unwrap();
    let four = meta(0x58, &[4, 2, 24, 8]);
    let three = meta(0x58, &[3, 2, 24, 8]);
    let one = meta(0x58, &[1, 2, 24, 8]);
    let mut events = tempo_events(&[120.0]);
    events.extend([(0, one), (TPQ, four)]);
    events.extend(notes("Drums", 32, 2));
    write_mid(&mid_path(d.path(), "Drums"), events.clone());
    let i = info(d.path());
    assert_eq!(i.downbeat, 1);
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);

    // A later change can't be kept on a bar line of a map that starts in 4/4.
    events.push((9 * TPQ, three));
    write_mid(&mid_path(d.path(), "Drums"), events);
    let i = info(d.path());
    assert_eq!(i.downbeat, 1);
    assert_eq!(
        i.warnings,
        [
            "Drums: its MIDI starts with a short bar, so its later time and key signatures are left out."
        ]
    );
}

#[test]
fn a_short_first_bar_is_rounded_to_a_beat() {
    let d = tempfile::tempdir().unwrap();
    let mut events = tempo_events(&[120.0]);
    // 3/8, a beat and a half, then 4/4.
    events.push((0, meta(0x58, &[3, 3, 12, 8])));
    events.push((TPQ * 3 / 2, meta(0x58, &[4, 2, 24, 8])));
    events.extend(notes("Drums", 32, 1));
    write_mid(&mid_path(d.path(), "Drums"), events);
    let i = info(d.path());
    assert_eq!(i.downbeat, 2);
    assert_eq!(
        i.beat_seconds.len(),
        33,
        "quarter notes, the second meter's"
    );
}

/// The beats are those of the MIDI's own meter.
#[test]
fn another_meter_has_its_own_beats() {
    let d = tempfile::tempdir().unwrap();
    let mut events = tempo_events(&[120.0]);
    events.push((0, meta(0x58, &[6, 3, 24, 8])));
    // The bass on the first beat of each bar of 6/8, from the third beat.
    for bar in 0..8u64 {
        let at = TPQ + bar * 3 * TPQ;
        let pitch = 33 + u8::try_from(bar % 4).unwrap();
        events.extend(note(0, pitch, at, at + 3 * TPQ));
    }
    write_mid(&mid_path(d.path(), "Bass"), events);
    let i = info(d.path());
    assert_eq!(i.downbeat, 2);
    assert_eq!(i.beat_seconds.len(), 2 * 25 + 1);
    assert_eq!(i.beat_seconds[1], 0.25);
}

/// Rewrites `name`'s MIDI of the folder of `spec` with a time signature of
/// `quarters` quarter notes.
fn restate(dir: &Path, spec: &StemsSpec, name: &str, quarters: u8) {
    let mut events = tempo_events(&spec.tempo);
    events.push((0, meta(0x58, &[quarters, 2, 24, 8])));
    events.extend(notes(name, 64, spec.downbeat));
    write_mid(&mid_path(dir, name), events);
}

/// The meter at the start of the project that the folder `dir` makes.
fn first_meter(r: StemsImportRequestRow) -> (u8, u8) {
    let (t, _) = imported(r);
    let meter = song(&doc_of(&t.s)).meter.entry_at(Tick(0)).meter;
    (meter.num, meter.den)
}

/// The tempo maps are equal, so the first file's is used; only the drums say
/// what the meter is.
#[test]
fn any_file_with_the_same_tempo_map_gives_the_meter() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    let spec = short_song(d.path());
    restate(d.path(), &spec, "Drums", 3);
    let i = info(d.path());
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(first_meter(request(d.path())), (3, 4));
}

#[test]
fn files_that_state_different_meters_warn() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    let spec = short_song(d.path());
    let not_used = "its MIDI has another time signature, which is not used.";
    // The first file, whose tempo map is used, states 4/4 and wins.
    restate(d.path(), &spec, "Vocals", 4);
    restate(d.path(), &spec, "Drums", 3);
    restate(d.path(), &spec, "Guitar", 4);
    assert_eq!(info(d.path()).warnings, [format!("Drums: {not_used}")]);
    assert_eq!(first_meter(request(d.path())), (4, 4));

    // When it states none, the first that isn't 4/4 does.
    let mut events = tempo_events(&spec.tempo);
    events.extend(notes("Vocals", 64, 1));
    write_mid(&mid_path(d.path(), "Vocals"), events);
    restate(d.path(), &spec, "Bass", 4);
    restate(d.path(), &spec, "Guitar", 3);
    assert_eq!(info(d.path()).warnings, [format!("Bass: {not_used}")]);
    assert_eq!(first_meter(request(d.path())), (3, 4));
}

/// With a typed tempo no file's map is used, and the rule is the same.
#[test]
fn without_a_tempo_different_meters_warn_too() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    let spec = StemsSpec {
        tempo: Vec::new(),
        frames: Some(48_000),
        ..test_spec()
    };
    stems_folder(d.path(), &spec);
    restate(d.path(), &spec, "Drums", 4);
    restate(d.path(), &spec, "Bass", 3);
    assert_eq!(
        info(d.path()).warnings,
        ["Drums: its MIDI has another time signature, which is not used."]
    );
    let r = StemsImportRequestRow {
        tempo: Some(120.0),
        ..request(d.path())
    };
    assert_eq!(first_meter(r), (3, 4));
}

#[test]
fn hostile_paths() {
    let d = tempfile::tempdir().unwrap();
    test_song(d.path());
    let dir = d.path().to_str().unwrap();
    assert_eq!(refusal(""), "choose a folder of stems");
    assert_eq!(refusal("Test Song"), "Test Song: choose an absolute path");
    assert_eq!(
        refusal(wav_path(d.path(), "Bass").to_str().unwrap()),
        "Test Song (Bass).wav is not a folder"
    );
    assert_eq!(
        refusal(&format!("{dir}/Not Here")),
        "Not Here is not a folder"
    );
    assert_eq!(
        refusal(&format!("{dir}\0")),
        "a path with a NUL character is not accepted"
    );
    assert!(refusal(&format!("{dir}/../x")).contains("is not accepted"));
    assert!(refusal(&format!("/{}", "x".repeat(5000))).contains("longer than"));
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(
        refusal(empty.path().to_str().unwrap()),
        "There are no stems in this folder."
    );
}

#[test]
fn reading_writes_nothing() {
    let d = tempfile::tempdir().unwrap();
    test_song(d.path());
    std::fs::create_dir(d.path().join("MIDI")).unwrap();
    std::fs::write(d.path().join("MIDI/Keys.mid"), b"bad").unwrap();
    let before = contents(d.path());
    assert_eq!(info(d.path()).tracks.len(), 5);
    assert_eq!(before.len(), 10);
    assert!(before == contents(d.path()));
}

// ----------------------------------------------------------- files not to trust

/// The header says 4 GB; the file holds a quarter of a second.
#[test]
fn a_wav_that_claims_a_huge_length() {
    let d = tempfile::tempdir().unwrap();
    let mut events = tempo_events(&[120.0]);
    events.extend(notes("Bass", 4, 0));
    write_mid(&mid_path(d.path(), "Bass"), events);
    for (name, claims) in [("Bass", u32::MAX), ("Guitar", u32::MAX - 35)] {
        let mut b = wav_header(48_000, 2, claims);
        b.resize(b.len() + 48_000, 1);
        std::fs::write(wav_path(d.path(), name), b).unwrap();
    }
    write_wav(&wav_path(d.path(), "Keys"), 48_000, 2, 12_000, &[]);
    let i = info(d.path());
    assert!(i.tracks.iter().all(|t| t.problem.is_none()), "{i:?}");
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(i.beat_seconds.len(), 5);
}

/// A MIDI file of one track: `head`, then `event` `count` times.
fn raw_mid(path: &Path, head: &[u8], event: &[u8], count: usize) {
    let mut body = head.to_vec();
    for _ in 0..count {
        body.extend_from_slice(event);
    }
    body.extend_from_slice(&[0, 0xFF, 0x2F, 0]);
    let mut f = b"MThd\0\0\0\x06\0\x01\0\x01\x01\xE0MTrk".to_vec();
    f.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
    f.extend_from_slice(&body);
    std::fs::write(path, f).unwrap();
}

#[test]
fn midi_of_hundreds_of_thousands_of_events() {
    let d = tempfile::tempdir().unwrap();
    test_song(d.path());
    // Running status: a drum hit on every tick, none of them ever ended.
    let drums = mid_path(d.path(), "Drums");
    raw_mid(&drums, &[0, 0x99, 36, 100], &[1, 36, 100], 500_000);
    // A tempo change on every tick.
    let bass = mid_path(d.path(), "Bass");
    let tempo = [1, 0xFF, 0x51, 3, 7, 0xA1, 0x20];
    raw_mid(&bass, &[], &tempo, 300_000);
    // The last event is further on than any song: 134 000 beats at a time.
    let far = mid_path(d.path(), "Guitar");
    let late = [0xFF, 0xFF, 0xFF, 0x7F, 0x90, 60, 100];
    raw_mid(&far, &[0, 0x90, 60, 100], &late, 500);
    // More than is read of one MIDI file, or of a folder.
    let huge = std::fs::File::create(mid_path(d.path(), "Vocals")).unwrap();
    huge.set_len(64 * 1024 * 1024 + 1).unwrap();
    let i = info(d.path());
    assert!(i.tracks.iter().all(|t| t.problem.is_none()), "{i:?}");
    assert!(!track(&i, "Vocals").midi);
    assert!(track(&i, "Drums").midi && track(&i, "Bass").midi && track(&i, "Guitar").midi);
    assert_eq!(
        i.warnings.last().unwrap(),
        "The MIDI file Test Song (Vocals).mid could not be read: it is too large to open."
    );
    assert!(i.tempo_low.is_some());
    assert!(i.beat_seconds.len() <= 100_001);
    assert!((i.downbeat as usize) < i.beat_seconds.len());
}

/// The files of a folder share a million events, as they are held at once.
#[test]
fn a_folder_of_more_than_a_million_events() {
    let d = tempfile::tempdir().unwrap();
    test_song(d.path());
    let hits = |name: &str, count: usize| {
        let path = mid_path(d.path(), name);
        raw_mid(&path, &[0, 0x99, 36, 100], &[1, 36, 100], count);
    };
    // More than a million in one file: it goes, and the others are read.
    hits("Drums", 1_000_000);
    let i = info(d.path());
    assert!(!track(&i, "Drums").midi && track(&i, "Bass").midi);
    assert!(i.warnings[0].contains("more than"), "{:?}", i.warnings);
    // More than a million in two, of which the first is read.
    hits("Drums", 600_000);
    hits("Bass", 600_000);
    let i = info(d.path());
    assert!(track(&i, "Drums").midi && !track(&i, "Bass").midi);
}

// ------------------------------------------------------------------ the import

/// A new project to import into: no tracks, saved as `I.vizdaw` in its own
/// folder.
struct Target {
    _dir: tempfile::TempDir,
    pkg: PathBuf,
    s: Arc<Session>,
}

fn new_session(dir: &Path, rate: u32) -> Arc<Session> {
    let s = Session::new_project(ProjectFormatRow {
        sample_rate: rate,
        depth: BitDepthRow::Int24,
    })
    .unwrap();
    s.debug_set_trash_dir(Some(text(&dir.join("Trash"))));
    s.debug_free_bytes(None).unwrap();
    s
}

fn target() -> Target {
    let dir = tempfile::tempdir().unwrap();
    let s = new_session(dir.path(), 48_000);
    let pkg = dir.path().join("I.vizdaw");
    s.save_as(text(&pkg)).unwrap();
    Target { _dir: dir, pkg, s }
}

/// What the sheet asks for when nothing in it was changed.
fn request(dir: &Path) -> StemsImportRequestRow {
    StemsImportRequestRow {
        path: text(dir),
        downbeat: None,
        tempo: None,
        leave_out: Vec::new(),
        expected: Some(info(dir).tracks),
    }
}

fn import(s: &Session, r: StemsImportRequestRow) -> JobRow {
    let j = wait_job(s, s.import_stems(r).unwrap());
    assert_eq!(j.kind, JobKindRow::ImportStems);
    j
}

/// Imports as `r` says into a new project, which must work.
fn imported(r: StemsImportRequestRow) -> (Target, ReportRow) {
    let t = target();
    let j = import(&t.s, r);
    assert_eq!(j.state, JobStateRow::Done, "{j:?}");
    (t, j.report.unwrap())
}

fn doc_of(s: &Session) -> Document {
    core_model::file::from_json(&s.debug_document_json()).unwrap()
}

fn song(d: &Document) -> &Sequence {
    assert_eq!(d.sequences().len(), 1);
    d.sequences().values().next().unwrap()
}

fn lane_names(d: &Document) -> Vec<&str> {
    song(d).lanes.iter().map(|l| l.name.as_str()).collect()
}

fn lane<'a>(d: &'a Document, name: &str) -> &'a Lane {
    song(d).lanes.iter().find(|l| l.name == name).unwrap()
}

/// A track's active-take events, as their ticks and what they are, without
/// the MIDI regions that own the notes.
fn events(l: &Lane) -> Vec<(i64, EventBody)> {
    let of = l.active().unwrap().events.values();
    of.filter(|e| !matches!(e.body, EventBody::MidiRegion { .. }))
        .map(|e| (e.tick.0, e.body.clone()))
        .collect()
}

/// The events the MIDI file at `path` holds, all its tracks' together, in
/// order and moved later by `by`.
fn file_events(path: &Path, by: i64) -> Vec<(i64, EventBody)> {
    let opts = ImportOptions::default();
    let m = parse_file(path, &opts, &Limits::default(), &AtomicBool::new(false)).unwrap();
    let all = m.tracks.into_iter().flat_map(|t| t.events);
    let mut out: Vec<(i64, EventBody)> = all.map(|e| (e.tick.0 + by, e.body)).collect();
    out.sort_by_key(|(t, _)| *t);
    out
}

/// The files under `<pkg>/Media`, hidden ones too.
fn media_files(pkg: &Path) -> Vec<String> {
    let mut all = listing(&pkg.join("Media"));
    all.retain(|f| !f.ends_with('/'));
    all
}

/// The report's items of this kind: what, how many and where.
fn items(r: &ReportRow, kind: ReportKindRow) -> Vec<(&str, u64, Vec<&str>)> {
    let of = r.items.iter().filter(|i| i.kind == kind);
    of.map(|i| {
        let details = i.details.iter().map(String::as_str).collect();
        (i.what.as_str(), i.count, details)
    })
    .collect()
}

/// Runs `r`, which must end Failed, and gives its sentence. The project and
/// its files must be as they were.
fn failure(t: &Target, r: StemsImportRequestRow) -> String {
    let (doc, files) = (t.s.debug_document_json(), listing(&t.pkg));
    let j = import(&t.s, r);
    assert_eq!(j.state, JobStateRow::Failed, "{j:?}");
    nothing_left(t, &doc, &files);
    j.message.unwrap()
}

/// The project is still `doc`, with no more files than `files`, though empty
/// folders may be left for the close to remove.
fn nothing_left(t: &Target, doc: &str, files: &[String]) {
    idle_until(&t.s, |s| s.debug_overviews_idle());
    assert_eq!(t.s.debug_document_json(), doc);
    assert!(t.s.snapshot().unwrap().undo_label.is_none());
    let mut now = listing(&t.pkg);
    now.retain(|f| !f.ends_with('/') || files.contains(f));
    assert_eq!(now, files);
}

#[test]
fn the_folder_becomes_a_project() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    test_song(d.path());
    let before = contents(d.path());
    let (t, report) = imported(request(d.path()));
    let doc = doc_of(&t.s);
    assert_eq!(song(&doc).name, SONG);
    assert_eq!(
        lane_names(&doc),
        [
            "Vocals",
            "Vocals MIDI",
            "Drums",
            "Drums MIDI",
            "Bass",
            "Bass MIDI",
            "Guitar",
            "Guitar MIDI"
        ]
    );
    // The first downbeat is beat 1, so everything moved three beats later.
    let by = 3 * PPQ;
    let mut outputs = Vec::new();
    for name in ["Vocals", "Drums", "Bass", "Guitar"] {
        let audio = lane(&doc, name);
        outputs.push(audio.audio_out.unwrap());
        let found = events(audio);
        let [(tick, body)] = &found[..] else {
            panic!("{name}: {found:?}");
        };
        let EventBody::AudioRegion {
            media,
            source_offset,
            length,
            gain_db,
            ..
        } = body
        else {
            panic!("{name}: {body:?}");
        };
        let m = &doc.media()[media];
        assert_eq!((*tick, *source_offset, *gain_db), (by, 0, 0.0), "{name}");
        assert_eq!((*length, m.channels), (m.length_frames, 2), "{name}");
        assert_eq!(m.name, format!("{SONG} ({name})"));
        assert!(t.pkg.join(&m.path).is_file());

        let midi = lane(&doc, &format!("{name} MIDI"));
        let want = file_events(&mid_path(d.path(), name), by);
        assert!(!want.is_empty());
        assert_eq!(events(midi), want, "{name}");
        assert!(midi.audio_out.is_none() && midi.drum.is_none());
    }
    // Each stem has an output, and so a mixer strip, of its own.
    outputs.sort();
    outputs.dedup();
    assert_eq!(outputs.len(), 4);
    assert!(doc.instruments().is_empty());
    let kinds: Vec<TrackKindRow> =
        t.s.lanes(song(&doc).id.0)
            .unwrap()
            .iter()
            .map(|l| l.kind)
            .collect();
    assert_eq!(kinds, [TrackKindRow::Audio, TrackKindRow::Midi].repeat(4));
    assert_eq!(core_model::rules::validate(&doc), Vec::<String>::new());

    let notes: usize = song(&doc)
        .lanes
        .iter()
        .flat_map(events)
        .filter(|(_, b)| matches!(b, EventBody::Note { .. }))
        .count();
    assert_eq!(
        report.summary,
        format!("Imported 8 tracks, 4 audio files, 4 regions, {notes} notes and the tempo map")
    );
    assert_eq!(
        items(&report, ReportKindRow::Changed),
        [(
            "Moved later by 3 beats so the first downbeat is on a bar line",
            1,
            vec![]
        )]
    );
    assert!(items(&report, ReportKindRow::LeftOut).is_empty());
    assert!(items(&report, ReportKindRow::Note).is_empty());

    // The originals are only read, and the copies are the project's own.
    assert!(before == contents(d.path()));
    t.s.save().unwrap();
    t.s.close().unwrap();
    let again = Session::open(text(&t.pkg)).unwrap();
    assert!(again.media().unwrap().iter().all(|m| m.offline.is_none()));
    assert_eq!(doc_of(&again).sequences(), doc.sequences());
}

#[test]
fn undo_does_not_reach_before_the_import() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    short_song(d.path());
    let t = target();
    // Something to undo in the empty project.
    let seq = doc_of(&t.s).sequences().keys().next().unwrap().0;
    let edit = SequenceEdit::Rename {
        seq,
        name: "Other".into(),
    };
    t.s.edit(EditCommand::Sequence { edit }, None).unwrap();
    assert!(t.s.snapshot().unwrap().undo_label.is_some());
    let j = import(&t.s, request(d.path()));
    assert_eq!(j.state, JobStateRow::Done, "{j:?}");
    let after = t.s.snapshot().unwrap();
    assert!(after.undo_label.is_none() && after.redo_label.is_none());
    let _ = t.s.undo();
    let _ = t.s.redo();
    assert_eq!(t.s.lanes(seq).unwrap().len(), 8);
}

#[test]
fn the_first_downbeat_is_on_a_bar_line() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    short_song(d.path());
    for downbeat in 0..4u32 {
        let r = StemsImportRequestRow {
            downbeat: Some(downbeat),
            ..request(d.path())
        };
        let (t, report) = imported(r);
        let doc = doc_of(&t.s);
        let start = events(lane(&doc, "Drums"))[0].0;
        let at = Tick(start + i64::from(downbeat) * PPQ);
        let bbu = song(&doc).meter.tick_to_bbu(at, 480);
        assert_eq!((bbu.beat, bbu.unit), (1, 0), "{downbeat}: {bbu:?}");
        let moved = items(&report, ReportKindRow::Changed);
        assert_eq!(moved.is_empty(), downbeat == 0, "{moved:?}");
        if downbeat == 3 {
            let what = "Moved later by 1 beat so the first downbeat is on a bar line";
            assert_eq!(moved[0].0, what);
        }
    }
}

/// Audio and notes move by whole beats, in a bar of four and of three, and
/// nothing takes them back to a bar line.
#[test]
fn everything_moves_by_the_shift_alone() {
    let _g = serial();
    for (meter, shifts) in [(4u8, 0..4u32), (3, 0..3)] {
        let d = tempfile::tempdir().unwrap();
        let spec = StemsSpec {
            meter: Some(meter),
            frames: Some(48_000),
            ..test_spec()
        };
        stems_folder(d.path(), &spec);
        let raw = beat_times(&spec.tempo);
        for shift in shifts {
            let downbeat = (u32::from(meter) - shift) % u32::from(meter);
            let r = StemsImportRequestRow {
                downbeat: Some(downbeat),
                ..request(d.path())
            };
            let (t, _) = imported(r);
            let doc = doc_of(&t.s);
            let s = song(&doc);
            let by = i64::from(shift) * PPQ;
            assert_eq!(s.start_offset, Tick(0));
            assert_eq!(s.meter.entry_at(Tick(0)).meter.num, meter);
            let clock = s.tempo.clock();
            let audio = clock.tick_to_seconds(Tick(by));
            for name in &spec.names {
                let region = events(lane(&doc, name));
                assert_eq!(region[0].0, by, "{name}, {meter}/4, {shift}");
                let notes = events(lane(&doc, &format!("{name} MIDI")));
                let want = file_events(&mid_path(d.path(), name), by);
                assert_eq!(notes, want, "{name}, {meter}/4, {shift}");
                // And so in seconds, from the start of the audio: each note
                // that is on a beat is heard with that beat's click.
                for (tick, _) in notes.iter().filter(|(t, _)| (t - by) % PPQ == 0) {
                    let beat = usize::try_from((tick - by) / PPQ).unwrap();
                    let off = clock.tick_to_seconds(Tick(*tick)) - audio - raw[beat];
                    assert!(off.abs() <= GRID_LIMIT, "{name}, beat {beat}: {off}");
                }
            }
        }
    }
}

#[test]
fn the_grid_holds_ten_ms_in_the_project() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    let spec = short_song(d.path());
    let opts = ImportOptions::default();
    let mid = mid_path(d.path(), "Drums");
    let raw = parse_file(&mid, &opts, &Limits::default(), &AtomicBool::new(false))
        .unwrap()
        .tempo;
    let end = Tick(i64::try_from(spec.tempo.len()).unwrap() * PPQ);
    for shift in 0..4u32 {
        let r = StemsImportRequestRow {
            downbeat: Some((4 - shift) % 4),
            ..request(d.path())
        };
        let (t, _) = imported(r);
        let doc = doc_of(&t.s);
        let grid = &song(&doc).tempo;
        let worst = max_error(&raw, grid, PPQ, end, shift);
        assert!(worst <= GRID_LIMIT, "{shift}: {worst}");
        assert!(grid.points().len() <= 12, "{}", grid.points().len());
    }
}

#[test]
fn mutes_follow_the_rules() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    short_song(d.path());
    write_wav(
        &d.path().join(format!("{SONG}.wav")),
        48_000,
        2,
        48_000,
        &[],
    );
    let mut events = tempo_events(&test_spec().tempo);
    events.extend(notes("Keys", 64, 1));
    write_mid(&d.path().join(format!("{SONG}.mid")), events);
    let (t, _) = imported(request(d.path()));
    let doc = doc_of(&t.s);
    let names = lane_names(&doc);
    assert_eq!(names.len(), 10);
    assert_eq!(names[8..], ["Full Mix", "Full Mix MIDI"]);
    for l in &song(&doc).lanes {
        let quiet = l.name.ends_with(" MIDI") || l.name == "Full Mix";
        assert_eq!(l.mute, quiet, "{}", l.name);
        assert!(l.midi_dest.is_none() && !l.solo && !l.arm, "{}", l.name);
    }
    let mixer = doc.mixer();
    for id in mixer.order().iter() {
        assert!(!mixer.strip(*id).unwrap().mute);
    }
}

#[test]
fn missing_files_still_make_tracks() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    let spec = StemsSpec {
        names: vec!["Vocals", "Drums", "Bass"],
        no_wav: vec!["Drums"],
        no_midi: vec!["Vocals"],
        frames: Some(48_000),
        ..test_spec()
    };
    stems_folder(d.path(), &spec);
    // A MIDI file with no events in it still has its track.
    write_mid(&mid_path(d.path(), "Guitar"), tempo_events(&spec.tempo));
    let (t, report) = imported(request(d.path()));
    let doc = doc_of(&t.s);
    assert_eq!(
        lane_names(&doc),
        ["Vocals", "Drums MIDI", "Bass", "Bass MIDI", "Guitar MIDI"]
    );
    assert!(events(lane(&doc, "Guitar MIDI")).is_empty());
    assert_eq!(doc.media().len(), 2);
    assert!(
        report
            .summary
            .starts_with("Imported 5 tracks, 2 audio files")
    );

    // Only MIDI, and only audio.
    let d = tempfile::tempdir().unwrap();
    let mut spec = test_spec();
    spec.no_wav = spec.names.clone();
    stems_folder(d.path(), &spec);
    let (t, _) = imported(request(d.path()));
    assert_eq!(lane_names(&doc_of(&t.s)).len(), 4);
    let d = tempfile::tempdir().unwrap();
    spec.no_midi = spec.names.clone();
    spec.no_wav.clear();
    stems_folder(d.path(), &spec);
    let (t, _) = imported(StemsImportRequestRow {
        tempo: Some(120.0),
        ..request(d.path())
    });
    assert_eq!(
        lane_names(&doc_of(&t.s)),
        ["Vocals", "Drums", "Bass", "Guitar"]
    );
}

#[test]
fn a_typed_tempo_starts_at_bar_one() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    let spec = StemsSpec {
        tempo: Vec::new(),
        meter: Some(3),
        frames: Some(48_000),
        ..test_spec()
    };
    stems_folder(d.path(), &spec);
    let (t, report) = imported(StemsImportRequestRow {
        tempo: Some(133.337),
        ..request(d.path())
    });
    let doc = doc_of(&t.s);
    let s = song(&doc);
    let points: Vec<(i64, u32)> = s
        .tempo
        .points()
        .iter()
        .map(|p| (p.tick.0, p.bpm.0))
        .collect();
    assert_eq!(points, [(0, 133_337)]);
    assert_eq!(s.meter.entries().len(), 1);
    assert_eq!(s.meter.entry_at(Tick(0)).meter.num, 3);
    for name in &spec.names {
        assert_eq!(events(lane(&doc, name))[0].0, 0);
        assert_eq!(
            events(lane(&doc, &format!("{name} MIDI"))),
            file_events(&mid_path(d.path(), name), 0)
        );
    }
    assert!(items(&report, ReportKindRow::Changed).is_empty());
    assert!(!report.summary.contains("tempo map"), "{}", report.summary);
}

#[test]
fn the_request_is_checked() {
    let _g = serial();
    let t = target();
    let d = tempfile::tempdir().unwrap();
    short_song(d.path());
    let ask = |downbeat, tempo| StemsImportRequestRow {
        downbeat,
        tempo,
        ..request(d.path())
    };
    assert_eq!(failure(&t, ask(None, Some(120.0))), TEMPO_GIVEN);
    let beats = u32::try_from(info(d.path()).beat_seconds.len()).unwrap();
    assert_eq!(failure(&t, ask(Some(beats), None)), DOWNBEAT_RANGE);
    assert_eq!(failure(&t, ask(Some(u32::MAX), None)), DOWNBEAT_RANGE);

    let e = tempfile::tempdir().unwrap();
    let mut spec = test_spec();
    spec.no_midi = spec.names.clone();
    stems_folder(e.path(), &spec);
    let ask = |downbeat, tempo| StemsImportRequestRow {
        downbeat,
        tempo,
        ..request(e.path())
    };
    let bad = [f64::NAN, f64::INFINITY, 4.9, 999.1, 0.0, -120.0];
    for tempo in bad.map(Some).into_iter().chain([None]) {
        assert_eq!(failure(&t, ask(None, tempo)), TEMPO_NEEDED, "{tempo:?}");
    }
    // There are no beats to choose from.
    assert_eq!(failure(&t, ask(Some(0), Some(120.0))), DOWNBEAT_RANGE);

    // The path is checked at once, and the folder in the job.
    let at = |path: String| StemsImportRequestRow {
        path,
        expected: None,
        ..request(d.path())
    };
    for path in ["", "Stems", "/a/../b", "/a\0"] {
        let r = t.s.import_stems(at(path.into()));
        assert!(matches!(r, Err(VizError::Model { .. })), "{path:?}: {r:?}");
    }
    let gone = format!("{}/Not Here", text(d.path()));
    assert_eq!(failure(&t, at(gone)), "Not Here is not a folder");
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(
        failure(&t, at(text(empty.path()))),
        "There are no stems in this folder."
    );
}

#[test]
fn leave_out_leaves_out() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    short_song(d.path());
    let before = request(d.path());
    let ask = |names: &[&str]| StemsImportRequestRow {
        leave_out: names.iter().map(|n| n.to_string()).collect(),
        ..before.clone()
    };
    let (t, report) = imported(ask(&["drums", "Vocals"]));
    let doc = doc_of(&t.s);
    assert_eq!(
        lane_names(&doc),
        ["Bass", "Bass MIDI", "Guitar", "Guitar MIDI"]
    );
    assert_eq!(doc.media().len(), 2);
    assert_eq!(
        items(&report, ReportKindRow::LeftOut),
        [("Tracks not chosen", 2, vec!["Vocals", "Drums"])]
    );
    // The drums left out still say where the downbeat is.
    assert_eq!(events(lane(&doc, "Bass"))[0].0, 3 * PPQ);

    let t = target();
    let all = ["Vocals", "Drums", "Bass", "Guitar"];
    assert_eq!(failure(&t, ask(&all)), NO_TRACKS);
    assert_eq!(
        failure(&t, ask(&["Harp"])),
        "There is no track named Harp in this folder."
    );
}

/// What can't be imported holds the import back until it is left out.
#[test]
fn a_problem_must_be_left_out() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    short_song(d.path());
    write_wav(&wav_path(d.path(), "Guitar"), 48_000, 2, 0, &[]);
    let t = target();
    assert_eq!(
        failure(&t, request(d.path())),
        "Test Song (Guitar).wav holds no audio."
    );
    let j = import(
        &t.s,
        StemsImportRequestRow {
            leave_out: vec!["Guitar".into()],
            ..request(d.path())
        },
    );
    assert_eq!(j.state, JobStateRow::Done, "{j:?}");
    assert_eq!(lane_names(&doc_of(&t.s)).len(), 6);
}

#[test]
fn a_track_gone_since_the_sheet_fails() {
    let _g = serial();
    let t = target();
    let changed = |change: &dyn Fn(&Path), leave_out: &[&str]| {
        let d = tempfile::tempdir().unwrap();
        short_song(d.path());
        let r = StemsImportRequestRow {
            leave_out: leave_out.iter().map(|n| n.to_string()).collect(),
            ..request(d.path())
        };
        change(d.path());
        failure(&t, r)
    };
    let says = |track: &str| {
        format!(
            "The files of {track} have changed since the folder was read. Choose the folder again."
        )
    };
    let gone = |p: PathBuf| std::fs::remove_file(p).unwrap();
    // An included track's audio, its MIDI, and both.
    assert_eq!(changed(&|d| gone(wav_path(d, "Drums")), &[]), says("Drums"));
    assert_eq!(changed(&|d| gone(mid_path(d, "Drums")), &[]), says("Drums"));
    let both = |d: &Path| {
        gone(wav_path(d, "Drums"));
        gone(mid_path(d, "Drums"));
    };
    assert_eq!(changed(&both, &[]), says("Drums"));
    // One that was left out: it may have given the tempo map.
    assert_eq!(changed(&both, &["Drums"]), says("Drums"));
    // MIDI that can't be read any more, and a new track.
    let damage = |d: &Path| std::fs::write(mid_path(d, "Bass"), b"no").unwrap();
    assert_eq!(changed(&damage, &[]), says("Bass"));
    let add = |d: &Path| write_wav(&wav_path(d, "Keys"), 48_000, 2, 480, &[]);
    assert_eq!(changed(&add, &[]), says("Keys"));
}

/// The header is damaged after the sheet read it.
#[test]
fn a_damaged_wav_fails_the_whole_import() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    short_song(d.path());
    let r = request(d.path());
    let bass = wav_path(d.path(), "Bass");
    let mut b = std::fs::read(&bass).unwrap();
    b[..12].copy_from_slice(b"not a header");
    std::fs::write(&bass, b).unwrap();
    assert_eq!(
        failure(&target(), r),
        "The audio file Test Song (Bass).wav could not be read: not a WAV file."
    );
}

#[test]
fn cancel_at_every_stage_leaves_nothing() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    short_song(d.path());
    let before = contents(d.path());
    let t = target();
    let (doc, files) = (t.s.debug_document_json(), listing(&t.pkg));
    // Before it starts.
    t.s.debug_hold_jobs(true).unwrap();
    let id = t.s.import_stems(request(d.path())).unwrap();
    t.s.cancel_job(id).unwrap();
    t.s.debug_hold_jobs(false).unwrap();
    assert_eq!(wait_job(&t.s, id).state, JobStateRow::Cancelled);
    nothing_left(&t, &doc, &files);
    // Read, the first file converted, planned.
    for stage in [5, 7, 8] {
        t.s.debug_stems_cancel_at(Some(stage)).unwrap();
        let j = import(&t.s, request(d.path()));
        assert_eq!(j.state, JobStateRow::Cancelled, "stage {stage}: {j:?}");
        nothing_left(&t, &doc, &files);
        assert!(media_files(&t.pkg).is_empty(), "stage {stage}");
        assert!(t.s.lanes(song(&doc_of(&t.s)).id.0).unwrap().is_empty());
    }
    assert!(before == contents(d.path()));
    // The hook is used once.
    assert_eq!(import(&t.s, request(d.path())).state, JobStateRow::Done);
}

/// Bytes of a converted file of `frames` stereo 24-bit frames.
fn converted(frames: u64) -> u64 {
    frames * 6
}

#[test]
fn not_enough_space_refuses() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    let spec = StemsSpec {
        frames: Some(48_000 * 10),
        ..test_spec()
    };
    stems_folder(d.path(), &spec);
    let t = target();
    let says = "Not enough free space to import this file (it needs ";
    let all = 4 * converted(48_000 * 10);
    t.s.debug_free_bytes(Some(all - 1)).unwrap();
    let m = failure(&t, request(d.path()));
    assert_eq!(m, format!("{says}12 MB)."));
    // In the middle: there is room for two files and a half, and what is
    // kept free.
    let one = converted(48_000 * 10);
    let budget = converted(48_000) + 2 * 64 * 1024;
    let free = LOW_DISK_STOP + 2 * one + one / 2 + budget;
    assert!(free > all);
    t.s.debug_free_bytes(Some(free)).unwrap();
    let m = failure(&t, request(d.path()));
    assert!(m.starts_with(says), "{m}");
    assert!(media_files(&t.pkg).is_empty());
    t.s.debug_free_bytes(None).unwrap();
    assert_eq!(import(&t.s, request(d.path())).state, JobStateRow::Done);
}

#[test]
fn a_project_with_tracks_is_refused() {
    let _g = serial();
    // Plugin-suite Task 9: no live Channel EQ, whose state a capture would
    // write: this test lists the package's files.
    vizdaw_ffi::set_new_channel_eq(false);
    let d = tempfile::tempdir().unwrap();
    short_song(d.path());
    let t = target();
    let seq = song(&doc_of(&t.s)).id.0;
    let refused = |r: Result<u64, VizError>| match r {
        Err(VizError::Model { message }) => assert_eq!(message, NOT_NEW_STEMS),
        other => panic!("{other:?}"),
    };
    // A track made while the job runs: everything was converted, and goes.
    let before = listing(&t.pkg);
    t.s.debug_hold_jobs(true).unwrap();
    let id = t.s.import_stems(request(d.path())).unwrap();
    t.s.new_track(seq, TrackKindRow::Midi, None).unwrap();
    t.s.debug_hold_jobs(false).unwrap();
    let j = wait_job(&t.s, id);
    assert_eq!(j.state, JobStateRow::Failed, "{j:?}");
    assert_eq!(j.message.as_deref(), Some(NOT_NEW_STEMS));
    idle_until(&t.s, |s| s.debug_overviews_idle());
    let mut now = listing(&t.pkg);
    now.retain(|f| !f.ends_with('/') || before.contains(f));
    assert_eq!(now, before);
    assert_eq!(t.s.lanes(seq).unwrap().len(), 1);

    refused(t.s.import_stems(request(d.path())));
    vizdaw_ffi::set_new_channel_eq(true);
}

/// An import that did not work leaves nothing on the disk once the project
/// made for it closes, nor does one the close cuts short.
#[test]
fn a_failed_import_leaves_no_scratch_package() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    short_song(d.path());
    let dir = tempfile::tempdir().unwrap();
    let scratch = dir.path().join("scratch");
    set_scratch_dir(Some(scratch.clone()));
    let files = || listing(&scratch);
    for stage in [5, 7, 8] {
        let s = new_session(dir.path(), 48_000);
        s.debug_stems_cancel_at(Some(stage)).unwrap();
        let j = import(&s, request(d.path()));
        assert_eq!(j.state, JobStateRow::Cancelled, "{j:?}");
        s.close().unwrap();
        assert_eq!(files(), Vec::<String>::new(), "stage {stage}");
    }
    // A failure with two files converted.
    let s = new_session(dir.path(), 48_000);
    let one = converted(u64::from(wav_frames(&wav_path(d.path(), "Bass"))));
    let free = LOW_DISK_STOP + 2 * one + one / 2 + converted(48_000) + 2 * 64 * 1024;
    s.debug_free_bytes(Some(free)).unwrap();
    let j = import(&s, request(d.path()));
    assert_eq!(j.state, JobStateRow::Failed, "{j:?}");
    s.close().unwrap();
    assert_eq!(files(), Vec::<String>::new());
    // Closed, and dropped, with the job finished but not applied.
    for close in [true, false] {
        let s = new_session(dir.path(), 48_000);
        s.import_stems(request(d.path())).unwrap();
        while !s.debug_jobs_settled() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(files().iter().any(|f| f.ends_with(".caf")));
        if close {
            s.close().unwrap();
            assert_eq!(files(), Vec::<String>::new());
        }
        drop(s);
        assert!(
            !files().iter().any(|f| f.ends_with(".caf")),
            "{:?}",
            files()
        );
    }
    set_scratch_dir(None);
}

/// The frames of a stereo 16-bit WAV this file made.
fn wav_frames(path: &Path) -> u32 {
    let bytes = std::fs::metadata(path).unwrap().len() - 44;
    u32::try_from(bytes / 4).unwrap()
}

/// One job at a time, as for the other imports.
#[test]
fn a_second_job_waits() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    short_song(d.path());
    let t = target();
    t.s.debug_hold_jobs(true).unwrap();
    let id = t.s.import_stems(request(d.path())).unwrap();
    let again = t.s.import_stems(request(d.path()));
    assert!(matches!(again, Err(VizError::Busy { .. })), "{again:?}");
    // A change of format would leave the stems in the old one.
    let format = t.s.set_project_format(ProjectFormatRow {
        sample_rate: 44_100,
        depth: BitDepthRow::Int24,
    });
    assert!(matches!(format, Err(VizError::Busy { .. })), "{format:?}");
    t.s.debug_hold_jobs(false).unwrap();
    assert_eq!(wait_job(&t.s, id).state, JobStateRow::Done);
}

/// What the MIDI says and the project can't hold is listed.
#[test]
fn the_report_lists_what_is_left_out() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    let spec = short_song(d.path());
    let mut events = tempo_events(&spec.tempo);
    events.extend(notes("Vocals", 64, 1));
    // 4/4, 3/4 from bar 3, and 4/4 again four bars later. After a move of
    // three beats the first change is off the bar lines; the second, 20
    // beats from the start, is at beat 23.
    events.push((0, meta(0x58, &[4, 2, 24, 8])));
    events.push((8 * TPQ, meta(0x58, &[3, 2, 24, 8])));
    events.push((20 * TPQ, meta(0x58, &[4, 2, 24, 8])));
    events.push((0, meta(0x06, b"Intro")));
    events.push((16 * TPQ, meta(0x06, b"Verse")));
    // Every map is the same, so the first file's is used.
    write_mid(&mid_path(d.path(), "Vocals"), events);
    std::fs::write(mid_path(d.path(), "Guitar"), b"not music").unwrap();
    std::fs::create_dir(d.path().join("output")).unwrap();
    std::fs::write(d.path().join("Mix.ogg"), b"x").unwrap();
    let i = info(d.path());
    // The meter changes keep the beat at 0; the user moves it.
    assert_eq!(i.downbeat, 0);
    let (t, report) = imported(StemsImportRequestRow {
        downbeat: Some(1),
        ..request(d.path())
    });
    assert_eq!(
        items(&report, ReportKindRow::LeftOut),
        [
            ("Files and folders not read", 2, vec!["Mix.ogg", "output"]),
            (
                "Time and key signature changes that are no longer on a bar line",
                2,
                vec!["3/4 at bar 3", "4/4 at bar 7"]
            ),
            ("Markers in the MIDI", 1, vec!["Vocals"]),
        ]
    );
    assert!(!i.warnings.is_empty());
    let notes: Vec<&str> = items(&report, ReportKindRow::Note)
        .into_iter()
        .map(|n| n.0)
        .collect();
    assert_eq!(notes, i.warnings);
    assert_eq!(song(&doc_of(&t.s)).meter.entries().len(), 1);
    assert!(song(&doc_of(&t.s)).markers.is_empty());
}

/// A time signature change in the MIDI says where the bars are, so the notes,
/// most of which are after a short bar here, don't move them.
#[test]
fn a_stated_meter_change_keeps_its_bar_lines() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    // 4/4, 2/4 for bar 9, and 4/4 again.
    let bars: Vec<u64> = (1..=40).map(|bar| if bar == 9 { 2 } else { 4 }).collect();
    let spec = StemsSpec {
        names: vec!["Drums", "Bass"],
        frames: Some(48_000),
        tempo: vec![120.0; usize::try_from(bars.iter().sum::<u64>()).unwrap()],
        ..test_spec()
    };
    stems_folder(d.path(), &spec);
    let mut stated = tempo_events(&spec.tempo);
    let (mut drums, mut bass) = (Vec::new(), Vec::new());
    let mut at = 0;
    for (i, beats) in (0u8..).zip(&bars) {
        if i == 0 || i == 8 || i == 9 {
            let quarters = u8::try_from(*beats).unwrap();
            stated.push((at, meta(0x58, &[quarters, 2, 24, 8])));
        }
        for b in 0..*beats {
            let pitch = if b % 2 == 0 { 36 } else { 38 };
            drums.extend(note(9, pitch, at + b * TPQ, at + b * TPQ + 60));
        }
        bass.extend(note(0, 33 + i % 5, at, at + beats * TPQ - 20));
        at += beats * TPQ;
    }
    for (name, notes) in [("Drums", drums), ("Bass", bass)] {
        write_mid(&mid_path(d.path(), name), [stated.clone(), notes].concat());
    }

    let i = info(d.path());
    assert_eq!(i.downbeat, 0);
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let (t, report) = imported(request(d.path()));
    let doc = doc_of(&t.s);
    let meter = &song(&doc).meter;
    let changes: Vec<_> = meter
        .entries()
        .iter()
        .map(|e| {
            let bar = meter.tick_to_bbu(e.tick, 480).bar;
            (e.tick.0 / PPQ, bar, (e.meter.num, e.meter.den))
        })
        .collect();
    assert_eq!(changes, [(0, 1, (4, 4)), (32, 9, (2, 4)), (34, 10, (4, 4))]);
    for kind in [
        ReportKindRow::Changed,
        ReportKindRow::LeftOut,
        ReportKindRow::Note,
    ] {
        assert_eq!(items(&report, kind), []);
    }
    for (tick, _) in events(lane(&doc, "Bass MIDI")) {
        let bbu = meter.tick_to_bbu(Tick(tick), 480);
        assert_eq!((bbu.beat, bbu.unit), (1, 0), "{bbu:?}");
    }
}

/// One meter for the whole song, even stated twice, leaves the first downbeat
/// to the notes.
#[test]
fn one_meter_does_not_stop_the_guess() {
    for stated in [&[0][..], &[0, 8 * TPQ]] {
        let d = tempfile::tempdir().unwrap();
        for name in ["Drums", "Bass"] {
            let mut events = tempo_events(&[120.0]);
            events.extend(stated.iter().map(|at| (*at, meta(0x58, &[4, 2, 24, 8]))));
            events.extend(notes(name, 64, 3));
            write_mid(&mid_path(d.path(), name), events);
        }
        assert_eq!(info(d.path()).downbeat, 3, "{stated:?}");
    }
}

/// Notes past any song are left out, and the last one that is in is inside
/// the sequence.
#[test]
fn events_at_and_past_the_end() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    let mid = mid_path(d.path(), "Bass");
    let mut events = tempo_events(&[120.0]);
    // A controller on a bar line is the last event.
    let cc = |v| SmfEvent::Channel(Midi1Msg::three(0xB0, 7, v));
    events.extend([(0, cc(1)), (16 * TPQ, cc(2))]);
    write_mid(&mid, events);
    let (t, _) = imported(request(d.path()));
    let doc = doc_of(&t.s);
    let length = core_model::query::seq_length(&doc, song(&doc).id).unwrap();
    assert!(length > Tick(16 * PPQ), "{length:?}");

    // The last tick there is: moved, it would be past the end.
    let last = u64::try_from(core_model::rules::MAX_TICKS / PPQ).unwrap() * TPQ;
    let mut far = vec![0, 0x90, 36, 100, 0x83, 0x60, 0x80, 36, 0];
    let step = 0x0FFF_FFFFu64;
    let (steps, rest) = ((last - TPQ) / step, (last - TPQ) % step);
    for _ in 0..steps {
        far.extend([0xFF, 0xFF, 0xFF, 0x7F, 0xB0, 7, 1]);
    }
    let seven = |by: u32| u8::try_from(rest >> by & 0x7F).unwrap();
    far.extend([
        0x80 | seven(21),
        0x80 | seven(14),
        0x80 | seven(7),
        seven(0),
    ]);
    far.extend([0xB0, 7, 2]);
    raw_mid(
        &mid,
        &[&[0, 0xFF, 0x51, 3, 7, 0xA1, 0x20], &far[..]].concat(),
        &[],
        0,
    );
    let (t, report) = imported(StemsImportRequestRow {
        downbeat: Some(1),
        ..request(d.path())
    });
    assert_eq!(
        items(&report, ReportKindRow::LeftOut),
        [("Events past the end of the timeline", 1, vec![])]
    );
    let doc = doc_of(&t.s);
    assert_eq!(
        self::events(lane(&doc, "Bass MIDI")).len() as u64,
        1 + steps
    );
}

/// A lane's MIDI regions on its active take: `(id, tick, length, name)`.
fn midi_regions(l: &Lane) -> Vec<(EventId, i64, i64, Option<String>)> {
    let of = l.active().unwrap().events.values();
    of.filter_map(|e| match &e.body {
        EventBody::MidiRegion { length, name, .. } => {
            Some((e.id, e.tick.0, length.0, name.clone()))
        }
        _ => None,
    })
    .collect()
}

/// Each stem's MIDI goes in as one region per silence group, named after
/// the stem, and each region owns its group's events.
#[test]
fn stems_midi_parts_land_in_regions() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    let spec = short_song(d.path());
    // The guitar plays a bar, rests for two and plays another: two regions.
    let mut guitar = tempo_events(&spec.tempo);
    guitar.extend(note(0, 60, 4 * TPQ, 7 * TPQ));
    guitar.extend(note(0, 62, 16 * TPQ, 19 * TPQ));
    write_mid(&mid_path(d.path(), "Guitar"), guitar);
    let (t, _) = imported(request(d.path()));
    let doc = doc_of(&t.s);
    let by = 3 * PPQ;
    for name in ["Vocals", "Drums", "Bass", "Guitar"] {
        let midi = lane(&doc, &format!("{name} MIDI"));
        let specs: Vec<EventSpec> = file_events(&mid_path(d.path(), name), by)
            .into_iter()
            .map(|(tick, body)| EventSpec::new(Tick(tick), body))
            .collect();
        let want: Vec<(i64, i64, Option<String>)> = wrap_groups(name, &specs)
            .into_iter()
            .map(|(r, _)| match r.body {
                EventBody::MidiRegion { length, name, .. } => (r.tick.0, length.0, name),
                other => panic!("{other:?}"),
            })
            .collect();
        let regions = midi_regions(midi);
        let got: Vec<(i64, i64, Option<String>)> = regions
            .iter()
            .map(|(_, tick, length, name)| (*tick, *length, name.clone()))
            .collect();
        assert_eq!(got, want, "{name}");
        assert!(got.iter().all(|r| r.2.as_deref() == Some(name)), "{name}");
        if name == "Guitar" {
            assert_eq!(got.len(), 2);
        }
        // Every ownable event is owned by the region whose window holds it.
        let take = midi.active().unwrap();
        for e in take.events.values().filter(|e| ownable(&e.body)) {
            let owner = e.region.unwrap_or_else(|| panic!("{name}: loose {e:?}"));
            let (_, tick, length, _) = regions.iter().find(|r| r.0 == owner).unwrap();
            assert!(
                *tick <= e.tick.0 && e.tick.0 < tick + length,
                "{name}: {e:?}"
            );
        }
    }
    assert_eq!(core_model::rules::validate(&doc), Vec::<String>::new());
}

/// The regions go in with the rest of the import: there is still nothing
/// to undo, and Undo takes no region away.
#[test]
fn stems_import_is_one_undo_step() {
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    short_song(d.path());
    let (t, _) = imported(request(d.path()));
    let after = t.s.snapshot().unwrap();
    assert!(after.undo_label.is_none() && after.redo_label.is_none());
    let before = doc_of(&t.s);
    let regions =
        |doc: &Document| -> Vec<_> { song(doc).lanes.iter().flat_map(midi_regions).collect() };
    assert!(!regions(&before).is_empty());
    let _ = t.s.undo();
    assert_eq!(regions(&doc_of(&t.s)), regions(&before));
    assert_eq!(doc_of(&t.s).sequences(), before.sequences());
}

/// A folder of AIFF, CAF, FLAC and MP3 stems: each becomes a track with its
/// audio at full length.
#[test]
fn stems_in_other_formats_are_imported() {
    use audio_files::{aiff16, flac, mp3_frame_at};
    let _g = serial();
    let d = tempfile::tempdir().unwrap();
    let at = |name: &str| d.path().join(format!("{SONG} ({name})"));
    let ramp: Vec<i16> = (0..48_000).map(|i| (i % 2_000) as i16).collect();
    let be: Vec<u8> = ramp.iter().flat_map(|s| s.to_be_bytes()).collect();
    std::fs::write(at("Bass").with_extension("aiff"), aiff16(1, 48_000, &be)).unwrap();
    std::fs::write(at("Keys").with_extension("flac"), flac(&ramp, 48_000)).unwrap();
    std::fs::write(
        at("Vocals").with_extension("mp3"),
        mp3_frame_at(48_000, 9).repeat(50),
    )
    .unwrap();
    let mut w = PcmWriter::create(
        &at("Drums").with_extension("caf"),
        &ExportFormat {
            container: Container::Caf,
            depth: BitDepth::Int16,
            rate: 48_000,
            dither: false,
            dither_stream: 0,
        },
        1,
    )
    .unwrap();
    w.write(&vec![0.25; 48_000]).unwrap();
    w.finish().unwrap();

    let i = info(d.path());
    assert_eq!(i.tracks.len(), 4);
    assert_eq!(i.sample_rate, 48_000);
    for t in &i.tracks {
        assert!(t.audio && t.problem.is_none(), "{t:?}");
    }
    let (t, _) = imported(StemsImportRequestRow {
        tempo: Some(120.0),
        ..request(d.path())
    });
    let doc = doc_of(&t.s);
    let mut lengths: Vec<(String, u64)> = doc
        .media()
        .values()
        .map(|m| (m.name.clone(), m.length_frames))
        .collect();
    lengths.sort();
    let of = |n: &str| {
        lengths
            .iter()
            .find(|(name, _)| name.contains(n))
            .unwrap_or_else(|| panic!("{n} in {lengths:?}"))
            .1
    };
    assert_eq!(
        (of("Bass"), of("Drums"), of("Keys")),
        (48_000, 48_000, 48_000)
    );
    // 50 frames of 1152, less at most the codec's delay.
    assert!((55_000..=57_600).contains(&of("Vocals")), "{lengths:?}");
}

/// A damaged file is named with what is wrong with it, not called a WAV.
#[test]
fn a_damaged_stem_in_another_format_says_why() {
    let d = tempfile::tempdir().unwrap();
    short_song(d.path());
    let bad = d.path().join(format!("{SONG} (Pad).flac"));
    std::fs::write(&bad, b"<html>not audio</html>").unwrap();
    let why = track(&info(d.path()), "Pad").problem.clone().unwrap();
    assert!(
        why.starts_with("The audio file Test Song (Pad).flac could not be read: ")
            && !why.contains("not a WAV")
            && !why.contains(d.path().to_str().unwrap()),
        "{why}"
    );
}
