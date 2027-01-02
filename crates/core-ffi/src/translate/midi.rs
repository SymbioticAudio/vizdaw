//! The MIDI writes of the gap slice (Task 8, H3): notes written, deleted,
//! moved and set over a named range, controller points written over their
//! span, and `file.import_midi` onto a named track (the file's notes). Each
//! acts on the active take of a MIDI or instrument track named by `seq` and
//! `lane`, never on the selection, and checks its targets against the song,
//! so a hostile argument is a `Model` error naming it, never a panic.

use super::args::{model, need_int, need_text, opt_flag, opt_int, opt_text, track};
use crate::error::VizError;
use crate::mixer_chores::PluginLookup;
use crate::tracks::TrackKindRow;
use core_control::registry::{ArgValue, MAX_NOTES};
use core_model::command::{Command, EventCmd};
use core_model::document::Document;
use core_model::event::{Event, EventBody, EventSpec};
use core_model::ids::{EventId, LaneId, SeqId};
use core_model::rules::MAX_TICKS;
use core_model::time::Tick;

/// The refusal of an import onto a track whose file changed after its
/// preview was shown (final review I2).
pub const MIDI_FILE_CHANGED: &str = "The MIDI file changed after it was shown; preview it again.";

/// A MIDI file read onto a track and its bytes' BLAKE3 digest (final
/// review I2): what a preview read, and what the apply must read again.
pub type FileDigest = (std::path::PathBuf, [u8; 32]);

thread_local! {
    /// The files read while [`recording_reads`] runs, on this thread.
    static READ: std::cell::RefCell<Option<Vec<FileDigest>>> =
        const { std::cell::RefCell::new(None) };
    /// The files [`expecting`] holds the reads to, on this thread.
    static EXPECTED: std::cell::RefCell<Option<Vec<FileDigest>>> =
        const { std::cell::RefCell::new(None) };
}

/// The thread-local cell both [`READ`] and [`EXPECTED`] are.
type Cell = std::cell::RefCell<Option<Vec<FileDigest>>>;

/// Puts a thread-local back as it was when dropped (also on a panic).
struct Restore {
    key: &'static std::thread::LocalKey<Cell>,
    was: Option<Vec<FileDigest>>,
}

impl Drop for Restore {
    fn drop(&mut self) {
        let was = self.was.take();
        self.key.with(|c| *c.borrow_mut() = was);
    }
}

/// Sets `key` to `now` until the guard drops.
fn set(key: &'static std::thread::LocalKey<Cell>, now: Vec<FileDigest>) -> Restore {
    let was = key.with(|c| c.borrow_mut().replace(now));
    Restore { key, was }
}

/// Runs `f`, and the files `file.import_midi` onto a track read in it,
/// with their digests (a preview keeps them with its token).
pub(crate) fn recording_reads<T>(f: impl FnOnce() -> T) -> (T, Vec<FileDigest>) {
    let _guard = set(&READ, Vec::new());
    let out = f();
    let read = READ.with(|c| c.borrow_mut().take()).unwrap_or_default();
    (out, read)
}

/// Runs `f` with an import onto a track held to `files`: a file among
/// them whose bytes now differ is refused with [`MIDI_FILE_CHANGED`].
pub(crate) fn expecting<T>(files: &[FileDigest], f: impl FnOnce() -> T) -> T {
    let _guard = set(&EXPECTED, files.to_vec());
    f()
}

/// Notes for [`recording_reads`] that `path` was read and is known by
/// `digest`.
pub(crate) fn note_read(path: std::path::PathBuf, digest: [u8; 32]) {
    READ.with(|c| {
        if let Some(read) = c.borrow_mut().as_mut() {
            read.push((path, digest));
        }
    });
}

/// Notes `bytes`, read from `path`, for [`recording_reads`], and checks
/// them against [`expecting`]'s digest of `path`.
fn check_read(path: &std::path::Path, bytes: &[u8]) -> Result<(), VizError> {
    let digest: [u8; 32] = *blake3::hash(bytes).as_bytes();
    note_read(path.to_path_buf(), digest);
    let changed = EXPECTED.with(|c| {
        c.borrow()
            .as_ref()
            .and_then(|files| files.iter().rev().find(|(p, _)| p == path))
            .is_some_and(|(_, d)| *d != digest)
    });
    if changed {
        return Err(model(MIDI_FILE_CHANGED.to_string()));
    }
    Ok(())
}

