//! The merge's decisions (plan 6e Task 5, Rulings 5, 7, 10, 11 and 15):
//! the rule table per unit, the preview's counts and the report's lines.
//!
//! Each test exports `common::merge::fixture()` (its "Bass" strip at
//! −6 dB), edits theirs in the returned file (`return_file`) and ours with
//! `History` commands on a copy of the exported document, then plans.

mod common;

use common::merge::{Strip, Trip, exported, fixture, return_file, theirs_of, trip, trip_with};
use common::package::{TestPlist, media_of};
use core_engine::fixtures::BAR;
use core_io::IoError;
use core_io::dawproject::export::RegionGain;
use core_io::dawproject::import::{ImportEnv, MediaSource, map};
use core_io::dawproject::merge::apply::{LABEL, apply_merge};
use core_io::dawproject::merge::decide::{
    Decision, MergePlan, MergePreview, Outcome, StripField, Unit, plan,
};
use core_io::dawproject::merge::text::{
    self, ADDED_BOTH, BY_NAME, CONFLICT_SETTING, CONFLICT_TAKE, DELETED_HERE, DELETED_THERE,
    KEPT_EMPTY, LINES, LOOPS_UNROLLED, MERGED, NOT_APPLIED, NOTHING, OLD_EXPORT, PRIVATE_COPIES,
    SEND_CURVES_GONE, SEQUENCE_GONE, SHARED_ELSEWHERE, SNAPSHOT_CHOSEN, TAKE_PARTS, USES_AS_NOTES,
    VST_KEPT, summary,
};
use core_io::dawproject::merge::theirs::{Theirs, theirs};
use core_io::dawproject::package::open;
use core_io::dawproject::{
    DpChannel, DpClip, DpDeviceKind, DpMarker, DpNamed, DpNote, DpProject, DpStructureItem,
    DpTimeline, DpTrack,
};
use core_io::limits::PackageLimits;
use core_io::report::{ItemKind, Report};
use core_model::automation::AutomationTarget;
use core_model::command::{
    AudioCmd, Command, EventCmd, LaneCmd, MixerCmd, RoutingCmd, SequenceCmd, SettingsCmd,
};
use core_model::document::{Document, SongInfo};
use core_model::event::{EventBody, EventSpec};
use core_model::history::History;
use core_model::ids::{AnyId, EventId, LaneId, SeqId, StripId};
use core_model::lane::MonitorMode;
use core_model::meter::{KeySig, Meter, MeterEntry, MeterMap};
use core_model::mixer::PluginFormat;
use core_model::mixer::StripKind;
use core_model::selection::ViewFilter;
use core_model::sequence::Marker;
use core_model::tempo::{Bpm, TempoMap, TempoPoint};
use core_model::time::{PPQ, Tick};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

// ---------------------------------------------------------------- helpers

fn never() -> AtomicBool {
    AtomicBool::new(false)
}

/// Beats in a bar of 4/4.
const BAR_BEATS: f64 = 4.0;

/// Who the fixture's parts are (from the snapshot's identity).
struct Ids {
    seq: SeqId,
    bass: LaneId,
    keys: LaneId,
    bass_strip: StripId,
    keys_strip: StripId,
    /// Keys audio's strip ("Audio 1").
    audio_strip: StripId,
    reverb: StripId,
    /// Bass's first note (tick 0, key 36).
    bass_note: EventId,
    /// Keys audio's first region.
    keys_region: EventId,
}

fn ids(t: &Trip) -> Ids {
    let i = t.snapshot.identity.as_ref().expect("format 2");
    let strip = |n: usize| StripId(i.strips[n].strip.expect("a strip"));
    Ids {
        seq: t.seq,
        bass: LaneId(i.tracks[0].lane),
        keys: LaneId(i.tracks[1].lane),
        bass_strip: strip(0),
        keys_strip: strip(1),
        audio_strip: strip(2),
        reverb: strip(3),
        bass_note: EventId(i.tracks[0].notes[0].event),
        keys_region: EventId(i.tracks[2].regions[0].event),
    }
}

/// An edit ours makes.
type OursEdit = dyn Fn(&mut History, &Ids);

fn run(h: &mut History, cmd: Command) {
    h.execute(&cmd, &ViewFilter::default()).expect("runs");
}

/// Ours: the exported document, edited by `edit`.
fn ours(t: &Trip, edit: impl FnOnce(&mut History, &Ids)) -> Document {
    let ids = ids(t);
    let mut h = History::new(t.base_doc.clone());
    edit(&mut h, &ids);
    h.doc().clone()
}

/// The plan for the file at `path` against `ours`.
fn plan_with(t: &Trip, path: &Path, ours: &Document, chosen: bool) -> MergePlan {
    let th = theirs_of(t, path);
    plan(t.snapshot.clone(), th, ours, chosen, &never()).expect("plans")
}

/// The plan for the file at `path` against `ours`, the snapshot not
/// chosen.
fn plan_of(t: &Trip, path: &Path, ours: &Document) -> MergePlan {
    plan_with(t, path, ours, false)
}

/// Each decision's unit, outcome and `what`, in order.
fn decided(p: &MergePlan) -> Vec<(Unit, Outcome, String)> {
    p.decisions
        .iter()
        .map(|d| (d.unit.clone(), d.outcome, d.what.clone()))
        .collect()
}

fn of(unit: Unit, outcome: Outcome, what: &str) -> (Unit, Outcome, String) {
    (unit, outcome, what.to_owned())
}

/// The one decision on `unit`.
#[track_caller]
fn decision<'a>(p: &'a MergePlan, unit: &Unit) -> &'a Decision {
    let found: Vec<_> = p.decisions.iter().filter(|d| &d.unit == unit).collect();
    assert_eq!(found.len(), 1, "{unit:?}: {:?}", decided(p));
    found[0]
}

/// The report item `what` (under `kind`).
#[track_caller]
fn item<'a>(r: &'a Report, kind: ItemKind, what: &str) -> &'a core_io::report::Item {
    r.items
        .iter()
        .find(|i| i.kind == kind && i.what == what)
        .unwrap_or_else(|| panic!("no {kind:?} '{what}' in {:#?}", r.items))
}

fn has(r: &Report, what: &str) -> bool {
    r.items.iter().any(|i| i.what == what)
}

// ------------------------------------------------- theirs: the file's parts

fn tracks(p: &mut DpProject) -> impl Iterator<Item = &mut DpTrack> {
    p.structure.iter_mut().filter_map(|i| match i {
        DpStructureItem::Track(t) => Some(t),
        DpStructureItem::Channel(_) => None,
    })
}

/// The channel with XML ID `id`.
fn channel<'a>(p: &'a mut DpProject, id: &str) -> &'a mut DpChannel {
    tracks(p)
        .filter_map(|t| t.channel.as_deref_mut())
        .find(|c| c.named.id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("no channel {id}"))
}

/// Sets channel `id`'s volume to `db`.
fn set_db(p: &mut DpProject, id: &str, db: f64) {
    let v = channel(p, id).volume.as_deref_mut().expect("a volume");
    v.value = Some(10f64.powf(db / 20.0));
}

/// The clips on the track with XML ID `id`.
fn clips<'a>(p: &'a mut DpProject, id: &str) -> &'a mut Vec<DpClip> {
    let lanes = p.arrangement.as_mut().unwrap().lanes.as_mut().unwrap();
    for item in &mut lanes.items {
        if let DpTimeline::Lanes(l) = item
            && l.head.track.as_deref() == Some(id)
        {
            for inner in &mut l.items {
                if let DpTimeline::Clips(c) = inner {
                    return &mut c.clips;
                }
            }
        }
    }
    panic!("no clips on {id}")
}

/// Bass's first note (in its first clip, which is no sequence use).
fn bass_note(p: &mut DpProject) -> &mut DpNote {
    let clip = &mut clips(p, "t0")[0];
    match clip.content.as_deref_mut() {
        Some(DpTimeline::Notes(n)) => &mut n.notes[0],
        other => panic!("not notes: {other:?}"),
    }
}

fn markers(p: &mut DpProject) -> &mut Vec<DpMarker> {
    &mut p.arrangement.as_mut().unwrap().markers
}

