//! Import Stems Folder, from the app: reading the folder for the import
//! sheet, and the import job. The job reads the folder again with the same
//! code, so it imports what the sheet showed, or fails. It converts the audio
//! with the DAWproject import's converter; the session then makes the whole
//! project in one step, or nothing.
//!
//! The folder is only read, and no file is trusted: the MIDI files of a folder
//! share one limit, and the audio's headers are all that is read of it.

use std::collections::{BTreeMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use core_io::IoError;
use core_io::dawproject::import::{MediaSource, SlotStates, cover_last_event};
use core_io::dawproject::package::{AudioPackage, AudioRef, AudioSource, majority_rate};
use core_io::limits::{Limits, MAX_DETAILS, MAX_MIDI_FILE_BYTES};
use core_io::midi_in::{ImportOptions, MidiImport, PAST_END, parse};
use core_io::read::read_regular;
use core_io::report::{ItemKind, Report};
use core_io::stems::{
    MapOf, Onset, Role, StemGroup, StemsFolder, beat_times, choose, guess, read, shift_for,
    shift_meter, smooth,
};
use core_media::MediaError;
use core_media::export::display_name;
use core_media::import::{Imported, MediaImporter, SourceInfo};
use core_media::wav::WavReader;
use core_model::command::lane::LaneCmd;
use core_model::command::{AudioCmd, Command, EventCmd, MediaCmd, SequenceCmd};
use core_model::document::{Document, MediaOrigin};
use core_model::event::{EventBody, EventSpec, Fade};
use core_model::history::History;
use core_model::ids::{AnyId, LaneId, SeqId};
use core_model::lane::valid_name;
use core_model::meter::{Meter, MeterEntry, MeterMap};
use core_model::rules::MAX_TICKS;
use core_model::tempo::{Bpm, TempoMap};
use core_model::time::Tick;

use crate::VizError;
use crate::aaf::{midi_file_not_read, not_a_folder};
use crate::dawproject::{ImportFiles, ImportJob, Stop, read_and_convert};
use crate::events::bad;
use crate::for_daw::CANCELLED;
use crate::guard::panic_message;
use crate::interchange::{file_path, io_error};
use crate::jobs::Work;
use crate::media::{IMPORTER_RESAMPLES, importer};
use crate::tracks::{created_lane, new_output_path, step};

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

/// Import a folder of stems into this new, empty project.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct StemsImportRequestRow {
    /// The folder (absolute).
    pub path: String,
    /// The beat to put on a bar line, as an index into
    /// [`StemsInfoRow::beat_seconds`]; `None`: the guess. Only taken when the
    /// MIDI gives a tempo.
    #[uniffi(default = None)]
    pub downbeat: Option<u32>,
    /// The tempo in BPM, 5 to 999; needed, and only taken, when the MIDI
    /// gives none.
    #[uniffi(default = None)]
    pub tempo: Option<f64>,
    /// The tracks to leave out, by name, ignoring case.
    #[uniffi(default = [])]
    pub leave_out: Vec<String>,
    /// The tracks as `stems_info` gave them: the import fails when the folder
    /// has others now. `None`: whatever is there is imported.
    #[uniffi(default = None)]
    pub expected: Option<Vec<StemTrackRow>>,
}

// ---- wording ----

/// The undo label of the import's one transaction.
pub(crate) const LABEL: &str = "Import Stems";

/// The refusal of a request with no tempo, or a bad one, when the MIDI has
/// none.
pub const TEMPO_NEEDED: &str = "The MIDI gives no tempo. Type one from 5 to 999 BPM.";
/// The refusal of a tempo when the MIDI has one.
pub const TEMPO_GIVEN: &str = "The MIDI gives the tempo.";
/// The refusal of a downbeat past the song's last beat, or with no beats to
/// choose from.
pub const DOWNBEAT_RANGE: &str = "The downbeat is not a beat of this song.";
/// The refusal of an import into a project that has tracks.
pub const NOT_NEW_STEMS: &str = "A folder of stems opens as a new project.";
/// The refusal of a request that leaves every track out.
pub const NO_TRACKS: &str = "Choose at least one track to import.";

