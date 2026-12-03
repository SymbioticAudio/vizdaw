//! Import Stems Folder, from the app: reading the folder for the import
//! sheet. The import job reads it again with the same code, so it imports
//! what the sheet showed.
//!
//! Nothing here writes, and no file is trusted: the MIDI files of a folder
//! share one limit, and the audio's headers are all that is read of it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use core_io::IoError;
use core_io::dawproject::package::majority_rate;
use core_io::limits::{Limits, MAX_MIDI_FILE_BYTES};
use core_io::midi_in::{ImportOptions, MidiImport, parse};
use core_io::read::read_regular;
use core_io::stems::{
    MapOf, Onset, Role, StemGroup, StemsFolder, beat_times, choose, guess, read, smooth,
};
use core_media::MediaError;
use core_media::export::display_name;
use core_media::import::{MediaImporter, SourceInfo};
use core_media::wav::WavReader;
use core_model::event::EventBody;
use core_model::meter::{Meter, MeterEntry, MeterMap};
use core_model::rules::MAX_TICKS;
use core_model::tempo::TempoMap;
use core_model::time::Tick;

use crate::VizError;
use crate::aaf::{midi_file_not_read, not_a_folder};
use crate::interchange::{file_path, io_error};
use crate::media::{IMPORTER_RESAMPLES, importer};

/// One track of a folder of stems.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct StemTrackRow {
    /// Its name, unique in the folder ignoring case.
    pub name: String,
    /// It has an audio file.
    pub audio: bool,
    /// It has a MIDI file, which can be read.
    pub midi: bool,
    /// Why it can't be imported, as a sentence; `None` when it can.
    pub problem: Option<String>,
}

/// What the import sheet shows of a folder of stems.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct StemsInfoRow {
    /// The song's name; may be empty.
    pub song: String,
    /// The rate of the project to make.
    pub sample_rate: u32,
    /// The tracks, in their order in the project.
    pub tracks: Vec<StemTrackRow>,
    /// The lowest tempo in BPM; `None`: the MIDI gives no tempo, and the
    /// user types one.
    pub tempo_low: Option<f64>,
    /// The highest, likewise.
    pub tempo_high: Option<f64>,
    /// The guess at the first downbeat: an index into `beat_seconds`, or 0
    /// when that is empty.
    pub downbeat: u32,
    /// Each beat's time in the audio, in seconds; empty without a tempo.
    pub beat_seconds: Vec<f64>,
    /// What may not be right, or is left out, as sentences.
    pub warnings: Vec<String>,
}

// ---- wording ----

/// What `file_path` calls a folder of stems.
const STEMS_FOLDER: &str = "a folder of stems";

/// Why a MIDI file is not read when the others have used up the limit.
const MIDI_TOGETHER: &str = "the folder's MIDI files are too large to open together";

/// A problem: the WAV `file` can't be read.
fn audio_not_read(file: &str, why: &str) -> String {
    format!("The audio file {file} could not be read: {why}.")
}

/// A problem: the WAV `file` has no frames.
fn no_audio(file: &str) -> String {
    format!("{file} holds no audio.")
}

/// A problem: the WAV `file` is neither mono nor stereo.
fn too_many_channels(file: &str, channels: u16) -> String {
    format!("{file} has {channels} channels. A stem must be mono or stereo.")
}

/// A problem, where sample rates can't be converted.
fn other_rate(file: &str, from: u32, to: u32) -> String {
    format!(
        "{file} is at {} and the project will be at {}. \
         VizDAW can't convert sample rates on this system yet.",
        khz(from),
        khz(to)
    )
}

/// A warning, where they can.
fn will_convert(file: &str, from: u32, to: u32) -> String {
    format!(
        "{file} is at {} and will be converted to {}.",
        khz(from),
        khz(to)
    )
}

/// A warning: the shortest and the longest audio file, in seconds.
fn lengths_differ(short: u64, long: u64) -> String {
    let at = |s: u64| format!("{}:{:02}", s / 60, s % 60);
    if short == long {
        let at = at(short);
        return format!("The audio files differ in length by less than a second, at {at}.");
    }
    let (short, long) = (at(short), at(long));
    format!("The audio files differ in length, from {short} to {long}.")
}