/// Moves marker `name` to `beats`.
fn move_marker(p: &mut DpProject, name: &str, beats: f64) {
    let m = markers(p)
        .iter_mut()
        .find(|m| m.named.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no marker {name}"));
    m.time = beats;
}

/// Takes marker `name` out of the file (the other markers keep their
/// tags).
fn remove_marker(p: &mut DpProject, name: &str) {
    markers(p).retain(|m| m.named.name.as_deref() != Some(name));
}

/// Takes the track with XML ID `id`, and its timeline, out of the file.
fn remove_track(p: &mut DpProject, id: &str) {
    p.structure
        .retain(|i| !matches!(i, DpStructureItem::Track(t) if t.named.id.as_deref() == Some(id)));
    let lanes = p.arrangement.as_mut().unwrap().lanes.as_mut().unwrap();
    lanes
        .items
        .retain(|i| !matches!(i, DpTimeline::Lanes(l) if l.head.track.as_deref() == Some(id)));
}

/// The other DAW's new parts: a notes track "New" (a copy of Keys' first
/// clip, with no channel), a bus "Hall" and a marker "Bridge" at bar 9,
/// none of them tagged.
fn add_new_parts(p: &mut DpProject) {
    let mut new = tracks(p)
        .find(|t| t.named.id.as_deref() == Some("t1"))
        .unwrap()
        .clone();
    new.named = DpNamed {
        id: Some("tnew".into()),
        name: Some("New".into()),
        ..DpNamed::default()
    };
    new.channel = None;
    let mut bus = tracks(p)
        .find(|t| t.named.id.as_deref() == Some("b4"))
        .unwrap()
        .clone();
    bus.named = DpNamed {
        id: Some("bnew".into()),
        name: Some("Hall".into()),
        ..DpNamed::default()
    };
    let c = bus.channel.as_deref_mut().unwrap();
    c.named = DpNamed {
        id: Some("cnew".into()),
        name: Some("Hall".into()),
        ..DpNamed::default()
    };
    c.mute.as_deref_mut().unwrap().named.id = Some("cnewm".into());
    c.pan.as_deref_mut().unwrap().named.id = Some("cnewp".into());
    c.volume.as_deref_mut().unwrap().named.id = Some("cnewv".into());
    let at = p.structure.len() - 1;
    p.structure.insert(at, DpStructureItem::Track(bus));
    p.structure.insert(at, DpStructureItem::Track(new));
    let lanes = p.arrangement.as_mut().unwrap().lanes.as_mut().unwrap();
    let mut timeline = lanes
        .items
        .iter()
        .find_map(|i| match i {
            DpTimeline::Lanes(l) if l.head.track.as_deref() == Some("t1") => Some(l.clone()),
            _ => None,
        })
        .unwrap();
    timeline.head.track = Some("tnew".into());
    timeline.head.named = DpNamed::default();
    lanes.items.push(DpTimeline::Lanes(timeline));
    markers(p).push(DpMarker {
        named: DpNamed {
            name: Some("Bridge".into()),
            ..DpNamed::default()
        },
        time: 8.0 * BAR_BEATS,
    });
}

/// `doc`'s tempo map, written as the export writes it, in place of the
/// file's.
fn tempo_of(p: &mut DpProject, doc: &Document, seq: SeqId) {
    let (other, _) = exported(doc, seq);
    p.tempo = other.tempo.clone();
    p.arrangement.as_mut().unwrap().tempo_automation =
        other.arrangement.as_ref().unwrap().tempo_automation.clone();
}

/// `doc`'s meter map, as [`tempo_of`].
fn meter_of(p: &mut DpProject, doc: &Document, seq: SeqId) {
    let (other, _) = exported(doc, seq);
    p.time_signature = other.time_signature.clone();
    p.arrangement.as_mut().unwrap().time_signature_automation = other
        .arrangement
        .as_ref()
        .unwrap()
        .time_signature_automation
        .clone();
}

// ------------------------------------------------- ours: commands

fn set_gain(h: &mut History, strip: StripId, gain_db: f64) {
    run(h, Command::Mixer(MixerCmd::SetGain { strip, gain_db }));
}

fn set_pitch(h: &mut History, note: EventId, pitch: u8) {
    run(
        h,
        Command::Event(EventCmd::SetPitch {
            events: vec![note],
            pitch,
        }),
    );
}

fn set_markers(h: &mut History, seq: SeqId, markers: &[(&str, i64)]) {
    run(
        h,
        Command::Sequence(SequenceCmd::SetMarkers {
            seq,
            markers: markers
                .iter()
                .map(|(name, tick)| Marker {
                    tick: Tick(*tick),
                    name: (*name).into(),
                })
                .collect(),
        }),
    );
}

fn tempo(points: &[(i64, u32)]) -> TempoMap {
    TempoMap::new(
        points
            .iter()
            .map(|&(tick, bpm)| TempoPoint::hold(Tick(tick), Bpm(bpm * 1_000)))
            .collect(),
    )
    .unwrap()
}

fn set_tempo(h: &mut History, seq: SeqId, points: &[(i64, u32)]) {
    run(
        h,
        Command::Sequence(SequenceCmd::SetTempo {
            seq,
            tempo: tempo(points),
        }),
    );
}

fn set_info(h: &mut History, edit: impl FnOnce(&mut SongInfo)) {
    let mut info = h.doc().settings().info.clone();
    edit(&mut info);
    run(h, Command::Settings(SettingsCmd::SetInfo { info }));
}

/// A tick `bars` bars after bar 1 (4/4).
fn bar(bars: i64) -> i64 {
    bars * BAR
}

/// The three edits of the rule-table tests: the Bass strip's level, Bass's
/// first note's key and the Chorus marker's bar.
#[derive(Clone, Copy)]
struct Edit {
    db: f64,
    key: u8,
    chorus_bar: i64,
}

/// Theirs makes `e` in the file.
fn theirs_edit(e: Edit) -> impl FnOnce(&mut DpProject, &mut core_io::dawproject::DpMetaData) {
    move |p, _| {
        set_db(p, "c1", e.db);
        bass_note(p).key = i32::from(e.key);
        move_marker(p, "Chorus", (e.chorus_bar - 1) as f64 * BAR_BEATS);
    }
}

/// Ours makes `e` with commands.
fn ours_edit(e: Edit) -> impl FnOnce(&mut History, &Ids) {
    move |h, ids| {
        set_gain(h, ids.bass_strip, e.db);
        set_pitch(h, ids.bass_note, e.key);
        set_markers(
            h,
            ids.seq,
            &[("Verse", 0), ("Chorus", bar(e.chorus_bar - 1))],
        );
    }
}

/// The decisions on the three edited units, in decision order: Bass's
/// notes, the Bass strip's level, the Chorus marker.
fn three(outcome: Outcome) -> Vec<(Unit, Outcome, String)> {
    vec![
        of(Unit::Notes, outcome, "Track 'Bass': notes"),
        of(
            Unit::Strip(StripField::Level),
            outcome,
            "Strip 'Bass': level",
        ),
        of(Unit::Marker, outcome, "Marker 'Chorus'"),
    ]
}

/// The file with Bass (track and timeline), the Reverb bus and the
/// Chorus marker deleted (and `then`).
fn deleted_there(t: &Trip, then: impl FnOnce(&mut DpProject)) -> PathBuf {
    return_file(t, Strip::Nothing, |p, _| {
        remove_track(p, "t0");
        p.structure.retain(
            |i| !matches!(i, DpStructureItem::Track(t) if t.named.id.as_deref() == Some("b4")),
        );
        remove_marker(p, "Chorus");
        then(p);
    })
}

/// The decisions on the three deleted parts.
fn three_deleted(outcome: Outcome) -> Vec<(Unit, Outcome, String)> {
    vec![
        of(Unit::Track, outcome, "Track 'Bass'"),
        of(Unit::Bus, outcome, "Bus 'Reverb'"),
        of(Unit::Marker, outcome, "Marker 'Chorus'"),
    ]
}

// ---------------------------------------------------------------- the rule table

#[test]
fn theirs_changed_ours_unchanged_is_theirs() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let e = Edit {
        db: -3.0,
        key: 38,
        chorus_bar: 4,
    };
    let p = plan_of(
        &t,
        &return_file(&t, Strip::Nothing, theirs_edit(e)),
        &t.base_doc,
    );
    assert_eq!(decided(&p), three(Outcome::Theirs));
    let level = decision(&p, &Unit::Strip(StripField::Level));
    assert_eq!(level.ours.as_deref(), Some("\u{2212}6.0 dB"));
    assert_eq!(level.theirs.as_deref(), Some("\u{2212}3.0 dB"));
    assert_eq!(p.preview.applied, 3);
}