/// The track `seq`, `lane` name, which must be a MIDI or instrument track.
fn midi_track(
    id: &str,
    doc: &Document,
    args: &[(String, ArgValue)],
) -> Result<(SeqId, LaneId), VizError> {
    let (seq, lane) = track(id, doc, args)?;
    if crate::tracks::track_kind(doc, seq, lane)? == TrackKindRow::Audio {
        return Err(model(format!(
            "{id}: `lane` must be a MIDI or instrument track"
        )));
    }
    Ok((seq, lane))
}

/// The events of the track's active take (none without one).
fn active_events(
    doc: &Document,
    seq: SeqId,
    lane: LaneId,
) -> Result<impl Iterator<Item = &Event>, VizError> {
    let l = doc.lane(seq, lane)?;
    Ok(l.active().into_iter().flat_map(|t| t.events.values()))
}

/// A whole number of ASCII digits, maybe after a `-` when `signed`.
fn number(text: &str, signed: bool) -> Option<i64> {
    let t = text.trim();
    let digits = if signed {
        t.strip_prefix('-').unwrap_or(t)
    } else {
        t
    };
    if digits.is_empty() || digits.len() > 18 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse().ok()
}

/// The entries of a `;`-separated list (empty entries skipped), at most
/// [`MAX_NOTES`], at least one.
fn entries<'a>(id: &str, name: &str, text: &'a str) -> Result<Vec<&'a str>, VizError> {
    let list: Vec<&str> = text
        .split(';')
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .collect();
    if list.is_empty() {
        return Err(model(format!("{id}: `{name}`: give at least one entry")));
    }
    if list.len() > MAX_NOTES {
        return Err(model(format!(
            "{id}: `{name}` holds more than {MAX_NOTES} entries"
        )));
    }
    Ok(list)
}

/// A note of `velocity` (1–127), on the track's own destination and
/// channel.
fn note(tick: i64, pitch: u8, length: i64, velocity: u8) -> EventSpec {
    EventSpec::new(
        Tick(tick),
        EventBody::Note {
            pitch,
            velocity: crate::input::upscale_velocity(velocity),
            release_velocity: 0,
            duration: Tick(length),
            attribute: None,
            per_note: Default::default(),
        },
    )
}

/// `midi.write_notes`'s `notes`: `tick:pitch:length:velocity` entries
/// separated by `;`, tick 0 to the timeline's end, pitch 0–127, length at
/// least 1 tick, velocity 1–127; 1 to [`MAX_NOTES`] of them.
pub(crate) fn parse_notes(id: &str, text: &str) -> Result<Vec<EventSpec>, VizError> {
    let list = entries(id, "notes", text)?;
    let mut out = Vec::with_capacity(list.len());
    for (i, entry) in list.into_iter().enumerate() {
        let n = i + 1;
        let shape = || {
            model(format!(
                "{id}: `notes`: note {n} is not tick:pitch:length:velocity"
            ))
        };
        let fields: Vec<&str> = entry.split(':').collect();
        let [tick, pitch, length, velocity] = fields.as_slice() else {
            return Err(shape());
        };
        let (tick, pitch, length, velocity) = (
            number(tick, false).ok_or_else(shape)?,
            number(pitch, false).ok_or_else(shape)?,
            number(length, false).ok_or_else(shape)?,
            number(velocity, false).ok_or_else(shape)?,
        );
        let bad = |what: &str| model(format!("{id}: `notes`: note {n}'s {what}"));
        if tick > MAX_TICKS {
            return Err(bad("tick is past the end of the timeline"));
        }
        let pitch = u8::try_from(pitch)
            .ok()
            .filter(|p| *p <= 127)
            .ok_or_else(|| bad("pitch is not 0 to 127"))?;
        if !(1..=MAX_TICKS).contains(&length) {
            return Err(bad("length must be at least 1 tick"));
        }
        let velocity = u8::try_from(velocity)
            .ok()
            .filter(|v| (1..=127).contains(v))
            .ok_or_else(|| bad("velocity is not 1 to 127"))?;
        out.push(note(tick, pitch, length, velocity));
    }
    Ok(out)
}

