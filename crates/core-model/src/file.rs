//! The `.vizdaw` package: `project.json`, `Media/` and `Autosave/`.
//!
//! `project.json` is `{ "format": "vizdaw-project", "version": 20,
//! "document": { … } }`. Loading migrates older versions step by step,
//! refuses newer ones, rejects unknown fields and runs every integrity
//! check. Saving writes a temporary file, syncs it, renames it over the old
//! file and syncs the directory.

use crate::document::Document;
use crate::error::{ModelError, Result};
use crate::format::AudioFormat;
use crate::groups::MAX_VCAS;
use crate::history::Timestamp;
use crate::ids::PluginInstanceId;
use crate::mixer::{PluginRef, PluginSlot};
use crate::rules::validate;
use crate::state::{STATE_DIR, blob_file_name, parse_blob_file_name, try_states_in_json};
use crate::tempo::TempoMap;
use crate::time::Tick;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The `format` tag.
pub const FORMAT: &str = "vizdaw-project";
/// The version this build writes.
pub const VERSION: u64 = 20;
/// The oldest version this build can migrate from.
pub const FIRST_VERSION: u64 = 1;
/// The project file name inside a package.
pub const PROJECT_FILE: &str = "project.json";

/// A migration from version N to N+1, on raw JSON.
pub type Migration = fn(Value) -> Result<Value>;

/// Migrations indexed by `from - FIRST_VERSION`.
pub const MIGRATIONS: &[Migration] = &[
    migrate_v1_to_v2,
    migrate_v2_to_v3,
    migrate_v3_to_v4,
    migrate_v4_to_v5,
    migrate_v5_to_v6,
    migrate_v6_to_v7,
    migrate_v7_to_v8,
    migrate_v8_to_v9,
    migrate_v9_to_v10,
    migrate_v10_to_v11,
    migrate_v11_to_v12,
    migrate_v12_to_v13,
    migrate_v13_to_v14,
    migrate_v14_to_v15,
    migrate_v15_to_v16,
    migrate_v16_to_v17,
    migrate_v17_to_v18,
    migrate_v18_to_v19,
    migrate_v19_to_v20,
];

/// The project rate a migrated project gets (5a Ruling 2): the most
/// common media rate (the first item's on a tie), or 48 kHz when there is
/// no media or that rate is not an allowed project rate.
fn majority_rate(rates: &[u64]) -> u64 {
    let mut best: Option<(u64, usize)> = None;
    for r in rates {
        let n = rates.iter().filter(|x| *x == r).count();
        if best.is_none_or(|(_, m)| n > m) {
            best = Some((*r, n));
        }
    }
    best.map(|(r, _)| r)
        .filter(|r| u32::try_from(*r).is_ok_and(|r| AudioFormat::RATES.contains(&r)))
        .unwrap_or(u64::from(AudioFormat::DEFAULT.sample_rate))
}

/// A fade of `ticks` from `start` under `tempo`, in frames at `rate`.
fn fade_frames(tempo: &TempoMap, start: i64, ticks: i64, rate: f64) -> u64 {
    let s = tempo.tick_to_seconds(Tick(start));
    let e = tempo.tick_to_seconds(Tick(start.saturating_add(ticks.max(0))));
    // Float-to-int `as` saturates (and maps NaN to 0).
    ((e - s) * rate).round().max(0.0) as u64
}

/// Version 19 → 20 (hide and lock): a track gains optional `hidden` and
/// `locked`. A song without them is unchanged. The bump makes an older
/// build refuse a version-20 song with its `NewerFormat` message rather
/// than an unknown-field error.
pub fn migrate_v19_to_v20(v: Value) -> Result<Value> {
    Ok(v)
}

/// Version 18 → 19 (step sequencer): a MIDI region gains an optional
/// `pattern`, and the counters `step_row` once a pattern's row was made. A
/// song without them is unchanged. The bump makes an older build refuse a
/// version-19 song with its `NewerFormat` message rather than an
/// unknown-field error.
pub fn migrate_v18_to_v19(v: Value) -> Result<Value> {
    Ok(v)
}

/// Version 17 → 18 (looper): a looper's plug-in slot gains optional
/// `looper`, its loops, and a media item may have the origin `looped`. A
/// song without them is unchanged. The bump makes an older build refuse a
/// version-18 song with its `NewerFormat` message rather than an
/// unknown-field error.
pub fn migrate_v17_to_v18(v: Value) -> Result<Value> {
    Ok(v)
}

/// Version 16 → 17 (built-in plug-ins): a plug-in slot may hold the
/// `builtin` format, and a song without one is unchanged. The bump makes
/// an older build refuse a version-17 song with its `NewerFormat` message
/// rather than an unknown-variant error.
pub fn migrate_v16_to_v17(v: Value) -> Result<Value> {
    Ok(v)
}