/// A warning: `track`'s MIDI has another tempo map than the project's.
fn other_map(track: &str) -> String {
    format!("{track}: its MIDI has another tempo map, so its notes may not line up.")
}

/// A warning: `track`'s MIDI gives the meter, and changes it after a pickup.
fn later_meters_gone(track: &str) -> String {
    format!(
        "{track}: its MIDI starts with a short bar, \
         so its later time and key signatures are left out."
    )
}

/// A rate, as "44.1 kHz".
fn khz(rate: u32) -> String {
    format!("{} kHz", f64::from(rate) / 1000.0)
}

/// The MIDI file at `path` could not be read. The reader's own sentence may
/// begin with the file's name, and may lack its full stop.
fn midi_not_read(path: &Path, why: &str) -> String {
    let name = display_name(path);
    let why = match why.strip_prefix(&name) {
        Some(rest) => format!("it{rest}"),
        None => why.to_string(),
    };
    let stop = if why.ends_with('.') { "" } else { "." };
    midi_file_not_read(&name, &format!("{why}{stop}"))
}

// ---- the read ----

/// How far apart the audio files' lengths may be before the sheet warns, in
/// milliseconds.
const LENGTH_SLACK_MS: u64 = 100;

/// The most events read of a folder's MIDI files together: far more than an
/// export has, and about half a gigabyte held.
const MAX_STEMS_EVENTS: usize = 1_000_000;

/// A folder of stems, read: what the sheet shows and the import needs.
pub(crate) struct ReadStems {
    /// The tracks and their files.
    pub folder: StemsFolder,
    /// The MIDI that could be read, by the index of its group.
    pub midi: BTreeMap<usize, MidiImport>,
    /// What each WAV that could be read holds, likewise. Both platforms'
    /// readers cut the frames a header claims to those the file has.
    pub probes: BTreeMap<usize, SourceInfo>,
    /// Groups that can't be imported because a file could not be read, and
    /// why.
    pub unread: BTreeMap<usize, String>,
    /// The group whose tempo map the project follows; `None`: no MIDI file
    /// gives a tempo.
    pub map: Option<usize>,
    /// The guess at the first downbeat, in beats of `meter`'s first meter;
    /// always a beat of the song, and 0 without a tempo.
    pub downbeat: u32,
    /// The meter map, from the start of the audio. A pickup is not in it: the
    /// meter after it starts at tick 0.
    pub meter: MeterMap,
    /// The end of the last MIDI event, or of the longest audio when that is
    /// later. Without a tempo, of the MIDI alone.
    pub end: Tick,
    /// The rate of the project to make.
    pub rate: u32,
    /// What the sheet warns of.
    pub warnings: Vec<String>,
}

impl ReadStems {
    /// The tempo map the project follows.
    pub(crate) fn tempo(&self) -> Option<&TempoMap> {
        Some(&self.midi.get(&self.map?)?.tempo)
    }

    /// The ticks of a beat.
    pub(crate) fn beat_ticks(&self) -> i64 {
        first_meter(&self.meter).beat_ticks()
    }

    /// The tracks, with what can't be imported; `resamples`: whether the
    /// importer converts sample rates.
    pub(crate) fn tracks(&self, resamples: bool) -> Vec<StemTrackRow> {
        let row = |(i, g): (usize, &StemGroup)| StemTrackRow {
            name: g.name.clone(),
            audio: g.audio.is_some(),
            midi: self.midi.contains_key(&i),
            problem: self.unread.get(&i).cloned().or_else(|| {
                let info = self.probes.get(&i)?;
                problem(&audio_name(g), info, self.rate, resamples)
            }),
        };
        self.folder.groups.iter().enumerate().map(row).collect()
    }
}

/// The folder's path text, checked as `file_path` checks it; it must be a
/// folder now.
pub(crate) fn folder_path(text: &str) -> Result<PathBuf, VizError> {
    let path = file_path(text, STEMS_FOLDER)?;
    if !path.is_dir() {
        return Err(VizError::Model {
            message: not_a_folder(&display_name(&path)),
        });
    }
    Ok(path)
}