#[test]
fn ours_changed_theirs_unchanged_is_ours() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let e = Edit {
        db: -9.0,
        key: 38,
        chorus_bar: 4,
    };
    let o = ours(&t, ours_edit(e));
    let p = plan_of(&t, &return_file(&t, Strip::Nothing, |_, _| {}), &o);
    assert_eq!(decided(&p), three(Outcome::Ours));
    assert_eq!(p.preview.kept, 3);
}

#[test]
fn both_changed_the_same_way_is_applied_once() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let e = Edit {
        db: -3.0,
        key: 38,
        chorus_bar: 4,
    };
    let o = ours(&t, ours_edit(e));
    let p = plan_of(&t, &return_file(&t, Strip::Nothing, theirs_edit(e)), &o);
    assert_eq!(decided(&p), three(Outcome::Same));
    assert_eq!(
        p.preview,
        MergePreview {
            applied: 3,
            ..MergePreview::default()
        }
    );
}

#[test]
fn both_changed_differently_is_a_conflict() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let o = ours(
        &t,
        ours_edit(Edit {
            db: -9.0,
            key: 38,
            chorus_bar: 4,
        }),
    );
    let path = return_file(
        &t,
        Strip::Nothing,
        theirs_edit(Edit {
            db: -3.0,
            key: 41,
            chorus_bar: 5,
        }),
    );
    let p = plan_of(&t, &path, &o);
    assert_eq!(decided(&p), three(Outcome::Conflict));
    assert_eq!(
        decision(&p, &Unit::Notes).what,
        "Track 'Bass': notes",
        "the notes conflict as a whole"
    );
    let level = decision(&p, &Unit::Strip(StripField::Level));
    assert_eq!(level.ours.as_deref(), Some("\u{2212}9.0 dB"));
    assert_eq!(level.theirs.as_deref(), Some("\u{2212}3.0 dB"));
    let marker = decision(&p, &Unit::Marker);
    assert_eq!(marker.ours.as_deref(), Some("Chorus at bar 4"));
    assert_eq!(marker.theirs.as_deref(), Some("Chorus at bar 5"));

    // The settings are listed with both values; the notes become a take
    // when the merge is applied (Task 6), so the plan lists them in the
    // preview only.
    let settings = item(&p.report, ItemKind::Conflict, CONFLICT_SETTING);
    assert_eq!(
        settings.details,
        vec![
            "Strip 'Bass': level: here \u{2212}9.0 dB, there \u{2212}3.0 dB".to_owned(),
            "Marker 'Chorus': here Chorus at bar 4, there Chorus at bar 5".to_owned(),
        ]
    );
    assert!(!has(&p.report, CONFLICT_TAKE));
    assert_eq!(p.preview.conflicts, 3);
    assert_eq!(
        p.preview.conflict_lines,
        vec![
            "Track 'Bass': notes".to_owned(),
            "Strip 'Bass': level: here \u{2212}9.0 dB, there \u{2212}3.0 dB".to_owned(),
            "Marker 'Chorus': here Chorus at bar 4, there Chorus at bar 5".to_owned(),
        ]
    );
}

#[test]
fn deleted_there_unchanged_here_is_removed() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let p = plan_of(&t, &deleted_there(&t, |_| {}), &t.base_doc);
    assert_eq!(decided(&p), three_deleted(Outcome::Removed));
    assert_eq!(
        p.preview,
        MergePreview {
            removed: 3,
            ..MergePreview::default()
        }
    );
}

#[test]
fn deleted_there_changed_here_is_kept() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let o = ours(&t, |h, ids| {
        set_pitch(h, ids.bass_note, 38);
        set_gain(h, ids.reverb, -4.0);
        set_markers(h, ids.seq, &[("Verse", 0), ("Chorus", bar(3))]);
    });
    let p = plan_of(&t, &deleted_there(&t, |_| {}), &o);
    assert_eq!(decided(&p), three_deleted(Outcome::DeletedThere));
    let kept = item(&p.report, ItemKind::Conflict, DELETED_THERE);
    assert_eq!(
        kept.details,
        vec!["Track 'Bass'", "Bus 'Reverb'", "Marker 'Chorus'"]
    );
    assert_eq!(p.preview.conflicts, 3);
}

#[test]
fn ours_deleted_theirs_changed_stays_deleted() {
    // Review Focus 4: VizDAW's deletion wins, and is listed.
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let o = ours(&t, |h, ids| {
        run(
            h,
            Command::Lane(LaneCmd::Remove {
                seq: ids.seq,
                lane: ids.bass,
            }),
        );
        run(h, Command::Mixer(MixerCmd::RemoveBus { strip: ids.reverb }));
        set_markers(h, ids.seq, &[("Verse", 0)]);
    });
    let path = return_file(&t, Strip::Nothing, |p, _| {
        bass_note(p).key = 38;
        set_db(p, "c4", -4.0);
        move_marker(p, "Chorus", 3.0 * BAR_BEATS);
    });
    let p = plan_of(&t, &path, &o);
    assert_eq!(decided(&p), three_deleted(Outcome::DeletedHere));
    let left = item(&p.report, ItemKind::Conflict, DELETED_HERE);
    assert_eq!(
        left.details,
        vec!["Track 'Bass'", "Bus 'Reverb'", "Marker 'Chorus'"]
    );

    // Theirs unchanged: ours' deletions are ours' changes, kept.
    let p = plan_of(&t, &return_file(&t, Strip::Nothing, |_, _| {}), &o);
    assert_eq!(decided(&p), three_deleted(Outcome::Ours));
}

#[test]
fn a_split_track_deleted_here_and_unchanged_there_is_ours() {
    // Both parts of Keys, its audio part's strip named after the track in
    // theirs (the file does not carry that name).
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let o = ours(&t, |h, ids| {
        run(
            h,
            Command::Lane(LaneCmd::Remove {
                seq: ids.seq,
                lane: ids.keys,
            }),
        )
    });
    let p = plan_of(&t, &return_file(&t, Strip::Nothing, |_, _| {}), &o);
    assert_eq!(
        decided(&p),
        vec![
            of(Unit::Track, Outcome::Ours, "Track 'Keys'"),
            of(Unit::Track, Outcome::Ours, "Track 'Keys audio'"),
        ]
    );
}

#[test]
fn new_there_is_added() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let path = return_file(&t, Strip::Nothing, |p, _| add_new_parts(p));
    let p = plan_of(&t, &path, &t.base_doc);
    assert_eq!(
        decided(&p),
        vec![
            of(Unit::Track, Outcome::Added, "Track 'New'"),
            of(Unit::Bus, Outcome::Added, "Bus 'Hall'"),
            of(Unit::Marker, Outcome::Added, "Marker 'Bridge'"),
        ]
    );
    assert_eq!(p.preview.added, 3);
}

#[test]
fn what_both_sides_added_is_added_once() {
    // Review Focus 2: after a merge ours holds theirs' new parts, so the
    // same file merged again adds nothing.
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let path = return_file(&t, Strip::Nothing, |p, _| {
        add_new_parts(p);
        remove_track(p, "tnew");
    });
    let o = ours(&t, |h, ids| {
        run(
            h,
            Command::Mixer(MixerCmd::AddBus {
                name: "Hall".into(),
                index: None,
            }),
        );
        set_markers(
            h,
            ids.seq,
            &[("Verse", 0), ("Chorus", bar(2)), ("Bridge", bar(8))],
        );
    });
    let p = plan_of(&t, &path, &o);
    let added: Vec<_> = p
        .decisions
        .iter()
        .filter(|d| d.outcome == Outcome::Added)
        .collect();
    assert!(added.is_empty(), "{:?}", decided(&p));
    let marker = decision(&p, &Unit::Marker);
    assert_eq!(marker.outcome, Outcome::Same, "{:?}", decided(&p));
    let bus = decision(&p, &Unit::Bus);
    assert_eq!(bus.outcome, Outcome::Same, "{:?}", decided(&p));
}