/// Version 15 → 16 (MIDI regions): every take's loose MIDI and text
/// events are grouped by [`SILENCE_GAP`](crate::midi_region::SILENCE_GAP)
/// into MIDI regions named after the lane (none when region name rules
/// refuse the lane's name, e.g. an empty or blank one) that own them, with [`wrap_loose`](crate::midi_region::wrap_loose).
/// Every take is grouped, active or not. The new regions take event IDs
/// from `counters.event`, which moves past them, and are written in
/// `(tick, id)` order among the take's events.
pub fn migrate_v15_to_v16(mut v: Value) -> Result<Value> {
    use crate::event::Event;
    use crate::ids::EventId;
    let Some(doc) = v.get_mut("document") else {
        return Ok(v);
    };
    let mut next = doc
        .get("counters")
        .and_then(|c| c.get("event"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let seqs = doc.get_mut("sequences").and_then(Value::as_array_mut);
    for s in seqs.into_iter().flatten() {
        let lanes = s.get_mut("lanes").and_then(Value::as_array_mut);
        for l in lanes.into_iter().flatten() {
            let name = l
                .get("name")
                .and_then(Value::as_str)
                .and_then(crate::midi_region::region_name_for);
            let takes = l.get_mut("takes").and_then(Value::as_array_mut);
            for t in takes.into_iter().flatten() {
                let Some(raw) = t.get_mut("events") else {
                    continue;
                };
                let mut events: Vec<Event> = serde_json::from_value(raw.take()).map_err(corrupt)?;
                let mut alloc = || {
                    let id = EventId(next);
                    next += 1;
                    id
                };
                crate::midi_region::wrap_loose(&mut events, name.clone(), &mut alloc);
                events.sort_by_key(Event::key);
                *raw = serde_json::to_value(events).map_err(corrupt)?;
            }
        }
    }
    if let Some(c) = doc.get_mut("counters").and_then(Value::as_object_mut) {
        c.insert("event".into(), Value::from(next));
    }
    Ok(v)
}

/// Version 14 → 15 (MIDI effects on playback): lanes gain an optional
/// `acts_on`, and a lane without one acts on input, as it did, and the
/// chain gains a Euclidean kind, so the document is unchanged. The bump
/// makes an older build refuse a version-15 project with its `NewerFormat`
/// message rather than an unknown-field error.
pub fn migrate_v14_to_v15(v: Value) -> Result<Value> {
    Ok(v)
}

/// Version 13 → 14 (automation curves): a tempo point's `ramp` flag becomes
/// a `shape`, `"straight"` for true and `"hold"` for false. An automation
/// event gains an optional `shape`, and one without it is straight, as it
/// was, so those need nothing. The bump makes an older build refuse a
/// version-14 song with its `NewerFormat` message rather than an
/// unknown-field error.
pub fn migrate_v13_to_v14(mut v: Value) -> Result<Value> {
    let seqs = v
        .get_mut("document")
        .and_then(|d| d.get_mut("sequences"))
        .and_then(Value::as_array_mut);
    for s in seqs.into_iter().flatten() {
        if let Some(t) = s.get_mut("tempo") {
            tempo_ramps_to_shapes(t);
        }
    }
    Ok(v)
}

/// Turns each `"ramp": bool` of a raw tempo map into a `"shape"`.
fn tempo_ramps_to_shapes(tempo: &mut Value) {
    let points = tempo.get_mut("points").and_then(Value::as_array_mut);
    for p in points.into_iter().flatten() {
        let Some(obj) = p.as_object_mut() else {
            continue;
        };
        if let Some(ramp) = obj.remove("ramp") {
            let shape = if ramp.as_bool().unwrap_or(false) {
                "straight"
            } else {
                "hold"
            };
            obj.insert("shape".into(), Value::from(shape));
        }
    }
}

/// Version 12 → 13 (slice s88): a sequence gains an optional
/// `loop_range`, and one without it has no loop range, so the document is
/// unchanged. The bump makes an older build refuse a version-13 song with
/// its `NewerFormat` message rather than an unknown-field error.
pub fn migrate_v12_to_v13(v: Value) -> Result<Value> {
    Ok(v)
}

/// Version 11 → 12 (host track H1 Task 1, owner ruling 2026-11-23): a
/// plug-in reference may have the format `vst3`, whose ID is the VST3
/// class ID. A version-11 file has none, so the document is unchanged.
/// Every song is written as version 12, with or without a VST3 slot
/// (writing the older version for songs without one would make the writer
/// track what each later version adds); the bump makes an older build
/// refuse a version-12 song with its `NewerFormat` message rather than an
/// unknown-variant error.
pub fn migrate_v11_to_v12(v: Value) -> Result<Value> {
    Ok(v)
}

/// Version 10 → 11 (plan groups-vcas Ruling 1): the mixer gains optional
/// `groups` (fader groups) and `vcas` (VCAs) lists and the counters
/// optional `group` and `vca` counters, each 1 when absent. A group or
/// VCA has an optional `co_producer` mark (owner, 2026-11-19); without it,
/// it is the composer's. A file without the lists has no groups and no
/// VCAs, so the document is unchanged. The
/// settings gain an optional `settings.click` (the metronome, Ruling 19):
/// absent, it is off at −6 dB in `play_and_record`. The bump makes an older build
/// refuse a version-11 project with its `NewerFormat` message rather than
/// an unknown-field error.
pub fn migrate_v10_to_v11(v: Value) -> Result<Value> {
    Ok(v)
}

/// Version 9 → 10 (plan 8b): tracks, strips, sends and plug-in slots gain
/// an optional `co_producer` mark, and one without it is unmarked, so the
/// document is unchanged. The bump makes an older build refuse a
/// version-10 project with its `NewerFormat` message rather than an
/// unknown-field error.
pub fn migrate_v9_to_v10(v: Value) -> Result<Value> {
    Ok(v)
}

/// Version 8 → 9 (plan 6c): audio regions gain an optional `crossfade`
/// flag, and a region without it has none, so the document is unchanged:
/// an overlap in an older project stays a hard takeover. The bump makes an
/// older build refuse a version-9 project with its `NewerFormat` message
/// rather than an unknown-field error.
pub fn migrate_v8_to_v9(v: Value) -> Result<Value> {
    Ok(v)
}

/// Version 7 → 8 (plan 6a): settings gain an optional `info` and
/// `project_id`, and audio regions an optional `name`; a file without them
/// has no song info, no ID and unnamed regions, so the document is
/// unchanged. The bump makes an older build refuse a version-8 project with
/// its `NewerFormat` message rather than an unknown-field error.
pub fn migrate_v7_to_v8(v: Value) -> Result<Value> {
    Ok(v)
}

/// Version 6 → 7 (plan 5g-2): lanes and destinations gain an optional `mpe`,
/// and one without it has MPE off, so the document is unchanged. The bump
/// makes an older build refuse a version-7 project with its `NewerFormat`
/// message rather than an unknown-field error.
pub fn migrate_v6_to_v7(v: Value) -> Result<Value> {
    Ok(v)
}

/// Version 5 → 6 (plan 5g-1b): destinations gain an optional `midi_mix`,
/// and a destination without one has the default mix, so the document is
/// unchanged. The bump makes an older build refuse a version-6 project with
/// its `NewerFormat` message rather than an unknown-field error.
pub fn migrate_v5_to_v6(v: Value) -> Result<Value> {
    Ok(v)
}

/// Version 4 → 5 (plan 5g-1 Ruling 18): lanes gain an optional `input_fx`,
/// and a lane without one has an empty chain, so the document is unchanged.
/// The bump makes an older build refuse a version-5 project with its
/// `NewerFormat` message rather than an unknown-field error.
pub fn migrate_v4_to_v5(v: Value) -> Result<Value> {
    Ok(v)
}

/// Version 3 → 4 (plan 7b Ruling 8): strips gain an optional EQ slot and
/// an optional colour, and a strip without them has none, so the document
/// is unchanged. The bump makes an older build refuse a version-4 project
/// with its `NewerFormat` message rather than an unknown-field error.
pub fn migrate_v3_to_v4(v: Value) -> Result<Value> {
    Ok(v)
}

/// Version 2 → 3 (sub-project 5 spec §4.1–§4.3, 5a Ruling 2): settings
/// gain `format` (int24 at the majority media rate), media items gain
/// `name` and `origin`, and region fades turn from ticks into frames at
/// the tempo in force at the region's start, clamped to the region.
pub fn migrate_v2_to_v3(mut v: Value) -> Result<Value> {
    let doc = v
        .get_mut("document")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| corrupt("missing document"))?;
    let mut rates: Vec<u64> = Vec::new();
    let mut media_rate: BTreeMap<u64, f64> = BTreeMap::new();
    if let Some(Value::Array(items)) = doc.get_mut("media") {
        for m in items.iter_mut() {
            let obj = m
                .as_object_mut()
                .ok_or_else(|| corrupt("media item is not an object"))?;
            let path = obj
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let (file, stem) = crate::document::MediaItem::file_parts(&path);
            obj.insert("name".into(), Value::from(stem));
            obj.insert(
                "origin".into(),
                json!({ "imported": { "original_name": file } }),
            );
            let rate = obj.get("sample_rate").and_then(Value::as_u64).unwrap_or(0);
            if let Some(id) = obj.get("id").and_then(Value::as_u64) {
                media_rate.insert(id, rate as f64);
            }
            rates.push(rate);
        }
    }
    let rate = majority_rate(&rates);
    doc.get_mut("settings")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| corrupt("missing settings"))?
        .insert(
            "format".into(),
            json!({ "sample_rate": rate, "depth": "int24" }),
        );
    if let Some(Value::Array(seqs)) = doc.get_mut("sequences") {
        for s in seqs.iter_mut() {
            let tempo: TempoMap = match s.get("tempo") {
                Some(t) => {
                    // An old map has `ramp` flags; read it in the current form.
                    let mut t = t.clone();
                    tempo_ramps_to_shapes(&mut t);
                    serde_json::from_value(t).map_err(corrupt)?
                }
                None => TempoMap::default(),
            };
            let Some(Value::Array(lanes)) = s.get_mut("lanes") else {
                continue;
            };
            for lane in lanes.iter_mut() {
                let Some(Value::Array(takes)) = lane.get_mut("takes") else {
                    continue;
                };
                for take in takes.iter_mut() {
                    let Some(Value::Array(events)) = take.get_mut("events") else {
                        continue;
                    };
                    for ev in events.iter_mut() {
                        migrate_region_fades(ev, &tempo, &media_rate);
                    }
                }
            }
        }
    }
    Ok(v)
}

