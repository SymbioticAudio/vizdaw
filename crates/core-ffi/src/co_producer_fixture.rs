//! The fixture song every "preview equals apply" case starts from (gap
//! slice spec §10), and the one home of those cases: one planned command
//! per translated id ([`core_control::co_producer::TRANSLATED`]). The GPUI
//! parity harness and the slice's final check both call [`cases`]; neither
//! builds plans of its own. Each later task appends its ids' cases (and
//! any fixture fields they need; none is removed).
//!
//! Built the same way every time, so its ids are the same in every fresh
//! song.

use crate::co_producer::PlannedRow;
use crate::control::{ControlArg, ControlValue};
use crate::edit::{AudioEdit, EditCommand, EventEdit};
use crate::error::VizError;
use crate::events::{EventKindRow, EventRow, FadeRow, FadeShapeRow};
use crate::session::Session;
use crate::tracks::TrackKindRow;
use std::sync::Arc;

/// The fixture's ids. The composer's tracks were made before any request;
/// Co-Producer's inside one (begin, enter, leave, end).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fixture {
    /// The sequence every track is in ("Song").
    pub seq: u64,
    /// The composer's audio track.
    pub composers_audio: u64,
    /// Its one region.
    pub composers_region: u64,
    /// The composer's MIDI track, with 4 notes.
    pub composers_midi: u64,
    /// Co-Producer's instrument track, with 4 notes.
    pub own_midi: u64,
    /// Co-Producer's audio track.
    pub own_audio: u64,
    /// Its one region.
    pub own_region: u64,
    /// A media item only `own_region` uses (gap slice Task 15), named
    /// "loop": a real file in the song's package.
    pub own_media: u64,
    /// The composer's audio track's strip, which sends to `own_bus`.
    pub composers_strip: u64,
    /// Co-Producer's bus.
    pub own_bus: u64,
    /// The Built-in Synth destination Co-Producer's instrument track plays.
    pub synth_dest: u64,
    /// The demo's audio output, which the composer's tracks play out of.
    pub output: u64,
    /// The first of the two inserts on `own_bus` ([`GAIN`]), running.
    pub own_slot: u64,
    /// The second of the two inserts on `own_bus` ([`DUCKER`], gap slice
    /// Task 16), running: it has a sidechain input.
    pub own_ducker: u64,
    /// Co-Producer's group, holding `own_bus`.
    pub own_group: u64,
    /// Co-Producer's VCA, holding `own_bus`.
    pub own_vca: u64,
    /// Co-Producer's second audio track, empty (gap slice Task 7: a region
    /// moves onto it).
    pub own_audio_2: u64,
    /// A Standard MIDI File of one track: CC 1 at 64 and a centred pitch
    /// bend at its start, then C4 and E4, a quarter each (gap slice Task 8:
    /// `file.import_midi` onto a track). Deleted when the last clone of
    /// this fixture goes ([`MidiFile`]).
    pub midi_file: String,
    /// Keeps [`Fixture::midi_file`] on disk while a clone holds it.
    pub midi_file_guard: Arc<MidiFile>,
    /// The demo's "Groove", the composer's, used twice in `seq` (gap
    /// slice Task 10: a sequence deleted with its references).
    pub referenced_seq: u64,
    /// Co-Producer's drum track, with two rows, "Kick" and "Snare" (gap
    /// slice Task 12).
    pub own_drum: u64,
    /// Its first row, "Kick".
    pub own_drum_row: u64,
    /// Co-Producer's instrument track with two takes (gap slice Task 12):
    /// "Take 1", empty, then "Take 2", which plays and holds 4 notes.
    pub own_takes: u64,
    /// "Take 1".
    pub own_first_take: u64,
    /// "Take 2", the playing one.
    pub own_take: u64,
    /// The composer's external MIDI destination, "Hardware Synth" (gap
    /// slice Task 13), playing the fake synth's port on channel 1.
    pub ext_dest: u64,
    /// Co-Producer's second instrument track, plays nothing (gap slice
    /// Task 13: Track Synth sets its destination first).
    pub own_synth_midi: u64,
    /// The demo's "Beat", the composer's, which `referenced_seq` plays
    /// (gap slice Task 14: a reference re-pointed or inserted to it).
    pub second_seq: u64,
    /// The demo's first use of "Groove" in `seq`, at its start, on the
    /// composer's "Groove" track (gap slice Task 14).
    pub composers_reference: u64,
    /// A reference to `second_seq` at the start of a Co-Producer MIDI
    /// track of its own, which holds nothing else (gap slice Task 14).
    pub own_reference: u64,
    /// Co-Producer's third audio track (gap slice Task 14): two regions of
    /// the media, the second starting a bar into the first, its start a
    /// 10 ms equal-power crossfade.
    pub own_crossfade_audio: u64,
    /// The later of those two regions, whose start is the crossfade.
    pub own_crossfade_region: u64,
    /// The MIDI region (MIDI regions Task 17) that holds `own_midi`'s 4
    /// notes, made by the drawing rule.
    pub own_midi_region: u64,
    /// The MIDI region that holds `composers_midi`'s 4 notes.
    pub composers_midi_region: u64,
    /// The MIDI regions on `own_takes`' playing take (MIDI regions Task
    /// 19): the one that holds its 4 notes (bar 1), then an empty one-bar
    /// region at bar 3, for a join.
    pub own_take_regions: [u64; 2],
    /// Co-Producer's second bus, "Fixture Effects" (plugin-suite Task 6),
    /// made last so every id above stays as it was.
    pub own_effects_bus: u64,
    /// Its one insert, the built-in Compressor, running: a preset loads
    /// on it.
    pub own_builtin: u64,
    /// A looper (looper plan Task 10) on a bus made after that. Loop 1 has
    /// three layers of which two sound, and Loop 2 none.
    pub own_looper: u64,
    /// An instrument track of Co-Producer's made after that, with only a
    /// pattern on it (step sequencer plan Task 7).
    pub own_pattern_track: u64,
    /// That pattern, "Fixture Beat": two bars at the start, its kick on
    /// each beat.
    pub own_pattern: u64,
    /// Its rows: Kick, Snare and Closed Hi-Hat.
    pub own_pattern_rows: [u64; 3],
}

/// A fixture's MIDI file, deleted when dropped.
#[derive(Debug, PartialEq, Eq)]
pub struct MidiFile(std::path::PathBuf);