// ---------------------------------------------------------------- further rules

#[test]
fn nothing_changed_decides_nothing() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    for strip in [Strip::Nothing, Strip::Record, Strip::Tags, Strip::Both] {
        let p = plan_of(&t, &return_file(&t, strip, |_, _| {}), &t.base_doc);
        assert_eq!(decided(&p), vec![], "{strip:?}");
        assert_eq!(p.preview, MergePreview::default(), "{strip:?}");
        assert_eq!(summary(&p.preview), NOTHING, "{strip:?}");
        let merged = item(&p.report, ItemKind::Note, &text::merged(1_700_000_000));
        assert_eq!(merged.count, 1);
    }
}

#[test]
fn a_deleted_sequence_is_refused() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let o = ours(&t, |h, ids| {
        run(
            h,
            Command::Sequence(SequenceCmd::Delete {
                seq: ids.seq,
                delete_references: true,
            }),
        );
    });
    let th = theirs_of(&t, &return_file(&t, Strip::Nothing, |_, _| {}));
    match plan(t.snapshot.clone(), th, &o, false, &never()) {
        Err(IoError::Refused(why)) => assert_eq!(why, SEQUENCE_GONE),
        Err(e) => panic!("{e:?}"),
        Ok(p) => panic!("planned: {:?}", decided(&p)),
    }
}

#[test]
fn a_cancelled_plan_stops() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let th = theirs_of(&t, &return_file(&t, Strip::Nothing, |_, _| {}));
    let cancel = AtomicBool::new(true);
    assert!(matches!(
        plan(t.snapshot.clone(), th, &t.base_doc, false, &cancel),
        Err(IoError::Cancelled)
    ));
}

#[test]
fn levels_within_tolerance_are_unchanged() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let near = return_file(&t, Strip::Nothing, |p, _| set_db(p, "c1", -6.0 + 0.04));
    let p = plan_of(&t, &near, &t.base_doc);
    assert_eq!(decided(&p), vec![], "+0.04 dB is no change");

    let far = return_file(&t, Strip::Nothing, |p, _| set_db(p, "c1", -6.0 + 0.06));
    let p = plan_of(&t, &far, &t.base_doc);
    assert_eq!(
        decided(&p),
        vec![of(
            Unit::Strip(StripField::Level),
            Outcome::Theirs,
            "Strip 'Bass': level"
        )]
    );
}

/// The fixture with Keys audio's first region at −6 dB.
fn with_region_gain() -> (Document, SeqId) {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let ids = ids(&t);
    let mut h = History::new(doc);
    run(
        &mut h,
        Command::Audio(AudioCmd::SetGain {
            event: ids.keys_region,
            gain_db: -6.0,
        }),
    );
    (h.doc().clone(), seq)
}

/// The file at `path` as theirs, every audio file offline (its regions
/// have no content hash).
fn theirs_offline(t: &Trip, path: &Path) -> Theirs {
    let pkg = open(path, &PackageLimits::default(), &never()).expect("opens");
    let media: std::collections::BTreeMap<usize, MediaSource> =
        media_of(&pkg, &t.export, &t.base_doc)
            .into_keys()
            .map(|k| {
                (
                    k,
                    MediaSource::Offline {
                        why: "unreadable".into(),
                    },
                )
            })
            .collect();
    let installed = |_: PluginFormat, _: &str| true;
    let format = t.base_doc.settings().format;
    let imp = map(
        &pkg,
        &media,
        &ImportEnv {
            installed: &installed,
            plist: &TestPlist,
            rate: format.sample_rate,
            ids: Some(&t.snapshot.ids),
            eq_plugin: None,
        },
        &never(),
    )
    .expect("maps");
    theirs(imp, format, t.snapshot.origin, &never()).expect("theirs")
}

#[test]
fn region_gain_is_never_theirs() {
    // Ruling 11: the file has no clip gain, so its 0 dB is no change.
    let (doc, seq) = with_region_gain();
    for gain in [RegionGain::Apply, RegionGain::LeaveOut] {
        let t = trip_with(&doc, seq, gain);
        let p = plan_of(&t, &return_file(&t, Strip::Nothing, |_, _| {}), &t.base_doc);
        assert_eq!(decided(&p), vec![], "{gain:?}");

        // A format-1 snapshot has no gain option: Apply.
        let mut old = trip_with(&doc, seq, gain);
        old.snapshot.region_gain = None;
        if gain == RegionGain::Apply {
            let p = plan_of(
                &old,
                &return_file(&old, Strip::Nothing, |_, _| {}),
                &old.base_doc,
            );
            assert!(
                p.decisions.iter().all(|d| d.unit != Unit::Regions),
                "{:?}",
                decided(&p)
            );
        }
    }

    // Regions whose audio is offline in the scratch import have no hash.
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let th = theirs_offline(&t, &return_file(&t, Strip::Nothing, |_, _| {}));
    assert!(
        th.projection
            .tracks
            .iter()
            .flat_map(|x| &x.regions)
            .all(|r| r.media_hash.is_none()),
        "offline"
    );
    let p = plan(t.snapshot.clone(), th, &t.base_doc, false, &never()).expect("plans");
    assert!(
        p.decisions.iter().all(|d| d.unit != Unit::Regions),
        "{:?}",
        decided(&p)
    );
}

#[test]
fn regions_theirs_moved_are_theirs() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let path = return_file(&t, Strip::Nothing, |p, _| {
        clips(p, "t1a")[1].time += 1.0;
    });
    let p = plan_of(&t, &path, &t.base_doc);
    assert_eq!(
        decided(&p),
        vec![of(
            Unit::Regions,
            Outcome::Theirs,
            "Track 'Keys audio': regions"
        )]
    );
}

#[test]
fn vst_replacement_is_kept_and_listed() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let path = return_file(&t, Strip::Nothing, |p, _| {
        let c = channel(p, "c1");
        let d = c
            .devices
            .iter_mut()
            .find(|d| d.device_id.as_deref() == Some("org.example.Comp"))
            .unwrap();
        d.kind = DpDeviceKind::Vst2;
        d.device_id = Some("ABCDEF0123456789".into());
        d.device_name = "Fancy Comp".into();
        d.named.comment = None;
    });
    let p = plan_of(&t, &path, &t.base_doc);
    assert_eq!(
        decided(&p),
        vec![of(Unit::Devices, Outcome::Ours, "Strip 'Bass': plug-ins")]
    );
    let kept = item(&p.report, ItemKind::LeftOut, VST_KEPT);
    assert_eq!(kept.details, vec!["Strip 'Bass': Fancy Comp"]);
    assert!(
        !has(&p.report, core_io::dawproject::import::VST),
        "listed once, under VST_KEPT"
    );
    assert_eq!(p.preview.kept, 1);
}

#[test]
fn song_info_merges_field_by_field() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let path = return_file(&t, Strip::Nothing, |_, m| {
        m.fields[0] = Some("Their Title".into());
    });
    let o = ours(&t, |h, _| {
        set_info(h, |i| i.artist = Some("Our Artist".into()))
    });
    let p = plan_of(&t, &path, &o);
    assert_eq!(
        decided(&p),
        vec![
            of(Unit::Info(0), Outcome::Theirs, "Song info: title"),
            of(Unit::Info(1), Outcome::Ours, "Song info: artist"),
        ]
    );
    assert_eq!(p.preview.conflicts, 0);
}