/// One event of [`migrate_v2_to_v3`]: an audio region's fades to frames.
fn migrate_region_fades(ev: &mut Value, tempo: &TempoMap, media_rate: &BTreeMap<u64, f64>) {
    let tick = ev.get("tick").and_then(Value::as_i64).unwrap_or(0);
    let Some(body) = ev.get_mut("body").and_then(Value::as_object_mut) else {
        return;
    };
    if body.get("type").and_then(Value::as_str) != Some("audio_region") {
        return;
    }
    let rate = body
        .get("media")
        .and_then(Value::as_u64)
        .and_then(|m| media_rate.get(&m).copied())
        .unwrap_or(f64::from(AudioFormat::DEFAULT.sample_rate));
    let length = body.get("length").and_then(Value::as_u64).unwrap_or(0);
    let ticks = |name: &str, body: &serde_json::Map<String, Value>| {
        body.get(name)
            .and_then(|f| f.get("length"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    let fi = fade_frames(tempo, tick, ticks("fade_in", body), rate).min(length);
    let fo = fade_frames(tempo, tick, ticks("fade_out", body), rate).min(length - fi);
    for (name, frames) in [("fade_in", fi), ("fade_out", fo)] {
        if let Some(f) = body.get_mut(name).and_then(Value::as_object_mut) {
            f.remove("length");
            f.insert("length_frames".into(), Value::from(frames));
        }
    }
}

/// Version 1 → 2: each plugin instrument's `plugin_ref` string becomes a
/// `slot` holding `PluginRef::from_legacy(string)` with instance IDs 0, 1, …
/// in destination order; `counters` gains `strip` (0) and `plugin`. The
/// mixer is left out; loading derives it (Plan Ruling 6).
pub fn migrate_v1_to_v2(mut v: Value) -> Result<Value> {
    let doc = v
        .get_mut("document")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| corrupt("missing document"))?;
    let mut next = 0u64;
    if let Some(Value::Array(insts)) = doc.get_mut("instruments") {
        for d in insts.iter_mut() {
            let Some(p) = d.pointer_mut("/kind/plugin_instrument") else {
                continue;
            };
            let name = p
                .get("plugin_ref")
                .and_then(Value::as_str)
                .ok_or_else(|| corrupt("plugin_instrument without plugin_ref"))?
                .to_string();
            let slot = PluginSlot::new(PluginInstanceId(next), PluginRef::from_legacy(&name));
            *p = json!({ "slot": serde_json::to_value(slot).map_err(corrupt)? });
            next += 1;
        }
    }
    let counters = doc
        .get_mut("counters")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| corrupt("missing counters"))?;
    counters.insert("strip".into(), Value::from(0u64));
    counters.insert("plugin".into(), Value::from(next));
    Ok(v)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectFile {
    format: String,
    version: u64,
    document: Document,
}

#[derive(Serialize)]
struct ProjectFileRef<'a> {
    format: &'static str,
    version: u64,
    document: &'a Document,
}

fn corrupt(p: impl std::fmt::Display) -> ModelError {
    ModelError::Corrupt {
        problems: vec![p.to_string()],
    }
}

/// Serializes a document as pretty `project.json` text.
pub fn to_json(doc: &Document) -> Result<String> {
    serde_json::to_string_pretty(&ProjectFileRef {
        format: FORMAT,
        version: VERSION,
        document: doc,
    })
    .map_err(corrupt)
}

/// Runs `steps` to bring `value` from version `found` to `target`.
/// `steps[i]` migrates version `first + i` to `first + i + 1`.
pub fn run_migrations(
    mut value: Value,
    found: u64,
    target: u64,
    first: u64,
    steps: &[Migration],
) -> Result<Value> {
    if found < first {
        return Err(corrupt(format!("unsupported format version {found}")));
    }
    for v in found..target {
        let idx = usize::try_from(v - first).map_err(corrupt)?;
        let step = steps
            .get(idx)
            .ok_or_else(|| corrupt(format!("no migration from version {v}")))?;
        value = step(value)?;
        if let Some(obj) = value.as_object_mut() {
            obj.insert("version".into(), Value::from(v + 1));
        }
    }
    Ok(value)
}

/// Just the header, read without building the document.
#[derive(Deserialize)]
struct Header {
    format: Option<String>,
    version: Option<u64>,
}

/// Parses, migrates and validates `project.json` text.
pub fn from_json(text: &str) -> Result<Document> {
    from_json_noted(text).map(|(doc, _)| doc)
}

/// [`from_json`], with a line for each thing the load left out: past
/// [`MAX_VCAS`], the first VCAs by ID are kept and the rest dropped.
pub fn from_json_noted(text: &str) -> Result<(Document, Vec<String>)> {
    // Fast path: a current-version file deserializes in one pass.
    let mut file = match serde_json::from_str::<ProjectFile>(text) {
        Ok(f) if f.format == FORMAT && f.version == VERSION => f,
        _ => slow_path(text)?,
    };
    let mut notes = Vec::new();
    let had = file.document.mixer().vcas().len();
    let dropped = file.document.mixer_mut().keep_first_vcas(MAX_VCAS);
    if dropped > 0 {
        notes.push(too_many_vcas(had, dropped));
        let (tracks, points) = drop_missing_vca_automation(&mut file.document);
        if let Some(line) = vca_automation_left_out(tracks, points) {
            notes.push(line);
        }
    }
    crate::looper::settle_empty(&mut file.document);
    disarm_hidden_and_locked(&mut file.document);
    let problems = validate(&file.document);
    if !problems.is_empty() {
        return Err(ModelError::Corrupt { problems });
    }
    Ok((file.document, notes))
}

/// Turns the arm off on hidden and locked tracks, as hiding and locking
/// do: a file may have both, and such a track would record unseen or
/// against its lock.
fn disarm_hidden_and_locked(doc: &mut Document) {
    let mut armed = Vec::new();
    for (seq, s) in doc.sequences() {
        let wrong = s.lanes.iter().filter(|l| l.arm && (l.hidden || l.locked));
        armed.extend(wrong.map(|l| (*seq, l.id)));
    }
    for (seq, lane) in armed {
        if let Ok(l) = doc.lane_mut(seq, lane) {
            l.arm = false;
        }
    }
}

/// Takes out the automation of VCAs the document does not hold (those
/// the load's cap left out): a track whose every event drives one goes
/// whole; in any other track only those points go. Returns how many
/// tracks and how many other points went.
fn drop_missing_vca_automation(doc: &mut Document) -> (usize, usize) {
    use crate::automation::AutomationTarget;
    use crate::event::EventBody;
    let gone = |doc: &Document, body: &EventBody| match body {
        EventBody::Automation {
            target: AutomationTarget::VcaFader(v),
            ..
        } => doc.mixer().vca(*v).is_err(),
        _ => false,
    };
    let mut whole = Vec::new();
    let mut points = Vec::new();
    for (seq_id, seq) in doc.sequences() {
        for lane in &seq.lanes {
            let events = || lane.takes.iter().flat_map(|t| t.events.values());
            if !events().any(|e| gone(doc, &e.body)) {
                continue;
            }
            if events().all(|e| gone(doc, &e.body)) {
                whole.push((*seq_id, lane.id));
            } else {
                points.extend(events().filter(|e| gone(doc, &e.body)).map(|e| e.id));
            }
        }
    }
    for (seq, lane) in &whole {
        let _ = doc.remove_lane(*seq, *lane);
    }
    for id in &points {
        let _ = doc.remove_event(*id);
    }
    (whole.len(), points.len())
}

/// The load's line for the automation of the VCAs it left out: `tracks`
/// whole tracks and `points` points on other tracks; `None` for none.
fn vca_automation_left_out(tracks: usize, points: usize) -> Option<String> {
    let count = |n: usize, one: &str| match n {
        1 => format!("1 {one}"),
        n => format!("{n} {one}s"),
    };
    let what = match (tracks, points) {
        (0, 0) => return None,
        (t, 0) => count(t, "track"),
        (0, p) => format!("{} on other tracks", count(p, "point")),
        (t, p) => format!(
            "{} and {} on other tracks",
            count(t, "track"),
            count(p, "point")
        ),
    };
    Some(format!(
        "The automation of those VCAs was left out too: {what}."
    ))
}

/// The load's line for a song with `had` VCAs, `dropped` of them left out.
fn too_many_vcas(had: usize, dropped: usize) -> String {
    format!(
        "This song has {had} VCAs; a song holds at most {MAX_VCAS}, so the last {dropped} (by ID) were left out."
    )
}

/// Checks the header, refuses newer versions and migrates older ones.
fn slow_path(text: &str) -> Result<ProjectFile> {
    let header: Header = serde_json::from_str(text).map_err(corrupt)?;
    if header.format.as_deref() != Some(FORMAT) {
        return Err(corrupt("not a vizdaw-project file"));
    }
    let found = header.version.ok_or_else(|| corrupt("missing version"))?;
    if found > VERSION {
        return Err(ModelError::NewerFormat { found });
    }
    let value: Value = serde_json::from_str(text).map_err(corrupt)?;
    let value = run_migrations(value, found, VERSION, FIRST_VERSION, MIGRATIONS)?;
    serde_json::from_value(value).map_err(corrupt)
}

/// Writes `bytes` to `path` atomically: temp file, fsync, rename, fsync dir.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| ModelError::invalid("path has no parent directory"))?;
    let mut tmp_name = path.as_os_str().to_owned();
    tmp_name.push(".tmp");
    let tmp = PathBuf::from(tmp_name);
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    #[cfg(not(windows))]
    fs::rename(&tmp, path)?;
    // A folder can't be opened to be synced on Windows: the move itself
    // is write-through there, so it is on the disk when this returns.
    #[cfg(windows)]
    core_fsafe::rename_replace(&tmp, path)?;
    #[cfg(unix)]
    fs::File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// Writes every referenced blob that is not on disk yet (blobs are
/// immutable, so an existing file is already right). `save` and `autosave`
/// must not run concurrently (the FFI layer serializes them).
fn write_states(doc: &Document, package: &Path) -> Result<()> {
    let dir = package.join(STATE_DIR);
    fs::create_dir_all(&dir)?;
    for id in &doc.referenced_states() {
        let path = dir.join(blob_file_name(*id));
        if let Some(bytes) = doc.state_blob(*id) {
            if !path.exists() {
                write_atomic(&path, bytes)?;
            }
        }
    }
    Ok(())
}

/// Best-effort: deletes blob files referenced neither by `doc` nor by any
/// autosave nor by any Co-Producer copy (copies stay complete, plan 8a
/// Ruling 9). If any autosave or copy cannot be listed, read or parsed,
/// or the folder cannot be read, nothing is deleted. A failed delete is
/// ignored.
fn prune_states(doc: &Document, package: &Path) -> Option<()> {
    let mut keep = doc.referenced_states();
    let saved = list_autosaves(package)
        .ok()?
        .into_iter()
        .chain(list_copies(package).ok()?);
    for a in saved {
        keep.extend(try_states_in_json(&fs::read_to_string(&a).ok()?)?);
    }
    let dir = package.join(STATE_DIR);
    for entry in fs::read_dir(&dir).ok()? {
        let path = entry.ok()?.path();
        let id = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(parse_blob_file_name);
        if let Some(id) = id {
            if !keep.contains(&id) {
                let _ = fs::remove_file(&path);
            }
        }
    }
    Some(())
}

/// Reads every referenced blob that exists in the package.
fn read_states(doc: &mut Document, package: &Path) {
    let dir = package.join(STATE_DIR);
    for id in doc.referenced_states() {
        if let Ok(bytes) = fs::read(dir.join(blob_file_name(id))) {
            doc.states_mut().insert(id, Arc::from(bytes));
        }
    }
}

/// Saves `doc` into the package directory (created if missing): blobs
/// first, then `project.json`, then unreferenced blobs are removed.
pub fn save(doc: &Document, package: &Path) -> Result<()> {
    fs::create_dir_all(package.join("Media"))?;
    fs::create_dir_all(package.join("Autosave"))?;
    write_states(doc, package)?;
    write_atomic(&package.join(PROJECT_FILE), to_json(doc)?.as_bytes())?;
    // `project.json` is durable; pruning is best-effort.
    let _ = prune_states(doc, package);
    Ok(())
}

/// Loads the package's `project.json` and its plugin state blobs. A
/// missing blob is listed by `Document::missing_states`, not an error.
pub fn load(package: &Path) -> Result<Document> {
    load_noted(package).map(|(doc, _)| doc)
}

/// [`load`], with [`from_json_noted`]'s lines.
pub fn load_noted(package: &Path) -> Result<(Document, Vec<String>)> {
    let (mut doc, notes) = from_json_noted(&fs::read_to_string(package.join(PROJECT_FILE))?)?;
    read_states(&mut doc, package);
    Ok((doc, notes))
}

/// Loads the autosave copy at `autosave` (a file in the package's
/// `Autosave/` folder) with the package's plugin state blobs ("Restore
/// autosave", spec §10).
pub fn load_autosave(package: &Path, autosave: &Path) -> Result<Document> {
    load_autosave_noted(package, autosave).map(|(doc, _)| doc)
}

/// [`load_autosave`], with [`from_json_noted`]'s lines.
pub fn load_autosave_noted(package: &Path, autosave: &Path) -> Result<(Document, Vec<String>)> {
    let (mut doc, notes) = from_json_noted(&fs::read_to_string(autosave)?)?;
    read_states(&mut doc, package);
    Ok((doc, notes))
}

/// Autosave copies in the package, newest first.
pub fn list_autosaves(package: &Path) -> Result<Vec<PathBuf>> {
    let dir = package.join("Autosave");
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut v: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("project-") && n.ends_with(".json"))
        })
        .collect();
    v.sort();
    v.reverse();
    Ok(v)
}