/// Reads the folder at `text` for the sheet.
pub(crate) fn info(text: &str) -> Result<StemsInfoRow, VizError> {
    let path = folder_path(text)?;
    let stems = read_stems(&path, &AtomicBool::new(false)).map_err(io_error)?;
    let tracks = stems.tracks(IMPORTER_RESAMPLES);
    let (mut range, mut beat_seconds) = (None, Vec::new());
    if let Some(tempo) = stems.tempo() {
        let beat = stems.beat_ticks();
        let grid = smooth(tempo, beat, stems.end, 0);
        range = Some((grid.low, grid.high));
        beat_seconds = beat_times(tempo, beat, stems.end);
    }
    Ok(StemsInfoRow {
        song: stems.folder.song,
        sample_rate: stems.rate,
        tracks,
        tempo_low: range.map(|(low, _)| low),
        tempo_high: range.map(|(_, high)| high),
        downbeat: stems.downbeat,
        beat_seconds,
        warnings: stems.warnings,
    })
}

/// Reads the folder of stems at `path`: the names, all of the MIDI and the
/// WAVs' headers. `Cancelled` once `cancel` is set (looked at before each WAV
/// and in each MIDI file).
pub(crate) fn read_stems(path: &Path, cancel: &AtomicBool) -> Result<ReadStems, IoError> {
    read_with(path, importer().as_ref(), IMPORTER_RESAMPLES, cancel)
}

fn read_with(
    path: &Path,
    importer: &dyn MediaImporter,
    resamples: bool,
    cancel: &AtomicBool,
) -> Result<ReadStems, IoError> {
    let folder = read(path, cancel)?;
    let groups = &folder.groups;
    let mut unread = BTreeMap::new();

    let mut probes = BTreeMap::new();
    for (i, g) in groups.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(IoError::Cancelled);
        }
        let Some(wav) = &g.audio else { continue };
        match importer.probe(wav) {
            Ok(info) => {
                probes.insert(i, info);
            }
            Err(e) => {
                let why = wav_words(wav, e);
                unread.insert(i, audio_not_read(&audio_name(g), &why));
            }
        }
    }
    // Audio that no setting makes importable has no say in the rate.
    let rates = probes
        .values()
        .filter(|p| p.frames > 0 && p.channels <= 2)
        .map(rate_of);
    let rate = majority_rate(rates);
    let mut warnings = Vec::new();
    // The length in frames at `rate` of each WAV that can be imported.
    let mut lengths = Vec::new();
    for (i, g) in groups.iter().enumerate() {
        let Some(info) = probes.get(&i) else { continue };
        let name = audio_name(g);
        if problem(&name, info, rate, resamples).is_some() {
            continue;
        }
        let from = rate_of(info);
        if from != rate {
            warnings.push(will_convert(&name, from, rate));
        }
        lengths.push(frames_at(info.frames, from, rate));
    }
    let longest = lengths.iter().copied().max().unwrap_or(0);
    let shortest = lengths.iter().copied().min().unwrap_or(0);
    if (longest - shortest).saturating_mul(1000) > u64::from(rate) * LENGTH_SLACK_MS {
        let secs = |frames: u64| frames / u64::from(rate.max(1));
        warnings.push(lengths_differ(secs(shortest), secs(longest)));
    }

    let Midi { files: midi, bad } =
        read_midi(groups, MAX_MIDI_FILE_BYTES, MAX_STEMS_EVENTS, cancel)?;
    let name_of = |i: usize| groups.get(i).map(|g| g.name.as_str()).unwrap_or_default();
    let map = chosen_map(groups, &midi).map(|(map, others)| {
        warnings.extend(others.into_iter().map(|i| other_map(name_of(i))));
        map
    });
    for (i, why) in bad {
        // Without audio nothing is left of the track.
        if groups.get(i).is_some_and(|g| g.audio.is_some()) {
            warnings.push(why);
        } else {
            unread.insert(i, why);
        }
    }

    // Without a tempo, the first file that states another meter gives it.
    let states_one = |m: &MidiImport| m.meter.entries().iter().any(|e| e.meter != FOUR_FOUR);
    let metered = map.or_else(|| Some(*midi.iter().find(|(_, m)| states_one(m))?.0));
    let (mut meter, mut pickup) = (MeterMap::default(), Tick::ZERO);
    if let Some((i, m)) = metered.and_then(|i| Some((i, midi.get(&i)?))) {
        let gone;
        (meter, gone) = after_pickup(m);
        pickup = m.start_offset;
        if gone {
            warnings.push(later_meters_gone(name_of(i)));
        }
    }

    let mut end = midi.values().map(last_tick).max().unwrap_or(Tick::ZERO);
    let mut downbeat = 0;
    if let Some(tempo) = map.and_then(|i| midi.get(&i)).map(|m| &m.tempo) {
        let seconds = longest as f64 / f64::from(rate.max(1));
        let audio = tempo.seconds_to_tick(seconds);
        end = end.max(audio.min(Tick(MAX_TICKS)));
        let first = first_meter(&meter);
        downbeat = if pickup > Tick::ZERO {
            (pickup.0 as f64 / first.beat_ticks().max(1) as f64).round() as u32
        } else {
            guess(
                &onsets(groups, &midi, &[Role::Drums, Role::Percussion], first),
                &onsets(groups, &midi, &[Role::Bass], first),
                u32::from(first.num),
            )
        };
        let beats = beat_times(tempo, first.beat_ticks(), end).len();
        downbeat = within_song(downbeat, u32::from(first.num), beats);
    }
    Ok(ReadStems {
        folder,
        midi,
        probes,
        unread,
        map,
        downbeat,
        meter,
        end,
        rate,
        warnings,
    })
}