/// The MIDI 2.0 32-bit value of a 7-bit one.
fn up7(v: i64) -> u32 {
    crate::passes::up32(u32::try_from(v).unwrap_or(0), 7)
}

/// `midi.write_controller`'s `points` of `kind` (`number`: the CC's):
/// `tick:value` entries separated by `;`, ticks rising, values 0–127 (bend
/// −8192 to 8191, 0 the centre); 1 to [`MAX_NOTES`] of them.
pub(crate) fn parse_points(
    id: &str,
    kind: &str,
    number_of: Option<u8>,
    text: &str,
) -> Result<Vec<EventSpec>, VizError> {
    match (kind, number_of) {
        ("cc", Some(_)) | ("bend" | "pressure" | "program", None) => {}
        ("cc", None) => return Err(model(format!("{id}: give the CC's `number`"))),
        ("bend" | "pressure" | "program", Some(_)) => {
            return Err(model(format!("{id}: `number` is for cc only")));
        }
        _ => {
            return Err(model(format!(
                "{id}: `kind` must be cc, bend, pressure or program"
            )));
        }
    }
    let (min, max) = if kind == "bend" {
        (-8192, 8191)
    } else {
        (0, 127)
    };
    let list = entries(id, "points", text)?;
    let mut out: Vec<EventSpec> = Vec::with_capacity(list.len());
    for (i, entry) in list.into_iter().enumerate() {
        let n = i + 1;
        let shape = || model(format!("{id}: `points`: point {n} is not tick:value"));
        let (tick, value) = entry.split_once(':').ok_or_else(shape)?;
        let tick = number(tick, false).ok_or_else(shape)?;
        let value = number(value, true).ok_or_else(shape)?;
        if tick > MAX_TICKS {
            return Err(model(format!(
                "{id}: `points`: point {n} is past the end of the timeline"
            )));
        }
        if out.last().is_some_and(|p| Tick(tick) <= p.tick) {
            return Err(model(format!(
                "{id}: `points`: point {n} is not after point {}",
                n - 1
            )));
        }
        if !(min..=max).contains(&value) {
            return Err(model(format!(
                "{id}: `points`: point {n}'s value is not {min} to {max}"
            )));
        }
        let body = match kind {
            "cc" => EventBody::Cc {
                index: number_of.unwrap_or(0),
                value: up7(value),
            },
            "bend" => EventBody::PitchBend {
                value: crate::passes::up32(u32::try_from(value + 8192).unwrap_or(0), 14),
            },
            "pressure" => EventBody::ChannelPressure { value: up7(value) },
            _ => EventBody::Program {
                program: u8::try_from(value).unwrap_or(0),
                bank: None,
            },
        };
        out.push(EventSpec::new(Tick(tick), body));
    }
    Ok(out)
}

/// `pitches` ("60,62"), if given: note numbers 0–127, each once.
fn pitches(id: &str, args: &[(String, ArgValue)]) -> Result<Option<Vec<u8>>, VizError> {
    let Some(text) = opt_text(id, args, "pitches")? else {
        return Ok(None);
    };
    let bad = || {
        model(format!(
            "{id}: `pitches` must be note numbers 0 to 127 separated by commas, each once"
        ))
    };
    let mut out: Vec<u8> = Vec::new();
    for p in text.split(',') {
        let p = number(p, false)
            .and_then(|v| u8::try_from(v).ok())
            .filter(|v| *v <= 127)
            .ok_or_else(bad)?;
        if out.contains(&p) || out.len() >= 128 {
            return Err(bad());
        }
        out.push(p);
    }
    Ok(Some(out))
}

/// The note range `start`, `end` (end after start).
fn note_range(id: &str, args: &[(String, ArgValue)]) -> Result<(Tick, Tick), VizError> {
    let start = need_int(id, args, "start")?;
    let end = need_int(id, args, "end")?;
    if !(0..=MAX_TICKS).contains(&start) {
        return Err(model(format!("{id}: `start` is outside the timeline")));
    }
    if end <= start || end > MAX_TICKS {
        return Err(model(format!(
            "{id}: `end` must be after `start`, within the timeline"
        )));
    }
    Ok((Tick(start), Tick(end)))
}