/// Where a package keeps Co-Producer's saved copies (plan 8a Ruling 9).
pub const COPIES_DIR: &str = "Co-Producer/Copies";

/// Most bytes of the title a copy's name keeps: the name stays well
/// inside a file name's 255 bytes.
const COPY_TITLE_BYTES: usize = 180;

/// True when `stamp` is "YYYY-MM-DD HH-MM".
fn check_stamp(stamp: &str) -> bool {
    stamp.len() == 16
        && stamp.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 | 13 => b == b'-',
            10 => b == b' ',
            _ => b.is_ascii_digit(),
        })
}

/// `title` made safe for a file name and a media path: `/`, `:`, `\`
/// and control characters become `-`, leading dots go, and it is cut to [`COPY_TITLE_BYTES`].
fn copy_title(title: &str) -> String {
    let mut out = String::new();
    for c in title
        .chars()
        .map(|c| {
            // Windows also refuses `< > " | ? *` in a name.
            if matches!(c, '/' | ':' | '\\')
                || c.is_control()
                || (cfg!(windows) && matches!(c, '\\' | '<' | '>' | '"' | '|' | '?' | '*'))
            {
                '-'
            } else {
                c
            }
        })
        .skip_while(|c| *c == '.')
    {
        if out.len() + c.len_utf8() > COPY_TITLE_BYTES {
            break;
        }
        out.push(c);
    }
    out
}