impl Drop for MidiFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// [`Fixture::midi_file`]'s bytes: type 0, 480 per quarter, CC 1 at 64 and
/// a centred pitch bend at 0, then C4 at 0 and E4 at a quarter, each a
/// quarter long.
const MIDI_FILE: &[u8] = &[
    b'M', b'T', b'h', b'd', 0, 0, 0, 6, 0, 0, 0, 1, 0x01, 0xE0, // header
    b'M', b'T', b'r', b'k', 0, 0, 0, 30, // one track of 30 bytes
    0x00, 0xB0, 1, 64, // CC 1 = 64
    0x00, 0xE0, 0x00, 0x40, // pitch bend, centred
    0x00, 0x90, 60, 100, 0x83, 0x60, 0x80, 60, 64, // C4
    0x00, 0x90, 64, 100, 0x83, 0x60, 0x80, 64, 64, // E4
    0x00, 0xFF, 0x2F, 0x00, // end of track
];

/// Writes [`MIDI_FILE`] to a file of its own in the temp folder.
fn write_midi_file() -> Result<(String, Arc<MidiFile>), VizError> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "vizdaw-co-producer-fixture-{}-{n}.mid",
        std::process::id()
    ));
    std::fs::write(&path, MIDI_FILE).map_err(|e| VizError::Io {
        message: e.to_string(),
    })?;
    let guard = Arc::new(MidiFile(path.clone()));
    let text = path
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| bad("the fixture's MIDI file has no text path"))?;
    Ok((text, guard))
}