#[test]
fn tempo_and_meter_are_whole_maps() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let o = ours(&t, |h, ids| {
        set_tempo(h, ids.seq, &[(0, 120), (bar(16), 140)])
    });
    let mut there = t.base_doc.clone();
    {
        let mut h = History::new(there);
        set_tempo(&mut h, seq, &[(0, 120), (bar(8), 100)]);
        run(
            &mut h,
            Command::Sequence(SequenceCmd::SetMeter {
                seq,
                meter: MeterMap::new(vec![
                    MeterEntry {
                        tick: Tick(0),
                        meter: Meter { num: 4, den: 4 },
                        key: KeySig::default(),
                    },
                    MeterEntry {
                        tick: Tick(bar(12)),
                        meter: Meter { num: 3, den: 4 },
                        key: KeySig::default(),
                    },
                ])
                .unwrap(),
            }),
        );
        there = h.doc().clone();
    }
    let path = return_file(&t, Strip::Nothing, |p, _| {
        tempo_of(p, &there, seq);
        meter_of(p, &there, seq);
    });
    let p = plan_of(&t, &path, &o);
    assert_eq!(
        decided(&p),
        vec![
            of(Unit::Tempo, Outcome::Conflict, "Tempo map"),
            of(Unit::Meter, Outcome::Theirs, "Meter map"),
        ]
    );
    let tempo = decision(&p, &Unit::Tempo);
    assert_eq!(
        tempo.ours.as_deref(),
        Some("120 BPM at bar 1; 140 BPM at bar 17")
    );
    assert_eq!(
        tempo.theirs.as_deref(),
        Some("120 BPM at bar 1; 100 BPM at bar 9")
    );
}

#[test]
fn deleted_tracks_holding_what_the_file_cannot_carry_are_kept_empty() {
    // Ruling 7: the keep rule reads the lane in ours.
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let path = return_file(&t, Strip::Nothing, |p, _| remove_track(p, "t1a"));
    let keeps: [(&str, Box<OursEdit>); 4] = [
        (
            "monitoring",
            Box::new(|h, ids| {
                run(
                    h,
                    Command::Lane(LaneCmd::SetMonitor {
                        seq: ids.seq,
                        lane: ids.keys,
                        monitor: MonitorMode::Input,
                    }),
                )
            }),
        ),
        (
            "an inactive take",
            Box::new(|h, ids| {
                let first = h.doc().lane(ids.seq, ids.keys).unwrap().active_take;
                run(
                    h,
                    Command::Lane(LaneCmd::AddTake {
                        seq: ids.seq,
                        lane: ids.keys,
                        name: "Take 2".into(),
                    }),
                );
                run(
                    h,
                    Command::Lane(LaneCmd::SetActiveTake {
                        seq: ids.seq,
                        lane: ids.keys,
                        take: first,
                    }),
                );
            }),
        ),
        (
            "its own length",
            Box::new(|h, ids| {
                run(
                    h,
                    Command::Lane(LaneCmd::SetLength {
                        seq: ids.seq,
                        lane: ids.keys,
                        length: Some(Tick(bar(8))),
                        looped: false,
                        locked: false,
                    }),
                )
            }),
        ),
        ("nothing", Box::new(|_, _| {})),
    ];
    for (why, edit) in keeps {
        let o = ours(&t, |h, ids| edit(h, ids));
        let p = plan_of(&t, &path, &o);
        let want = match why {
            "monitoring" | "an inactive take" | "its own length" => Outcome::KeptEmpty,
            _ => Outcome::Removed,
        };
        assert_eq!(
            decided(&p),
            vec![of(Unit::Track, want, "Track 'Keys audio'")],
            "{why}"
        );
        if want == Outcome::KeptEmpty {
            let kept = item(&p.report, ItemKind::Conflict, KEPT_EMPTY);
            assert_eq!(kept.details, vec!["Track 'Keys audio'"], "{why}");
        }
    }
}

// ---------------------------------------------------------------- preview and report

/// The fixture with four more markers, M1 to M4 at bars 5 to 8.
fn with_markers() -> (Document, SeqId) {
    let (doc, seq) = fixture();
    let mut h = History::new(doc);
    set_markers(
        &mut h,
        seq,
        &[
            ("Verse", 0),
            ("Chorus", bar(2)),
            ("M1", bar(4)),
            ("M2", bar(5)),
            ("M3", bar(6)),
            ("M4", bar(7)),
        ],
    );
    (h.doc().clone(), seq)
}

#[test]
fn preview_counts() {
    let (doc, seq) = with_markers();
    let t = trip(&doc, seq);
    let mut there = t.base_doc.clone();
    {
        let mut h = History::new(there);
        set_tempo(&mut h, seq, &[(0, 120), (bar(8), 100)]);
        there = h.doc().clone();
    }
    let path = return_file(&t, Strip::Nothing, |p, m| {
        set_db(p, "c1", -3.0); // Theirs
        m.fields[0] = Some("Their Title".into()); // Theirs
        bass_note(p).key = 38; // Same
        tempo_of(p, &there, seq); // Conflict
        remove_marker(p, "M1"); // Removed
        remove_track(p, "t1a"); // KeptEmpty
        remove_marker(p, "M2"); // DeletedThere
        move_marker(p, "M3", 6.0 * BAR_BEATS + 2.0); // DeletedHere
        markers(p).push(DpMarker {
            named: DpNamed {
                name: Some("Bridge".into()),
                ..DpNamed::default()
            },
            time: 8.0 * BAR_BEATS,
        }); // Added
    });
    let o = ours(&t, |h, ids| {
        run(
            h,
            Command::Mixer(MixerCmd::SetPan {
                strip: ids.keys_strip,
                pan: -0.5,
            }),
        ); // Ours
        set_info(h, |i| i.artist = Some("Our Artist".into())); // Ours
        set_pitch(h, ids.bass_note, 38); // Same
        set_tempo(h, ids.seq, &[(0, 120), (bar(16), 140)]); // Conflict
        run(
            h,
            Command::Lane(LaneCmd::SetMonitor {
                seq: ids.seq,
                lane: ids.keys,
                monitor: MonitorMode::Input,
            }),
        ); // KeptEmpty
        set_markers(
            h,
            ids.seq,
            &[
                ("Verse", 0),
                ("Chorus", bar(2)),
                ("M1", bar(4)),
                ("M2", bar(5) + PPQ * 2), // DeletedThere
                ("M4", bar(7)),           // M3: DeletedHere
            ],
        );
    });
    let p = plan_of(&t, &path, &o);
    assert_eq!(
        decided(&p),
        vec![
            of(Unit::Notes, Outcome::Same, "Track 'Bass': notes"),
            of(Unit::Track, Outcome::KeptEmpty, "Track 'Keys audio'"),
            of(
                Unit::Strip(StripField::Level),
                Outcome::Theirs,
                "Strip 'Bass': level"
            ),
            of(
                Unit::Strip(StripField::Pan),
                Outcome::Ours,
                "Strip 'Keys': pan"
            ),
            of(Unit::Marker, Outcome::Removed, "Marker 'M1'"),
            of(Unit::Marker, Outcome::DeletedThere, "Marker 'M2'"),
            of(Unit::Marker, Outcome::DeletedHere, "Marker 'M3'"),
            of(Unit::Marker, Outcome::Added, "Marker 'Bridge'"),
            of(Unit::Tempo, Outcome::Conflict, "Tempo map"),
            of(Unit::Info(0), Outcome::Theirs, "Song info: title"),
            of(Unit::Info(1), Outcome::Ours, "Song info: artist"),
        ]
    );
    let tempo = "Tempo map: here 120 BPM at bar 1; 140 BPM at bar 17, \
                 there 120 BPM at bar 1; 100 BPM at bar 9";
    assert_eq!(
        p.preview,
        MergePreview {
            applied: 3,
            kept: 2,
            added: 1,
            removed: 1,
            conflicts: 4,
            conflict_lines: vec![
                "Track 'Keys audio'".to_owned(),
                "Marker 'M2'".to_owned(),
                "Marker 'M3'".to_owned(),
                tempo.to_owned(),
            ],
        }
    );
    assert_eq!(
        summary(&p.preview),
        "Merged: 3 applied, 2 kept, 1 added, 1 removed, 4 in conflict"
    );
    assert_eq!(
        item(&p.report, ItemKind::Conflict, CONFLICT_SETTING).details,
        vec![tempo]
    );
}