/// What `file_path` calls a folder of stems.
pub(crate) const STEMS_FOLDER: &str = "a folder of stems";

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

/// A warning: `track`'s MIDI states another meter than the project's.
fn other_meter(track: &str) -> String {
    format!("{track}: its MIDI has another time signature, which is not used.")
}

/// A warning: `track`'s MIDI gives the meter, and changes it after a pickup.
fn later_meters_gone(track: &str) -> String {
    format!(
        "{track}: its MIDI starts with a short bar, \
         so its later time and key signatures are left out."
    )
}

/// The import's failure when the sheet saw other files of `track`.
fn files_changed(track: &str) -> String {
    format!("The files of {track} have changed since the folder was read. Choose the folder again.")
}

/// The refusal of a track to leave out that is not there.
fn no_such_track(name: &str) -> String {
    format!("There is no track named {name} in this folder.")
}

/// Changed: the whole song starts `beats` beats later.
fn moved_later(beats: u32) -> String {
    let s = if beats == 1 { "" } else { "s" };
    format!("Moved later by {beats} beat{s} so the first downbeat is on a bar line")
}

/// Left out: what `StemsFolder::skipped` names.
const NOT_READ: &str = "Files and folders not read";
/// Left out: tracks, by name.
const NOT_CHOSEN: &str = "Tracks not chosen";
/// Left out: a MIDI file's markers, by its track's name.
const MARKERS: &str = "Markers in the MIDI";
/// Left out: meter changes, by where the MIDI has them.
const OFF_THE_BAR: &str = "Time and key signature changes that are no longer on a bar line";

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
    /// always a beat of the song, and 0 without a tempo or when `meter`
    /// changes to another meter.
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
    read_with(path, importer().as_ref(), IMPORTER_RESAMPLES, None, cancel)
}

/// [`read_stems`] with this importer; `rate`: the project's, when there is
/// one already.
fn read_with(
    path: &Path,
    importer: &dyn MediaImporter,
    resamples: bool,
    rate: Option<u32>,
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
    let rate = rate.unwrap_or_else(|| majority_rate(rates));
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
    let chosen = chosen_map(groups, &midi);
    let map = chosen.as_ref().map(|(map, _)| *map);
    let other_maps = chosen.map(|(_, others)| others).unwrap_or_default();
    warnings.extend(other_maps.iter().map(|i| other_map(name_of(*i))));
    for (i, why) in bad {
        // Without audio nothing is left of the track.
        if groups.get(i).is_some_and(|g| g.audio.is_some()) {
            warnings.push(why);
        } else {
            unread.insert(i, why);
        }
    }

    let (metered, other_meters) = chosen_meter(&midi, map, &other_maps);
    warnings.extend(other_meters.into_iter().map(|i| other_meter(name_of(i))));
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
        } else if meters(&meter).len() > 1 {
            // A change of meter says where the bars are. The guess, which
            // counts in the first meter only, could move it off them.
            0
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

/// The group whose MIDI gives the project's meter, and the groups whose MIDI
/// states another. The file whose tempo map is used (`map`) wins; if it states
/// none, the first that states another than 4/4 does. Files with another tempo
/// map (`other_maps`) have no say.
fn chosen_meter(
    midi: &BTreeMap<usize, MidiImport>,
    map: Option<usize>,
    other_maps: &[usize],
) -> (Option<usize>, Vec<usize>) {
    let states: BTreeMap<usize, Vec<(Tick, Meter)>> = midi
        .iter()
        .filter(|(i, m)| m.has_meter && !other_maps.contains(i))
        .map(|(i, m)| (*i, meters(&m.meter)))
        .collect();
    let used = map.filter(|i| states.contains_key(i)).or_else(|| {
        let odd = |m: &[(Tick, Meter)]| m.iter().any(|(_, meter)| *meter != FOUR_FOUR);
        Some(*states.iter().find(|(_, m)| odd(m))?.0)
    });
    let Some(ours) = used.and_then(|i| states.get(&i)) else {
        // None states one, or all that do state 4/4.
        return (map, Vec::new());
    };
    let others = states.iter().filter(|(_, m)| *m != ours);
    (used, others.map(|(i, _)| *i).collect())
}

/// The meters of `map`, without its key signatures.
fn meters(map: &MeterMap) -> Vec<(Tick, Meter)> {
    let mut all: Vec<_> = map.entries().iter().map(|e| (e.tick, e.meter)).collect();
    all.dedup_by_key(|(_, meter)| *meter);
    all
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

// ---- the import ----

/// What a stems import makes, worked out by its job and applied by the
/// session.
pub struct StemsImported {
    /// The song's name; may be empty.
    song: String,
    /// The project's maps, with the song at its place.
    tempo: TempoMap,
    meter: MeterMap,
    /// Where the audio starts.
    start: Tick,
    /// The tracks, in order.
    tracks: Vec<StemTrack>,
    /// What is in the project, changed and left out.
    report: Report,
}

/// One stem of an import: an audio track, a MIDI track below it, or one of
/// the two.
struct StemTrack {
    name: String,
    /// It is the whole song, so its audio would double the others'.
    full_mix: bool,
    audio: Option<Imported>,
    /// The events at their places; a file with none still has its track.
    midi: Option<Vec<EventSpec>>,
}

impl std::fmt::Debug for StemsImported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StemsImported").finish_non_exhaustive()
    }
}