/// The notes of the active take of track `seq`, `lane` that start in
/// `start..end`, of `pitches` when given, in tick order.
pub(crate) fn notes_in(
    doc: &Document,
    seq: SeqId,
    lane: LaneId,
    start: Tick,
    end: Tick,
    pitches: Option<&[u8]>,
) -> Result<Vec<EventId>, VizError> {
    Ok(active_events(doc, seq, lane)?
        .filter(|e| (start..end).contains(&e.tick))
        .filter(|e| match &e.body {
            EventBody::Note { pitch, .. } => pitches.is_none_or(|ps| ps.contains(pitch)),
            _ => false,
        })
        .map(|e| e.id)
        .collect())
}

/// The target notes of a range command: its track, then the notes.
fn targets(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
) -> Result<(SeqId, LaneId, Vec<EventId>), VizError> {
    let (seq, lane) = midi_track(id, doc, args)?;
    let (start, end) = note_range(id, args)?;
    let pitches = pitches(id, args)?;
    let notes = notes_in(doc, seq, lane, start, end, pitches.as_deref())?;
    if notes.is_empty() && meets_pattern(doc, id, args)? {
        return Err(model(super::pattern::IT_IS_A_PATTERN));
    }
    Ok((seq, lane, notes))
}

/// Whether a pattern plays where range command `id` changes notes.
pub(crate) fn meets_pattern(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
) -> Result<bool, VizError> {
    let (seq, lane) = midi_track(id, doc, args)?;
    let range = Some(note_range(id, args)?);
    let pitches = pitches(id, args)?;
    let pitches = pitches.as_deref();
    Ok(super::pattern::meets(doc, seq, lane, range, pitches))
}

/// `midi.write_notes`: the notes added to the track's active take.
pub(crate) fn write_notes(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane) = midi_track(id, doc, args)?;
    let events = parse_notes(id, need_text(id, args, "notes")?)?;
    Ok(vec![Command::Event(EventCmd::Insert { seq, lane, events })])
}

/// `midi.delete_notes`: the notes that start in the range (of `pitches`).
pub(crate) fn delete_notes(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (_, _, events) = targets(doc, id, args)?;
    if events.is_empty() {
        return Ok(vec![]);
    }
    Ok(vec![Command::Event(EventCmd::Delete { events })])
}

/// `midi.move_notes`: the notes that start in the range moved by `ticks`
/// and `semitones`; none may move before 0 or past the timeline's end.
/// The notes a trimmed region hides stay where they are, hidden.
pub(crate) fn move_notes(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (_, _, mut events) = targets(doc, id, args)?;
    let mut hearing = core_model::midi_region::Hearing::new(doc);
    events.retain(|e| !hearing.of(*e).hidden);
    let ticks = need_int(id, args, "ticks")?;
    let semitones = opt_int(id, args, "semitones")?.unwrap_or(0);
    let semitones = i8::try_from(semitones)
        .ok()
        .filter(|s| (-48..=48).contains(s))
        .ok_or_else(|| model(format!("{id}: `semitones` must be -48 to 48")))?;
    if !(-MAX_TICKS..=MAX_TICKS).contains(&ticks) {
        return Err(model(format!("{id}: `ticks` is outside the timeline")));
    }
    if events.is_empty() || (ticks == 0 && semitones == 0) {
        return Ok(vec![]);
    }
    for e in &events {
        let at = doc.event(*e)?.0.tick.0 + ticks;
        if !(0..=MAX_TICKS).contains(&at) {
            return Err(model(format!(
                "{id}: `ticks` would move a note before 0 or past the end of the timeline"
            )));
        }
    }
    Ok(vec![Command::Event(EventCmd::Nudge {
        events,
        ticks: Tick(ticks),
        semitones,
    })])
}