/// Every line the plan lists, with its kind, across the cases that make
/// each one.
#[test]
fn report_lines_are_listed() {
    let kind_of = |what: &str| {
        LINES
            .iter()
            .find(|(w, _)| *w == what)
            .map(|(_, k)| *k)
            .unwrap_or_else(|| panic!("{what} is not in LINES"))
    };
    for (what, kind) in [
        (CONFLICT_TAKE, ItemKind::Conflict),
        (text::THEIRS_TAKE, ItemKind::Conflict),
        (CONFLICT_SETTING, ItemKind::Conflict),
        (KEPT_EMPTY, ItemKind::Conflict),
        (DELETED_THERE, ItemKind::Conflict),
        (DELETED_HERE, ItemKind::Conflict),
        (ADDED_BOTH, ItemKind::Conflict),
        (NOT_APPLIED, ItemKind::Conflict),
        (text::LOOPS_KEPT, ItemKind::Conflict),
        (text::LOOPS_WRITTEN, ItemKind::Changed),
        (text::LOOPS_LONGER, ItemKind::Changed),
        (text::LOOPS_SHORTER, ItemKind::Changed),
        (text::PATTERNS_COUNTED, ItemKind::Changed),
        (PRIVATE_COPIES, ItemKind::Changed),
        (LOOPS_UNROLLED, ItemKind::Changed),
        (USES_AS_NOTES, ItemKind::Changed),
        (SEND_CURVES_GONE, ItemKind::Changed),
        (text::BUILTINS_GONE, ItemKind::Changed),
        (text::LOOPS_BACK, ItemKind::Changed),
        (VST_KEPT, ItemKind::LeftOut),
        (MERGED, ItemKind::Note),
        (BY_NAME, ItemKind::Note),
        (SNAPSHOT_CHOSEN, ItemKind::Note),
        (OLD_EXPORT, ItemKind::Note),
        (SHARED_ELSEWHERE, ItemKind::Note),
        (TAKE_PARTS, ItemKind::Note),
    ] {
        assert_eq!(kind_of(what), kind, "{what}");
    }
    assert_eq!(LINES.len(), 26);

    let mut reports: Vec<Report> = Vec::new();
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);

    // Conflicts: a setting, a deletion each way, a kept-empty track.
    let o = ours(&t, |h, ids| {
        set_gain(h, ids.bass_strip, -9.0);
        set_gain(h, ids.reverb, -4.0);
        run(
            h,
            Command::Lane(LaneCmd::SetMonitor {
                seq: ids.seq,
                lane: ids.keys,
                monitor: MonitorMode::Input,
            }),
        );
        set_markers(h, ids.seq, &[("Chorus", bar(2))]);
    });
    let path = return_file(&t, Strip::Nothing, |p, _| {
        set_db(p, "c1", -3.0);
        p.structure.retain(
            |i| !matches!(i, DpStructureItem::Track(t) if t.named.id.as_deref() == Some("b4")),
        );
        remove_track(p, "t1a");
        move_marker(p, "Verse", 1.0);
    });
    reports.push(plan_of(&t, &path, &o).report);

    // Left out: a plug-in VizDAW cannot host.
    let vst = return_file(&t, Strip::Nothing, |p, _| {
        let d = &mut channel(p, "c1").devices[1];
        d.kind = DpDeviceKind::Vst2;
        d.device_name = "Fancy Comp".into();
    });
    reports.push(plan_of(&t, &vst, &t.base_doc).report);

    // Notes: tags lost; the snapshot chosen; an old export; a take of one
    // part of a split track.
    reports.push(plan_of(&t, &return_file(&t, Strip::Both, |_, _| {}), &t.base_doc).report);
    reports.push(
        plan_with(
            &t,
            &return_file(&t, Strip::Both, |_, _| {}),
            &t.base_doc,
            true,
        )
        .report,
    );
    let mut old = trip(&doc, seq);
    old.snapshot.format = 1;
    old.snapshot.identity = None;
    old.snapshot.region_gain = None;
    let p = plan_of(
        &old,
        &return_file(&old, Strip::Nothing, |_, _| {}),
        &old.base_doc,
    );
    assert!(has(&p.report, OLD_EXPORT));
    assert!(!has(&p.report, BY_NAME), "an old export says OLD_EXPORT");
    reports.push(p.report);
    let o = ours(&t, |h, _| {
        let keys_note = EventId(t.snapshot.identity.as_ref().unwrap().tracks[1].notes[0].event);
        set_pitch(h, keys_note, 62);
    });
    let path = return_file(&t, Strip::Nothing, |p, _| {
        let clip = &mut clips(p, "t1")[0];
        if let Some(DpTimeline::Notes(n)) = clip.content.as_deref_mut() {
            n.notes[0].key = 64;
        }
    });
    let p = plan_of(&t, &path, &o);
    assert_eq!(
        decided(&p),
        vec![of(Unit::Notes, Outcome::Conflict, "Track 'Keys': notes")]
    );
    assert_eq!(p.preview.conflict_lines, vec!["Track 'Keys': notes"]);
    reports.push(p.report);

    let merged = text::merged(t.snapshot.exported_at);
    assert_eq!(
        merged,
        "This file was merged into the project it came from (the export of 2023-11-14)"
    );
    for (what, kind, detail) in [
        (
            CONFLICT_SETTING,
            ItemKind::Conflict,
            Some("Strip 'Bass': level: here \u{2212}9.0 dB, there \u{2212}3.0 dB"),
        ),
        (KEPT_EMPTY, ItemKind::Conflict, Some("Track 'Keys audio'")),
        (DELETED_THERE, ItemKind::Conflict, Some("Bus 'Reverb'")),
        (DELETED_HERE, ItemKind::Conflict, Some("Marker 'Verse'")),
        (
            VST_KEPT,
            ItemKind::LeftOut,
            Some("Strip 'Bass': Fancy Comp"),
        ),
        (merged.as_str(), ItemKind::Note, None),
        (BY_NAME, ItemKind::Note, None),
        (SNAPSHOT_CHOSEN, ItemKind::Note, None),
        (OLD_EXPORT, ItemKind::Note, None),
        (TAKE_PARTS, ItemKind::Note, Some("Keys")),
    ] {
        let found = reports
            .iter()
            .find_map(|r| r.items.iter().find(|i| i.what == what && i.kind == kind));
        let found = found.unwrap_or_else(|| panic!("no {kind:?} '{what}'"));
        if let Some(d) = detail {
            assert!(
                found.details.iter().any(|x| x == d),
                "{what}: {:?}",
                found.details
            );
        }
    }
    // The import's own note that the file came from VizDAW is replaced.
    for r in &reports {
        assert!(!has(r, core_io::dawproject::import::FROM_VIZDAW));
        // The take is listed when the merge is applied (Task 6); none of
        // these cases edits inside a use, so the preview's dry run (Task 6b
        // fix round 1) lists no Ruling 8 line.
        for later in [
            CONFLICT_TAKE,
            text::THEIRS_TAKE,
            PRIVATE_COPIES,
            LOOPS_UNROLLED,
            USES_AS_NOTES,
            SHARED_ELSEWHERE,
        ] {
            assert!(!has(r, later), "{later}");
        }
    }
    assert_eq!(
        text::conflict_take("Bass", "Returned 2026-11-13"),
        "Bass: take \u{201c}Returned 2026-11-13\u{201d}"
    );
}

#[test]
fn values_are_written_as_the_app_shows_them() {
    assert_eq!(text::level(-6.0), "\u{2212}6.0 dB");
    assert_eq!(text::level(3.0), "+3.0 dB");
    assert_eq!(text::level(0.0), "0.0 dB");
    assert_eq!(text::level(-0.04), "0.0 dB");
    assert_eq!(text::level(-144.0), "\u{2212}\u{221e} dB");
    assert_eq!(text::level(f64::NEG_INFINITY), "\u{2212}\u{221e} dB");
    assert_eq!(text::level(f64::NAN), "\u{2212}\u{221e} dB");
    assert_eq!(text::pan(0.0), "C");
    assert_eq!(text::pan(-0.24), "L 24");
    assert_eq!(text::pan(0.1), "R 10");
    assert_eq!(text::on_off(true), "on");
    assert_eq!(text::on_off(false), "off");
    assert_eq!(text::bpm(120_000), "120 BPM");
    assert_eq!(text::bpm(120_500), "120.5 BPM");
    assert_eq!(text::points(12), "12 points");
    assert_eq!(text::points(1), "1 point");
    assert_eq!(text::utc_date(0), "1970-01-01");
    assert_eq!(text::utc_date(951_782_400), "2000-02-29");
    assert!(text::utc_date(u64::MAX).len() >= 10);
    assert_eq!(
        summary(&MergePreview {
            conflicts: 1,
            ..MergePreview::default()
        }),
        "Merged: 0 applied, 0 kept, 0 added, 0 removed, 1 in conflict"
    );
}