/// The sequence an import goes into; refused when the project has a track.
pub(crate) fn empty_sequence(doc: &Document) -> Result<SeqId, VizError> {
    let model = |message: &str| VizError::Model {
        message: message.into(),
    };
    if doc.sequences().values().any(|s| !s.lanes.is_empty()) {
        return Err(model(NOT_NEW_STEMS));
    }
    let first = doc.sequences().keys().next().copied();
    first.ok_or_else(|| model("the project has no sequence"))
}

/// Which of `rows`, the tracks in the folder now, `req` imports. Refused: a
/// folder that is not as the sheet saw it, and a track with a problem.
fn chosen(req: &StemsImportRequestRow, rows: &[StemTrackRow]) -> Result<Vec<bool>, String> {
    if let Some(seen) = &req.expected {
        // The tracks left out count too: one may give the tempo map, or share
        // its name with another.
        let same = |a: &StemTrackRow, b: &StemTrackRow| {
            (&a.name, a.audio, a.midi) == (&b.name, b.audio, b.midi)
        };
        let only_in = |these: &[StemTrackRow], those: &[StemTrackRow]| {
            let only = these.iter().find(|a| !those.iter().any(|b| same(a, b)));
            only.map(|a| a.name.clone())
        };
        if let Some(track) = only_in(seen, rows).or_else(|| only_in(rows, seen)) {
            return Err(files_changed(&track));
        }
    }
    let names: HashSet<String> = rows.iter().map(|t| t.name.to_lowercase()).collect();
    let mut out = HashSet::new();
    for name in &req.leave_out {
        let key = name.to_lowercase();
        if !names.contains(&key) {
            return Err(no_such_track(name));
        }
        out.insert(key);
    }
    let wanted = |t: &StemTrackRow| !out.contains(&t.name.to_lowercase());
    if let Some(why) = rows
        .iter()
        .filter(|t| wanted(t))
        .find_map(|t| t.problem.as_ref())
    {
        return Err(why.clone());
    }
    let chosen: Vec<bool> = rows.iter().map(wanted).collect();
    if chosen.contains(&true) {
        Ok(chosen)
    } else {
        Err(NO_TRACKS.into())
    }
}