/// Ruling 9's name: "<stamp> before <title>.vizdaw", with " 2", " 3"…
/// when taken in `dir`. `stamp` must be "YYYY-MM-DD HH-MM" (digits
/// checked), else Invalid.
pub fn copy_name(dir: &Path, stamp: &str, title: &str) -> Result<String> {
    if !check_stamp(stamp) {
        return Err(ModelError::invalid(
            "a copy's stamp is \"YYYY-MM-DD HH-MM\"",
        ));
    }
    let base = format!("{stamp} before {}", copy_title(title));
    for n in 1..=10_000u32 {
        let name = if n == 1 {
            format!("{base}.vizdaw")
        } else {
            format!("{base} {n}.vizdaw")
        };
        // A link (even a dangling one) counts as taken.
        if fs::symlink_metadata(dir.join(&name)).is_err() {
            return Ok(name);
        }
    }
    Err(ModelError::invalid("no free name for the copy"))
}

/// Writes `doc`'s blobs into the package's state folder and a new
/// `<COPIES_DIR>/<name>/project.json`; never replaces (the folder is
/// created with `create_dir`, which fails if it exists). Returns the
/// copy's path.
pub fn write_copy(doc: &Document, package: &Path, stamp: &str, title: &str) -> Result<PathBuf> {
    write_copy_from(doc, package, stamp, title, None)
}