// ---------------------------------------------------------------- fix round 1

/// Adds audio track `name` with an output path of its own; its strip.
fn add_audio_track(h: &mut History, seq: SeqId, name: &str) -> StripId {
    let r = h
        .execute(
            &Command::Routing(RoutingCmd::AddOutput {
                name: name.into(),
                reference: "hw:1".into(),
            }),
            &ViewFilter::default(),
        )
        .unwrap();
    let out = r
        .created
        .iter()
        .find_map(|i| match i {
            AnyId::Output(o) => Some(*o),
            _ => None,
        })
        .unwrap();
    let r = h
        .execute(
            &Command::Lane(LaneCmd::Add {
                seq,
                name: name.into(),
                index: None,
            }),
            &ViewFilter::default(),
        )
        .unwrap();
    let lane = r
        .created
        .iter()
        .find_map(|i| match i {
            AnyId::Lane(l) => Some(*l),
            _ => None,
        })
        .unwrap();
    run(
        h,
        Command::Lane(LaneCmd::SetOutput {
            seq,
            lane,
            output: Some(out),
        }),
    );
    h.doc()
        .mixer()
        .strips()
        .iter()
        .find(|(_, s)| s.kind == StripKind::AudioPath(out))
        .map(|(id, _)| *id)
        .unwrap()
}

/// The returned file is `doc`'s export (its project and metadata), as
/// the other DAW would write a project it was given.
fn returned_as(t: &Trip, doc: &Document) -> PathBuf {
    let (project, metadata) = exported(doc, t.seq);
    return_file(t, Strip::Nothing, move |p, m| {
        *p = project;
        *m = metadata;
    })
}