/// Imports a silent mono file long enough for a two-bar region into `s`
/// and names it "loop", as the demo's own item is (a region is shown by
/// its media's name, so the cases that name `own_region` keep their
/// wording); its media ID.
fn add_media(s: &Session) -> Result<u64, VizError> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let io = |e: std::io::Error| VizError::Io {
        message: e.to_string(),
    };
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "vizdaw-co-producer-fixture-media-{}-{n}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(io)?;
    let path = dir.join("fixture-audio.wav");
    // 16-bit PCM silence, mono, 48 kHz, four seconds.
    let (rate, frames) = (48_000u32, 192_000u32);
    let data = frames * 2;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    b.resize(b.len() + data as usize, 0);
    std::fs::write(&path, b).map_err(io)?;
    let before: Vec<u64> = s.media()?.iter().map(|m| m.id).collect();
    let job = s.import_audio(vec![path.display().to_string()], None)?;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let done = loop {
        let row = s.job(job)?;
        if row.state != crate::jobs::JobStateRow::Running {
            break row;
        }
        if std::time::Instant::now() > until {
            return Err(bad("the fixture's media import did not finish"));
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let _ = std::fs::remove_dir_all(&dir);
    if done.state != crate::jobs::JobStateRow::Done {
        return Err(bad(format!("the fixture's media import failed: {done:?}")));
    }
    let media = s
        .media()?
        .iter()
        .map(|m| m.id)
        .find(|id| !before.contains(id))
        .ok_or_else(|| bad("the fixture's media was not made"))?;
    s.rename_media(media, "loop".into())?;
    Ok(media)
}

/// The stamp the fixture's request enters with.
const STAMP: &str = "2026-12-14 12-00";

/// The effect the fixture's inserts are: the test gain plug-in, which the
/// caller puts in the catalog (`catalog::add_test_bundle`) so it runs.
pub const GAIN: &str = "clap:vizdaw.test.gain";

/// The fixture's second insert: the test ducker, which has a sidechain
/// input.
pub const DUCKER: &str = "clap:vizdaw.test.ducker";

/// A quarter note in ticks.
const Q: i64 = 15_360;

fn bad(message: impl Into<String>) -> VizError {
    VizError::Model {
        message: message.into(),
    }
}

/// An integer argument.
pub fn int(name: &str, value: u64) -> ControlArg {
    ControlArg {
        name: name.into(),
        value: ControlValue::Int {
            value: value as i64,
        },
    }
}

/// A text argument.
pub fn text(name: &str, value: &str) -> ControlArg {
    ControlArg {
        name: name.into(),
        value: ControlValue::Text {
            value: value.into(),
        },
    }
}

/// A flag argument.
pub fn flag(name: &str, value: bool) -> ControlArg {
    ControlArg {
        name: name.into(),
        value: ControlValue::Flag { value },
    }
}

fn planned(id: &str, args: Vec<ControlArg>) -> PlannedRow {
    PlannedRow {
        id: id.into(),
        args,
    }
}

/// The track `run` adds to `seq`: the lane that was not there before.
fn new_track(s: &Session, seq: u64, kind: TrackKindRow) -> Result<u64, VizError> {
    let before: Vec<u64> = s.lanes(seq)?.iter().map(|l| l.id).collect();
    s.new_track(seq, kind, None)?;
    s.lanes(seq)?
        .into_iter()
        .map(|l| l.id)
        .find(|l| !before.contains(l))
        .ok_or_else(|| bad("the fixture's track was not made"))
}

/// Waits until slot `slot`'s plug-in runs, so `mixer.set_param` can read
/// its parameters.
fn wait_live(s: &Session, slot: u64) -> Result<(), VizError> {
    let start = std::time::Instant::now();
    loop {
        let live = s
            .plugin_slots()?
            .iter()
            .any(|r| r.id == slot && r.status == crate::snapshot::SlotStatus::Live);
        if live {
            return Ok(());
        }
        if start.elapsed() > std::time::Duration::from_secs(20) {
            return Err(bad(format!("the fixture's slot {slot} never ran")));
        }
        s.idle()?;
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// The strips `run` adds.
fn new_strips(
    s: &Session,
    run: impl FnOnce() -> Result<(), VizError>,
) -> Result<Vec<u64>, VizError> {
    let before: Vec<u64> = s.mixer()?.strips.iter().map(|st| st.id).collect();
    run()?;
    Ok(s.mixer()?
        .strips
        .into_iter()
        .map(|st| st.id)
        .filter(|st| !before.contains(st))
        .collect())
}

/// 4 notes on `lane`, each a little after its beat (so a quantize moves
/// them).
fn add_notes(s: &Session, seq: u64, lane: u64) -> Result<(), VizError> {
    let events = [(60u8, 0i64), (62, 1), (64, 2), (65, 3)]
        .into_iter()
        .map(|(pitch, beat)| {
            let mut row = EventRow::blank(0, beat * Q + 100, EventKindRow::Note);
            row.pitch = pitch;
            row.velocity = crate::input::upscale_velocity(100);
            row.duration = Q / 2;
            row
        })
        .collect();
    s.edit(
        EditCommand::Event {
            edit: EventEdit::Insert { seq, lane, events },
        },
        None,
    )?;
    Ok(())
}

/// The one MIDI region on `lane`'s active take (MIDI regions Task 17).
fn midi_region_on(s: &Session, seq: u64, lane: u64) -> Result<u64, VizError> {
    s.lane_events(seq, lane)?
        .events
        .into_iter()
        .find(|e| e.kind == EventKindRow::MidiRegion)
        .map(|e| e.id)
        .ok_or_else(|| bad("the fixture's notes have no region"))
}

/// One region of `media` on `lane`, two bars long, with linear fades;
/// its event ID.
fn add_region(s: &Session, seq: u64, lane: u64, media: u64) -> Result<u64, VizError> {
    add_region_at(s, seq, lane, media, 0)
}

/// [`add_region`] starting at `tick`, on a lane with no region there yet.
fn add_region_at(s: &Session, seq: u64, lane: u64, media: u64, tick: i64) -> Result<u64, VizError> {
    let fade = FadeRow {
        length: 4_800,
        shape: FadeShapeRow::Linear,
    };
    s.edit(
        EditCommand::Audio {
            edit: AudioEdit::Insert {
                seq,
                lane,
                tick,
                media,
                source_offset: 0,
                length: 192_000,
                gain_db: 0.0,
                fade_in: fade,
                fade_out: fade,
            },
        },
        None,
    )?;
    s.lane_events(seq, lane)?
        .events
        .into_iter()
        .find(|e| e.kind == EventKindRow::AudioRegion && e.tick == tick)
        .map(|e| e.id)
        .ok_or_else(|| bad("the fixture's region was not made"))
}

/// The pattern of [`Fixture::own_pattern`] on `lane`, and its rows.
fn add_pattern(s: &Session, seq: u64, lane: u64) -> Result<(u64, [u64; 3]), VizError> {
    s.run_translated(
        "pattern.create".into(),
        vec![
            int("track", lane),
            int("tick", 0),
            int("length", 8 * Q as u64),
            text("name", "Fixture Beat"),
        ],
    )?;
    let region = s
        .lane_events(seq, lane)?
        .events
        .iter()
        .find(|e| e.kind == EventKindRow::MidiRegion)
        .map(|e| e.id)
        .ok_or_else(|| bad("the fixture's pattern was not made"))?;
    let rows: Vec<u64> = s.pattern_read(region)?.rows.iter().map(|r| r.id).collect();
    let rows: [u64; 3] = rows
        .try_into()
        .map_err(|_| bad("the fixture's pattern has not three rows"))?;
    s.run_translated(
        "pattern.set_steps".into(),
        vec![
            int("region", region),
            int("row", rows[0]),
            text("steps", "100 . . . 100 . . . 100 . . . 100 . . ."),
        ],
    )?;
    Ok((region, rows))
}

/// A looper on a bus of its own ([`Fixture::own_looper`]), its layers
/// copies of the file of `media`; its slot.
fn add_looper(s: &Session, seq: u64, media: u64) -> Result<u64, VizError> {
    use core_model::command::{LooperCmd, NewLoop, NewMedia};
    use core_model::ids::{PluginInstanceId, SeqId};
    let made = new_strips(s, || s.add_bus("Fixture Loops".into()).map(|_| ()))?;
    let bus = *made
        .first()
        .ok_or_else(|| bad("the fixture's looper bus was not made"))?;
    let looper = core_host::builtin::looper::looper_ref();
    s.add_insert(bus, None, (&looper).into())?;
    let slot = s
        .mixer()?
        .strips
        .into_iter()
        .find(|st| st.id == bus)
        .and_then(|st| st.inserts.first().map(|i| i.id))
        .ok_or_else(|| bad("the fixture's looper was not made"))?;
    wait_live(s, slot)?;
    let file = std::path::PathBuf::from(s.media_file(media)?);
    let folder = file.parent().unwrap_or(&file).to_path_buf();
    let frames = s
        .media()?
        .iter()
        .find(|m| m.id == media)
        .map(|m| (m.sample_rate, m.frames))
        .ok_or_else(|| bad("the fixture's media is gone"))?;
    for n in 1..=3 {
        let name = format!("Fixture Loop {n}.wav");
        std::fs::copy(&file, folder.join(&name)).map_err(|e| VizError::Io {
            message: e.to_string(),
        })?;
        s.looper_edit(LooperCmd::AddLayer {
            slot: PluginInstanceId(slot),
            seq: SeqId(seq),
            loop_: 0,
            media: NewMedia {
                path: format!("Media/{name}"),
                sample_rate: frames.0,
                channels: 1,
                length_frames: frames.1,
                content_hash: format!("fixture-loop-{n}"),
                name: format!("Loop {n}"),
            },
            row: NewLoop {
                unit: Default::default(),
                count: 0,
                beats: None,
                frames_exact: frames.1 as f64,
                rate: f64::from(frames.0),
                bpm: 120.0,
                beats_per_bar: 4,
                offset_beats: 0.0,
                on: false,
                speed: 1.0,
                reversed: false,
            },
        })?;
    }
    s.looper_edit(LooperCmd::ShowLayers {
        slot: PluginInstanceId(slot),
        loop_: 0,
        shown: 2,
    })?;
    Ok(slot)
}

/// The fixture song, from [`Session::new_demo_audio`]: a composer's audio
/// track with one region and a composer's MIDI track with 4 notes, a
/// marker, then inside a Co-Producer request an instrument track with 4
/// notes, an audio track with one region, and a bus the composer's audio
/// strip sends to, with two inserts, in a group and on a VCA.
pub fn build() -> Result<(Arc<Session>, Fixture), VizError> {
    let s = Session::new_demo_audio()?;
    // A Co-Producer copy of an untitled song reads its media from here.
    s.make_scratch_root()?;
    let seq_named = |name: &str| -> Result<u64, VizError> {
        s.snapshot()?
            .sequences
            .into_iter()
            .find(|q| q.name == name)
            .map(|q| q.id)
            .ok_or_else(|| bad(format!("the demo has no {name}")))
    };
    let seq = seq_named("Song")?;
    let referenced_seq = seq_named("Groove")?;
    let second_seq = seq_named("Beat")?;
    let composers_reference = s
        .lanes(seq)?
        .into_iter()
        .find(|l| l.name == "Groove")
        .map(|l| s.lane_events(seq, l.id))
        .transpose()?
        .and_then(|rows| {
            rows.events
                .into_iter()
                .find(|e| e.kind == EventKindRow::Reference && e.tick == 0)
        })
        .map(|e| e.id)
        .ok_or_else(|| bad("the demo has no Groove at the start of Song"))?;
    let media = s
        .media()?
        .first()
        .map(|m| m.id)
        .ok_or_else(|| bad("the demo has no media"))?;
    let output = s
        .lanes(seq)?
        .into_iter()
        .find_map(|l| l.audio_out)
        .ok_or_else(|| bad("the demo has no audio output"))?;

    let own_media = add_media(&s)?;

    // The composer's work.
    let mut composers_audio = 0;
    let made = new_strips(&s, || {
        composers_audio = new_track(&s, seq, TrackKindRow::Audio)?;
        Ok(())
    })?;
    let composers_region = add_region(&s, seq, composers_audio, media)?;
    s.edit(
        EditCommand::Lane {
            edit: crate::edit::LaneEdit::SetOutput {
                seq,
                lane: composers_audio,
                output: Some(output),
            },
        },
        None,
    )?;
    let composers_strip = match made.as_slice() {
        [one] => *one,
        _ => s
            .mixer()?
            .strips
            .into_iter()
            .find(|st| st.kind == crate::mixer::StripKindRow::AudioPath { path: output })
            .map(|st| st.id)
            .ok_or_else(|| bad("the composer's audio track has no strip"))?,
    };
    let composers_midi = new_track(&s, seq, TrackKindRow::Midi)?;
    add_notes(&s, seq, composers_midi)?;
    let composers_midi_region = midi_region_on(&s, seq, composers_midi)?;
    // Gap slice Task 13: an external MIDI destination, so the tracks made
    // from here on play it, and its return latency, mix and MPE edit.
    let ext_dest = s.debug_add_external_destination(
        "Hardware Synth".into(),
        core_engine::offline::FAKE_SYNTH_PORT.into(),
        0,
    )?;
    s.run_chore(
        "marker.add".into(),
        vec![
            int("seq", seq),
            int("tick", 4 * Q as u64),
            text("name", "Verse"),
        ],
    )?;
    s.run_translated(
        "transport.set_loop_range".into(),
        vec![int("seq", seq), int("start", 0), int("end", 8 * Q as u64)],
    )?;
    // Gap slice Task 11: a second tempo point and meter entry, at bar 21
    // and changing nothing (120 BPM, 4/4), on a barline of a 3/4 change
    // at bar 3 too.
    s.run_chore(
        "transport.insert_tempo".into(),
        vec![
            int("seq", seq),
            int("tick", 80 * Q as u64),
            text("bpm", "120"),
        ],
    )?;
    s.run_chore(
        "transport.insert_meter".into(),
        vec![
            int("seq", seq),
            int("tick", 80 * Q as u64),
            text("meter", "4/4"),
        ],
    )?;

    // Co-Producer's, inside a request.
    s.co_producer_begin("fixture".into())?;
    s.co_producer_enter(STAMP.into())?;
    let own_midi = new_track(&s, seq, TrackKindRow::Instrument)?;
    add_notes(&s, seq, own_midi)?;
    let own_midi_region = midi_region_on(&s, seq, own_midi)?;
    let own_audio = new_track(&s, seq, TrackKindRow::Audio)?;
    let own_region = add_region(&s, seq, own_audio, own_media)?;
    let buses = new_strips(&s, || s.add_bus("Fixture Bus".into()).map(|_| ()))?;
    let own_bus = *buses
        .first()
        .ok_or_else(|| bad("the fixture's bus was not made"))?;
    s.add_send(composers_strip, own_bus)?;
    // Two inserts, so the first can move.
    for plugin in [GAIN, DUCKER] {
        s.run_mixer(
            "mixer.add_insert".into(),
            vec![int("strip", own_bus), text("plugin", plugin)],
        )?;
    }
    let inserts = s
        .mixer()?
        .strips
        .into_iter()
        .find(|st| st.id == own_bus)
        .map(|st| st.inserts)
        .unwrap_or_default();
    let (own_slot, own_ducker) = match inserts.as_slice() {
        [first, second] => (first.id, second.id),
        _ => return Err(bad("the fixture's inserts were not made")),
    };
    wait_live(&s, own_slot)?;
    wait_live(&s, own_ducker)?;
    s.run_mixer(
        "mixer.new_group".into(),
        vec![
            text("strips", &own_bus.to_string()),
            text("name", "Fixture Group"),
        ],
    )?;
    s.run_mixer(
        "mixer.new_vca".into(),
        vec![
            text("strips", &own_bus.to_string()),
            text("name", "Fixture VCA"),
        ],
    )?;
    let m = s.mixer()?;
    let own_group = m.groups.first().map(|g| g.id);
    let own_vca = m.vcas.first().map(|v| v.id);
    let own_group = own_group.ok_or_else(|| bad("the fixture's group was not made"))?;
    let own_vca = own_vca.ok_or_else(|| bad("the fixture's VCA was not made"))?;
    s.run_creative(
        "automation.write".into(),
        vec![
            int("seq", seq),
            text("target", &format!("fader:{own_bus}")),
            int("start", 0),
            int("end", 8 * Q as u64),
            text("points", &format!("0:-6 {}:0", 4 * Q)),
        ],
    )?;
    // Three points on a line: the middle one can go (`automation.thin`).
    s.run_creative(
        "automation.write".into(),
        vec![
            int("seq", seq),
            text("target", &format!("pan:{own_bus}")),
            int("start", 0),
            int("end", 8 * Q as u64),
            text("points", &format!("0:0 {}:10 {}:20", 2 * Q, 4 * Q)),
        ],
    )?;
    let own_audio_2 = new_track(&s, seq, TrackKindRow::Audio)?;
    // Gap slice Task 12: a drum track with two rows, and a track with two
    // takes, the second playing and holding the notes.
    let own_drum = new_track(&s, seq, TrackKindRow::Instrument)?;
    let drum = |edit| EditCommand::Drum { edit };
    s.edit(
        drum(crate::drum::DrumEdit::MarkLane {
            seq,
            lane: own_drum,
            drum: true,
        }),
        None,
    )?;
    for (name, note) in [("Kick", 36), ("Snare", 38)] {
        s.edit(
            drum(crate::drum::DrumEdit::AddRow {
                seq,
                lane: own_drum,
                name: name.into(),
                note,
                dest: None,
            }),
            None,
        )?;
    }
    let own_drum_row = s
        .drum_lanes(seq)?
        .into_iter()
        .find(|l| l.lane == own_drum)
        .and_then(|l| l.rows.first().map(|r| r.id))
        .ok_or_else(|| bad("the fixture's drum row was not made"))?;
    let own_takes = new_track(&s, seq, TrackKindRow::Instrument)?;
    s.edit(
        EditCommand::Lane {
            edit: crate::edit::LaneEdit::AddTake {
                seq,
                lane: own_takes,
                name: "Take 2".into(),
            },
        },
        None,
    )?;
    add_notes(&s, seq, own_takes)?;
    let take_ids: Vec<u64> = s
        .lanes(seq)?
        .into_iter()
        .find(|l| l.id == own_takes)
        .map(|l| l.takes.iter().map(|t| t.id).collect())
        .unwrap_or_default();
    let (own_first_take, own_take) = match take_ids.as_slice() {
        [first, second] => (*first, *second),
        _ => return Err(bad("the fixture's track has no two takes")),
    };
    // MIDI regions Task 19: a second region on the playing take, to join.
    s.edit(
        EditCommand::Region {
            edit: crate::edit::RegionEdit::Insert {
                seq,
                lane: own_takes,
                tick: 8 * Q,
                length: 4 * Q,
                name: None,
                events: vec![],
            },
        },
        None,
    )?;
    let own_take_regions = match s
        .lane_events(seq, own_takes)?
        .events
        .iter()
        .filter(|e| e.kind == EventKindRow::MidiRegion)
        .map(|e| e.id)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [first, second] => [*first, *second],
        _ => return Err(bad("the fixture's take has no two regions")),
    };
    let own_synth_midi = new_track(&s, seq, TrackKindRow::Midi)?;
    // Gap slice Task 14: a reference on a track of its own, and two
    // overlapping regions whose later one starts with a crossfade.
    let own_ref_track = new_track(&s, seq, TrackKindRow::Midi)?;
    s.edit(
        EditCommand::Reference {
            edit: crate::edit::ReferenceEdit::Insert {
                seq,
                lane: own_ref_track,
                tick: 0,
                target: second_seq,
                length: None,
                loop_count: 1,
                transpose: 0,
            },
        },
        None,
    )?;
    let own_reference = s
        .lane_events(seq, own_ref_track)?
        .events
        .into_iter()
        .find(|e| e.kind == EventKindRow::Reference)
        .map(|e| e.id)
        .ok_or_else(|| bad("the fixture's reference was not made"))?;
    let own_crossfade_audio = new_track(&s, seq, TrackKindRow::Audio)?;
    add_region_at(&s, seq, own_crossfade_audio, media, 0)?;
    let own_crossfade_region = add_region_at(&s, seq, own_crossfade_audio, media, 4 * Q)?;
    s.edit(
        EditCommand::Audio {
            edit: AudioEdit::Crossfade {
                event: own_crossfade_region,
                length: crate::edit::CrossfadeLengthRow::Frames { frames: 480 },
                shape: FadeShapeRow::EqualPower,
            },
        },
        None,
    )?;
    // Plugin-suite Task 6: a bus with a built-in effect, for
    // `mixer.load_preset`.
    let made = new_strips(&s, || s.add_bus("Fixture Effects".into()).map(|_| ()))?;
    let own_effects_bus = *made
        .first()
        .ok_or_else(|| bad("the fixture's effects bus was not made"))?;
    s.add_insert(
        own_effects_bus,
        None,
        crate::snapshot::PluginRefRow {
            format: crate::snapshot::PluginFormatTag::Builtin,
            id: "compressor".into(),
            name: "Compressor".into(),
            vendor: "VizDAW".into(),
            version: "1".into(),
        },
    )?;
    let own_builtin = s
        .mixer()?
        .strips
        .into_iter()
        .find(|st| st.id == own_effects_bus)
        .and_then(|st| st.inserts.first().map(|i| i.id))
        .ok_or_else(|| bad("the fixture's built-in insert was not made"))?;
    wait_live(&s, own_builtin)?;
    let own_looper = add_looper(&s, seq, own_media)?;
    let own_pattern_track = new_track(&s, seq, TrackKindRow::Instrument)?;
    let (own_pattern, own_pattern_rows) = add_pattern(&s, seq, own_pattern_track)?;
    s.co_producer_leave();
    s.co_producer_end()?;
    // An empty request's copy stores the running inserts' states, as
    // every later request's copy will: a preview made before its enter
    // then has them too.
    s.co_producer_begin("fixture states".into())?;
    s.co_producer_enter(STAMP.into())?;
    s.co_producer_leave();
    s.co_producer_end()?;
    let synth_dest = s
        .lanes(seq)?
        .into_iter()
        .find(|l| l.id == own_midi)
        .and_then(|l| l.midi_dest)
        .ok_or_else(|| bad("Co-Producer's instrument track plays nothing"))?;
    let (midi_file, midi_file_guard) = write_midi_file()?;
    Ok((
        s,
        Fixture {
            seq,
            composers_audio,
            composers_region,
            composers_midi,
            own_midi,
            own_audio,
            own_region,
            own_media,
            composers_strip,
            own_bus,
            synth_dest,
            output,
            own_slot,
            own_ducker,
            own_group,
            own_vca,
            own_audio_2,
            midi_file,
            midi_file_guard,
            referenced_seq,
            own_drum,
            own_drum_row,
            own_takes,
            own_first_take,
            own_take,
            ext_dest,
            own_synth_midi,
            second_seq,
            composers_reference,
            own_reference,
            own_crossfade_audio,
            own_crossfade_region,
            own_midi_region,
            composers_midi_region,
            own_take_regions,
            own_effects_bus,
            own_builtin,
            own_looper,
            own_pattern_track,
            own_pattern,
            own_pattern_rows,
        },
    ))
}

/// One planned command per translated id, on the fixture `fx`: the single
/// home of every "preview equals apply" case (gap slice spec §10).
pub fn cases(fx: &Fixture) -> Vec<(&'static str, Vec<PlannedRow>)> {
    let seq = int("seq", fx.seq);
    let track = |lane: u64| vec![seq.clone(), int("lane", lane)];
    let strip = |id: u64| int("strip", id);
    let bus = fx.own_bus.to_string();
    let pattern = || int("region", fx.own_pattern);
    let [kick, snare, hat] = fx.own_pattern_rows;
    let row = |id: u64| vec![pattern(), int("row", id)];
    let notes = |more: Vec<ControlArg>| {
        let mut args = vec![seq.clone(), text("lanes", &fx.own_midi.to_string())];
        args.extend(more);
        args
    };
    let fader = format!("fader:{}", fx.own_bus);
    let region = int("event", fx.own_region);
    let one = |id: &'static str, args: Vec<ControlArg>| (id, vec![planned(id, args)]);
    let drum_row = vec![
        seq.clone(),
        int("lane", fx.own_drum),
        int("row", fx.own_drum_row),
    ];
    let take = |t: u64| vec![seq.clone(), int("lane", fx.own_takes), int("take", t)];
    let ext = || int("dest", fx.ext_dest);
    let looper = |loop_: u64, more: Vec<ControlArg>| {
        let mut args = vec![int("slot", fx.own_looper), int("loop", loop_)];
        args.extend(more);
        args
    };
    vec![
        one("track.rename", {
            let mut a = track(fx.own_midi);
            a.push(text("name", "Lead"));
            a
        }),
        one("track.delete", track(fx.own_audio)),
        one(
            "mixer.set_colour",
            vec![strip(fx.own_bus), text("colour", "teal")],
        ),
        one("modify.quantize_notes", notes(vec![text("grid", "1/16")])),
        one("modify.transpose_notes", notes(vec![int("semitones", 3)])),
        one(
            "modify.velocity_notes",
            notes(vec![text("op", "set"), int("amount", 90)]),
        ),
        one("modify.move_notes", notes(vec![int("ticks", 240)])),
        one(
            "modify.length_notes",
            notes(vec![text("op", "scale"), int("amount", 50)]),
        ),
        one(
            "modify.humanize_notes",
            notes(vec![
                int("timing_ticks", 30),
                int("velocity", 8),
                int("seed", 5),
            ]),
        ),
        one("modify.thin_notes", notes(vec![int("keep_every", 2)])),
        one(
            "marker.rename",
            vec![seq.clone(), int("index", 1), text("name", "Chorus")],
        ),
        one("marker.remove", vec![seq.clone(), int("index", 1)]),
        one(
            "mixer.new_bus",
            vec![strip(fx.composers_strip), text("name", "Verb")],
        ),
        one(
            "mixer.set_strip",
            vec![strip(fx.own_bus), text("gain_db", "-3"), int("pan", 20)],
        ),
        one(
            "mixer.set_output",
            vec![strip(fx.composers_strip), int("bus", fx.own_bus)],
        ),
        one(
            "mixer.add_send",
            vec![
                strip(fx.composers_strip),
                int("bus", fx.own_bus),
                text("level_db", "-6"),
            ],
        ),
        one(
            "mixer.set_send",
            vec![
                strip(fx.composers_strip),
                int("index", 1),
                text("level_db", "-12"),
            ],
        ),
        one(
            "mixer.remove_send",
            vec![strip(fx.composers_strip), int("index", 1)],
        ),
        one(
            "mixer.add_insert",
            vec![strip(fx.own_bus), text("plugin", GAIN)],
        ),
        one("mixer.remove_insert", vec![int("slot", fx.own_slot)]),
        one(
            "mixer.move_insert",
            vec![int("slot", fx.own_slot), int("index", 2)],
        ),
        one(
            "mixer.set_bypass",
            vec![int("slot", fx.own_slot), flag("bypass", true)],
        ),
        one(
            "mixer.set_eq",
            vec![strip(fx.own_bus), text("plugin", GAIN)],
        ),
        one(
            "mixer.set_param",
            vec![
                int("slot", fx.own_slot),
                int("param", 0),
                text("value", "1"),
            ],
        ),
        one("mixer.remove_bus", vec![strip(fx.own_bus)]),
        one("track.set_instrument", {
            let mut a = track(fx.composers_midi);
            a.push(text("plugin", "built-in-synth"));
            a
        }),
        one(
            "automation.write",
            vec![
                seq.clone(),
                text("target", &fader),
                int("start", 0),
                int("end", 4 * Q as u64),
                text("points", &format!("0:-12 {}:-3", 2 * Q)),
            ],
        ),
        one(
            "automation.set_shape",
            vec![
                seq.clone(),
                text("target", &fader),
                int("start", 0),
                int("end", 8 * Q as u64),
                text("shape", "ease_in"),
            ],
        ),
        one(
            "automation.thin",
            vec![
                seq.clone(),
                text("target", &format!("pan:{}", fx.own_bus)),
                int("start", 0),
                int("end", 8 * Q as u64),
                text("amount", "high"),
            ],
        ),
        one("region.set_fade_shape", {
            let mut a = track(fx.own_audio);
            a.extend([
                int("event", fx.own_region),
                text("fade", "in"),
                text("shape", "s_curve"),
            ]);
            a
        }),
        one(
            "destination.set_sound",
            vec![int("dest", fx.synth_dest), text("sound", "pad")],
        ),
        one("lane.set_output", {
            let mut a = track(fx.own_audio);
            a.push(int("output", fx.output));
            a
        }),
        one(
            "mixer.new_group",
            vec![
                text("strips", &fx.composers_strip.to_string()),
                text("name", "Keys"),
            ],
        ),
        one(
            "mixer.rename_group",
            vec![int("group", fx.own_group), text("name", "Room")],
        ),
        one(
            "mixer.set_group_colour",
            vec![int("group", fx.own_group), text("colour", "blue")],
        ),
        one(
            "mixer.add_to_group",
            vec![
                int("group", fx.own_group),
                text("strips", &fx.composers_strip.to_string()),
            ],
        ),
        one(
            "mixer.remove_from_group",
            vec![int("group", fx.own_group), text("strips", &bus)],
        ),
        one(
            "mixer.set_group_links",
            vec![int("group", fx.own_group), flag("mute", false)],
        ),
        one("mixer.delete_group", vec![int("group", fx.own_group)]),
        one(
            "mixer.new_vca",
            vec![
                text("strips", &fx.composers_strip.to_string()),
                text("name", "Rhythm"),
            ],
        ),
        one(
            "mixer.rename_vca",
            vec![int("vca", fx.own_vca), text("name", "Glue")],
        ),
        one(
            "mixer.set_vca_colour",
            vec![int("vca", fx.own_vca), text("colour", "pink")],
        ),
        one(
            "mixer.assign_vca",
            vec![
                int("vca", fx.own_vca),
                text("strips", &fx.composers_strip.to_string()),
            ],
        ),
        one(
            "mixer.unassign_vca",
            vec![int("vca", fx.own_vca), text("strips", &bus)],
        ),
        one(
            "mixer.set_vca",
            vec![int("vca", fx.own_vca), text("gain_db", "-4")],
        ),
        one("mixer.delete_vca", vec![int("vca", fx.own_vca)]),
        one(
            "transport.set_loop_range",
            vec![seq.clone(), int("start", 0), int("end", 16 * Q as u64)],
        ),
        one("transport.clear_loop_range", vec![seq.clone()]),
        one(
            "transport.insert_tempo",
            vec![seq.clone(), int("tick", 8 * Q as u64), text("bpm", "100")],
        ),
        one(
            "transport.insert_meter",
            vec![seq.clone(), int("tick", 8 * Q as u64), text("meter", "3/4")],
        ),
        one("track.set_flags", {
            let mut a = track(fx.own_midi);
            a.extend([flag("mute", true), flag("solo", true)]);
            a
        }),
        one(
            "mixer.rename_strip",
            vec![strip(fx.own_bus), text("name", "Room")],
        ),
        one("lane.set_destination", {
            let mut a = track(fx.composers_midi);
            a.push(int("destination", fx.synth_dest));
            a
        }),
        one("lane.set_play_quantize", {
            let mut a = track(fx.own_midi);
            a.push(text("grid", "1/16"));
            a
        }),
        one("lane.set_play_shift", {
            let mut a = track(fx.own_midi);
            a.push(int("ticks", 120));
            a
        }),
        one(
            "region.set_gain",
            vec![region.clone(), text("gain_db", "-3")],
        ),
        one("region.rename", vec![region.clone(), text("name", "Lead")]),
        one(
            "region.move",
            vec![
                region.clone(),
                int("tick", 4 * Q as u64),
                int("lane", fx.own_audio_2),
            ],
        ),
        one(
            "region.copy",
            vec![
                region.clone(),
                int("tick", 4 * Q as u64),
                int("lane", fx.own_audio_2),
            ],
        ),
        one(
            "region.trim",
            vec![
                region.clone(),
                int("start_frames", 24_000),
                int("length_frames", 96_000),
            ],
        ),
        one(
            "region.split",
            vec![region.clone(), int("tick", 2 * Q as u64)],
        ),
        one("region.delete", vec![region.clone()]),
        one(
            "region.set_fades",
            vec![region, int("fade_in_ms", 10), int("fade_out_ms", 0)],
        ),
        one(
            "region.mute",
            vec![int("event", fx.own_midi_region), flag("mute", true)],
        ),
        one("region.create", {
            let mut a = track(fx.own_synth_midi);
            a.extend([int("bar", 3), int("bars", 2), text("name", "Verse")]);
            a
        }),
        one(
            "region.loop",
            vec![int("event", fx.own_midi_region), text("loop", "4")],
        ),
        one(
            "region.join",
            vec![text(
                "events",
                &format!("{},{}", fx.own_take_regions[0], fx.own_take_regions[1]),
            )],
        ),
        one("midi.write_notes", {
            let mut a = track(fx.own_midi);
            a.push(text("notes", &format!("0:72:{Q}:100;{Q}:74:{Q}:90")));
            a
        }),
        one("midi.delete_notes", {
            let mut a = track(fx.own_midi);
            a.extend([int("start", 0), int("end", 2 * Q as u64)]);
            a
        }),
        one("midi.move_notes", {
            let mut a = track(fx.own_midi);
            a.extend([
                int("start", 0),
                int("end", 4 * Q as u64),
                int("ticks", 960),
                int("semitones", 2),
            ]);
            a
        }),
        one("midi.set_notes", {
            let mut a = track(fx.own_midi);
            a.extend([
                int("start", 0),
                int("end", 4 * Q as u64),
                int("velocity", 90),
                int("length", 960),
                flag("mute", true),
                int("channel", 2),
            ]);
            a
        }),
        one("midi.write_controller", {
            let mut a = track(fx.own_midi);
            a.extend([
                text("kind", "cc"),
                int("number", 1),
                text("points", &format!("0:0;{Q}:64;{}:127", 2 * Q)),
            ]);
            a
        }),
        one("file.import_midi", {
            let mut a = vec![text("path", &fx.midi_file)];
            a.extend(track(fx.own_midi));
            a.push(int("tick", 4 * Q as u64));
            a
        }),
        one("sequence.rename", vec![seq.clone(), text("name", "Verse")]),
        one("sequence.delete", vec![int("seq", fx.referenced_seq)]),
        one(
            "sequence.set_comment",
            vec![seq.clone(), text("text", "rough")],
        ),
        one(
            "sequence.set_key_slot",
            vec![seq.clone(), text("key", "3"), text("modifiers", "ctrl+opt")],
        ),
        one(
            "transport.set_tempo",
            vec![
                seq.clone(),
                int("index", 1),
                text("bpm", "96"),
                text("shape", "s_curve"),
            ],
        ),
        one(
            "transport.set_meter",
            vec![seq.clone(), int("index", 1), text("meter", "3/4")],
        ),
        one("transport.remove_tempo", vec![seq.clone(), int("index", 1)]),
        one("transport.remove_meter", vec![seq.clone(), int("index", 1)]),
        one(
            "marker.move",
            vec![seq.clone(), int("index", 1), int("tick", 32 * Q as u64)],
        ),
        one(
            "drum.add_row",
            vec![
                seq.clone(),
                int("lane", fx.own_drum),
                text("name", "Hat"),
                int("pitch", 42),
            ],
        ),
        one("drum.rename_row", {
            let mut a = drum_row.clone();
            a.push(text("name", "Kick 2"));
            a
        }),
        one("drum.set_row_note", {
            let mut a = drum_row.clone();
            a.push(int("pitch", 35));
            a
        }),
        one("drum.split_row", drum_row.clone()),
        one("drum.remove_row", drum_row),
        one("track.choose_take", take(fx.own_first_take)),
        one("track.rename_take", {
            let mut a = take(fx.own_take);
            a.push(text("name", "Best"));
            a
        }),
        one("track.delete_take", take(fx.own_take)),
        one("lane.set_input", {
            let mut a = track(fx.own_audio);
            a.extend([
                text("kind", "audio"),
                int("channel", 2),
                flag("stereo", true),
            ]);
            a
        }),
        one("lane.set_monitor", {
            let mut a = track(fx.own_audio);
            a.push(text("mode", "input"));
            a
        }),
        one("lane.set_input_fx", {
            let mut a = track(fx.own_midi);
            a.push(text(
                "chain",
                r#"[{"kind": {"transpose": {"semitones": 12}}}]"#,
            ));
            a
        }),
        one("lane.set_fx_acts_on", {
            let mut a = track(fx.own_midi);
            a.push(text("acts_on", "playback"));
            a
        }),
        one("lane.set_mpe", {
            let mut a = track(fx.own_midi);
            a.extend([text("zone", "lower"), int("members", 8)]);
            a
        }),
        one("lane.track_synth", {
            let mut a = track(fx.own_synth_midi);
            a.extend([int("channel", 3), flag("stereo", true)]);
            a
        }),
        one(
            "destination.set_return_latency",
            vec![ext(), text("ms", "12")],
        ),
        one(
            "destination.set_midi_mix",
            vec![ext(), int("volume", 90), int("pan", 40), flag("mute", true)],
        ),
        one(
            "destination.set_mpe",
            vec![ext(), text("zone", "upper"), int("bend_range", 24)],
        ),
        one(
            "destination.add_midi",
            vec![
                text("name", "Second Synth"),
                text("port", core_engine::offline::FAKE_SYNTH_PORT),
                int("channel", 2),
            ],
        ),
        one(
            "destination.edit_midi",
            vec![
                ext(),
                text("name", "Hardware Lead"),
                text("port", core_engine::offline::FAKE_SYNTH_PORT),
                int("channel", 3),
            ],
        ),
        one(
            "region.remove_fades",
            vec![text("events", &fx.own_region.to_string())],
        ),
        one("region.crossfade", {
            let mut a = track(fx.own_crossfade_audio);
            a.extend([
                int("event", fx.own_crossfade_region),
                text("length_ms", "20"),
                text("shape", "linear"),
            ]);
            a
        }),
        one("region.remove_crossfade", {
            let mut a = track(fx.own_crossfade_audio);
            a.push(int("event", fx.own_crossfade_region));
            a
        }),
        one(
            "sequence.make_reference",
            vec![
                seq.clone(),
                text("lanes", &fx.own_midi.to_string()),
                int("start", 0),
                int("end", 2 * Q as u64),
            ],
        ),
        one(
            "sequence.set_reference",
            vec![
                int("event", fx.own_reference),
                int("length", 8 * Q as u64),
                int("loop_count", 2),
                int("transpose", 3),
            ],
        ),
        one(
            "sequence.make_private_copy",
            vec![int("event", fx.own_reference)],
        ),
        one("sequence.flatten", vec![int("event", fx.own_reference)]),
        one(
            "sequence.re_point",
            vec![
                int("event", fx.own_reference),
                int("target", fx.referenced_seq),
            ],
        ),
        one(
            "media.rename",
            vec![int("media", fx.own_media), text("name", "Lead Take")],
        ),
        one("media.remove", vec![int("media", fx.own_media)]),
        one(
            "file.set_song_info",
            vec![
                text("title", "Fixture Song"),
                text("artist", "Fixture Band"),
            ],
        ),
        one(
            "transport.set_click",
            vec![
                flag("on", true),
                text("level_db", "-12"),
                text("mode", "record_only"),
            ],
        ),
        one(
            "mixer.set_sidechain",
            vec![
                int("slot", fx.own_ducker),
                text("source", &fx.composers_strip.to_string()),
            ],
        ),
        one(
            "mixer.replace_insert",
            vec![int("slot", fx.own_slot), text("plugin", DUCKER)],
        ),
        // Every strip, the composer's too: the sheet asks, and the real
        // run takes the app's own handler's `all`.
        one(
            "automation.set_mode",
            vec![text("strips", "all"), text("mode", "touch")],
        ),
        // Plugin-suite Task 6: every value of a factory preset, one step.
        one(
            "mixer.load_preset",
            vec![int("slot", fx.own_builtin), text("preset", "Drum Smash")],
        ),
        one("looper.undo_layer", looper(1, vec![])),
        one("looper.redo_layer", looper(1, vec![])),
        one("looper.reverse", looper(1, vec![])),
        one("looper.half", looper(1, vec![])),
        one(
            "looper.set_length",
            looper(2, vec![text("unit", "beats"), int("count", 6)]),
        ),
        one("looper.set_level", looper(1, vec![text("db", "-3.5")])),
        one(
            "looper.set_option",
            vec![
                int("slot", fx.own_looper),
                text("option", "stop_at"),
                text("value", "fade"),
            ],
        ),
        one(
            "looper.set_output",
            looper(1, vec![text("to", "bus"), int("bus", fx.own_effects_bus)]),
        ),
        one(
            "pattern.create",
            vec![
                int("track", fx.own_synth_midi),
                int("tick", 0),
                int("length", 4 * Q as u64),
            ],
        ),
        one("pattern.set_steps", {
            let mut a = row(snare);
            a.push(text("steps", ". . . . 100 . . . . . . . 90x2 . . ."));
            a
        }),
        one("pattern.set_row", {
            let mut a = row(hat);
            a.extend([int("steps", 12), text("size", "1/8T")]);
            a
        }),
        one("pattern.add_row", vec![pattern(), int("note", 39)]),
        one("pattern.remove_row", row(hat)),
        one("pattern.row_up", row(snare)),
        one("pattern.row_down", row(kick)),
        one("pattern.spread", {
            let mut a = row(snare);
            a.push(int("hits", 5));
            a
        }),
        one("pattern.turn", {
            let mut a = row(kick);
            a.push(int("by", 2));
            a
        }),
        one("pattern.set_swing", vec![pattern(), int("swing", 58)]),
        one("pattern.to_notes", vec![pattern()]),
        one(
            "pattern.from_notes",
            vec![int("region", fx.own_midi_region)],
        ),
    ]
}

/// The region edits on a MIDI region (MIDI regions Task 17), beside
/// [`cases`]' one case per id: a move onto another MIDI track, a trim in
/// ticks, a split, a mute, an empty region made at a bar and a loop
/// until the next region (Task 18). The GPUI parity harness runs them as
/// it runs [`cases`].
pub fn midi_region_cases(fx: &Fixture) -> Vec<(&'static str, Vec<PlannedRow>)> {
    let region = || int("event", fx.own_midi_region);
    let one = |id: &'static str, args: Vec<ControlArg>| (id, vec![planned(id, args)]);
    vec![
        one(
            "region.move",
            vec![
                region(),
                int("tick", 8 * Q as u64),
                int("lane", fx.own_synth_midi),
            ],
        ),
        one(
            "region.copy",
            vec![
                region(),
                int("tick", 8 * Q as u64),
                int("lane", fx.own_synth_midi),
            ],
        ),
        one(
            "region.trim",
            vec![region(), int("tick", 0), int("length_ticks", 2 * Q as u64)],
        ),
        one("region.split", vec![region(), int("tick", 2 * Q as u64)]),
        one("region.mute", vec![region(), flag("mute", true)]),
        one(
            "region.create",
            vec![int("seq", fx.seq), int("lane", fx.own_midi), int("bar", 5)],
        ),
        one("region.loop", vec![region(), text("loop", "until_next")]),
    ]
}

/// The built-in effect edits (plugin-suite Task 7), beside [`cases`]'
/// one case per id: a built-in Reverb added to Co-Producer's bus, and a
/// preset loaded on the fixture's built-in Compressor. The GPUI parity
/// harness runs them as it runs [`cases`].
pub fn builtin_cases(fx: &Fixture) -> Vec<(&'static str, Vec<PlannedRow>)> {
    let one = |id: &'static str, args: Vec<ControlArg>| (id, vec![planned(id, args)]);
    vec![
        one(
            "mixer.add_insert",
            vec![int("strip", fx.own_bus), text("plugin", "builtin:reverb")],
        ),
        one(
            "mixer.load_preset",
            vec![int("slot", fx.own_builtin), text("preset", "Gentle Bus")],
        ),
    ]
}