// ---- audio ----

/// The name of `g`'s WAV.
fn audio_name(g: &StemGroup) -> String {
    g.audio.as_deref().map(display_name).unwrap_or_default()
}

/// Why the WAV `file` can't be imported into a project at `rate`.
fn problem(file: &str, info: &SourceInfo, rate: u32, resamples: bool) -> Option<String> {
    let from = rate_of(info);
    if info.frames == 0 {
        Some(no_audio(file))
    } else if info.channels > 2 {
        Some(too_many_channels(file, info.channels))
    } else if from != rate && !resamples {
        Some(other_rate(file, from, rate))
    } else {
        None
    }
}

/// The rate in whole Hz (the cast saturates).
fn rate_of(info: &SourceInfo) -> u32 {
    info.sample_rate.round() as u32
}

/// `frames` at the rate `from` as frames at `to`, to the nearest.
fn frames_at(frames: u64, from: u32, to: u32) -> u64 {
    let from = u128::from(from.max(1));
    let n = (u128::from(frames) * u128::from(to) + from / 2) / from;
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// Why the WAV at `path` can't be read, in plain words without its path. The
/// system's importer gives an error number, so VizDAW's own reader is asked;
/// `e` is what there is to say when that one can read the file.
fn wav_words(path: &Path, e: MediaError) -> String {
    let why = match WavReader::open(path).err().unwrap_or(e) {
        MediaError::Io(s) | MediaError::Unsupported(s) => s,
        other => other.to_string(),
    };
    let why = why
        .strip_prefix(&format!("{}: ", path.display()))
        .unwrap_or(&why);
    why.trim_end_matches('.').to_string()
}

// ---- MIDI ----

/// A folder's MIDI files.
struct Midi {
    /// Those that could be read, by the index of their group.
    files: BTreeMap<usize, MidiImport>,
    /// The others, and why, as sentences.
    bad: Vec<(usize, String)>,
}

/// Reads the MIDI files of `groups`: at most `bytes` bytes and `events`
/// events of them all together, since all are held at once.
fn read_midi(
    groups: &[StemGroup],
    bytes: u64,
    events: usize,
    cancel: &AtomicBool,
) -> Result<Midi, IoError> {
    let opts = ImportOptions {
        split_channels: Some(false),
        mpe: false,
    };
    let (mut bytes_left, mut events_left) = (bytes, events);
    let mut out = Midi {
        files: BTreeMap::new(),
        bad: Vec::new(),
    };
    for (i, g) in groups.iter().enumerate() {
        let Some(path) = &g.midi else { continue };
        let over = std::fs::metadata(path).is_ok_and(|m| m.len() > bytes_left);
        let parsed = if over && bytes_left < bytes || events_left == 0 {
            Err(IoError::Refused(MIDI_TOGETHER.into()))
        } else {
            read_regular(path, bytes_left).and_then(|file| {
                // A file that turns out to be damaged took time to read too.
                bytes_left = bytes_left.saturating_sub(file.len() as u64);
                let limits = Limits {
                    max_events: events_left,
                    ..Limits::default()
                };
                parse(&file, &opts, &limits, cancel)
            })
        };
        match parsed {
            Ok(m) => {
                events_left = events_left.saturating_sub(held(&m));
                out.files.insert(i, m);
            }
            Err(IoError::Cancelled) => return Err(IoError::Cancelled),
            Err(e) => out.bad.push((i, midi_not_read(path, &e.to_string()))),
        }
    }
    Ok(out)
}

/// How many things `m` holds of those a file can have any number of.
fn held(m: &MidiImport) -> usize {
    let events: usize = m.tracks.iter().map(|t| t.events.len()).sum();
    events + m.markers.len() + m.tempo.points().len() + m.meter.entries().len()
}

/// The end of the last event of `m`.
fn last_tick(m: &MidiImport) -> Tick {
    let end = |(tick, body): (Tick, &EventBody)| match body {
        EventBody::Note { duration, .. } => Tick(tick.0.saturating_add(duration.0)),
        _ => tick,
    };
    let events = m.tracks.iter().flat_map(|t| &t.events);
    events
        .map(|e| end((e.tick, &e.body)))
        .max()
        .unwrap_or(Tick::ZERO)
}

/// The group whose tempo map the project follows, and the groups whose MIDI
/// has another or none.
fn chosen_map(
    groups: &[StemGroup],
    midi: &BTreeMap<usize, MidiImport>,
) -> Option<(usize, Vec<usize>)> {
    let with_role = midi
        .iter()
        .filter_map(|(i, m)| Some((*i, groups.get(*i)?.role, m)));
    let (at, maps): (Vec<usize>, Vec<MapOf>) = with_role
        .map(|(i, role, m)| {
            let tempo = m.has_tempo.then_some(&m.tempo);
            (i, MapOf { role, tempo })
        })
        .unzip();
    let (used, others) = choose(&maps)?;
    let group = |k: usize| at.get(k).copied();
    Some((group(used)?, others.into_iter().filter_map(group).collect()))
}

const FOUR_FOUR: Meter = Meter { num: 4, den: 4 };

fn first_meter(map: &MeterMap) -> Meter {
    map.entries().front().map_or(FOUR_FOUR, |e| e.meter)
}

/// The meter map of `m` with the meter at its pickup's end from tick 0. The
/// changes after a pickup are not on that map's bar lines, so they go; the
/// flag says whether there were any.
fn after_pickup(m: &MidiImport) -> (MeterMap, bool) {
    if m.start_offset <= Tick::ZERO {
        return (m.meter.clone(), false);
    }
    let first = MeterEntry {
        tick: Tick::ZERO,
        ..m.meter.entry_at(m.start_offset)
    };
    let gone = m.meter.entries().iter().any(|e| e.tick > m.start_offset);
    (MeterMap::new(vec![first]).unwrap_or_default(), gone)
}

/// The most notes the downbeat is guessed from, of the drums and of the bass;
/// more than any song has.
const MAX_ONSETS: usize = 1_000_000;

/// The notes of the groups of these roles, in beats of `meter`.
fn onsets(
    groups: &[StemGroup],
    midi: &BTreeMap<usize, MidiImport>,
    roles: &[Role],
    meter: Meter,
) -> Vec<Onset> {
    let beat = meter.beat_ticks().max(1) as f64;
    let ours = |i: usize| groups.get(i).is_some_and(|g| roles.contains(&g.role));
    midi.iter()
        .filter(|(i, _)| ours(**i))
        .flat_map(|(_, m)| &m.tracks)
        .flat_map(|t| &t.events)
        .filter_map(|e| match &e.body {
            EventBody::Note {
                pitch, duration, ..
            } => Some(Onset {
                beat: e.tick.0 as f64 / beat,
                pitch: *pitch,
                beats: duration.0 as f64 / beat,
            }),
            _ => None,
        })
        .take(MAX_ONSETS)
        .collect()
}

/// `downbeat` if it is one of the song's `beats` beats, else the last one in
/// the same place in its bar, else the last there is.
fn within_song(downbeat: u32, bar: u32, beats: usize) -> u32 {
    let last = u32::try_from(beats.saturating_sub(1)).unwrap_or(u32::MAX);
    let over = downbeat.saturating_sub(last);
    let back = over.div_ceil(bar.max(1)).saturating_mul(bar.max(1));
    downbeat.checked_sub(back).unwrap_or(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_engine::midi1::Midi1Msg;
    use core_io::smf::{Division, SmfEvent, SmfFile, SmfTrack, write};

    /// Tells of every file that its frames, channels and rate are the numbers
    /// in its name ("1 Bass_480_2_44100.wav"), and sets `cancel` when asked
    /// of one with no numbers.
    struct Named<'a>(&'a AtomicBool);

    impl MediaImporter for Named<'_> {
        fn probe(&self, path: &Path) -> Result<SourceInfo, MediaError> {
            let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
            let n: Vec<u64> = stem.split('_').filter_map(|s| s.parse().ok()).collect();
            let [frames, channels, rate] = n[..] else {
                self.0.store(true, Ordering::Relaxed);
                return Err(MediaError::Io("no numbers".into()));
            };
            Ok(SourceInfo {
                format_name: "WAVE".into(),
                sample_rate: rate as f64,
                bits: 0,
                channels: u16::try_from(channels).unwrap(),
                frames,
            })
        }

        fn decode(
            &self,
            _: &Path,
            _: u32,
            _: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>,
            _: &AtomicBool,
        ) -> Result<u64, MediaError> {
            Err(MediaError::Io("the read decodes nothing".into()))
        }
    }

    /// A folder of empty files.
    fn folder(names: &[&str]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for n in names {
            std::fs::write(d.path().join(n), b"").unwrap();
        }
        d
    }

    fn read_named(names: &[&str], resamples: bool) -> Result<ReadStems, IoError> {
        let d = folder(names);
        let cancel = AtomicBool::new(false);
        read_with(d.path(), &Named(&cancel), resamples, &cancel)
    }

    fn problems(r: &ReadStems, resamples: bool) -> Vec<Option<String>> {
        let rows = r.tracks(resamples).into_iter();
        rows.map(|t| t.problem).collect()
    }

    /// Both platforms' rules, on either.
    #[test]
    fn another_rate_is_converted_or_refused() {
        // Two at 48 kHz, 10 s each, and 12 s at 22.05 kHz.
        let names = [
            "1 Drums_480000_2_48000.wav",
            "2 Bass_480000_1_48000.wav",
            "3 Keys_264600_2_22050.wav",
        ];
        let r = read_named(&names, true).ok().unwrap();
        assert_eq!(r.rate, 48_000);
        assert_eq!(
            r.warnings,
            [
                "3 Keys_264600_2_22050.wav is at 22.05 kHz and will be converted to 48 kHz.",
                "The audio files differ in length, from 0:10 to 0:12.",
            ]
        );
        assert_eq!(problems(&r, true), [None, None, None]);

        // What can't be imported has no say in the length.
        let r = read_named(&names, false).ok().unwrap();
        assert_eq!(r.rate, 48_000);
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        let keys = "3 Keys_264600_2_22050.wav is at 22.05 kHz and the project will be at 48 kHz. \
                    VizDAW can't convert sample rates on this system yet.";
        assert_eq!(problems(&r, false), [None, None, Some(keys.to_string())]);
    }

    #[test]
    fn numbers_past_any_song_do_no_harm() {
        let most = u64::MAX;
        let huge = format!("1 Drums_{most}_2_48000.wav");
        let slow = format!("2 Bass_{most}_2_1.wav");
        let fast = format!("3 Keys_1_2_{most}.wav");
        let still = "4 Pad_9_2_0.wav";
        let r = read_named(&[&huge, &slow, &fast, still], true)
            .ok()
            .unwrap();
        assert_eq!(r.rate, 48_000);
        assert_eq!(r.warnings.len(), 4, "{:?}", r.warnings);
        assert_eq!(frames_at(u64::MAX, 0, u32::MAX), u64::MAX);
    }

    #[test]
    fn a_cancel_stops_the_read() {
        let d = folder(&["1 Drums_9_2_48000.wav"]);
        let cancel = AtomicBool::new(true);
        let r = read_with(d.path(), &Named(&cancel), true, &cancel);
        assert!(matches!(r, Err(IoError::Cancelled)));
        // Set by the last probe: the MIDI is not read, nor called damaged.
        let d = folder(&["Drums.wav"]);
        std::fs::write(d.path().join("Drums.mid"), controllers(1)).unwrap();
        let cancel = AtomicBool::new(false);
        let r = read_with(d.path(), &Named(&cancel), true, &cancel);
        assert!(matches!(r, Err(IoError::Cancelled)));
    }

    /// `n` controllers, as a MIDI file.
    fn controllers(n: u32) -> Vec<u8> {
        let msg = Midi1Msg::three(0xB0, 7, 100);
        let events = (0..n).map(|t| (u64::from(t), SmfEvent::Channel(msg)));
        write(&SmfFile {
            format: 1,
            division: Division::Ppq(480),
            tracks: vec![SmfTrack {
                events: events.collect(),
            }],
        })
        .unwrap()
    }

    /// The files of a folder are held at once, so they share the limits.
    #[test]
    fn the_midi_files_share_the_limits() {
        let d = tempfile::tempdir().unwrap();
        let file = controllers(10);
        let groups: Vec<StemGroup> = ["a.mid", "b.mid", "c.mid"]
            .iter()
            .map(|n| {
                let path = d.path().join(n);
                std::fs::write(&path, &file).unwrap();
                StemGroup {
                    name: n.to_string(),
                    role: Role::Other,
                    audio: None,
                    midi: Some(path),
                }
            })
            .collect();
        let size = file.len() as u64;
        let read = |bytes: u64, events: usize| {
            let m = read_midi(&groups, bytes, events, &AtomicBool::new(false))
                .ok()
                .unwrap();
            let files: Vec<usize> = m.files.into_keys().collect();
            (files, m.bad)
        };
        assert_eq!(read(3 * size, 1000), (vec![0, 1, 2], vec![]));
        // Two fit in full: the third is refused unread.
        let (files, bad) = read(3 * size - 1, 1000);
        assert_eq!(files, [0, 1]);
        let why = "The MIDI file c.mid could not be read: \
                   the folder's MIDI files are too large to open together.";
        assert_eq!(bad, [(2, why.to_string())]);
        // One alone that is too large says so of itself.
        let (files, bad) = read(size - 1, 1000);
        assert!(files.is_empty());
        let why = "The MIDI file a.mid could not be read: it is too large to open.";
        assert_eq!(bad[0], (0, why.to_string()));
        // Each holds 10 events, a tempo and a meter: 8 are left for the third.
        let (files, bad) = read(3 * size, 32);
        assert_eq!(files, [0, 1]);
        assert!(bad[0].1.contains("c.mid"), "{bad:?}");
        assert!(bad[0].1.contains("more than 8 events"), "{bad:?}");
        let (files, bad) = read(3 * size, 24);
        assert_eq!(files, [0, 1]);
        assert!(bad[0].1.contains("too large to open together"), "{bad:?}");
    }

    /// A typed tempo still gets the meter the MIDI states.
    #[test]
    fn without_a_tempo_the_first_stated_meter_is_kept() {
        let d = folder(&["1 Drums.mid"]);
        std::fs::write(d.path().join("1 Drums.mid"), controllers(1)).unwrap();
        let three = SmfEvent::Meta {
            kind: 0x58,
            data: vec![3, 2, 24, 8],
        };
        let last = SmfEvent::Channel(Midi1Msg::three(0xB0, 7, 100));
        let bass = SmfFile {
            format: 1,
            division: Division::Ppq(480),
            tracks: vec![SmfTrack {
                events: vec![(0, three), (960, last)],
            }],
        };
        std::fs::write(d.path().join("2 Bass.mid"), write(&bass).unwrap()).unwrap();
        let r = read_stems(d.path(), &AtomicBool::new(false)).ok().unwrap();
        assert_eq!((r.map, r.downbeat), (None, 0));
        assert_eq!(first_meter(&r.meter), Meter { num: 3, den: 4 });
        assert_eq!(r.end, Tick(2 * core_model::time::PPQ));
    }

    #[test]
    fn a_downbeat_past_the_end_is_the_same_beat_of_an_earlier_bar() {
        assert_eq!(within_song(17, 4, 65), 17);
        assert_eq!(within_song(64, 4, 65), 64);
        assert_eq!(within_song(65, 4, 65), 61);
        assert_eq!(within_song(u32::MAX, 4, 65), 63);
        assert_eq!(within_song(2, 4, 2), 1);
        assert_eq!(within_song(u32::MAX, 0, 0), 0);
    }
}