#[test]
fn parts_added_on_both_sides_under_one_name() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);

    // Equal: the same file merged before adds nothing.
    let mut extra = History::new(t.base_doc.clone());
    let path_strip = add_audio_track(&mut extra, seq, "Extra");
    let there = returned_as(&t, extra.doc());
    let p = plan_of(&t, &there, extra.doc());
    assert_eq!(
        decided(&p),
        vec![of(Unit::Track, Outcome::Same, "Track 'Extra'")]
    );

    // An audio track that differs: ours stays, theirs is listed.
    set_gain(&mut extra, path_strip, -3.0);
    let p = plan_of(&t, &there, extra.doc());
    assert_eq!(
        decided(&p),
        vec![of(Unit::Track, Outcome::Conflict, "Track 'Extra'")]
    );
    assert_eq!(
        item(&p.report, ItemKind::Conflict, ADDED_BOTH).details,
        vec!["Track 'Extra'"]
    );
    assert_eq!(
        p.preview,
        MergePreview {
            conflicts: 1,
            conflict_lines: vec!["Track 'Extra'".to_owned()],
            ..MergePreview::default()
        }
    );

    // A notes track that differs: its notes are a notes conflict (theirs
    // becomes the alternate take), and the rest is listed.
    let path = return_file(&t, Strip::Nothing, |p, _| {
        add_new_parts(p);
        p.structure.retain(
            |i| !matches!(i, DpStructureItem::Track(t) if t.named.id.as_deref() == Some("bnew")),
        );
        remove_marker(p, "Bridge");
    });
    let o = ours(&t, |h, ids| {
        let dest = h.doc().lane(ids.seq, ids.keys).unwrap().midi_dest;
        let r = h
            .execute(
                &Command::Lane(LaneCmd::Add {
                    seq: ids.seq,
                    name: "New".into(),
                    index: None,
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let lane = r
            .created
            .iter()
            .find_map(|i| match i {
                AnyId::Lane(l) => Some(*l),
                _ => None,
            })
            .unwrap();
        run(
            h,
            Command::Lane(LaneCmd::SetDest {
                seq: ids.seq,
                lane,
                dest,
            }),
        );
    });
    let p = plan_of(&t, &path, &o);
    assert_eq!(
        decided(&p),
        vec![
            of(Unit::Notes, Outcome::Conflict, "Track 'New': notes"),
            of(Unit::Track, Outcome::Conflict, "Track 'New'"),
        ]
    );
    let notes = decision(&p, &Unit::Notes);
    assert_eq!(notes.ours.as_deref(), Some("0 notes"));
    assert_eq!(notes.theirs.as_deref(), Some("1 note"));
    assert!(p.decisions.iter().all(|d| d.outcome != Outcome::Ours));

    // A bus that differs.
    let path = return_file(&t, Strip::Nothing, |p, _| {
        add_new_parts(p);
        remove_track(p, "tnew");
        remove_marker(p, "Bridge");
    });
    let o = ours(&t, |h, _| {
        let r = h
            .execute(
                &Command::Mixer(MixerCmd::AddBus {
                    name: "Hall".into(),
                    index: None,
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let hall = r
            .created
            .iter()
            .find_map(|i| match i {
                AnyId::Strip(s) => Some(*s),
                _ => None,
            })
            .unwrap();
        set_gain(h, hall, -3.0);
    });
    let p = plan_of(&t, &path, &o);
    assert_eq!(
        decided(&p),
        vec![of(Unit::Bus, Outcome::Conflict, "Bus 'Hall'")]
    );
    assert_eq!(
        item(&p.report, ItemKind::Conflict, ADDED_BOTH).details,
        vec!["Bus 'Hall'"]
    );
}

#[test]
fn an_audio_channel_renamed_there_is_theirs() {
    // The import names an audio track's strip after the track; theirs'
    // name for it is the file's channel name.
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let renamed = || {
        return_file(&t, Strip::Nothing, |p, _| {
            channel(p, "c3").named.name = Some("Loops".into());
        })
    };
    let p = plan_of(&t, &renamed(), &t.base_doc);
    assert_eq!(
        decided(&p),
        vec![of(
            Unit::Strip(StripField::Name),
            Outcome::Theirs,
            "Strip 'Keys audio': name"
        )]
    );
    let d = decision(&p, &Unit::Strip(StripField::Name));
    assert_eq!(
        (d.ours.as_deref(), d.theirs.as_deref()),
        (Some("Audio 1"), Some("Loops"))
    );

    let here = ours(&t, |h, ids| {
        run(
            h,
            Command::Mixer(MixerCmd::RenameStrip {
                strip: ids.audio_strip,
                name: "Stems".into(),
            }),
        )
    });
    let p = plan_of(&t, &renamed(), &here);
    assert_eq!(
        decided(&p),
        vec![of(
            Unit::Strip(StripField::Name),
            Outcome::Conflict,
            "Strip 'Keys audio': name"
        )]
    );
    assert_eq!(
        item(&p.report, ItemKind::Conflict, CONFLICT_SETTING).details,
        vec!["Strip 'Keys audio': name: here Stems, there Loops"]
    );

    // Ours alone renamed it: kept. A channel with no name is no change.
    let p = plan_of(&t, &return_file(&t, Strip::Nothing, |_, _| {}), &here);
    assert_eq!(
        decided(&p),
        vec![of(
            Unit::Strip(StripField::Name),
            Outcome::Ours,
            "Strip 'Keys audio': name"
        )]
    );
    let nameless = return_file(&t, Strip::Nothing, |p, _| {
        channel(p, "c3").named.name = None;
    });
    assert_eq!(decided(&plan_of(&t, &nameless, &t.base_doc)), vec![]);
}

#[test]
fn an_audio_track_merged_before_is_the_same_whatever_its_channel_name() {
    // Theirs' channel is "Stems"; the merge adds the track's strip named
    // after the track ("Extra"), as the import does. Merging the file
    // again changes nothing.
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let mut there = History::new(t.base_doc.clone());
    let strip = add_audio_track(&mut there, seq, "Extra");
    run(
        &mut there,
        Command::Mixer(MixerCmd::RenameStrip {
            strip,
            name: "Stems".into(),
        }),
    );
    let path = returned_as(&t, there.doc());
    let mut here = History::new(t.base_doc.clone());
    add_audio_track(&mut here, seq, "Extra");
    let p = plan_of(&t, &path, here.doc());
    assert_eq!(
        decided(&p),
        vec![of(Unit::Track, Outcome::Same, "Track 'Extra'")]
    );
    assert!(!has(&p.report, ADDED_BOTH));
    assert_eq!(p.preview.conflicts, 0);
}

#[test]
fn a_notes_track_added_on_both_sides_with_no_notes_there_is_ours() {
    // No "0 notes" take: theirs has nothing to give.
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let ids = ids(&t);
    let mut there = History::new(t.base_doc.clone());
    let dest = there.doc().lane(seq, ids.keys).unwrap().midi_dest;
    let r = there
        .execute(
            &Command::Lane(LaneCmd::Add {
                seq,
                name: "New".into(),
                index: None,
            }),
            &ViewFilter::default(),
        )
        .unwrap();
    let lane = r
        .created
        .iter()
        .find_map(|i| match i {
            AnyId::Lane(l) => Some(*l),
            _ => None,
        })
        .unwrap();
    run(
        &mut there,
        Command::Lane(LaneCmd::SetDest { seq, lane, dest }),
    );
    let path = returned_as(&t, there.doc());
    let mut here = History::new(there.doc().clone());
    run(
        &mut here,
        Command::Event(EventCmd::Insert {
            seq,
            lane,
            events: vec![core_model::event::EventSpec::new(
                Tick(0),
                core_model::event::EventBody::note(62, 0x8000, Tick(PPQ)),
            )],
        }),
    );
    let p = plan_of(&t, &path, here.doc());
    assert_eq!(
        decided(&p),
        vec![of(Unit::Track, Outcome::Ours, "Track 'New'")]
    );
    assert_eq!(p.preview.conflicts, 0);
}

// ---------------------------------------------------------------- locked tracks

/// The fixture with a region on Bass.
fn with_bass_region() -> (Document, SeqId) {
    let (doc, seq) = fixture();
    let mut h = History::new(doc);
    let media = *h.doc().media().keys().next().unwrap();
    let lane = h.doc().sequence(seq).unwrap().lanes[0].id;
    let insert = AudioCmd::Insert {
        seq,
        lane,
        tick: Tick(BAR * 2),
        media,
        source_offset: 0,
        length: 48_000,
        gain_db: 0.0,
        fade_in: Default::default(),
        fade_out: Default::default(),
    };
    run(&mut h, Command::Audio(insert));
    (h.doc().clone(), seq)
}

fn lock(h: &mut History, seq: SeqId, lane: LaneId) {
    let lanes = vec![lane];
    run(
        h,
        Command::Lane(LaneCmd::SetLocked {
            seq,
            lanes,
            locked: true,
        }),
    );
}

/// Every change the lock kept is listed with the reason, whether it would
/// have been an edit, an alternate take or a deletion, and none counts as
/// applied or removed.
#[test]
fn the_preview_lists_what_a_lock_kept() {
    let (doc, seq) = with_bass_region();
    let t = trip(&doc, seq);
    let bass = t.base_doc.sequence(seq).unwrap().lanes[0].clone();
    let mut strips = t.base_doc.mixer().strips().values();
    let strip = strips
        .find(|s| s.kind == StripKind::Instrument(bass.midi_dest.unwrap()))
        .unwrap()
        .id;
    let of_kind = |region: bool| {
        let mut e = bass.active().unwrap().events.values();
        e.find(|e| match e.body {
            EventBody::AudioRegion { .. } => region,
            EventBody::Note { .. } => !region,
            _ => false,
        })
        .unwrap()
        .id
    };
    let (note, region) = (of_kind(false), of_kind(true));
    let mv = |h: &mut History, events: Vec<EventId>, by: i64| {
        let delta = Tick(by);
        run(
            h,
            Command::Event(EventCmd::Move {
                events,
                delta,
                to_lane: None,
            }),
        );
    };
    let mut h = History::new(t.base_doc.clone());
    mv(&mut h, vec![note, region], PPQ);
    run(
        &mut h,
        Command::Lane(LaneCmd::Rename {
            seq,
            lane: bass.id,
            name: "Low".into(),
        }),
    );
    let point = EventBody::automation(AutomationTarget::StripFader(strip), 0.5);
    run(
        &mut h,
        Command::Event(EventCmd::Insert {
            seq,
            lane: bass.id,
            events: vec![EventSpec::new(Tick(0), point)],
        }),
    );
    let changed = returned_as(&t, h.doc());
    let deleted = return_file(&t, Strip::Nothing, |p, _| {
        for name in ["Bass", "Bass audio"] {
            let id = tracks(p)
                .find(|t| t.named.name.as_deref() == Some(name))
                .and_then(|t| t.named.id.clone());
            if let Some(id) = id {
                remove_track(p, &id);
            }
        }
    });

    // Unlocked: what the lock is about to keep.
    let open = plan_of(&t, &changed, &t.base_doc);
    assert!(open.preview.applied >= 4, "{:?}", decided(&open));

    for ours_too in [false, true] {
        let mut o = History::new(t.base_doc.clone());
        if ours_too {
            mv(&mut o, vec![note, region], 2 * PPQ);
        }
        lock(&mut o, seq, bass.id);
        let p = plan_of(&t, &changed, o.doc());
        let c = &p.preview;
        // The file's name for the strip of Bass's audio part: the mixer is
        // free.
        let applied = p.decisions.iter().filter(|d| d.outcome == Outcome::Theirs);
        let applied: Vec<_> = applied.map(|d| &d.unit).collect();
        assert_eq!(applied, [&Unit::Strip(StripField::Name)]);
        assert_eq!((c.applied, c.removed), (1, 0), "{:?}", decided(&p));
        let lines = &item(&p.report, ItemKind::Conflict, NOT_APPLIED).details;
        for part in ["name", "notes", "regions", "level automation"] {
            let found = lines
                .iter()
                .filter(|l| l.contains(&format!(": {part} (Bass is locked): here ")))
                .count();
            // Both parts of the split track have a name.
            let want = if part == "name" { 2 } else { 1 };
            assert_eq!(found, want, "{part}: {lines:#?}");
        }
        assert_eq!(lines.len(), c.conflicts as usize, "{lines:#?}");
        assert_eq!(lines, &c.conflict_lines);
        assert!(!has(&p.report, TAKE_PARTS));
    }

    let mut o = History::new(t.base_doc.clone());
    lock(&mut o, seq, bass.id);
    let p = plan_of(&t, &deleted, o.doc());
    let c = &p.preview;
    assert_eq!((c.applied, c.removed), (0, 0), "{:?}", decided(&p));
    assert_eq!(
        item(&p.report, ItemKind::Conflict, NOT_APPLIED).details,
        [
            "Track 'Bass': deleted in the other DAW (Bass is locked)",
            "Track 'Bass audio': deleted in the other DAW (Bass is locked)",
        ]
    );
    assert_eq!(text::track_locked("Bass"), "Bass is locked");
}

/// The lock leaves the mixer free (H2): theirs' level and pan land.
#[test]
fn the_mixer_of_a_locked_track_still_merges() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let i = ids(&t);
    let path = return_file(&t, Strip::Nothing, |p, _| {
        set_db(p, "c1", -3.0);
        let pan = channel(p, "c1").pan.as_deref_mut().expect("a pan");
        // The file's pan runs from 0 to 1.
        pan.value = Some(0.75);
    });
    let o = ours(&t, |h, i| lock(h, seq, i.bass));
    let p = plan_of(&t, &path, &o);
    for (field, what) in [(StripField::Level, "level"), (StripField::Pan, "pan")] {
        let d = decision(&p, &Unit::Strip(field));
        assert_eq!(d.outcome, Outcome::Theirs, "{what}");
    }
    assert!(!has(&p.report, NOT_APPLIED));
    let mut h = History::new(o.clone());
    h.begin(LABEL).unwrap();
    apply_merge(&mut h, &p, "2026-11-13", &mut Report::default()).expect("applies");
    h.commit().unwrap();
    let strip = h.doc().mixer().strip(i.bass_strip).unwrap();
    assert!((strip.gain_db + 3.0).abs() < 1e-6, "{}", strip.gain_db);
    assert!((strip.pan - 0.5).abs() < 1e-6, "{}", strip.pan);
    assert_eq!(
        h.doc().lane(seq, i.bass).unwrap(),
        o.lane(seq, i.bass).unwrap()
    );
}