/// The project's maps and where the song starts on them.
struct Placed {
    tempo: TempoMap,
    meter: MeterMap,
    start: Tick,
}

/// Where the song goes, as `req` says; `report` gets what moved and the meter
/// changes that had to go. With a typed tempo it starts at bar 1.
fn placed(
    stems: &ReadStems,
    req: &StemsImportRequestRow,
    report: &mut Report,
) -> Result<Placed, String> {
    let Some(raw) = stems.tempo() else {
        let typed = req.tempo.filter(|t| (5.0..=999.0).contains(t));
        // The cast is of a number in range.
        let bpm = typed.map(|t| Bpm((t * 1000.0).round() as u32));
        let tempo = bpm.and_then(|b| TempoMap::constant(b).ok());
        let tempo = tempo.ok_or(TEMPO_NEEDED)?;
        if req.downbeat.is_some() {
            return Err(DOWNBEAT_RANGE.into());
        }
        return Ok(Placed {
            tempo,
            meter: stems.meter.clone(),
            start: Tick::ZERO,
        });
    };
    if req.tempo.is_some() {
        return Err(TEMPO_GIVEN.into());
    }
    let beat = stems.beat_ticks();
    let downbeat = req.downbeat.unwrap_or(stems.downbeat);
    let beats = beat_times(raw, beat, stems.end).len();
    if usize::try_from(downbeat).map_or(true, |d| d >= beats) {
        return Err(DOWNBEAT_RANGE.into());
    }
    let shift = shift_for(downbeat, first_meter(&stems.meter));
    let start = i64::from(shift).saturating_mul(beat);
    if shift > 0 {
        report.add(ItemKind::Changed, &moved_later(shift), None);
    }
    let (meter, _) = shift_meter(&stems.meter, shift);
    let kept: HashSet<i64> = meter.entries().iter().map(|e| e.tick.0).collect();
    let changes = stems.meter.entries().iter().skip(1);
    let gone = changes.filter(|e| !kept.contains(&e.tick.0.saturating_add(start)));
    for (n, e) in gone.enumerate() {
        // Counting the bars takes a while in a long map.
        let detail = (n < MAX_DETAILS).then(|| {
            let bar = stems.meter.tick_to_bbu(e.tick, 1).bar;
            format!("{}/{} at bar {bar}", e.meter.num, e.meter.den)
        });
        report.add(ItemKind::LeftOut, OFF_THE_BAR, detail);
    }
    Ok(Placed {
        tempo: smooth(raw, beat, stems.end, shift).tempo,
        meter,
        start: Tick(start),
    })
}

/// The chosen WAVs, as the converter takes them; it reads them where they
/// are. Their keys are their groups' indexes.
struct StemsAudio {
    audio: Vec<AudioRef>,
    /// The project's rate.
    rate: u32,
}

impl StemsAudio {
    fn new(stems: &ReadStems, chosen: &[bool]) -> StemsAudio {
        let groups = stems.folder.groups.iter().zip(chosen).enumerate();
        let audio = groups
            .filter(|(_, (_, chosen))| **chosen)
            .filter_map(|(key, (g, _))| {
                let (path, info) = (g.audio.as_ref()?, stems.probes.get(&key)?);
                let stem = path.file_stem().unwrap_or_default();
                Some(AudioRef {
                    key,
                    source: AudioSource::External(path.clone()),
                    channels: info.channels,
                    sample_rate: rate_of(info),
                    frames: info.frames,
                    name: stem.to_string_lossy().into_owned(),
                })
            });
        StemsAudio {
            audio: audio.collect(),
            rate: stems.rate,
        }
    }
}

impl AudioPackage for StemsAudio {
    fn audio(&self) -> &[AudioRef] {
        &self.audio
    }