/// `midi.set_notes`: the length, velocity, mute and channel given (at
/// least one) of the notes that start in the range.
pub(crate) fn set_notes(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (_, _, events) = targets(doc, id, args)?;
    let length = opt_int(id, args, "length")?;
    let velocity = opt_int(id, args, "velocity")?;
    let mute = opt_flag(id, args, "mute")?;
    let channel = opt_int(id, args, "channel")?;
    if length.is_none() && velocity.is_none() && mute.is_none() && channel.is_none() {
        return Err(model(format!(
            "{id}: give at least one of `length`, `velocity`, `mute` and `channel`"
        )));
    }
    let length = length
        .map(|l| {
            (1..=MAX_TICKS)
                .contains(&l)
                .then_some(Tick(l))
                .ok_or_else(|| model(format!("{id}: `length` must be at least 1 tick")))
        })
        .transpose()?;
    let velocity = velocity
        .map(|v| {
            u8::try_from(v)
                .ok()
                .filter(|v| (1..=127).contains(v))
                .ok_or_else(|| model(format!("{id}: `velocity` must be 1 to 127")))
        })
        .transpose()?;
    let channel = channel
        .map(|c| {
            u8::try_from(c)
                .ok()
                .filter(|c| (1..=16).contains(c))
                .ok_or_else(|| model(format!("{id}: `channel` must be 1 to 16")))
        })
        .transpose()?;
    if events.is_empty() {
        return Ok(vec![]);
    }
    let mut out = Vec::new();
    if let Some(duration) = length {
        out.push(EventCmd::SetDuration {
            events: events.clone(),
            duration,
        });
    }
    if let Some(v) = velocity {
        out.push(EventCmd::SetVelocity {
            events: events.clone(),
            velocity: crate::input::upscale_velocity(v),
        });
    }
    if let Some(mute) = mute {
        out.push(EventCmd::SetMute {
            events: events.clone(),
            mute,
        });
    }
    if let Some(c) = channel {
        out.push(EventCmd::SetGroupChannel {
            events,
            group_channel: Some((0, c - 1)),
        });
    }
    Ok(out.into_iter().map(Command::Event).collect())
}

/// Whether `e` is a point of `kind` (the CC `number`'s for cc).
fn of_kind(e: &Event, kind: &str, number_of: Option<u8>) -> bool {
    match (&e.body, kind) {
        (EventBody::Cc { index, .. }, "cc") => Some(*index) == number_of,
        (EventBody::PitchBend { .. }, "bend") => true,
        (EventBody::ChannelPressure { .. }, "pressure") => true,
        (EventBody::Program { .. }, "program") => true,
        _ => false,
    }
}

/// `midi.write_controller`: the points of `kind` already in the new
/// points' span (first to last tick) deleted, then the points added.
/// With `channel` (1–16, midi.notes' base) the points go on that channel
/// and only that channel's points are deleted.
pub(crate) fn write_controller(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane) = midi_track(id, doc, args)?;
    let kind = need_text(id, args, "kind")?;
    let number_of = opt_int(id, args, "number")?
        .map(|n| {
            u8::try_from(n)
                .ok()
                .filter(|n| *n <= 127)
                .ok_or_else(|| model(format!("{id}: `number` must be 0 to 127")))
        })
        .transpose()?;
    let channel = opt_int(id, args, "channel")?
        .map(|c| {
            u8::try_from(c)
                .ok()
                .filter(|c| (1..=16).contains(c))
                .ok_or_else(|| model(format!("{id}: `channel` must be 1 to 16")))
        })
        .transpose()?;
    let mut events = parse_points(id, kind, number_of, need_text(id, args, "points")?)?;
    if let Some(c) = channel {
        for e in &mut events {
            e.group_channel = Some((0, c - 1));
        }
    }
    let (Some(first), Some(last)) = (events.first(), events.last()) else {
        return Ok(vec![]);
    };
    let span = first.tick..=last.tick;
    let l = doc.lane(seq, lane)?;
    // The channel as midi.notes reads it (1 when nothing sets one).
    let on_channel = |e: &Event| {
        channel.is_none_or(|c| {
            core_model::query::routing::resolve(doc, l, e)
                .group_channel
                .map_or(0, |(_, ch)| ch.min(15))
                == c - 1
        })
    };
    let old: Vec<EventId> = active_events(doc, seq, lane)?
        .filter(|e| span.contains(&e.tick) && of_kind(e, kind, number_of) && on_channel(e))
        .map(|e| e.id)
        .collect();
    let mut out = Vec::with_capacity(2);
    if !old.is_empty() {
        out.push(Command::Event(EventCmd::Delete { events: old }));
    }
    out.push(Command::Event(EventCmd::Insert { seq, lane, events }));
    Ok(out)
}