/// [`write_copy`] for a document whose media live outside `package` (an
/// untitled song's scratch root `media_root`; plan 8a Task 3 fix round 1):
/// each media file that is there is copied (`std::fs::copy`, which clones
/// on APFS) into the copy's own folder at the same relative path, and the
/// copy's project names it there (`<COPIES_DIR>/<name>/<path>`). A file
/// that is missing or not a regular file stays named where it was
/// (offline already). `media_root` is only read. On any failure nothing
/// of this copy is left.
pub fn write_copy_with_media(
    doc: &Document,
    package: &Path,
    stamp: &str,
    title: &str,
    media_root: &Path,
) -> Result<PathBuf> {
    write_copy_from(doc, package, stamp, title, Some(media_root))
}

/// The regular media files of `doc` under `root`, as (package-relative
/// path, bytes): what [`write_copy_with_media`] copies.
pub fn copy_media_files(doc: &Document, root: &Path) -> Result<Vec<(String, u64)>> {
    let mut out = Vec::new();
    for m in doc.media().values() {
        match fs::symlink_metadata(root.join(&m.path)) {
            Ok(md) if md.is_file() => out.push((m.path.clone(), md.len())),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(out)
}

/// Refuses when a folder of `rel` under `base` (each of its parts in
/// turn, `base` itself not included) is a link or not a folder, so a
/// write there never goes through a link (release gate Task 5). Parts
/// not made yet are fine; checked again once they are made.
pub fn refuse_linked_folders(base: &Path, rel: &Path) -> Result<()> {
    let mut at = base.to_path_buf();
    for part in rel.components() {
        at.push(part);
        match fs::symlink_metadata(&at) {
            Ok(m) if m.file_type().is_symlink() => {
                return Err(ModelError::invalid(format!(
                    "{} is a link; Co-Producer does not write through it",
                    at.display()
                )));
            }
            Ok(m) if m.is_dir() => {}
            Ok(_) => {
                return Err(ModelError::invalid(format!(
                    "{} is not a folder",
                    at.display()
                )));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

fn write_copy_from(
    doc: &Document,
    package: &Path,
    stamp: &str,
    title: &str,
    media_root: Option<&Path>,
) -> Result<PathBuf> {
    let dir = package.join(COPIES_DIR);
    // Checked before anything is written.
    refuse_linked_folders(package, Path::new(COPIES_DIR))?;
    copy_name(&dir, stamp, title)?;
    fs::create_dir_all(&dir)?;
    // A link swapped in while the folders were made.
    refuse_linked_folders(package, Path::new(COPIES_DIR))?;
    write_states(doc, package)?;
    // Another writer may take the free name first: try the next one.
    let mut tries = 0;
    let (copy, name) = loop {
        let name = copy_name(&dir, stamp, title)?;
        let copy = dir.join(&name);
        match fs::create_dir(&copy) {
            Ok(()) => break (copy, name),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries < 8 => tries += 1,
            Err(e) => return Err(e.into()),
        }
    };
    let pj = copy.join(PROJECT_FILE);
    let written = match media_root {
        None => to_json(doc).and_then(|t| write_atomic(&pj, t.as_bytes())),
        Some(root) => with_own_media(doc, root, &copy, &name)
            .and_then(|d| to_json(&d))
            .and_then(|t| write_atomic(&pj, t.as_bytes())),
    };
    if let Err(e) = written {
        // This call's own folder, made by its `create_dir`: a half-made
        // copy would stop every later prune.
        if media_root.is_some() {
            let _ = fs::remove_dir_all(&copy);
        } else {
            let mut tmp = pj.into_os_string();
            tmp.push(".tmp");
            let _ = fs::remove_file(PathBuf::from(tmp));
            let _ = fs::remove_dir(&copy);
        }
        return Err(e);
    }
    Ok(copy)
}

/// `doc` with each media file under `root` copied into `copy` (named
/// `name` in [`COPIES_DIR`]) and named there.
fn with_own_media(doc: &Document, root: &Path, copy: &Path, name: &str) -> Result<Document> {
    let mut out = doc.clone();
    let files: std::collections::BTreeSet<String> = copy_media_files(doc, root)?
        .into_iter()
        .map(|(p, _)| p)
        .collect();
    for (id, m) in doc.media().iter() {
        if !files.contains(&m.path) {
            continue;
        }
        let to = copy.join(&m.path);
        if let Some(d) = to.parent() {
            fs::create_dir_all(d)?;
        }
        // Several items may name one file: it is copied once.
        if fs::symlink_metadata(&to).is_err() {
            fs::copy(root.join(&m.path), &to)?;
        }
        let path = format!("{COPIES_DIR}/{name}/{}", m.path);
        crate::rules::check_media_path(&path)?;
        if let Some(item) = out.media_mut().get_mut(id) {
            item.path = path;
        }
    }
    Ok(out)
}

/// The copies' `project.json` paths, sorted; Err when the folder cannot
/// be read.
pub fn list_copies(package: &Path) -> Result<Vec<PathBuf>> {
    let dir = package.join(COPIES_DIR);
    if fs::symlink_metadata(&dir).is_err() {
        return Ok(Vec::new());
    }
    let mut v = Vec::new();
    for e in fs::read_dir(&dir)? {
        let path = e?.path();
        let copy = path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("vizdaw"))
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !n.starts_with('.'))
            && path.is_dir();
        if copy {
            v.push(path.join(PROJECT_FILE));
        }
    }
    v.sort();
    Ok(v)
}

/// The package a copy belongs to, when `path` is
/// `<pkg>/Co-Producer/Copies/<x>.vizdaw` (`<pkg>` is a `.vizdaw` package,
/// or the folder that stands in for an untitled one, Ruling P9). Names are
/// compared without case, as macOS volumes do.
pub fn copy_parent(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let mut parts: Vec<Component<'_>> = path
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();
    let named = |c: Option<Component<'_>>, want: &str| matches!(c, Some(Component::Normal(n)) if n.to_str().is_some_and(|n| n.eq_ignore_ascii_case(want)));
    let Some(Component::Normal(last)) = parts.pop() else {
        return None;
    };
    let last = Path::new(last);
    let is_copy = last
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("vizdaw"))
        && last.file_stem().is_some_and(|s| !s.is_empty());
    if !is_copy || !named(parts.pop(), "Copies") || !named(parts.pop(), "Co-Producer") {
        return None;
    }
    if !matches!(parts.last(), Some(Component::Normal(_))) {
        return None;
    }
    Some(parts.iter().collect())
}

/// Opens `path` for reading only when it is a regular file: a final link
/// is not followed and a FIFO is not waited on, and the open file itself
/// is checked, so nothing can be swapped in between the check and the read
/// (release gate Task 5). The checks are [`core_fsafe::open_regular`]'s.
pub fn open_regular(path: &Path) -> std::io::Result<fs::File> {
    core_fsafe::open_regular(path)
}

/// The bytes of the regular file `path` ([`open_regular`]).
fn read_regular(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    open_regular(path)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The copy's document with the parent's blobs (like `load_autosave`).
/// Only regular files are read: inside a package, a `project.json` or a
/// blob that is a link or a FIFO is refused or missing.
pub fn load_copy(copy: &Path) -> Result<Document> {
    load_copy_noted(copy).map(|(doc, _)| doc)
}

/// [`load_copy`], with [`from_json_noted`]'s lines.
pub fn load_copy_noted(copy: &Path) -> Result<(Document, Vec<String>)> {
    let package =
        copy_parent(copy).ok_or_else(|| ModelError::invalid("that is not a Co-Producer copy"))?;
    refuse_linked_folders(&package, Path::new(COPIES_DIR))?;
    let text = String::from_utf8(read_regular(&copy.join(PROJECT_FILE))?)
        .map_err(|_| ModelError::invalid("the copy's project.json is not UTF-8"))?;
    let (mut doc, notes) = from_json_noted(&text)?;
    if refuse_linked_folders(&package, Path::new(STATE_DIR)).is_ok() {
        let dir = package.join(STATE_DIR);
        for id in doc.referenced_states() {
            if let Ok(bytes) = read_regular(&dir.join(blob_file_name(id))) {
                doc.states_mut().insert(id, Arc::from(bytes));
            }
        }
    }
    Ok((doc, notes))
}

/// Writes a timestamped copy to `Autosave/` and keeps the newest
/// `settings.autosave_keep` copies. Returns the new file's path.
pub fn autosave(doc: &Document, package: &Path, at: Timestamp) -> Result<PathBuf> {
    let dir = package.join("Autosave");
    fs::create_dir_all(&dir)?;
    let mut ms = at.0;
    let mut path = dir.join(format!("project-{ms:020}.json"));
    while path.exists() {
        ms = ms.saturating_add(1);
        path = dir.join(format!("project-{ms:020}.json"));
    }
    write_states(doc, package)?;
    write_atomic(&path, to_json(doc)?.as_bytes())?;
    let keep = usize::try_from(doc.settings().autosave_keep.max(1)).unwrap_or(usize::MAX);
    for old in list_autosaves(package)?.into_iter().skip(keep) {
        fs::remove_file(old)?;
    }
    Ok(path)
}