    fn needed_bytes(&self, depth_bytes: u32, _: &AtomicBool) -> Result<u64, IoError> {
        let bytes = |a: &AudioRef| {
            frames_at(a.frames, a.sample_rate, self.rate)
                .saturating_mul(u64::from(a.channels))
                .saturating_mul(u64::from(depth_bytes))
        };
        Ok(self.audio.iter().map(bytes).fold(0, u64::saturating_add))
    }

    fn extract(&self, a: &AudioRef, _: &Path, _: &AtomicBool) -> Result<u64, IoError> {
        Err(IoError::Refused(format!("{} is read where it is", a.name)))
    }
}

/// The one media item `group`'s WAV became. A stems import has no offline
/// media: anything else is why the import fails.
fn one_item(group: &StemGroup, media: MediaSource) -> Result<Imported, String> {
    let file = audio_name(group);
    match media {
        MediaSource::Online(items) => match <[Imported; 1]>::try_from(items) {
            Ok([item]) if item.length_frames > 0 => Ok(item),
            Ok(_) => Err(no_audio(&file)),
            Err(_) => Err(audio_not_read(&file, "it is neither mono nor stereo")),
        },
        MediaSource::Offline { why } => {
            let path = group.audio.as_deref().unwrap_or(Path::new(""));
            Err(audio_not_read(&file, &wav_words(path, MediaError::Io(why))))
        }
    }
}

/// The events of all the tracks of `m`, each `by` later and otherwise as they
/// were read; `report` gets those past the end of the timeline.
fn moved(m: MidiImport, by: Tick, report: &mut Report) -> Vec<EventSpec> {
    let mut out = Vec::new();
    for mut e in m.tracks.into_iter().flat_map(|t| t.events) {
        match e.tick.0.checked_add(by.0).filter(|t| *t <= MAX_TICKS) {
            Some(tick) => {
                e.tick = Tick(tick);
                out.push(e);
            }
            None => report.add(ItemKind::LeftOut, PAST_END, None),
        }
    }
    out
}

/// The import job's body: what to make, or how it stopped. Media it makes
/// goes into `files` as it is made, so the caller can remove it whatever
/// happens. Of `job`, `path` is the folder; stages 5 (read), 7 (the first
/// file converted) and 8 (planned) can cancel it.
fn import_body(
    job: &ImportJob,
    req: &StemsImportRequestRow,
    importer: &dyn MediaImporter,
    resamples: bool,
    files: &mut ImportFiles,
    progress: &AtomicU32,
    cancel: &AtomicBool,
) -> Result<Box<StemsImported>, Stop> {
    let go_on = |stage: u32| {
        if job.cancel_at == Some(stage) {
            cancel.store(true, Ordering::Relaxed);
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(Stop::Cancelled);
        }
        Ok(())
    };
    // 1. The folder, read again, and what is wanted of it.
    if !job.path.is_dir() {
        return Err(Stop::Failed(not_a_folder(&display_name(&job.path))));
    }
    let rate = job.format.sample_rate;
    let mut stems = read_with(&job.path, importer, resamples, Some(rate), cancel)?;
    go_on(5)?;
    progress.store(0.1f32.to_bits(), Ordering::Relaxed);
    let rows = stems.tracks(resamples);
    let chosen = chosen(req, &rows).map_err(Stop::Failed)?;
    let mut report = Report::default();
    for warning in &stems.warnings {
        report.add(ItemKind::Note, warning, None);
    }
    for path in &stems.folder.skipped {
        report.add(ItemKind::LeftOut, NOT_READ, Some(path.clone()));
    }
    for (row, _) in rows.iter().zip(&chosen).filter(|(_, chosen)| !**chosen) {
        report.add(ItemKind::LeftOut, NOT_CHOSEN, Some(row.name.clone()));
    }
    let place = placed(&stems, req, &mut report).map_err(Stop::Failed)?;

    // 2. The free space and the audio (stage 7).
    let audio = StemsAudio::new(&stems, &chosen);
    let mut media = read_and_convert(job, &audio, importer, files, progress, cancel)?;

    // 3. The tracks.
    report.summary.tempo_map = stems.map.is_some();
    let mut tracks = Vec::new();
    let groups = stems.folder.groups.into_iter().zip(chosen).enumerate();
    for (i, (group, _)) in groups.filter(|(_, (_, chosen))| *chosen) {
        let audio = match media.remove(&i) {
            Some(source) => Some(one_item(&group, source).map_err(Stop::Failed)?),
            None => None,
        };
        let midi = stems.midi.remove(&i).map(|mut m| {
            report.merge(std::mem::take(&mut m.report));
            if !m.markers.is_empty() {
                report.add(ItemKind::LeftOut, MARKERS, Some(group.name.clone()));
            }
            moved(m, place.start, &mut report)
        });
        let is_note = |e: &&EventSpec| matches!(e.body, EventBody::Note { .. });
        let sum = &mut report.summary;
        sum.notes += midi.iter().flatten().filter(is_note).count() as u64;
        sum.tracks += u64::from(audio.is_some()) + u64::from(midi.is_some());
        sum.audio_files += u64::from(audio.is_some());
        sum.regions += u64::from(audio.is_some());
        tracks.push(StemTrack {
            name: group.name,
            full_mix: group.role == Role::FullMix,
            audio,
            midi,
        });
    }
    go_on(8)?;
    progress.store(0.95f32.to_bits(), Ordering::Relaxed);
    Ok(Box::new(StemsImported {
        song: stems.folder.song,
        tempo: place.tempo,
        meter: place.meter,
        start: place.start,
        tracks,
        report,
    }))
}