/// Whether `body` is a channel-voice event the import onto a track
/// carries: a note, a CC, pitch bend, channel or poly pressure, or a
/// program change.
fn channel_voice(body: &EventBody) -> bool {
    matches!(
        body,
        EventBody::Note { .. }
            | EventBody::Cc { .. }
            | EventBody::PitchBend { .. }
            | EventBody::ChannelPressure { .. }
            | EventBody::PolyPressure { .. }
            | EventBody::Program { .. }
    )
}

/// `file.import_midi` onto a track (`seq` and `lane`, Co-Producer's form):
/// the channel-voice events (notes, CCs, pitch bend, channel and poly
/// pressure, program changes) of a one-track file, read by the importer
/// the app's import uses, inserted from `tick` (a negative tick is 0),
/// each on its own channel. Onto a track the file's tempo and meter, a
/// channel map, a channel split and a new project do not apply, so each
/// is refused, as are a file of several tracks and an event past the end
/// of the timeline.
pub(crate) fn import_onto_track(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let (seq, lane) = midi_track(id, doc, args)?;
    for (name, why) in [
        ("new_project", "an import onto a track goes into this song"),
        (
            "use_tempo",
            "the file's tempo and meter cannot be previewed onto a track in this version",
        ),
    ] {
        if opt_flag(id, args, name)? == Some(true) {
            return Err(model(format!("{id}: `{name}`: {why}")));
        }
    }
    if opt_flag(id, args, "split_channels")?.is_some() {
        return Err(model(format!(
            "{id}: `split_channels` is not used onto a track: the file's events all go on the one track"
        )));
    }
    if opt_text(id, args, "channel_map")?.is_some() {
        return Err(model(format!(
            "{id}: `channel_map` is not used onto a track: the events play on the track's instrument"
        )));
    }
    let tick = opt_int(id, args, "tick")?.unwrap_or(0);
    if !(-MAX_TICKS..=MAX_TICKS).contains(&tick) {
        return Err(model(format!("{id}: `tick` is outside the timeline")));
    }
    let base = tick.max(0);
    let path = need_text(id, args, "path")?;
    let path = crate::interchange::file_path(path, crate::interchange::MIDI_FILE)
        .map_err(|e| model(format!("{id}: `path`: {e}")))?;
    let opts = core_io::midi_in::ImportOptions {
        split_channels: None,
        mpe: opt_flag(id, args, "mpe")?.unwrap_or(false),
    };
    let bytes = core_io::read::read_regular(&path, core_io::limits::MAX_MIDI_FILE_BYTES)
        .map_err(|e| model(format!("{id}: `path`: {e}")))?;
    check_read(&path, &bytes)?;
    let imp = core_io::midi_in::parse(
        &bytes,
        &opts,
        &core_io::limits::Limits::default(),
        &std::sync::atomic::AtomicBool::new(false),
    )
    .map_err(|e| model(format!("{id}: `path`: {e}")))?;
    let mut with_events = imp
        .tracks
        .iter()
        .filter(|t| t.events.iter().any(|e| channel_voice(&e.body)));
    let Some(one) = with_events.next() else {
        return Err(model(format!(
            "{id}: `path`: the file has no notes or controllers to place on the track"
        )));
    };
    if with_events.next().is_some() {
        return Err(model(format!(
            "{id}: `path`: the file has several tracks; onto one track Co-Producer imports a file of one track"
        )));
    }
    let mut events = Vec::with_capacity(one.events.len());
    for e in one.events.iter().filter(|e| channel_voice(&e.body)) {
        let at = e
            .tick
            .0
            .checked_add(base)
            .filter(|t| (0..=MAX_TICKS).contains(t))
            .ok_or_else(|| {
                model(format!(
                    "{id}: `tick`: the file's events would go past the end of the timeline"
                ))
            })?;
        let mut e = e.clone();
        e.tick = Tick(at);
        e.dest = None;
        events.push(e);
    }
    Ok(vec![Command::Event(EventCmd::Insert { seq, lane, events })])
}
