//! Import Stems Folder from the app: what the sheet is told of a folder.
//! Every folder is made here: 16-bit WAVs with a click on each beat, and
//! MIDI files with the tempo map the clicks follow.
// `im` maps nest deeply; sending a `Session` to a thread needs more depth.
#![recursion_limit = "256"]

use core_engine::midi1::Midi1Msg;
use core_io::smf::{Division, SmfEvent, SmfFile, SmfTrack, write};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use vizdaw_ffi::media::IMPORTER_RESAMPLES;
use vizdaw_ffi::{StemTrackRow, StemsInfoRow, VizError, stems_info};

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
        no_wav: Vec::new(),
        no_midi: Vec::new(),
    }
}

fn test_song(dir: &Path) -> StemsSpec {
    let spec = test_spec();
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
fn another_rate_warns_or_is_refused() {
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
    if IMPORTER_RESAMPLES {
        // As long as the others, at one rate: no warning of that.
        assert_eq!(
            i.warnings,
            ["Test Song (Bass).wav is at 44.1 kHz and will be converted to 48 kHz."]
        );
        assert_eq!(bass.problem, None);
    } else {
        assert!(i.warnings.is_empty(), "{:?}", i.warnings);
        assert_eq!(
            bass.problem.as_deref(),
            Some(
                "Test Song (Bass).wav is at 44.1 kHz and the project will be at 48 kHz. \
                 VizDAW can't convert sample rates on this system yet."
            )
        );
    }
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