/// The import job: every step inside `catch_unwind`. Whatever it converted
/// is returned with the result, so the session removes it when the import is
/// not applied.
pub(crate) fn import_job(
    job: ImportJob,
    req: StemsImportRequestRow,
) -> impl FnOnce(&AtomicU32, &AtomicBool) -> Work + Send + 'static {
    move |progress, cancel| {
        let mut files = ImportFiles::new();
        if cancel.load(Ordering::Relaxed) {
            return Work::ImportStems {
                files,
                result: Err(CANCELLED.to_owned()),
            };
        }
        let importer = importer();
        let ran = catch_unwind(AssertUnwindSafe(|| {
            import_body(
                &job,
                &req,
                importer.as_ref(),
                IMPORTER_RESAMPLES,
                &mut files,
                progress,
                cancel,
            )
        }));
        progress.store(1f32.to_bits(), Ordering::Relaxed);
        let result = match ran {
            Ok(Ok(imported)) => Ok(imported),
            Ok(Err(Stop::Cancelled)) => Err(CANCELLED.to_owned()),
            Ok(Err(Stop::Failed(why))) => Err(why),
            Err(p) => Err(format!("internal error: {}", panic_message(p.as_ref()))),
        };
        Work::ImportStems { files, result }
    }
}

/// A new last track of `seq`; `muted` is the only mute it sets.
fn add_lane(
    h: &mut History,
    seq: SeqId,
    notes: &mut Vec<String>,
    name: String,
    muted: bool,
) -> Result<LaneId, VizError> {
    let index = None;
    let add = LaneCmd::Add { seq, name, index };
    let lane = created_lane(&step(h, notes, Command::Lane(add))?)?;
    if muted {
        let flags = LaneCmd::SetFlags {
            seq,
            lane,
            mute: Some(true),
            solo: None,
            arm: None,
        };
        step(h, notes, Command::Lane(flags))?;
    }
    Ok(lane)
}

/// The media item `item` and one region of all of it on `lane`, at `tick`.
fn add_region(
    h: &mut History,
    seq: SeqId,
    notes: &mut Vec<String>,
    lane: LaneId,
    item: Imported,
    tick: Tick,
) -> Result<(), VizError> {
    let length = item.length_frames;
    let media = MediaCmd::Add {
        path: item.path,
        sample_rate: item.sample_rate,
        channels: item.channels,
        length_frames: length,
        content_hash: Some(item.content_hash),
        name: Some(item.name),
        origin: Some(MediaOrigin::Imported {
            original_name: item.original_name,
        }),
    };
    let made = step(h, notes, Command::Media(media))?;
    let media = made.created.iter().find_map(|id| match id {
        AnyId::Media(m) => Some(*m),
        _ => None,
    });
    let region = AudioCmd::Insert {
        seq,
        lane,
        tick,
        media: media.ok_or_else(|| bad("no media was added"))?,
        source_offset: 0,
        length,
        gain_db: 0.0,
        fade_in: Fade::default(),
        fade_out: Fade::default(),
    };
    step(h, notes, Command::Audio(region))?;
    Ok(())
}

/// Makes the project in `seq`, inside the caller's open transaction. Each
/// stem's audio gets a track with an output of its own, as a new audio track
/// does, and one region of the whole file; its MIDI gets a track below, muted
/// and with no destination, so it stays silent when it is given an instrument
/// until the user unmutes it.
pub(crate) fn apply(
    h: &mut History,
    stems: StemsImported,
    seq: SeqId,
    report: &mut Report,
) -> Result<SlotStates, VizError> {
    let mut notes = Vec::new();
    report.merge(stems.report);
    // A name of bad characters leaves the sequence's own.
    if let Some(name) = valid_name(&stems.song) {
        let name = name.to_owned();
        let rename = SequenceCmd::Rename { seq, name };
        step(h, &mut notes, Command::Sequence(rename))?;
    }
    let StemsImported { tempo, meter, .. } = stems;
    let tempo = SequenceCmd::SetTempo { seq, tempo };
    step(h, &mut notes, Command::Sequence(tempo))?;
    let meter = SequenceCmd::SetMeter { seq, meter };
    step(h, &mut notes, Command::Sequence(meter))?;
    for t in stems.tracks {
        if let Some(item) = t.audio {
            let lane = add_lane(h, seq, &mut notes, t.name.clone(), t.full_mix)?;
            let output = Some(new_output_path(h, &mut notes, &t.name)?);
            let output = LaneCmd::SetOutput { seq, lane, output };
            step(h, &mut notes, Command::Lane(output))?;
            add_region(h, seq, &mut notes, lane, item, stems.start)?;
        }
        if let Some(events) = t.midi {
            let name = format!("{} MIDI", t.name);
            let lane = add_lane(h, seq, &mut notes, name, true)?;
            if !events.is_empty() {
                let insert = EventCmd::Insert { seq, lane, events };
                step(h, &mut notes, Command::Event(insert))?;
            }
        }
    }
    cover_last_event(h, seq, report)?;
    for note in notes {
        report.add(ItemKind::Note, &note, None);
    }
    Ok(Vec::new())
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
        read_with(d.path(), &Named(&cancel), resamples, None, &cancel)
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
        let r = read_with(d.path(), &Named(&cancel), true, None, &cancel);
        assert!(matches!(r, Err(IoError::Cancelled)));
        // Set by the last probe: the MIDI is not read, nor called damaged.
        let d = folder(&["Drums.wav"]);
        std::fs::write(d.path().join("Drums.mid"), controllers(1)).unwrap();
        let cancel = AtomicBool::new(false);
        let r = read_with(d.path(), &Named(&cancel), true, None, &cancel);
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

    /// What the third file it is asked to decode does.
    #[derive(Clone, Copy, PartialEq)]
    enum Third {
        Decodes,
        Fails,
        HoldsNothing,
        Cancels,
    }

    /// [`Named`], which decodes every file to 480 stereo frames but the third.
    struct Decodes<'a>(Named<'a>, Third, std::sync::atomic::AtomicUsize);

    impl MediaImporter for Decodes<'_> {
        fn probe(&self, path: &Path) -> Result<SourceInfo, MediaError> {
            self.0.probe(path)
        }

        fn decode(
            &self,
            _: &Path,
            _: u32,
            sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>,
            cancel: &AtomicBool,
        ) -> Result<u64, MediaError> {
            if self.2.fetch_add(1, Ordering::Relaxed) == 2 {
                match self.1 {
                    Third::Decodes => {}
                    Third::Fails => return Err(MediaError::Io("error -50".into())),
                    Third::HoldsNothing => return Ok(0),
                    Third::Cancels => cancel.store(true, Ordering::Relaxed),
                }
            }
            sink(&[0.25; 960])?;
            Ok(480)
        }
    }

    /// Imports four WAVs of `frames` frames at 48 kHz into a project at
    /// `rate`. How it ended, the media it says it made and the media there is.
    fn import_four(
        third: Third,
        rate: u32,
        resamples: bool,
    ) -> (Result<Box<StemsImported>, Stop>, usize, usize) {
        let names =
            ["1 Drums", "2 Bass", "3 Keys", "4 Pad"].map(|n| format!("{n}_480_2_48000.wav"));
        let d = folder(&[&names[0], &names[1], &names[2], &names[3]]);
        let root = tempfile::tempdir().unwrap();
        let job = ImportJob {
            path: d.path().to_path_buf(),
            root: root.path().to_path_buf(),
            format: core_model::format::AudioFormat {
                sample_rate: rate,
                depth: core_model::format::BitDepth::Int24,
            },
            reserved: Default::default(),
            installed: Default::default(),
            cancel_at: None,
            free: None,
        };
        let req = StemsImportRequestRow {
            path: String::new(),
            downbeat: None,
            tempo: Some(120.0),
            leave_out: Vec::new(),
            expected: None,
        };
        let cancel = AtomicBool::new(false);
        let importer = Decodes(Named(&cancel), third, Default::default());
        let mut files = ImportFiles::new();
        let progress = AtomicU32::new(0);
        let r = import_body(
            &job, &req, &importer, resamples, &mut files, &progress, &cancel,
        );
        let cafs = std::fs::read_dir(root.path().join("Media"))
            .into_iter()
            .flatten()
            .filter(|e| e.as_ref().unwrap().path().extension().is_some())
            .count();
        (r, files.len(), cafs)
    }

    /// No media goes offline: one file that can't be converted fails the
    /// import, which says what it made so that it can be removed.
    #[test]
    fn a_failure_at_the_third_file_fails_the_import() {
        let (r, files, cafs) = import_four(Third::Decodes, 48_000, true);
        assert!(r.is_ok());
        assert_eq!((files, cafs), (4, 4));

        let (r, files, cafs) = import_four(Third::Fails, 48_000, true);
        let why = "The audio file 3 Keys_480_2_48000.wav could not be read: not a WAV file.";
        assert!(matches!(r, Err(Stop::Failed(w)) if w == why));
        assert!(files >= 2 && files == cafs, "{files}, {cafs}");

        let (r, files, cafs) = import_four(Third::HoldsNothing, 48_000, true);
        assert!(matches!(r, Err(Stop::Failed(w)) if w.contains("3 Keys_480_2_48000.wav")));
        assert!(files >= 2 && files == cafs, "{files}, {cafs}");

        let (r, files, cafs) = import_four(Third::Cancels, 48_000, true);
        assert!(matches!(r, Err(Stop::Cancelled)));
        assert_eq!((files, cafs), (2, 2));
    }

    /// The audio is judged by the project it goes into.
    #[test]
    fn the_projects_rate_counts() {
        let (r, files, _) = import_four(Third::Decodes, 44_100, false);
        let why = other_rate("1 Drums_480_2_48000.wav", 48_000, 44_100);
        assert!(matches!(r, Err(Stop::Failed(w)) if w == why));
        assert_eq!(files, 0);
        assert!(import_four(Third::Decodes, 44_100, true).0.is_ok());
    }
}
