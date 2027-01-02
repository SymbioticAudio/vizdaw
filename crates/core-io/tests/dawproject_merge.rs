//! The merge applied (plan 6e Task 6, Rulings 5–7 and 9–11): each test
//! exports `common::merge::fixture()` (its "Bass" strip at −6 dB), makes
//! theirs (the returned file, edited in the file or as commands on a copy
//! of the exported document and exported again) and ours (`History`
//! commands on a copy of the exported document), plans, then applies the
//! plan inside `begin(LABEL)` … `commit()` on a `History` of ours.

mod common;

use common::generators::loose;
use common::merge::{
    Strip, Trip, clap, fixture, return_file, stripped_package, theirs_of, trip, vizdaw_only,
};
use common::package::{TestPlist, media_of};
use core_engine::fixtures::{BAR, Builder, Q};
use core_io::dawproject::import::{FROM_VIZDAW, ImportEnv, MediaSource, map};
use core_io::dawproject::merge::apply::{LABEL, apply_merge};
use core_io::dawproject::merge::decide::{Decision, MergePlan, MergePreview, Outcome, Unit, plan};
use core_io::dawproject::merge::text::{
    self, CONFLICT_SETTING, CONFLICT_TAKE, DELETED_HERE, KEPT_EMPTY, NOT_APPLIED, NOTHING,
    THEIRS_TAKE, summary,
};
use core_io::dawproject::merge::theirs::{Theirs, theirs};
use core_io::dawproject::package::open;
use core_io::dawproject::record::{PStrip, PTrack, Projection, projection};
use core_io::dawproject::{
    DpClip, DpExpression, DpMarker, DpNamed, DpNote, DpPointValue, DpPoints, DpProject, DpTimeline,
};
use core_io::limits::PackageLimits;
use core_io::report::{ItemKind, Report};
use core_model::automation::{AutomationMode, AutomationTarget, SendIndex};
use core_model::command::{
    AudioCmd, Command, CrossfadeLength, EventCmd, LaneCmd, LoopChange, LooperCmd, MixerCmd,
    NewLoop, NewMedia, ReferenceCmd, RegionCmd, RoutingCmd, SequenceCmd, SettingsCmd,
};
use core_model::document::{DestKind, Document};
use core_model::event::{EventBody, EventSpec, Fade, FadeShape, LoopCount};
use core_model::file::to_json;
use core_model::history::History;
use core_model::ids::{
    AnyId, EventId, LaneId, MediaId, PluginInstanceId, SeqId, StepRowId, StripId,
};
use core_model::input_fx::{InputFx, InputFxKind};
use core_model::lane::{Lane, LaneInput, MonitorMode, QuantizeSpec};
use core_model::learn::{LearnKind, LearnMap, LearnMode, LearnSource};
use core_model::looper::LoopUnit;
use core_model::mixer::{AuxSend, Output, ParamId, PluginFormat, PluginRef, PluginSlot, StripKind};
use core_model::mpe::MpeConfig;
use core_model::pattern::{NEW_HIT, Step, StepPattern, StepRow, StepSize};
use core_model::rules;
use core_model::selection::ViewFilter;
use core_model::sequence::{KeySlot, Marker, SeqLength};
use core_model::shape::SegmentShape;
use core_model::tempo::{Bpm, TempoMap, TempoPoint};
use core_model::time::Tick;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

// ---------------------------------------------------------------- helpers

/// The date the tests merge on.
const DATE: &str = "2026-11-13";

fn never() -> AtomicBool {
    AtomicBool::new(false)
}

/// Who the fixture's parts are (from the snapshot's identity).
#[allow(dead_code)]
struct Ids {
    seq: SeqId,
    bass: LaneId,
    keys: LaneId,
    bass_strip: StripId,
    reverb: StripId,
    /// Bass's first note (tick 0, key 36).
    bass_note: EventId,
    /// Keys' note (tick 0, key 60).
    keys_note: EventId,
    /// The Comp insert on Bass's strip.
    comp: PluginInstanceId,
}

fn ids(t: &Trip) -> Ids {
    let i = t.snapshot.identity.as_ref().expect("format 2");
    let strip = |n: usize| StripId(i.strips[n].strip.expect("a strip"));
    let bass_strip = strip(0);
    let comp = t
        .base_doc
        .mixer()
        .strip(bass_strip)
        .unwrap()
        .inserts
        .front()
        .unwrap()
        .id;
    Ids {
        seq: t.seq,
        bass: LaneId(i.tracks[0].lane),
        keys: LaneId(i.tracks[1].lane),
        bass_strip,
        reverb: strip(3),
        bass_note: EventId(i.tracks[0].notes[0].event),
        keys_note: EventId(i.tracks[1].notes[0].event),
        comp,
    }
}

fn run(h: &mut History, cmd: Command) {
    h.execute(&cmd, &ViewFilter::default()).expect("runs");
}

/// `doc` edited by `edit` (with the fixture's IDs from `t`).
fn edited(t: &Trip, doc: &Document, edit: impl FnOnce(&mut History, &Ids)) -> Document {
    let ids = ids(t);
    let mut h = History::new(doc.clone());
    edit(&mut h, &ids);
    h.doc().clone()
}

/// Ours: the exported document, edited by `edit`.
fn ours(t: &Trip, edit: impl FnOnce(&mut History, &Ids)) -> Document {
    edited(t, &t.base_doc, edit)
}

/// The plan for the file at `path` against `ours`.
fn plan_of(t: &Trip, path: &Path, ours: &Document) -> MergePlan {
    plan(
        t.snapshot.clone(),
        theirs_of(t, path),
        ours,
        chosen(),
        &never(),
    )
    .expect("plans")
}

static DOCS: AtomicUsize = AtomicUsize::new(0);

/// Theirs as the other DAW would return `doc` (an edited copy of
/// `t.base_doc`): `doc` exported with the harness's IDs, packaged as the
/// test's [`strip()`] says (with its record, which names `t`'s export,
/// unless stripped), opened and mapped with the snapshot's IDs trusted when
/// the record is there.
fn theirs_doc(t: &Trip, doc: &Document) -> Theirs {
    theirs_with(t, doc, |_| {})
}

/// [`theirs_doc`], with the media a conversion made changed by `media`.
fn theirs_with(
    t: &Trip,
    doc: &Document,
    tweak: impl FnOnce(&mut std::collections::BTreeMap<usize, MediaSource>),
) -> Theirs {
    let x = trip(doc, t.seq).export;
    let n = DOCS.fetch_add(1, Ordering::Relaxed);
    let path = t.dir.path().join(format!("Doc {n}.dawproject"));
    std::fs::write(&path, stripped_package(&x, strip())).expect("writes");
    let pkg = open(&path, &PackageLimits::default(), &never()).expect("opens");
    let mut media = media_of(&pkg, &x, doc);
    tweak(&mut media);
    let installed = |_: core_model::mixer::PluginFormat, _: &str| true;
    let format = t.base_doc.settings().format;
    let trusted = pkg.ret.record.is_some();
    let imp = map(
        &pkg,
        &media,
        &ImportEnv {
            installed: &installed,
            plist: &TestPlist,
            rate: format.sample_rate,
            ids: trusted.then_some(&t.snapshot.ids),
            eq_plugin: None,
        },
        &never(),
    )
    .expect("maps");
    theirs(imp, format, t.snapshot.origin, &never()).expect("theirs")
}

/// The plan for theirs `doc` (an edited copy of `t.base_doc`) against
/// `ours`.
fn plan_doc(t: &Trip, doc: &Document, ours: &Document) -> MergePlan {
    plan(
        t.snapshot.clone(),
        theirs_doc(t, doc),
        ours,
        chosen(),
        &never(),
    )
    .expect("plans")
}

/// `plan` applied on a `History` of `ours` in one transaction labelled
/// [`LABEL`], merged on [`DATE`].
fn apply_on(ours: &Document, plan: &MergePlan) -> (History, Report) {
    apply_history(History::new(ours.clone()), plan, DATE)
}

fn apply_history(mut h: History, plan: &MergePlan, date: &str) -> (History, Report) {
    let mut report = Report::default();
    h.begin(LABEL).expect("begins");
    apply_merge(&mut h, plan, date, &mut report).expect("applies");
    h.commit().expect("commits");
    if chosen() {
        // The heuristic path, with the snapshot chosen (Task 7).
        assert!(has(&report, text::SNAPSHOT_CHOSEN), "{:#?}", report.items);
        assert!(
            has(&report, text::BY_NAME) || has(&report, text::OLD_EXPORT),
            "{:#?}",
            report.items
        );
    }
    (h, report)
}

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

/// The lane named `name` in `seq`.
#[track_caller]
fn lane<'a>(doc: &'a Document, seq: SeqId, name: &str) -> &'a Lane {
    doc.sequence(seq)
        .unwrap()
        .lanes
        .iter()
        .find(|l| l.name == name)
        .unwrap_or_else(|| panic!("no track {name}"))
}

fn has_lane(doc: &Document, seq: SeqId, name: &str) -> bool {
    doc.sequence(seq)
        .unwrap()
        .lanes
        .iter()
        .any(|l| l.name == name)
}

/// The notes of `lane`'s active take: (tick, pitch).
fn notes_of(lane: &Lane) -> Vec<(i64, u8)> {
    lane.active()
        .unwrap()
        .events
        .values()
        .filter_map(|e| match e.body {
            EventBody::Note { pitch, .. } => Some((e.tick.0, pitch)),
            _ => None,
        })
        .collect()
}

/// The take named `name` on `lane`.
#[track_caller]
fn take<'a>(lane: &'a Lane, name: &str) -> &'a core_model::lane::Take {
    lane.takes
        .iter()
        .find(|t| t.name == name)
        .unwrap_or_else(|| {
            panic!(
                "no take {name} in {:?}",
                lane.takes.iter().map(|t| &t.name).collect::<Vec<_>>()
            )
        })
}

/// A projection with levels rounded to 1e-6 dB, so a level that went
/// through the file's linear form compares equal.
fn rounded(mut p: Projection) -> Projection {
    let r = |x: f64| (x * 1e6).round() / 1e6;
    for s in &mut p.strips {
        s.gain_db = r(s.gain_db);
        s.pan = r(s.pan);
        for send in &mut s.sends {
            send.1 = r(send.1);
        }
    }
    p
}

fn gain(doc: &Document, strip: StripId) -> f64 {
    doc.mixer().strip(strip).unwrap().gain_db
}

fn markers_of(doc: &Document, seq: SeqId) -> Vec<(i64, String)> {
    doc.sequence(seq)
        .unwrap()
        .markers
        .iter()
        .map(|m| (m.tick.0, m.name.clone()))
        .collect()
}

// ------------------------------------------------- theirs: the file's parts

fn tracks(p: &mut DpProject) -> impl Iterator<Item = &mut core_io::dawproject::DpTrack> {
    p.structure.iter_mut().filter_map(|i| match i {
        core_io::dawproject::DpStructureItem::Track(t) => Some(t),
        core_io::dawproject::DpStructureItem::Channel(_) => None,
    })
}

/// Sets channel `id`'s volume to `db`.
fn set_db(p: &mut DpProject, id: &str, db: f64) {
    let c = tracks(p)
        .filter_map(|t| t.channel.as_deref_mut())
        .find(|c| c.named.id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("no channel {id}"));
    let v = c.volume.as_deref_mut().expect("a volume");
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

/// The first note of the first clip on track `id` (Bass's first clip is
/// no sequence use).
fn first_note<'a>(p: &'a mut DpProject, id: &str) -> &'a mut DpNote {
    let clip = &mut clips(p, id)[0];
    match clip.content.as_deref_mut() {
        Some(DpTimeline::Notes(n)) => &mut n.notes[0],
        other => panic!("not notes: {other:?}"),
    }
}

/// Moves Bass's first note `beats` later, its clip long enough to hold
/// it.
fn move_bass_note(p: &mut DpProject, beats: f64) {
    let n = first_note(p, "t0");
    n.time += beats;
    let end = n.time + n.duration;
    let clip = &mut clips(p, "t0")[0];
    clip.duration = Some(clip.duration.unwrap_or(0.0).max(end));
    clip.play_stop = None;
}

fn add_marker(p: &mut DpProject, name: &str, beats: f64) {
    p.arrangement.as_mut().unwrap().markers.push(DpMarker {
        named: DpNamed {
            name: Some(name.into()),
            ..DpNamed::default()
        },
        time: beats,
    });
}

/// Takes the track with XML ID `id`, and its timeline, out of the file.
fn remove_track(p: &mut DpProject, id: &str) {
    use core_io::dawproject::DpStructureItem;
    p.structure
        .retain(|i| !matches!(i, DpStructureItem::Track(t) if t.named.id.as_deref() == Some(id)));
    let lanes = p.arrangement.as_mut().unwrap().lanes.as_mut().unwrap();
    lanes
        .items
        .retain(|i| !matches!(i, DpTimeline::Lanes(l) if l.head.track.as_deref() == Some(id)));
}

/// The owner's check: Bass's first note one beat later, the Bass strip
/// at −3 dB and a marker "Bridge" at bar 9.
fn owners_check(p: &mut DpProject) {
    move_bass_note(p, 1.0);
    set_db(p, "c1", -3.0);
    add_marker(p, "Bridge", 32.0);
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

fn add_note(h: &mut History, seq: SeqId, lane: LaneId, tick: i64, pitch: u8) {
    run(
        h,
        Command::Event(EventCmd::Insert {
            seq,
            lane,
            events: vec![EventSpec::new(
                Tick(tick),
                EventBody::Note {
                    pitch,
                    velocity: 0x8000,
                    release_velocity: 0x8000,
                    duration: Tick(Q),
                    attribute: None,
                    per_note: Default::default(),
                },
            )],
        }),
    );
}

fn created<T>(r: &core_model::command::Report, f: impl Fn(&AnyId) -> Option<T>) -> T {
    r.created.iter().find_map(f).expect("created")
}

// ---------------------------------------------------------------- the tests

#[test]
fn theirs_only_edits_are_applied() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let i = ids(&t);
    let path = return_file(&t, strip(), |p, _| owners_check(p));
    let p = plan_of(&t, &path, &t.base_doc);
    assert_eq!(
        p.preview,
        MergePreview {
            applied: 2,
            added: 1,
            ..MergePreview::default()
        }
    );
    let (h, report) = apply_on(&t.base_doc, &p);

    let bass = lane(h.doc(), seq, "Bass");
    assert!(notes_of(bass).contains(&(Q, 36)), "{:?}", notes_of(bass));
    assert!(!notes_of(bass).contains(&(0, 36)));
    assert!((gain(h.doc(), i.bass_strip) - -3.0).abs() < 1e-6);
    assert!(markers_of(h.doc(), seq).contains(&(8 * BAR, "Bridge".to_owned())));
    assert_eq!(h.undo_label(), Some("Merge DAWproject"));

    // Nothing else changed: the merged project is the exported one with
    // the three edits made as commands.
    let expected = ours(&t, |h, i| {
        run(
            h,
            Command::Event(EventCmd::Move {
                events: vec![i.bass_note],
                delta: Tick(Q),
                to_lane: None,
            }),
        );
        set_gain(h, i.bass_strip, -3.0);
        run(
            h,
            Command::Sequence(SequenceCmd::SetMarkers {
                seq: i.seq,
                markers: [("Verse", 0), ("Chorus", 2 * BAR), ("Bridge", 8 * BAR)]
                    .into_iter()
                    .map(|(n, tick)| Marker {
                        tick: Tick(tick),
                        name: n.into(),
                    })
                    .collect(),
            }),
        );
    });
    assert_eq!(
        rounded(projection(h.doc(), seq).unwrap()),
        rounded(projection(&expected, seq).unwrap())
    );
    assert_eq!(vizdaw_only(h.doc(), seq), vizdaw_only(&t.base_doc, seq));
    assert!(has(&report, &text::merged(t.snapshot.exported_at)));
    assert!(!has(&report, FROM_VIZDAW));
}

#[test]
fn ours_only_edits_are_kept() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let i = ids(&t);
    let path = return_file(&t, strip(), |p, _| set_db(p, "c1", -3.0));
    let o = ours(&t, |h, i| {
        run(
            h,
            Command::Lane(LaneCmd::Rename {
                seq: i.seq,
                lane: i.bass,
                name: "Bass 2".into(),
            }),
        );
        add_note(h, i.seq, i.bass, 2 * Q, 50);
    });
    let p = plan_of(&t, &path, &o);
    let (h, _) = apply_on(&o, &p);
    let bass = h.doc().lane(seq, i.bass).unwrap();
    assert_eq!(bass.name, "Bass 2");
    assert!(notes_of(bass).contains(&(2 * Q, 50)));
    assert!(notes_of(bass).contains(&(0, 36)));
    assert!((gain(h.doc(), i.bass_strip) - -3.0).abs() < 1e-6);
}

/// Theirs moves Bass's first note a beat; ours raises it to key 38.
fn notes_conflict(t: &Trip) -> (std::path::PathBuf, Document) {
    let path = return_file(t, strip(), |p, _| move_bass_note(p, 1.0));
    let o = ours(t, |h, i| set_pitch(h, i.bass_note, 38));
    (path, o)
}

#[test]
fn both_changed_notes_become_an_alternate_take() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let i = ids(&t);
    let (path, o) = notes_conflict(&t);
    let p = plan_of(&t, &path, &o);
    let before = o.lane(seq, i.bass).unwrap().clone();
    let (h, report) = apply_on(&o, &p);

    let bass = h.doc().lane(seq, i.bass).unwrap();
    assert_eq!(bass.takes.len(), 2);
    // Ours' take is still active and unchanged.
    assert_eq!(bass.active_take, before.active_take);
    assert_eq!(bass.active().unwrap(), before.active().unwrap());
    // The new take holds theirs' notes as they play: the moved note and
    // the riff's six.
    let returned = take(bass, "Returned 2026-11-13");
    let mut notes: Vec<(i64, u8)> = returned
        .events
        .values()
        .filter_map(|e| match e.body {
            EventBody::Note { pitch, .. } => Some((e.tick.0, pitch)),
            _ => None,
        })
        .collect();
    notes.sort();
    assert_eq!(notes.len(), 7, "{notes:?}");
    assert!(notes.contains(&(Q, 36)));
    assert!(!notes.iter().any(|n| n.1 == 38));
    assert!(
        returned
            .events
            .values()
            .all(|e| !matches!(e.body, EventBody::Reference { .. }))
    );
    assert_eq!(p.preview.conflict_lines, ["Track 'Bass': notes"]);
    let line = item(&report, ItemKind::Conflict, CONFLICT_TAKE);
    assert_eq!(
        line.what,
        "Tracks changed here and in the other DAW (the other DAW's version is an alternate take)"
    );
    assert!(!report.items.iter().any(|i| i.what == THEIRS_TAKE));
    assert_eq!(
        line.details,
        vec!["Bass: take \u{201c}Returned 2026-11-13\u{201d}".to_owned()]
    );
    assert_eq!(h.undo_label(), Some(LABEL));
}

#[test]
fn take_names_count_up_on_the_same_day() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let i = ids(&t);
    let (first, o) = notes_conflict(&t);
    let (h, _) = apply_on(&o, &plan_of(&t, &first, &o));
    let once = h.doc().clone();

    // Other conflicting notes, the same day.
    let second = return_file(&t, strip(), |p, _| first_note(p, "t0").key = 40);
    let (h, report) = apply_history(h, &plan_of(&t, &second, &once), DATE);
    let bass = h.doc().lane(seq, i.bass).unwrap();
    assert_eq!(bass.takes.len(), 3);
    take(bass, "Returned 2026-11-13 (2)");
    assert_eq!(
        item(&report, ItemKind::Conflict, CONFLICT_TAKE).details,
        vec!["Bass: take \u{201c}Returned 2026-11-13 (2)\u{201d}".to_owned()]
    );

    // The first file again: its take already exists.
    let twice = h.doc().clone();
    let label = h.undo_label().map(str::to_owned);
    let (h, report) = apply_history(h, &plan_of(&t, &first, &twice), DATE);
    assert_eq!(h.doc().lane(seq, i.bass).unwrap().takes.len(), 3);
    assert_eq!(h.undo_label().map(str::to_owned), label);
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&twice).unwrap());
    assert_eq!(
        item(&report, ItemKind::Conflict, CONFLICT_TAKE).details,
        vec!["Bass: take \u{201c}Returned 2026-11-13\u{201d}".to_owned()]
    );
}

#[test]
fn both_changed_settings_keep_ours_and_list_theirs() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let i = ids(&t);
    let path = return_file(&t, strip(), |p, _| set_db(p, "c1", -3.0));
    let o = ours(&t, |h, i| set_gain(h, i.bass_strip, -9.0));
    let p = plan_of(&t, &path, &o);
    let h0 = History::new(o.clone());
    assert_eq!(h0.undo_label(), None);
    let (h, report) = apply_on(&o, &p);
    assert_eq!(gain(h.doc(), i.bass_strip), -9.0);
    assert_eq!(
        item(&report, ItemKind::Conflict, CONFLICT_SETTING).details,
        vec!["Strip 'Bass': level: here \u{2212}9.0 dB, there \u{2212}3.0 dB".to_owned()]
    );
    // The only decision is the conflict: no step.
    assert_eq!(h.undo_label(), None);
    assert_eq!(h.undo_depth(), 0);
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&o).unwrap());
    let _ = seq;
}

#[test]
fn deletions_follow_the_table() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let i = ids(&t);
    let keys_gone = |p: &mut DpProject| {
        remove_track(p, "t1");
        remove_track(p, "t1a");
    };

    // Deleted there, untouched here: gone.
    let path = return_file(&t, strip(), |p, _| keys_gone(p));
    let p = plan_of(&t, &path, &t.base_doc);
    let (h, _) = apply_on(&t.base_doc, &p);
    assert!(!has_lane(h.doc(), seq, "Keys"));
    assert!(has_lane(h.doc(), seq, "Bass"));

    // Deleted there, edited here: kept.
    let o = ours(&t, |h, i| set_pitch(h, i.keys_note, 62));
    let p = plan_of(&t, &path, &o);
    let (h, _) = apply_on(&o, &p);
    let keys = lane(h.doc(), seq, "Keys");
    assert!(notes_of(keys).contains(&(0, 62)));

    // Deleted here, edited there: still deleted.
    let path = return_file(&t, strip(), |p, _| first_note(p, "t1").key = 64);
    let o = ours(&t, |h, i| {
        run(
            h,
            Command::Lane(LaneCmd::Remove {
                seq: i.seq,
                lane: i.keys,
            }),
        )
    });
    let p = plan_of(&t, &path, &o);
    let (h, _) = apply_on(&o, &p);
    assert!(!has_lane(h.doc(), seq, "Keys"));
    assert!(h.doc().lane(seq, i.keys).is_err());
}

#[test]
fn deleted_track_with_vizdaw_only_state_is_kept_empty() {
    let (doc, seq) = fixture();
    // Bass gets an inactive take with a note, and input effects.
    let doc = {
        let t0 = trip(&doc, seq);
        edited(&t0, &doc, |h, i| {
            let first = h.doc().lane(i.seq, i.bass).unwrap().active_take;
            run(
                h,
                Command::Lane(LaneCmd::AddTake {
                    seq: i.seq,
                    lane: i.bass,
                    name: "Take 2".into(),
                }),
            );
            add_note(h, i.seq, i.bass, 0, 70);
            run(
                h,
                Command::Lane(LaneCmd::SetActiveTake {
                    seq: i.seq,
                    lane: i.bass,
                    take: first,
                }),
            );
            run(
                h,
                Command::Lane(LaneCmd::SetInputFx {
                    seq: i.seq,
                    lane: i.bass,
                    chain: vec![InputFx {
                        kind: InputFxKind::Transpose { semitones: 2 },
                        bypass: false,
                    }],
                }),
            );
        })
    };
    let t = trip(&doc, seq);
    let i = ids(&t);
    let path = return_file(&t, strip(), |p, _| remove_track(p, "t0"));
    let p = plan_of(&t, &path, &t.base_doc);
    let before = t.base_doc.lane(seq, i.bass).unwrap().clone();
    let (h, report) = apply_on(&t.base_doc, &p);

    let bass = h.doc().lane(seq, i.bass).unwrap();
    assert!(bass.active().unwrap().events.is_empty());
    assert_eq!(take(bass, "Take 2"), take(&before, "Take 2"));
    assert_eq!(bass.input_fx, before.input_fx);
    assert_eq!(
        item(&report, ItemKind::Conflict, KEPT_EMPTY).details,
        vec!["Track 'Bass'".to_owned()]
    );
}

/// The fixture with every kind of state the file cannot carry: a keyboard
/// slot on "Riff", an inactive take on Keys, input effects and MPE on
/// Bass, a MIDI input and monitoring on Keys, drum rows on Keys, an
/// automation mode on the master and a MIDI-learn map.
fn with_vizdaw_only(doc: &Document, seq: SeqId) -> Document {
    let t0 = trip(doc, seq);
    edited(&t0, doc, |h, i| {
        let riff = h
            .doc()
            .sequences()
            .values()
            .find(|s| s.name == "Riff")
            .unwrap()
            .id;
        run(
            h,
            Command::Sequence(SequenceCmd::SetKeyboardSlot {
                seq: riff,
                slot: Some(KeySlot {
                    key: "a".into(),
                    modifiers: 0,
                }),
            }),
        );
        let first = h.doc().lane(i.seq, i.keys).unwrap().active_take;
        run(
            h,
            Command::Lane(LaneCmd::AddTake {
                seq: i.seq,
                lane: i.keys,
                name: "Take 2".into(),
            }),
        );
        add_note(h, i.seq, i.keys, 0, 72);
        run(
            h,
            Command::Lane(LaneCmd::SetActiveTake {
                seq: i.seq,
                lane: i.keys,
                take: first,
            }),
        );
        run(
            h,
            Command::Lane(LaneCmd::SetInputFx {
                seq: i.seq,
                lane: i.bass,
                chain: vec![InputFx {
                    kind: InputFxKind::Transpose { semitones: 2 },
                    bypass: false,
                }],
            }),
        );
        run(
            h,
            Command::Lane(LaneCmd::SetMpe {
                seq: i.seq,
                lane: i.bass,
                mpe: Some(MpeConfig::default()),
            }),
        );
        run(
            h,
            Command::Lane(LaneCmd::SetInput {
                seq: i.seq,
                lane: i.keys,
                input: Some(LaneInput::Midi {
                    port: None,
                    channel: None,
                }),
            }),
        );
        run(
            h,
            Command::Lane(LaneCmd::SetMonitor {
                seq: i.seq,
                lane: i.keys,
                monitor: MonitorMode::Off,
            }),
        );
        run(
            h,
            Command::Drum(core_model::command::DrumCmd::MarkDrumLane {
                seq: i.seq,
                lane: i.keys,
                drum: true,
            }),
        );
        let master = h.doc().mixer().master();
        run(
            h,
            Command::Mixer(MixerCmd::SetAutomationMode {
                strips: vec![master],
                mode: AutomationMode::Touch,
            }),
        );
        run(
            h,
            Command::Settings(SettingsCmd::SetLearn {
                map: LearnMap {
                    source: LearnSource {
                        port: "Knobs".into(),
                        kind: LearnKind::Cc7 { channel: 0, cc: 7 },
                    },
                    target: AutomationTarget::StripFader(master),
                    mode: LearnMode::Absolute,
                    pickup: true,
                },
            }),
        );
    })
}

/// Theirs changes every carried thing: Bass's first note, the Bass
/// strip's level, pan, mute, colour and send, a Keys region, the markers,
/// the tempo and meter maps and the title, and adds a track.
fn change_everything(t: &Trip, doc: &Document) -> Document {
    edited(t, doc, |h, i| {
        run(
            h,
            Command::Event(EventCmd::Move {
                events: vec![i.bass_note],
                delta: Tick(Q),
                to_lane: None,
            }),
        );
        set_gain(h, i.bass_strip, -3.0);
        run(
            h,
            Command::Mixer(MixerCmd::SetPan {
                strip: i.bass_strip,
                pan: 0.5,
            }),
        );
        run(
            h,
            Command::Mixer(MixerCmd::SetMute {
                strip: i.bass_strip,
                mute: true,
            }),
        );
        run(
            h,
            Command::Mixer(MixerCmd::SetColour {
                strip: i.bass_strip,
                colour: Some(core_model::mixer::Swatch::Red),
            }),
        );
        run(
            h,
            Command::Mixer(MixerCmd::EditSend {
                strip: i.bass_strip,
                index: 0,
                send: AuxSend {
                    target: i.reverb,
                    level_db: -4.0,
                    pre_fader: false,
                    enabled: true,
                    co_producer: false,
                },
            }),
        );
        let region = h
            .doc()
            .lane(i.seq, i.keys)
            .unwrap()
            .active()
            .unwrap()
            .events
            .values()
            .find(|e| matches!(e.body, EventBody::AudioRegion { .. }))
            .unwrap()
            .id;
        run(
            h,
            Command::Event(EventCmd::Move {
                events: vec![region],
                delta: Tick(8 * BAR),
                to_lane: None,
            }),
        );
        run(
            h,
            Command::Sequence(SequenceCmd::SetMarkers {
                seq: i.seq,
                markers: [("Verse", 0), ("Chorus", 3 * BAR), ("Bridge", 8 * BAR)]
                    .into_iter()
                    .map(|(n, tick)| Marker {
                        tick: Tick(tick),
                        name: n.into(),
                    })
                    .collect(),
            }),
        );
        run(
            h,
            Command::Sequence(SequenceCmd::SetTempo {
                seq: i.seq,
                tempo: TempoMap::new(vec![
                    TempoPoint::hold(Tick(0), Bpm(120_000)),
                    TempoPoint::hold(Tick(4 * BAR), Bpm(140_000)),
                ])
                .unwrap(),
            }),
        );
        let mut meter = h.doc().sequence(i.seq).unwrap().meter.clone();
        let mut entries: Vec<_> = meter.entries().iter().copied().collect();
        let mut e = entries[0];
        e.tick = Tick(4 * BAR);
        e.meter = core_model::meter::Meter { num: 3, den: 4 };
        entries.push(e);
        meter = core_model::meter::MeterMap::new(entries).unwrap();
        run(
            h,
            Command::Sequence(SequenceCmd::SetMeter { seq: i.seq, meter }),
        );
        let mut info = h.doc().settings().info.clone();
        info.title = Some("Returned".into());
        run(h, Command::Settings(SettingsCmd::SetInfo { info }));
        let r = h
            .execute(
                &Command::Lane(LaneCmd::Add {
                    seq: i.seq,
                    name: "Extra".into(),
                    index: None,
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let extra = created(&r, |id| match id {
            AnyId::Lane(l) => Some(*l),
            _ => None,
        });
        let dest = h.doc().lane(i.seq, i.bass).unwrap().midi_dest;
        run(
            h,
            Command::Lane(LaneCmd::SetDest {
                seq: i.seq,
                lane: extra,
                dest,
            }),
        );
        add_note(h, i.seq, extra, 0, 48);
    })
}

#[test]
fn vizdaw_only_state_is_byte_equal() {
    let (doc, seq) = fixture();
    let doc = with_vizdaw_only(&doc, seq);
    let t = trip(&doc, seq);
    let theirs = change_everything(&t, &t.base_doc);
    let p = plan_doc(&t, &theirs, &t.base_doc);
    // Without tags a marker moved by more than a tick ("Chorus") is new
    // plus deleted (Ruling 4: by tag, else name and tick).
    assert!(
        p.decisions.iter().all(|d| match d.outcome {
            Outcome::Theirs | Outcome::Added => true,
            Outcome::Removed => !tagged() && d.unit == Unit::Marker,
            _ => false,
        }),
        "{:#?}",
        p.decisions
    );
    for unit in [
        Unit::Notes,
        Unit::Regions,
        Unit::Marker,
        Unit::Tempo,
        Unit::Meter,
    ] {
        assert!(p.decisions.iter().any(|d| d.unit == unit), "{unit:?}");
    }
    let before = vizdaw_only(&t.base_doc, seq);
    let (h, _) = apply_on(&t.base_doc, &p);
    assert_eq!(vizdaw_only(h.doc(), seq), before);
    assert!(has_lane(h.doc(), seq, "Extra"));
    assert_eq!(
        h.doc().sequence(seq).unwrap().meter.entries().len(),
        2,
        "the meter map is theirs"
    );
}

#[test]
fn one_undo_restores_the_project_exactly() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    // The owner's check.
    let path = return_file(&t, strip(), |p, _| owners_check(p));
    let p = plan_of(&t, &path, &t.base_doc);
    let (mut h, _) = apply_on(&t.base_doc, &p);
    h.undo().unwrap();
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&t.base_doc).unwrap());

    // A notes conflict, a setting conflict and theirs-only edits.
    let path = return_file(&t, strip(), |p, _| {
        owners_check(p);
        set_db(p, "c1", -3.0);
    });
    let o = ours(&t, |h, i| {
        set_pitch(h, i.bass_note, 38);
        set_gain(h, i.bass_strip, -9.0);
    });
    let p = plan_of(&t, &path, &o);
    assert!(p.preview.conflicts >= 2, "{:?}", p.preview);
    let (mut h, _) = apply_on(&o, &p);
    assert_eq!(h.undo_label(), Some(LABEL));
    h.undo().unwrap();
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&o).unwrap());
    let _ = seq;
}

#[test]
fn new_tracks_and_buses_are_added_as_an_import_would() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let theirs_doc_ = edited(&t, &t.base_doc, |h, i| {
        let r = h
            .execute(
                &Command::Routing(RoutingCmd::AddDestination {
                    name: "Lead Synth".into(),
                    kind: DestKind::PluginInstrument {
                        slot: PluginSlot::new(
                            PluginInstanceId(0),
                            common::merge::clap("org.example.Lead"),
                        ),
                    },
                    default_patch: None,
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let dest = created(&r, |id| match id {
            AnyId::Dest(d) => Some(*d),
            _ => None,
        });
        let r = h
            .execute(
                &Command::Lane(LaneCmd::Add {
                    seq: i.seq,
                    name: "Lead".into(),
                    index: None,
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let lead = created(&r, |id| match id {
            AnyId::Lane(l) => Some(*l),
            _ => None,
        });
        run(
            h,
            Command::Lane(LaneCmd::SetDest {
                seq: i.seq,
                lane: lead,
                dest: Some(dest),
            }),
        );
        add_note(h, i.seq, lead, 0, 72);
        add_note(h, i.seq, lead, Q, 74);
        let r = h
            .execute(
                &Command::Mixer(MixerCmd::AddBus {
                    name: "Hall".into(),
                    index: None,
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let hall = created(&r, |id| match id {
            AnyId::Strip(s) => Some(*s),
            _ => None,
        });
        set_gain(h, hall, -2.0);
        let strip = h
            .doc()
            .mixer()
            .find_kind(StripKind::Instrument(dest))
            .unwrap();
        set_gain(h, strip, -5.0);
        run(
            h,
            Command::Mixer(MixerCmd::AddSend {
                strip,
                send: AuxSend {
                    target: hall,
                    level_db: -8.0,
                    pre_fader: false,
                    enabled: true,
                    co_producer: false,
                },
            }),
        );
    });
    let th = theirs_doc(&t, &theirs_doc_);
    let import = th.projection.clone();
    let p = plan(t.snapshot.clone(), th, &t.base_doc, chosen(), &never()).expect("plans");
    assert_eq!(p.preview.added, 2, "{:#?}", p.decisions);
    let (h, _) = apply_on(&t.base_doc, &p);
    let merged = rounded(projection(h.doc(), seq).unwrap());
    let import = rounded(import);

    // The track as the import made it.
    let find = |p: &Projection, name: &str| -> PTrack {
        p.tracks.iter().find(|t| t.name == name).unwrap().clone()
    };
    let strip_of = |p: &Projection, tr: &PTrack| -> PStrip { p.strips[tr.strip.unwrap()].clone() };
    let (ours_lead, their_lead) = (find(&merged, "Lead"), find(&import, "Lead"));
    assert_eq!(
        PTrack {
            strip: None,
            ..ours_lead.clone()
        },
        PTrack {
            strip: None,
            ..their_lead.clone()
        }
    );
    let (os, ts) = (
        strip_of(&merged, &ours_lead),
        strip_of(&import, &their_lead),
    );
    let named_sends = |p: &Projection, s: &PStrip| -> Vec<(String, f64)> {
        s.sends
            .iter()
            .map(|x| (p.strips[x.0].name.clone(), x.1))
            .collect()
    };
    assert_eq!(os.gain_db, ts.gain_db);
    assert_eq!(os.devices, ts.devices);
    assert_eq!(named_sends(&merged, &os), named_sends(&import, &ts));
    assert_eq!(named_sends(&merged, &os), vec![("Hall".to_owned(), -8.0)]);
    let hall = |p: &Projection| p.strips.iter().find(|s| s.name == "Hall").cloned().unwrap();
    assert_eq!(hall(&merged).gain_db, hall(&import).gain_db);
    assert_eq!(hall(&merged).role, "effect");

    // The same file again adds nothing (Review Focus 2).
    let once = h.doc().clone();
    let again = plan_doc(&t, &theirs_doc_, &once);
    assert_eq!(again.preview.added, 0, "{:#?}", again.decisions);
    let label = h.undo_label().map(str::to_owned);
    let (h, _) = apply_history(h, &again, DATE);
    assert_eq!(h.undo_label().map(str::to_owned), label);
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&once).unwrap());
}

/// A region of media `media` at `tick`, one second long.
fn region(media: MediaId, tick: i64) -> EventSpec {
    let no = Fade {
        length_frames: 0,
        shape: FadeShape::Linear,
    };
    EventSpec::new(
        Tick(tick),
        EventBody::AudioRegion {
            media,
            source_offset: 0,
            length: 48_000,
            gain_db: 0.0,
            fade_in: no,
            fade_out: no,
            name: None,
            crossfade: false,
        },
    )
}

#[test]
fn crossfaded_pair_added_in_one_insert() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let theirs_doc_ = edited(&t, &t.base_doc, |h, i| {
        let media = *h.doc().media().keys().next().unwrap();
        let r = h
            .execute(
                &Command::Event(EventCmd::Insert {
                    seq: i.seq,
                    lane: i.keys,
                    events: vec![region(media, 8 * BAR), region(media, 8 * BAR + Q)],
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let second = r
            .created
            .iter()
            .filter_map(|id| match id {
                AnyId::Event(e) => Some(*e),
                _ => None,
            })
            .nth(1)
            .unwrap();
        run(
            h,
            Command::Audio(AudioCmd::Crossfade {
                event: second,
                length: CrossfadeLength::Frames(4_800),
                shape: FadeShape::EqualPower,
            }),
        );
    });
    let p = plan_doc(&t, &theirs_doc_, &t.base_doc);
    assert!(
        p.decisions
            .iter()
            .any(|d| d.unit == Unit::Regions && d.outcome == Outcome::Theirs),
        "{:#?}",
        p.decisions
    );
    let (h, report) = apply_on(&t.base_doc, &p);
    let keys = h.doc().lane(seq, ids(&t).keys).unwrap();
    let regions: Vec<(i64, bool)> = keys
        .active()
        .unwrap()
        .events
        .values()
        .filter_map(|e| match e.body {
            EventBody::AudioRegion { crossfade, .. } => Some((e.tick.0, crossfade)),
            _ => None,
        })
        .collect();
    assert_eq!(
        regions,
        vec![(0, false), (Q, true), (8 * BAR, false), (8 * BAR + Q, true)]
    );
    // The model changed no crossfade the merge made.
    assert!(!has(&report, core_io::dawproject::import::CROSSFADES_PLAIN));
}

#[test]
fn plugin_state_from_theirs_is_one_step() {
    let (doc, seq) = fixture();
    let comp_of = |doc: &Document| {
        let t0 = trip(doc, seq);
        ids(&t0).comp
    };
    let comp = comp_of(&doc);
    let mut h = History::new(doc);
    h.capture_state(comp, b"ours").unwrap();
    let doc = h.doc().clone();
    let t = trip(&doc, seq);
    let mut h = History::new(doc.clone());
    h.capture_state(comp, b"theirs").unwrap();
    let theirs_doc_ = h.doc().clone();

    let p = plan_doc(&t, &theirs_doc_, &t.base_doc);
    assert!(
        p.decisions
            .iter()
            .any(|d| matches!(d.unit, Unit::State(_)) && d.outcome == Outcome::Theirs),
        "{:#?}",
        p.decisions
    );
    let blob = |doc: &Document| -> Vec<u8> {
        let slot = doc.plugin_slot(comp).unwrap();
        doc.state_blob(slot.state.unwrap()).unwrap().to_vec()
    };
    let (mut h, _) = apply_on(&t.base_doc, &p);
    assert_eq!(blob(h.doc()), b"theirs");
    assert_eq!(h.undo_label(), Some(LABEL));
    h.undo().unwrap();
    assert_eq!(blob(h.doc()), b"ours");
    assert_eq!(h.undo_depth(), 0);
}

#[test]
fn nothing_to_merge_adds_no_step() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let path = return_file(&t, strip(), |_, _| {});
    // Ours has a step of its own before the merge.
    let mut h = History::new(t.base_doc.clone());
    set_gain(&mut h, ids(&t).bass_strip, -6.0);
    let label = h.undo_label().map(str::to_owned);
    let o = h.doc().clone();
    let p = plan_of(&t, &path, &o);
    assert!(p.decisions.is_empty(), "{:#?}", p.decisions);
    assert_eq!(summary(&p.preview), NOTHING);
    let (h, _) = apply_history(h, &p, DATE);
    assert_eq!(h.undo_label().map(str::to_owned), label);
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&o).unwrap());
    let _ = seq;
}

#[test]
fn merging_the_same_file_twice_changes_nothing_the_second_time() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let i = ids(&t);
    // The owner's check, and the notes conflict on Bass.
    let path = return_file(&t, strip(), |p, _| owners_check(p));
    let o = ours(&t, |h, i| set_pitch(h, i.bass_note, 38));
    let (h, _) = apply_on(&o, &plan_of(&t, &path, &o));
    let once = h.doc().clone();
    let label = h.undo_label().map(str::to_owned);
    assert_eq!(once.lane(seq, i.bass).unwrap().takes.len(), 2);

    let again = plan_of(&t, &path, &once);
    for d in &again.decisions {
        match d.outcome {
            Outcome::Same | Outcome::Ours => {}
            Outcome::Conflict => assert_eq!(d.unit, Unit::Notes, "{d:?}"),
            _ => panic!("{d:?}"),
        }
    }
    let (h, _) = apply_history(h, &again, DATE);
    assert_eq!(h.undo_label().map(str::to_owned), label);
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&once).unwrap());
    let bass = h.doc().lane(seq, i.bass).unwrap();
    assert_eq!(bass.takes.len(), 2);
    assert_eq!(
        markers_of(h.doc(), seq)
            .iter()
            .filter(|m| m.1 == "Bridge")
            .count(),
        1
    );
}

/// Theirs' edit inside Riff, played through both of its uses, plays on
/// ours exactly as on theirs (since Task 6b through an edit of Riff,
/// Ruling 8).
#[test]
fn edits_inside_a_use_play_as_theirs() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let theirs_doc_ = edited(&t, &t.base_doc, |h, _| {
        let riff = h
            .doc()
            .sequences()
            .values()
            .find(|s| s.name == "Riff")
            .unwrap();
        let first = riff.lanes[0]
            .active()
            .unwrap()
            .events
            .values()
            .next()
            .unwrap()
            .id;
        set_pitch(h, first, 41);
    });
    let th = theirs_doc(&t, &theirs_doc_);
    let played = |p: &Projection| {
        let mut n: Vec<(i64, u8)> = p.tracks[0]
            .notes_played
            .iter()
            .map(|n| (n.tick, n.pitch))
            .collect();
        n.sort();
        n
    };
    let want = played(&th.projection);
    // The riff plays once at bar 2 and twice from bar 4.
    assert_eq!(want.iter().filter(|n| n.1 == 41).count(), 3);
    let p = plan(t.snapshot.clone(), th, &t.base_doc, chosen(), &never()).expect("plans");
    let (h, _) = apply_on(&t.base_doc, &p);
    assert_eq!(played(&projection(h.doc(), seq).unwrap()), want);
    // Keys is untouched.
    assert_eq!(
        projection(h.doc(), seq).unwrap().tracks[1..],
        projection(&t.base_doc, seq).unwrap().tracks[1..]
    );
}

// ------------------------------------------------- fix round 1

/// The fixture, its sequence locked to eight bars, with a track "Loop" on
/// CLAP instrument "Loop Synth" (`org.example.Loop`) holding `notes`
/// (tick, key), then shaped by `shape` (its own loop, length or play
/// quantize).
fn with_loop_track(
    notes: &[(i64, u8)],
    shape: impl FnOnce(&mut History, SeqId, LaneId),
) -> (Document, SeqId) {
    let (doc, seq) = fixture();
    let mut h = History::new(doc);
    let r = h
        .execute(
            &Command::Routing(RoutingCmd::AddDestination {
                name: "Loop Synth".into(),
                kind: DestKind::PluginInstrument {
                    slot: PluginSlot::new(
                        PluginInstanceId(0),
                        common::merge::clap("org.example.Loop"),
                    ),
                },
                default_patch: None,
            }),
            &ViewFilter::default(),
        )
        .unwrap();
    let dest = created(&r, |id| match id {
        AnyId::Dest(d) => Some(*d),
        _ => None,
    });
    let r = h
        .execute(
            &Command::Lane(LaneCmd::Add {
                seq,
                name: "Loop".into(),
                index: None,
            }),
            &ViewFilter::default(),
        )
        .unwrap();
    let lp = created(&r, |id| match id {
        AnyId::Lane(l) => Some(*l),
        _ => None,
    });
    run(
        &mut h,
        Command::Lane(LaneCmd::SetDest {
            seq,
            lane: lp,
            dest: Some(dest),
        }),
    );
    for &(tick, key) in notes {
        add_note(&mut h, seq, lp, tick, key);
    }
    run(
        &mut h,
        Command::Sequence(SequenceCmd::SetLength {
            seq,
            length: SeqLength::Locked(Tick(8 * BAR)),
        }),
    );
    shape(&mut h, seq, lp);
    (h.doc().clone(), seq)
}

/// The XML ID of the track named `name`.
fn track_id(p: &mut DpProject, name: &str) -> String {
    tracks(p)
        .find(|t| t.named.name.as_deref() == Some(name))
        .and_then(|t| t.named.id.clone())
        .unwrap_or_else(|| panic!("no track {name}"))
}

/// The third note (by time) of the file's track `name`.
fn third_note<'a>(p: &'a mut DpProject, name: &str) -> &'a mut DpNote {
    let id = track_id(p, name);
    let mut at: Vec<(f64, usize, usize)> = Vec::new();
    for (c, clip) in clips(p, &id).iter().enumerate() {
        if let Some(DpTimeline::Notes(n)) = clip.content.as_deref() {
            for (k, note) in n.notes.iter().enumerate() {
                at.push((clip.time + note.time, c, k));
            }
        }
    }
    at.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (_, c, k) = at[2];
    match clips(p, &id)[c].content.as_deref_mut() {
        Some(DpTimeline::Notes(n)) => &mut n.notes[k],
        _ => unreachable!(),
    }
}

/// C1: theirs changes one played note of "Loop" (its third, on the third
/// pass when it loops). The export's tick transform has no inverse, so
/// ours' notes stay as they are on every pass and theirs' version becomes
/// the take "Returned 2026-11-13", listed under `THEIRS_TAKE`.
fn transformed_track_keeps_ours(doc: Document, seq: SeqId) {
    let t = trip(&doc, seq);
    let path = return_file(&t, strip(), |p, _| third_note(p, "Loop").key = 64);
    let p = plan_of(&t, &path, &t.base_doc);
    let notes = p
        .decisions
        .iter()
        .find(|d| d.unit == Unit::Notes)
        .unwrap_or_else(|| panic!("{:#?}", p.decisions));
    assert_eq!(notes.outcome, Outcome::Conflict, "{notes:?}");
    assert_eq!(
        notes.what,
        "Track 'Loop': notes, changed only in the other DAW"
    );
    assert_eq!(p.preview.conflict_lines, std::slice::from_ref(&notes.what));
    assert_eq!(p.preview.applied, 0, "{:?}", p.preview);

    let loop_of = |doc: &Document| lane(doc, seq, "Loop").clone();
    let played = |doc: &Document| -> Vec<(i64, u8)> {
        let pr = projection(doc, seq).unwrap();
        let tr = pr.tracks.iter().find(|t| t.name == "Loop").unwrap();
        tr.notes_played.iter().map(|n| (n.tick, n.pitch)).collect()
    };
    let before = loop_of(&t.base_doc);
    let (h, report) = apply_on(&t.base_doc, &p);
    let after = loop_of(h.doc());
    assert_eq!(after.active_take, before.active_take);
    assert_eq!(after.active(), before.active());
    assert_eq!(played(h.doc()), played(&t.base_doc), "every pass is ours'");
    assert!(!played(h.doc()).iter().any(|n| n.1 == 64));
    let returned = take(&after, "Returned 2026-11-13");
    assert!(
        returned
            .events
            .values()
            .any(|e| matches!(e.body, EventBody::Note { pitch: 64, .. })),
        "{returned:?}"
    );
    assert_eq!(
        item(&report, ItemKind::Conflict, THEIRS_TAKE).details,
        vec!["Loop: take \u{201c}Returned 2026-11-13\u{201d}".to_owned()]
    );
    assert_eq!(h.undo_label(), Some(LABEL));
}

#[test]
fn looped_track_edit_becomes_a_take() {
    // One note, looped every bar: it plays on eight passes.
    let (doc, seq) = with_loop_track(&[(0, 60)], |h, seq, lane| {
        run(
            h,
            Command::Lane(LaneCmd::SetLength {
                seq,
                lane,
                length: Some(Tick(BAR)),
                looped: true,
                locked: false,
            }),
        )
    });
    transformed_track_keeps_ours(doc, seq);
}

#[test]
fn own_length_track_edit_becomes_a_take() {
    let notes = [(0, 60), (BAR, 60), (2 * BAR, 60), (3 * BAR, 60)];
    let (doc, seq) = with_loop_track(&notes, |h, seq, lane| {
        run(
            h,
            Command::Lane(LaneCmd::SetLength {
                seq,
                lane,
                length: Some(Tick(6 * BAR)),
                looped: false,
                locked: false,
            }),
        )
    });
    transformed_track_keeps_ours(doc, seq);
}

#[test]
fn play_quantized_track_edit_becomes_a_take() {
    let notes = [
        (0, 60),
        (BAR + 100, 60),
        (2 * BAR + 200, 60),
        (3 * BAR + 300, 60),
    ];
    let (doc, seq) = with_loop_track(&notes, |h, seq, lane| {
        run(
            h,
            Command::Lane(LaneCmd::SetPlayQuantize {
                seq,
                lane,
                quantize: Some(QuantizeSpec::grid(Tick(Q), 50)),
            }),
        )
    });
    transformed_track_keeps_ours(doc, seq);
}

/// The fixture with inserts `org.example.Gate` and `org.example.Lim`
/// after Bass's Comp; the slots of Comp, Gate and Lim.
fn with_three_inserts() -> (Document, SeqId, [PluginInstanceId; 3]) {
    let (doc, seq) = fixture();
    let t0 = trip(&doc, seq);
    let strip = ids(&t0).bass_strip;
    let mut h = History::new(doc);
    for id in ["org.example.Gate", "org.example.Lim"] {
        run(
            &mut h,
            Command::Mixer(MixerCmd::AddInsert {
                strip,
                index: None,
                plugin: common::merge::clap(id),
            }),
        );
    }
    let ins: Vec<PluginInstanceId> = h
        .doc()
        .mixer()
        .strip(strip)
        .unwrap()
        .inserts
        .iter()
        .map(|s| s.id)
        .collect();
    (h.doc().clone(), seq, [ins[0], ins[1], ins[2]])
}

/// I2: theirs replaces Gate (a `Devices` change from the second insert)
/// and changes Comp's state (before it) and Lim's bypass (after it).
#[test]
fn device_list_and_slot_changes_on_one_strip_all_land() {
    let (doc, seq, [comp, gate, lim]) = with_three_inserts();
    let t = trip(&doc, seq);
    let strip = ids(&t).bass_strip;
    let theirs_doc_ = edited(&t, &t.base_doc, |h, _| {
        h.capture_state(comp, b"comp theirs").unwrap();
        run(h, Command::Mixer(MixerCmd::RemoveInsert { slot: gate }));
        run(
            h,
            Command::Mixer(MixerCmd::AddInsert {
                strip,
                index: Some(1),
                plugin: common::merge::clap("org.example.Gate2"),
            }),
        );
        run(
            h,
            Command::Mixer(MixerCmd::SetBypass {
                slot: lim,
                bypass: true,
            }),
        );
    });
    let p = plan_doc(&t, &theirs_doc_, &t.base_doc);
    for unit in [Unit::Devices, Unit::State(1), Unit::Bypass(3)] {
        assert!(
            p.decisions
                .iter()
                .any(|d| d.unit == unit && d.outcome == Outcome::Theirs),
            "{unit:?}: {:#?}",
            p.decisions
        );
    }
    let (h, _) = apply_on(&t.base_doc, &p);
    let s = h.doc().mixer().strip(strip).unwrap();
    let names: Vec<&str> = s.inserts.iter().map(|x| x.plugin.id.as_str()).collect();
    assert_eq!(
        names,
        ["org.example.Comp", "org.example.Gate2", "org.example.Lim"]
    );
    let comp_now = &s.inserts[0];
    assert_eq!(comp_now.id, comp, "Comp is kept");
    let blob = h
        .doc()
        .state_blob(comp_now.state.unwrap())
        .unwrap()
        .to_vec();
    assert_eq!(blob, b"comp theirs");
    assert!(s.inserts[2].bypass, "Lim's bypass is theirs");
    assert!(!s.inserts[1].bypass);
    assert_eq!(h.undo_label(), Some(LABEL));
}

/// The channel with XML ID `id`.
fn channel<'a>(p: &'a mut DpProject, id: &str) -> &'a mut core_io::dawproject::DpChannel {
    tracks(p)
        .filter_map(|t| t.channel.as_deref_mut())
        .find(|c| c.named.id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("no channel {id}"))
}

/// I3: theirs swaps Bass's instrument. VizDAW's is kept, listed under
/// `NOT_APPLIED` with both, and nothing counts as applied.
#[test]
fn instrument_swap_is_kept_and_listed() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let path = return_file(&t, strip(), |p, _| {
        let d = channel(p, "c1")
            .devices
            .iter_mut()
            .find(|d| d.device_id.as_deref() == Some("org.example.Bass"))
            .expect("the instrument");
        d.device_id = Some("org.example.Other".into());
        d.device_name = "Other Synth".into();
        d.named.comment = None;
    });
    let p = plan_of(&t, &path, &t.base_doc);
    let d = p
        .decisions
        .iter()
        .find(|d| d.unit == Unit::Instrument)
        .unwrap_or_else(|| panic!("{:#?}", p.decisions));
    assert_eq!(d.outcome, Outcome::Conflict);
    assert!(
        p.decisions.iter().all(|d| d.unit != Unit::Devices),
        "{:#?}",
        p.decisions
    );
    assert_eq!(p.preview.applied, 0, "{:?}", p.preview);
    assert_eq!(
        item(&p.report, ItemKind::Conflict, NOT_APPLIED).details,
        vec!["Strip 'Bass': instrument: here org.example.Bass, there org.example.Other".to_owned()]
    );
    let (h, report) = apply_on(&t.base_doc, &p);
    assert!(has(&report, NOT_APPLIED));
    assert_eq!(h.undo_depth(), 0);
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&t.base_doc).unwrap());
}

/// Task 7 carry-over (Task 5 hand-off): theirs swaps Bass's instrument for
/// a VST3 one. A swapped instrument is never applied (VST3 or not): ours
/// keeps its instrument, the swap is listed under `NOT_APPLIED`, and the
/// merge makes no step.
#[test]
fn instrument_swapped_for_a_vst3_is_kept_and_listed() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let path = return_file(&t, strip(), |p, _| {
        let d = channel(p, "c1")
            .devices
            .iter_mut()
            .find(|d| d.device_id.as_deref() == Some("org.example.Bass"))
            .expect("the instrument");
        d.kind = core_io::dawproject::DpDeviceKind::Vst3;
        d.device_id = Some("ABCDEF0123456789ABCDEF0123456789".into());
        d.device_name = "Other Synth".into();
        d.named.comment = None;
        d.state = None;
    });
    let p = plan_of(&t, &path, &t.base_doc);
    assert_eq!(p.preview.applied, 0, "{:#?} {:#?}", p.decisions, p.report);
    let i = item(&p.report, ItemKind::Conflict, NOT_APPLIED);
    assert_eq!(i.details.len(), 1, "{:?}", i.details);
    assert!(
        i.details[0].starts_with("Strip 'Bass': instrument: here org.example.Bass, there "),
        "{:?}",
        i.details
    );
    let (h, report) = apply_on(&t.base_doc, &p);
    assert!(has(&report, NOT_APPLIED));
    assert_eq!(h.undo_depth(), 0);
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&t.base_doc).unwrap());
}

/// I3: theirs drops Comp's state. No command clears one: ours stays,
/// listed under `NOT_APPLIED`, and nothing counts as applied.
#[test]
fn dropped_state_is_kept_and_listed() {
    let (doc, seq) = fixture();
    let comp = ids(&trip(&doc, seq)).comp;
    let mut h = History::new(doc);
    h.capture_state(comp, b"ours").unwrap();
    let doc = h.doc().clone();
    let t = trip(&doc, seq);
    let path = return_file(&t, strip(), |p, _| {
        let d = channel(p, "c1")
            .devices
            .iter_mut()
            .find(|d| d.device_id.as_deref() == Some("org.example.Comp"))
            .expect("Comp");
        d.state = None;
    });
    let p = plan_of(&t, &path, &t.base_doc);
    let d = p
        .decisions
        .iter()
        .find(|d| matches!(d.unit, Unit::State(_)))
        .unwrap_or_else(|| panic!("{:#?}", p.decisions));
    assert_eq!(d.outcome, Outcome::Conflict);
    assert_eq!(p.preview.applied, 0, "{:?}", p.preview);
    let hash = t.snapshot.projection.strips[0].devices[1]
        .3
        .expect("a state");
    assert_eq!(
        item(&p.report, ItemKind::Conflict, NOT_APPLIED).details,
        vec![format!(
            "Strip 'Bass': settings of org.example.Comp: here settings {hash:016x}, there none"
        )]
    );
    let (h, _) = apply_on(&t.base_doc, &p);
    assert_eq!(h.undo_depth(), 0);
    let slot = h.doc().plugin_slot(comp).unwrap();
    assert_eq!(h.doc().state_blob(slot.state.unwrap()).unwrap(), b"ours");
}

/// Ours: the exported document with bus "Reverb" deleted.
fn reverb_deleted(t: &Trip) -> Document {
    ours(t, |h, i| {
        run(h, Command::Mixer(MixerCmd::RemoveBus { strip: i.reverb }))
    })
}

fn keys_strip(doc: &Document, seq: SeqId) -> StripId {
    let dest = lane(doc, seq, "Keys").midi_dest.unwrap();
    doc.mixer().find_kind(StripKind::Instrument(dest)).unwrap()
}

fn has_bus(doc: &Document, name: &str) -> bool {
    doc.mixer()
        .strips()
        .values()
        .any(|s| s.kind == StripKind::Bus && s.name == name)
}

/// I3: theirs gives Keys a send to Reverb and plays it into Reverb, which
/// ours deleted: no send is made, Keys plays into the master, and both are
/// listed under `DELETED_HERE`.
#[test]
fn send_and_output_to_a_bus_deleted_here_are_listed() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let theirs_doc_ = edited(&t, &t.base_doc, |h, i| {
        let keys = keys_strip(h.doc(), i.seq);
        run(
            h,
            Command::Mixer(MixerCmd::AddSend {
                strip: keys,
                send: AuxSend {
                    target: i.reverb,
                    level_db: -12.0,
                    pre_fader: false,
                    enabled: true,
                    co_producer: false,
                },
            }),
        );
        run(
            h,
            Command::Mixer(MixerCmd::SetOutput {
                strip: keys,
                output: core_model::mixer::Output::Bus(i.reverb),
            }),
        );
    });
    let o = reverb_deleted(&t);
    let p = plan_doc(&t, &theirs_doc_, &o);
    assert_eq!(p.preview.applied, 0, "{:#?}", p.decisions);
    let mut details = item(&p.report, ItemKind::Conflict, DELETED_HERE)
        .details
        .clone();
    details.sort();
    assert_eq!(
        details,
        vec![
            "Strip 'Keys': output to 'Reverb'".to_owned(),
            "Strip 'Keys': send to 'Reverb'".to_owned(),
        ]
    );
    let (h, _) = apply_on(&o, &p);
    let keys = h.doc().mixer().strip(keys_strip(h.doc(), seq)).unwrap();
    assert!(keys.sends.is_empty());
    assert_eq!(keys.output, core_model::mixer::Output::Master);
    assert!(!has_bus(h.doc(), "Reverb"));
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&o).unwrap());
}

/// I4: theirs adds a track that plays into Reverb and sends to it; ours
/// deleted Reverb. The bus is not added back: the track plays into the
/// master with no send, listed under `DELETED_HERE`.
#[test]
fn new_track_needing_a_bus_deleted_here_plays_into_the_master() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let theirs_doc_ = edited(&t, &t.base_doc, |h, i| {
        let r = h
            .execute(
                &Command::Routing(RoutingCmd::AddDestination {
                    name: "Lead Synth".into(),
                    kind: DestKind::PluginInstrument {
                        slot: PluginSlot::new(
                            PluginInstanceId(0),
                            common::merge::clap("org.example.Lead"),
                        ),
                    },
                    default_patch: None,
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let dest = created(&r, |id| match id {
            AnyId::Dest(d) => Some(*d),
            _ => None,
        });
        let r = h
            .execute(
                &Command::Lane(LaneCmd::Add {
                    seq: i.seq,
                    name: "Lead".into(),
                    index: None,
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let lead = created(&r, |id| match id {
            AnyId::Lane(l) => Some(*l),
            _ => None,
        });
        run(
            h,
            Command::Lane(LaneCmd::SetDest {
                seq: i.seq,
                lane: lead,
                dest: Some(dest),
            }),
        );
        add_note(h, i.seq, lead, 0, 72);
        let strip = h
            .doc()
            .mixer()
            .find_kind(StripKind::Instrument(dest))
            .unwrap();
        run(
            h,
            Command::Mixer(MixerCmd::AddSend {
                strip,
                send: AuxSend {
                    target: i.reverb,
                    level_db: -8.0,
                    pre_fader: false,
                    enabled: true,
                    co_producer: false,
                },
            }),
        );
        run(
            h,
            Command::Mixer(MixerCmd::SetOutput {
                strip,
                output: core_model::mixer::Output::Bus(i.reverb),
            }),
        );
    });
    let o = reverb_deleted(&t);
    let p = plan_doc(&t, &theirs_doc_, &o);
    assert_eq!(p.preview.added, 1, "{:#?}", p.decisions);
    let mut details = item(&p.report, ItemKind::Conflict, DELETED_HERE)
        .details
        .clone();
    details.sort();
    assert_eq!(
        details,
        vec![
            "Strip 'Lead': output to 'Reverb'".to_owned(),
            "Strip 'Lead': send to 'Reverb'".to_owned(),
        ]
    );
    let (h, _) = apply_on(&o, &p);
    assert!(has_lane(h.doc(), seq, "Lead"));
    assert!(
        !has_bus(h.doc(), "Reverb"),
        "a bus deleted here stays deleted"
    );
    let dest = lane(h.doc(), seq, "Lead").midi_dest.unwrap();
    let lead = h
        .doc()
        .mixer()
        .strip(
            h.doc()
                .mixer()
                .find_kind(StripKind::Instrument(dest))
                .unwrap(),
        )
        .unwrap();
    assert!(lead.sends.is_empty());
    assert_eq!(lead.output, core_model::mixer::Output::Master);
}

fn no_fade() -> Fade {
    Fade {
        length_frames: 0,
        shape: FadeShape::Linear,
    }
}

/// Sequence "Song" with an audio track "Keys": region A of media "loop"
/// at 0, region B of it at bar 3 with −4 dB of gain, and sequence "Clip"
/// (region C of media "hit") used at bar 5. The events of A, B and the
/// use.
fn regions_fixture() -> (Document, SeqId, [EventId; 3]) {
    let mut b = Builder::new();
    let (seq, keys) = b.sequence("Song", "Keys", None).unwrap();
    let lp = common::merge::media(&mut b, "loop", 48_000, 2);
    let hit = common::merge::media(&mut b, "hit", 24_000, 2);
    let a = b
        .region(seq, keys, 0, lp, 0, 48_000, 0.0, no_fade(), no_fade())
        .unwrap();
    let r = b
        .region(
            seq,
            keys,
            2 * BAR,
            lp,
            0,
            48_000,
            -4.0,
            no_fade(),
            no_fade(),
        )
        .unwrap();
    let (clip, cl) = b.sequence("Clip", "Clip", None).unwrap();
    b.region(clip, cl, 0, hit, 0, 24_000, 0.0, no_fade(), no_fade())
        .unwrap();
    b.run(Command::Sequence(SequenceCmd::SetLength {
        seq: clip,
        length: SeqLength::Locked(Tick(BAR)),
    }))
    .unwrap();
    let u = b.reference(seq, keys, 4 * BAR, clip, 1, 0).unwrap();
    (b.finish(), seq, [a, r, u])
}

/// `doc` edited by `edit` (for a project other than the fixture).
fn changed(doc: &Document, edit: impl FnOnce(&mut History)) -> Document {
    let mut h = History::new(doc.clone());
    edit(&mut h);
    h.doc().clone()
}

/// The doc with events `events` moved `delta` later.
fn moved(t: &Trip, events: &[EventId], delta: i64) -> Document {
    changed(&t.base_doc, |h| {
        run(
            h,
            Command::Event(EventCmd::Move {
                events: events.to_vec(),
                delta: Tick(delta),
                to_lane: None,
            }),
        )
    })
}

/// Region `e`'s (tick, media, gain) in `doc`.
fn region_at(doc: &Document, e: EventId) -> (i64, MediaId, f32) {
    let (ev, _) = doc.event(e).unwrap();
    match ev.body {
        EventBody::AudioRegion { media, gain_db, .. } => (ev.tick.0, media, gain_db),
        _ => panic!("not a region"),
    }
}

/// I5 (fix round 2, ruling 1): theirs moves region A only, and its audio
/// comes back resampled (other hashes and names), so only the `vz:e`
/// tags pair regions: the region inside the use by its own event. A is
/// edited in place; B and the use of "Clip" keep their events, the use is
/// still a use with ours' media, and nothing is unrolled.
#[test]
fn untouched_regions_and_uses_keep_their_events() {
    let (doc, seq, [a, b, u]) = regions_fixture();
    let t = trip(&doc, seq);
    if !tagged() {
        // Only the tags pair resampled, renamed audio.
        return same_resampled_file_twice(&t, &moved(&t, &[a], BAR), "Keys", &[]);
    }
    let th = theirs_resampled(&t, &moved(&t, &[a], BAR));
    let p = plan(t.snapshot.clone(), th, &t.base_doc, chosen(), &never()).expect("plans");
    assert!(
        p.decisions
            .iter()
            .any(|d| d.unit == Unit::Regions && d.outcome == Outcome::Theirs),
        "{:#?}",
        p.decisions
    );
    let before_b = region_at(&t.base_doc, b);
    let media_before = t.base_doc.media().len();
    let (h, report) = apply_on(&t.base_doc, &p);
    assert_eq!(region_at(h.doc(), b), before_b, "B keeps its event");
    let keys = lane(h.doc(), seq, "Keys").active().unwrap();
    let use_ = keys.events.values().find(|e| e.id == u).expect("the use");
    assert!(matches!(use_.body, EventBody::Reference { .. }));
    let (tick_a, media_a, _) = region_at(h.doc(), a);
    assert_eq!(tick_a, BAR, "A is edited in place");
    assert_eq!(media_a, region_at(&t.base_doc, a).1, "ours' media");
    assert_eq!(h.doc().media().len(), media_before, "no media added");
    let ticks: Vec<i64> = keys.events.values().map(|e| e.tick.0).collect();
    assert_eq!(ticks, vec![BAR, 2 * BAR, 4 * BAR]);
    assert!(!has(&report, text::LOOPS_UNROLLED));
}

/// `doc` returned as `theirs_doc` does, its audio "resampled" by the other
/// DAW: every converted file has another content hash and name, so only
/// the `vz:e` tags pair its regions with ours'.
fn theirs_resampled(t: &Trip, doc: &Document) -> Theirs {
    theirs_with(t, doc, |media| {
        for m in media.values_mut() {
            if let MediaSource::Online(items) = m {
                for i in items {
                    i.content_hash = format!("{}-resampled", i.content_hash);
                    i.name = format!("{} resampled", i.name);
                    i.original_name = format!("{} resampled", i.original_name);
                    i.path = i.path.replace(".caf", " resampled.caf");
                }
            }
        }
    })
}

/// I5: after a merge that moved A, a second file from the same export
/// (A and B moved, its audio resampled) still pairs B by its original
/// event: theirs' version (the conflict take) plays B with ours' media
/// and gain (Ruling 11).
#[test]
fn second_merge_pairs_regions_by_their_original_events() {
    let (doc, seq, [a, b, _]) = regions_fixture();
    let t = trip(&doc, seq);
    if !tagged() {
        // Only the tags pair resampled, renamed audio.
        return same_resampled_file_twice(&t, &moved(&t, &[a, b], BAR), "Keys", &[]);
    }
    let (h, _) = apply_on(
        &t.base_doc,
        &plan_doc(&t, &moved(&t, &[a], BAR), &t.base_doc),
    );
    let once = h.doc().clone();
    let (_, ours_media, ours_gain) = region_at(&once, b);
    assert_eq!(ours_gain, -4.0);

    let second = theirs_resampled(&t, &moved(&t, &[a, b], BAR));
    let p = plan(t.snapshot.clone(), second, &once, chosen(), &never()).expect("plans");
    assert!(
        p.decisions
            .iter()
            .any(|d| d.unit == Unit::Regions && d.outcome == Outcome::Conflict),
        "{:#?}",
        p.decisions
    );
    let (h, _) = apply_history(h, &p, DATE);
    let returned = take(lane(h.doc(), seq, "Keys"), "Returned 2026-11-13");
    let b_there = returned
        .events
        .values()
        .find(|e| e.tick.0 == 3 * BAR)
        .unwrap_or_else(|| panic!("{returned:#?}"));
    match b_there.body {
        EventBody::AudioRegion { media, gain_db, .. } => {
            assert_eq!(media, ours_media, "ours' media");
            assert_eq!(gain_db, ours_gain, "ours' gain");
        }
        _ => panic!("not a region"),
    }
}

/// M2: an error midway through the merge (an invalid tempo map from
/// theirs, after the notes, strips and markers ran), then `abort`, leaves
/// the project exactly as it was.
#[test]
fn an_error_midway_then_abort_restores_the_project() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let path = return_file(&t, strip(), |p, _| owners_check(p));
    let mut p = plan_of(&t, &path, &t.base_doc);
    p.theirs.projection.tempo.clear();
    p.decisions.push(Decision {
        unit: Unit::Tempo,
        row: 0,
        outcome: Outcome::Theirs,
        what: "Tempo map".into(),
        ours: None,
        theirs: None,
        there_only: false,
    });
    let mut h = History::new(t.base_doc.clone());
    h.begin(LABEL).unwrap();
    let r = apply_merge(&mut h, &p, DATE, &mut Report::default());
    assert!(r.is_err(), "{r:?}");
    assert_ne!(
        projection(h.doc(), seq).unwrap(),
        projection(&t.base_doc, seq).unwrap(),
        "the edits before the error ran"
    );
    h.abort().unwrap();
    assert_eq!(
        projection(h.doc(), seq).unwrap(),
        projection(&t.base_doc, seq).unwrap()
    );
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&t.base_doc).unwrap());
    assert_eq!(h.undo_depth(), 0);
}

/// `doc` returned as `theirs_doc` does, every audio file offline in the
/// scratch import (no content hash).
fn theirs_offline(t: &Trip, doc: &Document) -> Theirs {
    theirs_with(t, doc, |media| {
        for m in media.values_mut() {
            *m = MediaSource::Offline {
                why: "unreadable".into(),
            };
        }
    })
}

/// M1: a regions conflict whose new region's media is offline in the
/// scratch import, merged twice: the second merge finds the take the
/// first made and adds none.
#[test]
fn offline_regions_conflict_take_is_not_made_twice() {
    let (doc, seq, [a, b, _]) = regions_fixture();
    let t = trip(&doc, seq);
    // Theirs adds a region; ours moves B.
    let theirs_doc_ = changed(&t.base_doc, |h| {
        let (_, media, _) = region_at(h.doc(), a);
        let keys = lane(h.doc(), seq, "Keys").id;
        run(
            h,
            Command::Event(EventCmd::Insert {
                seq,
                lane: keys,
                events: vec![region(media, 6 * BAR)],
            }),
        );
    });
    let o = changed(&t.base_doc, |h| {
        run(
            h,
            Command::Event(EventCmd::Move {
                events: vec![b],
                delta: Tick(BAR),
                to_lane: None,
            }),
        )
    });
    let p = plan(
        t.snapshot.clone(),
        theirs_offline(&t, &theirs_doc_),
        &o,
        chosen(),
        &never(),
    )
    .expect("plans");
    assert!(
        p.decisions
            .iter()
            .any(|d| d.unit == Unit::Regions && d.outcome == Outcome::Conflict),
        "{:#?}",
        p.decisions
    );
    let (h, _) = apply_on(&o, &p);
    let once = h.doc().clone();
    assert_eq!(lane(&once, seq, "Keys").takes.len(), 2);
    let label = h.undo_label().map(str::to_owned);
    let again = plan(
        t.snapshot.clone(),
        theirs_offline(&t, &theirs_doc_),
        &once,
        chosen(),
        &never(),
    )
    .expect("plans");
    let (h, report) = apply_history(h, &again, DATE);
    assert_eq!(lane(h.doc(), seq, "Keys").takes.len(), 2);
    assert_eq!(h.undo_label().map(str::to_owned), label);
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&once).unwrap());
    assert_eq!(
        item(&report, ItemKind::Conflict, CONFLICT_TAKE).details,
        vec!["Keys: take \u{201c}Returned 2026-11-13\u{201d}".to_owned()]
    );
}

/// Coordinator ruling on fix round 1's concern 2: Keys plays into bus
/// "Sub" (base and ours); theirs moves it to Reverb, which ours deleted.
/// VizDAW wins: Keys still plays into Sub, listed under `DELETED_HERE`.
#[test]
fn matched_output_to_a_bus_deleted_here_keeps_ours() {
    let (doc, seq) = fixture();
    let doc = changed(&doc, |h| {
        let r = h
            .execute(
                &Command::Mixer(MixerCmd::AddBus {
                    name: "Sub".into(),
                    index: None,
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let sub = created(&r, |id| match id {
            AnyId::Strip(s) => Some(*s),
            _ => None,
        });
        let keys = keys_strip(h.doc(), seq);
        run(
            h,
            Command::Mixer(MixerCmd::SetOutput {
                strip: keys,
                output: core_model::mixer::Output::Bus(sub),
            }),
        );
    });
    let t = trip(&doc, seq);
    let theirs_doc_ = edited(&t, &t.base_doc, |h, i| {
        let keys = keys_strip(h.doc(), i.seq);
        run(
            h,
            Command::Mixer(MixerCmd::SetOutput {
                strip: keys,
                output: core_model::mixer::Output::Bus(i.reverb),
            }),
        );
    });
    let o = reverb_deleted(&t);
    let before = o.mixer().strip(keys_strip(&o, seq)).unwrap().output;
    assert!(matches!(before, core_model::mixer::Output::Bus(_)));
    let p = plan_doc(&t, &theirs_doc_, &o);
    assert_eq!(p.preview.applied, 0, "{:#?}", p.decisions);
    assert_eq!(
        item(&p.report, ItemKind::Conflict, DELETED_HERE).details,
        vec!["Strip 'Keys': output to 'Reverb'".to_owned()]
    );
    let (h, _) = apply_on(&o, &p);
    let keys = h.doc().mixer().strip(keys_strip(h.doc(), seq)).unwrap();
    assert_eq!(keys.output, before, "ours' output stays");
    assert!(!has_bus(h.doc(), "Reverb"));
    assert_eq!(h.undo_depth(), 0);
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&o).unwrap());
}

// ------------------------------------------------- fix round 2

/// What a second merge of the same file must leave alone: the document
/// (JSON), the undo label and depth, the takes and the media.
struct Kept {
    json: String,
    label: Option<String>,
    depth: usize,
    takes: usize,
    media: usize,
}

fn kept(h: &History, seq: SeqId, track: &str) -> Kept {
    Kept {
        json: to_json(h.doc()).unwrap(),
        label: h.undo_label().map(str::to_owned),
        depth: h.undo_depth(),
        takes: lane(h.doc(), seq, track).takes.len(),
        media: h.doc().media().len(),
    }
}

/// Ruling 2: `theirs_doc_` (an edited copy of `t.base_doc`), returned with
/// its audio resampled, merged into the export, then the same file merged
/// again: the second merge makes no step, no take and no media item, and
/// the project is byte-identical. The regions theirs changed keep their
/// events (`changed`).
///
/// Without tags (the stripped variants) nothing pairs resampled, renamed
/// audio (Ruling 4: by tag, else media plus position), so each of theirs'
/// regions is new plus deleted and keeps no event of ours; the second
/// merge still adds nothing.
fn same_resampled_file_twice(t: &Trip, theirs_doc_: &Document, track: &str, changed: &[EventId]) {
    let seq = t.seq;
    let p = plan(
        t.snapshot.clone(),
        theirs_resampled(t, theirs_doc_),
        &t.base_doc,
        chosen(),
        &never(),
    )
    .expect("plans");
    assert!(
        p.decisions
            .iter()
            .any(|d| d.unit == Unit::Regions && d.outcome == Outcome::Theirs),
        "{:#?}",
        p.decisions
    );
    let (h, _) = apply_on(&t.base_doc, &p);
    assert!(rules::validate(h.doc()).is_empty());
    for e in changed.iter().filter(|_| tagged()) {
        assert!(h.doc().event(*e).is_ok(), "{e:?} keeps its event");
    }
    let once = kept(&h, seq, track);
    let again = plan(
        t.snapshot.clone(),
        theirs_resampled(t, theirs_doc_),
        h.doc(),
        chosen(),
        &never(),
    )
    .expect("plans");
    assert!(
        again
            .decisions
            .iter()
            .all(|d| matches!(d.outcome, Outcome::Same | Outcome::Ours)),
        "{:#?}",
        again.decisions
    );
    let (h, _) = apply_history(h, &again, DATE);
    let twice = kept(&h, seq, track);
    assert_eq!(twice.label, once.label, "no step");
    assert_eq!(twice.depth, once.depth, "no step");
    assert_eq!(twice.takes, once.takes, "no take");
    assert_eq!(twice.media, once.media, "no media item");
    assert_eq!(twice.json, once.json, "byte-identical");
}

#[test]
fn a_moved_region_merged_twice_from_resampled_audio_adds_nothing() {
    let (doc, seq, [a, _, _]) = regions_fixture();
    let t = trip(&doc, seq);
    same_resampled_file_twice(&t, &moved(&t, &[a], BAR), "Keys", &[a]);
}

/// The fixture's Keys regions: the earlier one, and the later one
/// crossfaded into it.
fn keys_regions(doc: &Document, seq: SeqId) -> [EventId; 2] {
    let ids: Vec<EventId> = lane(doc, seq, "Keys")
        .active()
        .unwrap()
        .events
        .values()
        .filter(|e| matches!(e.body, EventBody::AudioRegion { .. }))
        .map(|e| e.id)
        .collect();
    [ids[0], ids[1]]
}

/// `doc` with region `e` trimmed by 12 000 frames at its end (it still
/// overlaps its partner).
fn trimmed(doc: &Document, e: EventId) -> Document {
    changed(doc, |h| {
        run(
            h,
            Command::Audio(AudioCmd::Trim {
                event: e,
                front_frames: 0,
                back_frames: 12_000,
            }),
        )
    })
}

/// Whether `e` is still crossfaded in `doc`; without tags (where `e` came
/// back as a new region), whether some region of "Keys" is.
fn crossfaded(doc: &Document, seq: SeqId, e: EventId) -> bool {
    if tagged() {
        return crossfade_of(doc, e);
    }
    lane(doc, seq, "Keys")
        .active()
        .unwrap()
        .events
        .values()
        .any(|ev| crossfade_of(doc, ev.id))
}

fn crossfade_of(doc: &Document, e: EventId) -> bool {
    matches!(
        doc.event(e).unwrap().0.body,
        EventBody::AudioRegion {
            crossfade: true,
            ..
        }
    )
}

#[test]
fn crossfaded_pair_with_its_earlier_member_changed_merges_twice_to_nothing() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let [first, second] = keys_regions(&t.base_doc, seq);
    same_resampled_file_twice(&t, &trimmed(&t.base_doc, first), "Keys", &[first, second]);
    // The crossfade survived the merge.
    let p = plan(
        t.snapshot.clone(),
        theirs_resampled(&t, &trimmed(&t.base_doc, first)),
        &t.base_doc,
        chosen(),
        &never(),
    )
    .unwrap();
    let (h, report) = apply_on(&t.base_doc, &p);
    assert!(crossfaded(h.doc(), seq, second));
    assert!(!has(&report, core_io::dawproject::import::CROSSFADES_PLAIN));
}

#[test]
fn crossfaded_pair_with_its_later_member_changed_merges_twice_to_nothing() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let [first, second] = keys_regions(&t.base_doc, seq);
    same_resampled_file_twice(&t, &trimmed(&t.base_doc, second), "Keys", &[first, second]);
    let p = plan(
        t.snapshot.clone(),
        theirs_resampled(&t, &trimmed(&t.base_doc, second)),
        &t.base_doc,
        chosen(),
        &never(),
    )
    .unwrap();
    let (h, _) = apply_on(&t.base_doc, &p);
    assert!(crossfaded(h.doc(), seq, second));
}

/// Task 7 (found by the edit scripts): theirs moves the later region of
/// Keys' crossfaded pair a beat later, still crossfading. Without tags the
/// moved region is new (its old place deleted): inserted beside the pair's
/// earlier region, which stays, it keeps its crossfade.
#[test]
fn a_moved_crossfaded_region_keeps_its_crossfade() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let [_, second] = keys_regions(&t.base_doc, seq);
    let p = plan_doc(&t, &moved(&t, &[second], Q), &t.base_doc);
    let (h, _) = apply_on(&t.base_doc, &p);
    let regions: Vec<(i64, bool)> = lane(h.doc(), seq, "Keys")
        .active()
        .unwrap()
        .events
        .values()
        .filter_map(|e| match e.body {
            EventBody::AudioRegion { crossfade, .. } => Some((e.tick.0, crossfade)),
            _ => None,
        })
        .collect();
    assert_eq!(regions, vec![(0, false), (2 * Q, true)]);
    assert!(rules::validate(h.doc()).is_empty());
    merges_twice_to_nothing(&t, &moved(&t, &[second], Q), h);
}

/// Task 7 (found by the edit scripts): theirs sets the tempo to 600 BPM,
/// so Keys' regions (in beats in the file) come back shorter. They are
/// placed before the tempo map is: under ours' 120 BPM the pair no longer
/// overlaps, so its crossfade is settled away, then set again once the
/// tempo is theirs. Merged twice, nothing more happens.
#[test]
fn a_faster_tempo_keeps_theirs_crossfades() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let path = return_file(&t, strip(), |p, _| {
        p.tempo.as_mut().expect("a tempo").value = Some(600.0);
    });
    let p = plan_of(&t, &path, &t.base_doc);
    let (h, _) = apply_on(&t.base_doc, &p);
    let flags: Vec<bool> = lane(h.doc(), seq, "Keys")
        .active()
        .unwrap()
        .events
        .values()
        .filter_map(|e| match e.body {
            EventBody::AudioRegion { crossfade, .. } => Some(crossfade),
            _ => None,
        })
        .collect();
    assert_eq!(flags, vec![false, true]);
    assert!(rules::validate(h.doc()).is_empty());
    let json = to_json(h.doc()).unwrap();
    let again = plan_of(&t, &path, h.doc());
    let (h2, _) = apply_on(h.doc(), &again);
    assert_eq!(h2.undo_depth(), 0, "{:#?}", again.decisions);
    assert_eq!(to_json(h2.doc()).unwrap(), json);
}

/// Keys' regions on `doc`'s active take: (tick, crossfade, fade-in frames).
fn keys_fades(doc: &Document, seq: SeqId) -> Vec<(i64, bool, u64)> {
    lane(doc, seq, "Keys")
        .active()
        .unwrap()
        .events
        .values()
        .filter_map(|e| match &e.body {
            EventBody::AudioRegion {
                crossfade, fade_in, ..
            } => Some((e.tick.0, *crossfade, fade_in.length_frames)),
            _ => None,
        })
        .collect()
}

/// Task 7 fix round 2 (layout 1, ours' tempo kept): theirs moves Keys'
/// second region a beat later; ours sets 60 BPM. Under ours' tempo theirs'
/// pair no longer overlaps, so the model clears its crossfade. The merge
/// judges theirs' regions as the model holds them there: the change is
/// listed with the model's own line, and merging again finds it the same.
#[test]
fn theirs_crossfade_that_ours_tempo_cannot_hold_is_listed_and_merges_twice_to_nothing() {
    use core_io::dawproject::import::CROSSFADES_PLAIN;
    use core_model::tempo::{Bpm, TempoMap};
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let [_, second] = keys_regions(&t.base_doc, seq);
    let theirs_doc_ = moved(&t, &[second], Q);
    let o = ours(&t, |h, i| {
        run(
            h,
            Command::Sequence(SequenceCmd::SetTempo {
                seq: i.seq,
                tempo: TempoMap::constant(Bpm::whole(60)).unwrap(),
            }),
        )
    });
    assert!(keys_fades(&o, seq)[1].1, "ours' own pair still fits");
    let p = plan_doc(&t, &theirs_doc_, &o);
    let (h, report) = apply_on(&o, &p);
    assert_eq!(
        keys_fades(h.doc(), seq)
            .iter()
            .map(|f| (f.0, f.1))
            .collect::<Vec<_>>(),
        vec![(0, false), (2 * Q, false)]
    );
    let line = item(&report, ItemKind::Changed, CROSSFADES_PLAIN);
    assert_eq!(line.count, 1, "{:#?}", report.items);
    assert!(
        line.details[0].starts_with("Crossfade removed"),
        "{:?}",
        line.details
    );
    assert!(rules::validate(h.doc()).is_empty());
    merges_twice_to_nothing(&t, &theirs_doc_, h);
}

/// Task 7 fix round 3: theirs adds track "Pads" with a crossfaded pair;
/// ours sets 60 BPM, under which the pair no longer overlaps. The new
/// track is placed as the model holds it there: its crossfade is cleared
/// and listed with the model's line, nothing panics, and merging again
/// adds nothing.
#[test]
fn a_track_theirs_adds_with_a_crossfade_ours_tempo_cannot_hold() {
    use core_io::dawproject::import::CROSSFADES_PLAIN;
    use core_model::tempo::{Bpm, TempoMap};
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let theirs_doc_ = edited(&t, &t.base_doc, |h, i| {
        let media = *h.doc().media().keys().next().unwrap();
        let r = h
            .execute(
                &Command::Lane(LaneCmd::Add {
                    seq: i.seq,
                    name: "Pads".into(),
                    index: None,
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let pads = created(&r, |id| match id {
            AnyId::Lane(l) => Some(*l),
            _ => None,
        });
        let r = h
            .execute(
                &Command::Event(EventCmd::Insert {
                    seq: i.seq,
                    lane: pads,
                    events: vec![region(media, 0), region(media, Q)],
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let second = r
            .created
            .iter()
            .filter_map(|id| match id {
                AnyId::Event(e) => Some(*e),
                _ => None,
            })
            .nth(1)
            .unwrap();
        run(
            h,
            Command::Audio(AudioCmd::Crossfade {
                event: second,
                length: CrossfadeLength::Frames(4_800),
                shape: FadeShape::EqualPower,
            }),
        );
    });
    let o = ours(&t, |h, i| {
        run(
            h,
            Command::Sequence(SequenceCmd::SetTempo {
                seq: i.seq,
                tempo: TempoMap::constant(Bpm::whole(60)).unwrap(),
            }),
        )
    });
    let p = plan_doc(&t, &theirs_doc_, &o);
    assert_eq!(p.preview.added, 1, "{:#?}", p.decisions);
    let (h, report) = apply_on(&o, &p);
    let flags: Vec<(i64, bool)> = lane(h.doc(), seq, "Pads")
        .active()
        .unwrap()
        .events
        .values()
        .filter_map(|e| match e.body {
            EventBody::AudioRegion { crossfade, .. } => Some((e.tick.0, crossfade)),
            _ => None,
        })
        .collect();
    assert_eq!(flags, vec![(0, false), (Q, false)]);
    let line = item(&report, ItemKind::Changed, CROSSFADES_PLAIN);
    assert_eq!(line.count, 1, "{:#?}", report.items);
    assert!(
        line.details[0].starts_with("Crossfade removed"),
        "{:?}",
        line.details
    );
    assert!(rules::validate(h.doc()).is_empty());
    merges_twice_to_nothing(&t, &theirs_doc_, h);
}

/// Task 7 fix round 4 (N1): theirs is the unedited export; ours sets 25
/// BPM, under which Keys' own pair no longer overlaps, and adds a region
/// on Keys at 16 Q. Theirs never touched Keys' regions, so ours' tempo
/// must not make them look edited: no conflict, no take, no crossfade
/// line, and merging again adds nothing.
#[test]
fn ours_tempo_never_makes_theirs_untouched_regions_look_edited() {
    use core_io::dawproject::import::CROSSFADES_PLAIN;
    use core_model::tempo::{Bpm, TempoMap};
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let theirs_doc_ = t.base_doc.clone();
    let o = ours(&t, |h, i| {
        run(
            h,
            Command::Sequence(SequenceCmd::SetTempo {
                seq: i.seq,
                tempo: TempoMap::constant(Bpm::whole(25)).unwrap(),
            }),
        );
        let media = *h.doc().media().keys().next().unwrap();
        run(
            h,
            Command::Event(EventCmd::Insert {
                seq: i.seq,
                lane: i.keys,
                events: vec![region(media, 16 * Q)],
            }),
        );
    });
    assert!(
        !keys_fades(&o, seq).iter().any(|f| f.1),
        "ours' tempo cleared Keys' crossfade"
    );
    let takes = |d: &Document| lane(d, seq, "Keys").takes.len();
    let p = plan_doc(&t, &theirs_doc_, &o);
    assert_eq!(p.preview.conflicts, 0, "{:#?}", p.decisions);
    assert!(
        p.decisions
            .iter()
            .all(|d| matches!(d.outcome, Outcome::Ours | Outcome::Same)),
        "{:#?}",
        p.decisions
    );
    let (h, report) = apply_on(&o, &p);
    assert_eq!(takes(h.doc()), takes(&o), "no take");
    assert!(!has(&report, CROSSFADES_PLAIN), "{:#?}", report.items);
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&o).unwrap());
    merges_twice_to_nothing(&t, &theirs_doc_, h);
}

/// Theirs adds track "Ctl" (one note) whose automation drives Bass's
/// level; with `ours_too`, ours draws its own Bass level curve first.
fn a_new_track_driving_bass(ours_too: bool) -> (Trip, Document, Document) {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let point = |strip: StripId, tick: i64, value: f64| {
        EventSpec::new(
            Tick(tick),
            EventBody::automation(AutomationTarget::StripFader(strip), value),
        )
    };
    let theirs_doc_ = edited(&t, &t.base_doc, |h, i| {
        let r = h
            .execute(
                &Command::Lane(LaneCmd::Add {
                    seq: i.seq,
                    name: "Ctl".into(),
                    index: None,
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let ctl = created(&r, |id| match id {
            AnyId::Lane(l) => Some(*l),
            _ => None,
        });
        let note = EventSpec::new(
            Tick(0),
            EventBody::Note {
                pitch: 64,
                velocity: 0x8000,
                release_velocity: 0x8000,
                duration: Tick(Q),
                attribute: None,
                per_note: Default::default(),
            },
        );
        run(
            h,
            Command::Event(EventCmd::Insert {
                seq: i.seq,
                lane: ctl,
                events: vec![
                    note,
                    point(i.bass_strip, 0, 0.5),
                    point(i.bass_strip, BAR, 0.25),
                ],
            }),
        );
    });
    let o = ours(&t, |h, i| {
        if ours_too {
            run(
                h,
                Command::Event(EventCmd::Insert {
                    seq: i.seq,
                    lane: i.bass,
                    events: vec![
                        point(i.bass_strip, 0, 0.75),
                        point(i.bass_strip, 2 * BAR, 1.0),
                    ],
                }),
            );
        }
    });
    (t, theirs_doc_, o)
}

/// Bass's level automation in `doc`, wherever its points are: (tick,
/// value), in order.
fn bass_level_points(doc: &Document, t: &Trip) -> Vec<(i64, f64)> {
    let strip = ids(t).bass_strip;
    let mut out: Vec<(i64, f64)> = doc
        .sequence(t.seq)
        .unwrap()
        .lanes
        .iter()
        .filter_map(|l| l.active())
        .flat_map(|tk| tk.events.values())
        .filter_map(|e| match e.body {
            EventBody::Automation {
                target: AutomationTarget::StripFader(s),
                value,
                ..
            } if s == strip => Some((e.tick.0, value)),
            _ => None,
        })
        .collect();
    out.sort_by(|a, b| a.partial_cmp(b).unwrap());
    out
}

/// Task 7 fix round 4 (automation case A): a track theirs adds carries a
/// curve on Bass's level. Its target is found among every track, not only
/// the added ones: it is theirs' Bass level automation, which only theirs
/// changed, so it lands. Nothing is left out, and merging again adds
/// nothing and reports no conflict.
#[test]
fn a_new_tracks_curve_on_an_existing_tracks_level_lands() {
    let (t, theirs_doc_, o) = a_new_track_driving_bass(false);
    let p = plan_doc(&t, &theirs_doc_, &o);
    assert_eq!(p.preview.conflicts, 0, "{:#?}", p.decisions);
    let curve = p
        .decisions
        .iter()
        .find(|d| matches!(d.unit, Unit::Automation(_)))
        .unwrap_or_else(|| panic!("{:#?}", p.decisions));
    assert_eq!(curve.outcome, Outcome::Theirs);
    assert_eq!(curve.what, "Track 'Bass': level automation");
    let (h, report) = apply_on(&o, &p);
    assert!(
        !report.items.iter().any(|i| i.kind == ItemKind::LeftOut),
        "{:#?}",
        report.items
    );
    assert_eq!(
        bass_level_points(h.doc(), &t),
        vec![(0, 0.5), (BAR, 0.25)],
        "theirs' curve drives Bass"
    );
    assert!(rules::validate(h.doc()).is_empty());
    merges_twice_to_nothing(&t, &theirs_doc_, h);
}

/// Task 7 fix round 4 (automation case A): as above, but ours drew its
/// own Bass level curve. Both changed it: ours stays, listed as a
/// conflict, and merging again adds nothing.
#[test]
fn a_new_tracks_curve_on_a_level_ours_changed_keeps_ours() {
    let (t, theirs_doc_, o) = a_new_track_driving_bass(true);
    let before = bass_level_points(&o, &t);
    let p = plan_doc(&t, &theirs_doc_, &o);
    let curve = p
        .decisions
        .iter()
        .find(|d| matches!(d.unit, Unit::Automation(_)))
        .unwrap_or_else(|| panic!("{:#?}", p.decisions));
    assert_eq!(curve.outcome, Outcome::Conflict);
    assert_eq!(p.preview.conflicts, 1, "{:#?}", p.decisions);
    assert_eq!(
        p.preview.conflict_lines,
        vec!["Track 'Bass': level automation: here 2 points, there 2 points".to_owned()]
    );
    let (h, report) = apply_on(&o, &p);
    assert!(
        !report.items.iter().any(|i| i.kind == ItemKind::LeftOut),
        "{:#?}",
        report.items
    );
    assert_eq!(bass_level_points(h.doc(), &t), before, "ours stays");
    assert!(rules::validate(h.doc()).is_empty());
    // Merging again finds the same conflict, and the new track the same,
    // and changes nothing.
    let (depth, json) = (h.undo_depth(), to_json(h.doc()).unwrap());
    let again = plan(
        t.snapshot.clone(),
        theirs_doc(&t, &theirs_doc_),
        h.doc(),
        chosen(),
        &never(),
    )
    .expect("plans");
    let outcomes: Vec<(&Unit, Outcome)> = again
        .decisions
        .iter()
        .map(|d| (&d.unit, d.outcome))
        .collect();
    assert_eq!(
        outcomes,
        vec![
            (&Unit::Automation("fader 0".into()), Outcome::Conflict),
            (&Unit::Track, Outcome::Same),
        ]
    );
    let (h, _) = apply_history(h, &again, DATE);
    assert_eq!(h.undo_depth(), depth);
    assert_eq!(to_json(h.doc()).unwrap(), json);
}

/// Task 7 fix round 5 (N2): base has a Bass level curve on Bass's own
/// track; theirs adds "Ctl" with more points on Bass's level. The file
/// then holds two curves for one parameter, which cannot be merged
/// safely: Ctl's is not applied and is listed, Bass's own curve follows
/// the rule table (theirs left it as base had it, so no decision), and a
/// second merge lists the same line and changes nothing.
#[test]
fn a_new_tracks_curve_on_a_level_its_track_already_automates_is_listed() {
    let (mut doc, seq) = fixture();
    let point = |strip: StripId, tick: i64, value: f64| {
        EventSpec::new(
            Tick(tick),
            EventBody::automation(AutomationTarget::StripFader(strip), value),
        )
    };
    {
        let mut h = History::new(doc.clone());
        let l = lane(h.doc(), seq, "Bass");
        let (id, dest) = (l.id, l.midi_dest.unwrap());
        let strip = h
            .doc()
            .mixer()
            .find_kind(StripKind::Instrument(dest))
            .unwrap();
        run(
            &mut h,
            Command::Event(EventCmd::Insert {
                seq,
                lane: id,
                events: vec![point(strip, 0, 0.9), point(strip, 4 * BAR, 0.1)],
            }),
        );
        doc = h.doc().clone();
    }
    let t = trip(&doc, seq);
    let theirs_doc_ = edited(&t, &t.base_doc, |h, i| {
        let r = h
            .execute(
                &Command::Lane(LaneCmd::Add {
                    seq: i.seq,
                    name: "Ctl".into(),
                    index: None,
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let ctl = created(&r, |id| match id {
            AnyId::Lane(l) => Some(*l),
            _ => None,
        });
        let note = EventSpec::new(
            Tick(0),
            EventBody::Note {
                pitch: 64,
                velocity: 0x8000,
                release_velocity: 0x8000,
                duration: Tick(Q),
                attribute: None,
                per_note: Default::default(),
            },
        );
        run(
            h,
            Command::Event(EventCmd::Insert {
                seq: i.seq,
                lane: ctl,
                events: vec![
                    note,
                    point(i.bass_strip, BAR, 0.5),
                    point(i.bass_strip, 2 * BAR, 0.25),
                ],
            }),
        );
    });
    let o = t.base_doc.clone();
    let before = bass_level_points(&o, &t);
    assert_eq!(before, vec![(0, 0.9), (4 * BAR, 0.1)]);
    let line = "Track 'Ctl': its level curve for track 'Bass', which already has one in the file";
    let check = |p: &MergePlan| {
        let outcomes: Vec<(&Unit, Outcome)> =
            p.decisions.iter().map(|d| (&d.unit, d.outcome)).collect();
        assert!(
            !p.decisions
                .iter()
                .any(|d| d.what.starts_with("Track 'Bass'")),
            "Bass level follows the rule table: theirs' own curve is base's: {:#?}",
            p.decisions
        );
        assert_eq!(outcomes.len(), 2, "{:#?}", p.decisions);
        assert!(outcomes.contains(&(&Unit::Automation(line.into()), Outcome::Conflict)));
        assert_eq!(
            item(&p.report, ItemKind::Conflict, NOT_APPLIED).details,
            vec![line.to_owned()]
        );
        assert_eq!(p.preview.conflict_lines, vec![line.to_owned()]);
    };
    let p = plan_doc(&t, &theirs_doc_, &o);
    check(&p);
    assert!(
        p.decisions
            .iter()
            .any(|d| d.unit == Unit::Track && d.outcome == Outcome::Added)
    );
    let (h, report) = apply_on(&o, &p);
    assert!(
        !report.items.iter().any(|i| i.kind == ItemKind::LeftOut),
        "{:#?}",
        report.items
    );
    assert_eq!(
        bass_level_points(h.doc(), &t),
        before,
        "Bass keeps its curve"
    );
    assert!(rules::validate(h.doc()).is_empty());
    // Merging again lists the same line and changes nothing.
    let (depth, json) = (h.undo_depth(), to_json(h.doc()).unwrap());
    let again = plan(
        t.snapshot.clone(),
        theirs_doc(&t, &theirs_doc_),
        h.doc(),
        chosen(),
        &never(),
    )
    .expect("plans");
    check(&again);
    assert!(
        again
            .decisions
            .iter()
            .any(|d| d.unit == Unit::Track && d.outcome == Outcome::Same),
        "{:#?}",
        again.decisions
    );
    let (h, _) = apply_history(h, &again, DATE);
    assert_eq!(h.undo_depth(), depth);
    assert_eq!(to_json(h.doc()).unwrap(), json);
}

/// Whether this test's files are matched without VizDAW's tags (by name
/// and order), so a send's or plug-in's curve is listed, never merged
/// (Task 7 case B rulings).
fn guessed() -> bool {
    strip() == Strip::Both
}

/// The `NOT_APPLIED` line for a curve of `what` in a file matched without
/// VizDAW's tags.
fn unmatched(what: &str) -> String {
    format!("{what} ({})", text::CURVES_UNMATCHED)
}

/// The send-level points of `strip`'s send to `to` in `doc`, by tick.
fn send_points(doc: &Document, seq: SeqId, strip: StripId, to: StripId) -> Vec<(i64, f64)> {
    let Some(k) = doc
        .mixer()
        .strip(strip)
        .unwrap()
        .sends
        .iter()
        .position(|s| s.target == to)
    else {
        return Vec::new();
    };
    let mut out: Vec<(i64, f64)> = doc
        .sequence(seq)
        .unwrap()
        .lanes
        .iter()
        .filter_map(|l| l.active())
        .flat_map(|tk| tk.events.values())
        .filter_map(|e| match e.body {
            EventBody::Automation {
                target: AutomationTarget::SendLevel(s, i),
                value,
                ..
            } if s == strip && usize::from(i.0) == k => Some((e.tick.0, value)),
            _ => None,
        })
        .collect();
    out.sort_by(|a, b| a.partial_cmp(b).unwrap());
    out
}

/// Theirs' send-level curve on Keys' lane, for Keys' send `index`.
fn send_curve(h: &mut History, seq: SeqId, keys: LaneId, strip: StripId, index: u16) {
    let point = |tick: i64, value: f64| {
        EventSpec::new(
            Tick(tick),
            EventBody::automation(AutomationTarget::SendLevel(strip, SendIndex(index)), value),
        )
    };
    run(
        h,
        Command::Event(EventCmd::Insert {
            seq,
            lane: keys,
            events: vec![point(BAR, 0.5), point(2 * BAR, 0.25)],
        }),
    );
}

/// Task 7 fix round 6 (automation case B): theirs adds a send from Keys
/// to Reverb and a curve on its level. The curve is decided Theirs and
/// lands although the send is only made by the strip step, after the
/// track edits; nothing is left out, and merging again adds nothing.
#[test]
fn a_curve_on_a_send_theirs_adds_lands_with_it() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let theirs_doc_ = edited(&t, &t.base_doc, |h, i| {
        let strip = keys_strip(h.doc(), i.seq);
        run(
            h,
            Command::Mixer(MixerCmd::AddSend {
                strip,
                send: AuxSend {
                    target: i.reverb,
                    level_db: -12.0,
                    pre_fader: false,
                    enabled: true,
                    co_producer: false,
                },
            }),
        );
        send_curve(h, i.seq, i.keys, strip, 0);
    });
    let o = t.base_doc.clone();
    let i = ids(&t);
    let keys = keys_strip(&o, seq);
    assert!(send_points(&o, seq, keys, i.reverb).is_empty());
    let p = plan_doc(&t, &theirs_doc_, &o);
    let what = "Track 'Keys': send level automation";
    // Matched without tags, the curve is listed and lands nothing.
    let line = unmatched(what);
    let curve_is = |p: &MergePlan| {
        let curve = p
            .decisions
            .iter()
            .find(|d| matches!(d.unit, Unit::Automation(_)))
            .unwrap_or_else(|| panic!("{:#?}", p.decisions));
        if guessed() {
            assert_eq!(curve.what, line);
            assert_eq!(curve.outcome, Outcome::Conflict);
            assert_eq!(
                item(&p.report, ItemKind::Conflict, NOT_APPLIED).details,
                vec![line.clone()]
            );
        } else {
            assert_eq!(curve.what, what);
        }
    };
    curve_is(&p);
    if !guessed() {
        assert_eq!(
            p.decisions
                .iter()
                .find(|d| matches!(d.unit, Unit::Automation(_)))
                .map(|d| d.outcome),
            Some(Outcome::Theirs)
        );
    }
    assert!(
        p.decisions
            .iter()
            .any(|d| matches!(d.unit, Unit::Send(_)) && d.outcome == Outcome::Theirs),
        "{:#?}",
        p.decisions
    );
    let (h, report) = apply_on(&o, &p);
    assert!(
        !report.items.iter().any(|i| i.kind == ItemKind::LeftOut),
        "{:#?}",
        report.items
    );
    assert_eq!(has(&report, NOT_APPLIED), guessed(), "{:#?}", report.items);
    let landed = if guessed() {
        Vec::new()
    } else {
        vec![(BAR, 0.5), (2 * BAR, 0.25)]
    };
    assert_eq!(send_points(h.doc(), seq, keys, i.reverb), landed);
    assert!(rules::validate(h.doc()).is_empty());
    // Merging again adds nothing.
    let (depth, json) = (h.undo_depth(), to_json(h.doc()).unwrap());
    let again = plan(
        t.snapshot.clone(),
        theirs_doc(&t, &theirs_doc_),
        h.doc(),
        chosen(),
        &never(),
    )
    .expect("plans");
    if guessed() {
        curve_is(&again);
    }
    assert!(
        again.decisions.iter().all(|d| match d.outcome {
            Outcome::Same | Outcome::Ours => true,
            Outcome::Conflict => guessed() && d.what == line,
            _ => false,
        }),
        "{:#?}",
        again.decisions
    );
    let (h, _) = apply_history(h, &again, DATE);
    assert_eq!(h.undo_depth(), depth);
    assert_eq!(to_json(h.doc()).unwrap(), json);
}

/// Task 7 fix round 6 (automation case B): theirs automates Bass's send
/// to Reverb, which ours removed. Ours has no send for the curve to
/// drive, so it is listed under `NOT_APPLIED` with the reason, never
/// decided Theirs; the merge runs nothing, and merging again lists the
/// same line and changes nothing.
#[test]
fn a_curve_on_a_send_ours_removed_is_listed() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let theirs_doc_ = edited(&t, &t.base_doc, |h, i| {
        let point = |tick: i64, value: f64| {
            EventSpec::new(
                Tick(tick),
                EventBody::automation(
                    AutomationTarget::SendLevel(i.bass_strip, SendIndex(0)),
                    value,
                ),
            )
        };
        run(
            h,
            Command::Event(EventCmd::Insert {
                seq: i.seq,
                lane: i.bass,
                events: vec![point(BAR, 0.5), point(2 * BAR, 0.25)],
            }),
        );
    });
    let o = ours(&t, |h, i| {
        run(
            h,
            Command::Mixer(MixerCmd::RemoveSend {
                strip: i.bass_strip,
                index: 0,
            }),
        );
    });
    let line = if guessed() {
        unmatched("Track 'Bass': send level automation")
    } else {
        "Track 'Bass': send level automation (its send to 'Reverb' is not in this project): \
         here 0 points, there 2 points"
            .to_owned()
    };
    let check = |p: &MergePlan| {
        let curve = p
            .decisions
            .iter()
            .find(|d| matches!(d.unit, Unit::Automation(_)))
            .unwrap_or_else(|| panic!("{:#?}", p.decisions));
        assert_eq!(curve.outcome, Outcome::Conflict, "{:#?}", p.decisions);
        assert_eq!(
            item(&p.report, ItemKind::Conflict, NOT_APPLIED).details,
            vec![line.to_owned()]
        );
        assert!(p.preview.conflict_lines.contains(&line.to_owned()));
        assert!(
            !p.decisions.iter().any(|d| d.outcome == Outcome::Theirs),
            "{:#?}",
            p.decisions
        );
    };
    let p = plan_doc(&t, &theirs_doc_, &o);
    check(&p);
    let json = to_json(&o).unwrap();
    let (h, report) = apply_on(&o, &p);
    assert_eq!(h.undo_depth(), 0, "the merge runs nothing");
    assert_eq!(to_json(h.doc()).unwrap(), json);
    assert!(
        !report.items.iter().any(|i| i.kind == ItemKind::LeftOut),
        "{:#?}",
        report.items
    );
    assert_eq!(
        item(&report, ItemKind::Conflict, NOT_APPLIED).details,
        vec![line.to_owned()]
    );
    // Merging again lists the same line and changes nothing.
    let again = plan(
        t.snapshot.clone(),
        theirs_doc(&t, &theirs_doc_),
        h.doc(),
        chosen(),
        &never(),
    )
    .expect("plans");
    check(&again);
    let (h, _) = apply_history(h, &again, DATE);
    assert_eq!(h.undo_depth(), 0);
    assert_eq!(to_json(h.doc()).unwrap(), json);
}

/// The points of every parameter-7 curve on a slot of plug-in `plugin`
/// on `strip` in `doc`, by tick.
fn param_points(doc: &Document, seq: SeqId, strip: StripId, plugin: &str) -> Vec<(i64, f64)> {
    let slots: Vec<PluginInstanceId> = doc
        .mixer()
        .strip(strip)
        .unwrap()
        .inserts
        .iter()
        .filter(|s| s.plugin.id == plugin)
        .map(|s| s.id)
        .collect();
    let mut out: Vec<(i64, f64)> = doc
        .sequence(seq)
        .unwrap()
        .lanes
        .iter()
        .filter_map(|l| l.active())
        .flat_map(|tk| tk.events.values())
        .filter_map(|e| match e.body {
            EventBody::Automation {
                target: AutomationTarget::PluginParam(s, ParamId(7)),
                value,
                ..
            } if slots.contains(&s) => Some((e.tick.0, value)),
            _ => None,
        })
        .collect();
    out.sort_by(|a, b| a.partial_cmp(b).unwrap());
    out
}

/// Theirs' parameter-7 curve on `slot`, on `lane`.
fn param_curve(h: &mut History, seq: SeqId, lane: LaneId, slot: PluginInstanceId) {
    let point = |tick: i64, value: f64| {
        EventSpec::new(
            Tick(tick),
            EventBody::automation(AutomationTarget::PluginParam(slot, ParamId(7)), value),
        )
    };
    run(
        h,
        Command::Event(EventCmd::Insert {
            seq,
            lane,
            events: vec![point(BAR, 0.5), point(2 * BAR, 0.25)],
        }),
    );
}

/// Task 7 case B follow-up: theirs automates Bass's Comp; ours swapped
/// that slot for another plug-in (`org.example.Comp2`, in Comp's place).
/// A curve is found by its slot's plug-in, never its place, so it does not
/// land on Comp2's parameter: it is listed under `NOT_APPLIED` with the
/// reason, the merge runs nothing, and merging again lists the same line
/// and changes nothing.
#[test]
fn a_curve_on_a_plugin_ours_swapped_is_listed() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let theirs_doc_ = edited(&t, &t.base_doc, |h, i| {
        param_curve(h, i.seq, i.bass, i.comp);
    });
    let o = ours(&t, |h, i| {
        run(h, Command::Mixer(MixerCmd::RemoveInsert { slot: i.comp }));
        run(
            h,
            Command::Mixer(MixerCmd::AddInsert {
                strip: i.bass_strip,
                index: Some(0),
                plugin: common::merge::clap("org.example.Comp2"),
            }),
        );
    });
    let bass = ids(&t).bass_strip;
    let line = if guessed() {
        unmatched("Track 'Bass': plug-in parameter automation")
    } else {
        "Track 'Bass': plug-in parameter automation (its plug-in is not in this project): \
         here 0 points, there 2 points"
            .to_owned()
    };
    let check = |p: &MergePlan| {
        let curve = p
            .decisions
            .iter()
            .find(|d| matches!(d.unit, Unit::Automation(_)))
            .unwrap_or_else(|| panic!("{:#?}", p.decisions));
        assert_eq!(curve.outcome, Outcome::Conflict, "{:#?}", p.decisions);
        assert_eq!(
            item(&p.report, ItemKind::Conflict, NOT_APPLIED).details,
            vec![line.to_owned()]
        );
        assert!(p.preview.conflict_lines.contains(&line.to_owned()));
        assert!(
            !p.decisions.iter().any(|d| d.outcome == Outcome::Theirs),
            "{:#?}",
            p.decisions
        );
    };
    let p = plan_doc(&t, &theirs_doc_, &o);
    check(&p);
    let json = to_json(&o).unwrap();
    let (h, report) = apply_on(&o, &p);
    assert_eq!(h.undo_depth(), 0, "the merge runs nothing");
    assert_eq!(to_json(h.doc()).unwrap(), json);
    assert!(param_points(h.doc(), seq, bass, "org.example.Comp2").is_empty());
    assert!(
        !report.items.iter().any(|i| i.kind == ItemKind::LeftOut),
        "{:#?}",
        report.items
    );
    // Merging again lists the same line and changes nothing.
    let again = plan(
        t.snapshot.clone(),
        theirs_doc(&t, &theirs_doc_),
        h.doc(),
        chosen(),
        &never(),
    )
    .expect("plans");
    check(&again);
    let (h, _) = apply_history(h, &again, DATE);
    assert_eq!(h.undo_depth(), 0);
    assert_eq!(to_json(h.doc()).unwrap(), json);
}

/// Task 7 case B follow-up: theirs adds `org.example.Delay` to Keys'
/// strip and automates it. The device change lands in the strip step,
/// after the track edits; the curve is placed after it, on the slot the
/// step made. Nothing is left out, and merging again adds nothing.
#[test]
fn a_curve_on_a_plugin_theirs_adds_lands_and_merges_twice_to_nothing() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let theirs_doc_ = edited(&t, &t.base_doc, |h, i| {
        let strip = keys_strip(h.doc(), i.seq);
        let r = h
            .execute(
                &Command::Mixer(MixerCmd::AddInsert {
                    strip,
                    index: None,
                    plugin: common::merge::clap("org.example.Delay"),
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let slot = created(&r, |id| match id {
            AnyId::Plugin(p) => Some(*p),
            _ => None,
        });
        param_curve(h, i.seq, i.keys, slot);
    });
    let o = t.base_doc.clone();
    let keys = keys_strip(&o, seq);
    let p = plan_doc(&t, &theirs_doc_, &o);
    let theirs = |unit: fn(&Unit) -> bool| {
        p.decisions
            .iter()
            .any(|d| unit(&d.unit) && d.outcome == Outcome::Theirs)
    };
    assert!(theirs(|u| *u == Unit::Devices), "{:#?}", p.decisions);
    // Matched without tags, the curve is listed and lands nothing.
    let line = unmatched("Track 'Keys': plug-in parameter automation");
    let listed = |p: &MergePlan| {
        assert_eq!(
            item(&p.report, ItemKind::Conflict, NOT_APPLIED).details,
            vec![line.clone()]
        );
    };
    if guessed() {
        listed(&p);
    } else {
        assert!(
            theirs(|u| matches!(u, Unit::Automation(_))),
            "{:#?}",
            p.decisions
        );
    }
    let (h, report) = apply_on(&o, &p);
    assert!(
        !report.items.iter().any(|i| i.kind == ItemKind::LeftOut),
        "{:#?}",
        report.items
    );
    assert_eq!(has(&report, NOT_APPLIED), guessed(), "{:#?}", report.items);
    let landed = if guessed() {
        Vec::new()
    } else {
        vec![(BAR, 0.5), (2 * BAR, 0.25)]
    };
    assert_eq!(
        param_points(h.doc(), seq, keys, "org.example.Delay"),
        landed
    );
    assert!(rules::validate(h.doc()).is_empty());
    // Merging again finds the curve the same and adds nothing.
    let (depth, json) = (h.undo_depth(), to_json(h.doc()).unwrap());
    let again = plan(
        t.snapshot.clone(),
        theirs_doc(&t, &theirs_doc_),
        h.doc(),
        chosen(),
        &never(),
    )
    .expect("plans");
    if guessed() {
        listed(&again);
    }
    assert!(
        again.decisions.iter().all(|d| match d.outcome {
            Outcome::Same | Outcome::Ours => true,
            Outcome::Conflict => guessed() && d.what == line,
            _ => false,
        }),
        "{:#?}",
        again.decisions
    );
    let (h, _) = apply_history(h, &again, DATE);
    assert_eq!(h.undo_depth(), depth);
    assert_eq!(to_json(h.doc()).unwrap(), json);
}

/// Task 7 case B rulings: theirs removes Bass's send to Reverb (its first
/// send; a second goes to "Delay"), both automated. When the strip step
/// removes the send, every curve on it goes in the same transaction and
/// Delay's curve moves down with its send, so no curve drives another
/// send; in every mode (matched without tags, the Reverb curve is listed
/// and still goes with its send). Merging again changes nothing.
#[test]
fn a_removed_sends_curves_go_with_it_and_never_drive_another() {
    let (mut doc, seq) = fixture();
    let delay = {
        let mut h = History::new(doc.clone());
        let bass = lane(h.doc(), seq, "Bass").id;
        let dest = lane(h.doc(), seq, "Bass").midi_dest.unwrap();
        let strip = h
            .doc()
            .mixer()
            .find_kind(StripKind::Instrument(dest))
            .unwrap();
        let r = h
            .execute(
                &Command::Mixer(MixerCmd::AddBus {
                    name: "Delay".into(),
                    index: None,
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let delay = created(&r, |id| match id {
            AnyId::Strip(s) => Some(*s),
            _ => None,
        });
        run(
            &mut h,
            Command::Mixer(MixerCmd::AddSend {
                strip,
                send: AuxSend {
                    target: delay,
                    level_db: -6.0,
                    pre_fader: false,
                    enabled: true,
                    co_producer: false,
                },
            }),
        );
        let point = |i: u16, tick: i64, value: f64| {
            EventSpec::new(
                Tick(tick),
                EventBody::automation_shaped(
                    AutomationTarget::SendLevel(strip, SendIndex(i)),
                    value,
                    // Delay's first point is curved; it must stay so.
                    if i == 1 && tick == BAR {
                        SegmentShape::EaseIn { bend: 500 }
                    } else {
                        SegmentShape::Straight
                    },
                ),
            )
        };
        run(
            &mut h,
            Command::Event(EventCmd::Insert {
                seq,
                lane: bass,
                events: vec![
                    point(0, BAR, 0.5),
                    point(0, 2 * BAR, 0.25),
                    point(1, BAR, 0.75),
                    point(1, 3 * BAR, 0.125),
                ],
            }),
        );
        doc = h.doc().clone();
        delay
    };
    let t = trip(&doc, seq);
    let i = ids(&t);
    // Theirs as another DAW returns it: the send and its curve gone,
    // Delay's curve on Delay's send.
    let theirs_doc_ = edited(&t, &t.base_doc, |h, i| {
        let mut gone = Vec::new();
        let mut moved = Vec::new();
        for e in lane(h.doc(), i.seq, "Bass")
            .active()
            .unwrap()
            .events
            .values()
        {
            if let EventBody::Automation {
                target: AutomationTarget::SendLevel(s, k),
                value,
                shape,
            } = e.body
                && s == i.bass_strip
            {
                if k.0 == 0 {
                    gone.push(e.id);
                } else {
                    let mut spec = e.spec();
                    spec.body = EventBody::automation_shaped(
                        AutomationTarget::SendLevel(s, SendIndex(0)),
                        value,
                        shape,
                    );
                    moved.push((e.id, spec));
                }
            }
        }
        run(h, Command::Event(EventCmd::Delete { events: gone }));
        for (event, spec) in moved {
            run(h, Command::Event(EventCmd::Replace { event, spec }));
        }
        run(
            h,
            Command::Mixer(MixerCmd::RemoveSend {
                strip: i.bass_strip,
                index: 0,
            }),
        );
    });
    let o = t.base_doc.clone();
    assert_eq!(
        send_points(&o, seq, i.bass_strip, delay),
        vec![(BAR, 0.75), (3 * BAR, 0.125)]
    );
    let p = plan_doc(&t, &theirs_doc_, &o);
    assert!(
        p.decisions
            .iter()
            .any(|d| matches!(d.unit, Unit::Send(_)) && d.outcome == Outcome::Theirs),
        "{:#?}",
        p.decisions
    );
    let line = unmatched("Track 'Bass': send level automation");
    if guessed() {
        assert_eq!(
            item(&p.report, ItemKind::Conflict, NOT_APPLIED).details,
            vec![line.clone()]
        );
    }
    let (h, _) = apply_on(&o, &p);
    let bass_sends: Vec<StripId> = h
        .doc()
        .mixer()
        .strip(i.bass_strip)
        .unwrap()
        .sends
        .iter()
        .map(|s| s.target)
        .collect();
    assert_eq!(bass_sends, vec![delay]);
    assert_eq!(
        send_points(h.doc(), seq, i.bass_strip, delay),
        vec![(BAR, 0.75), (3 * BAR, 0.125)],
        "Delay's curve stays on Delay's send"
    );
    let shapes: Vec<SegmentShape> = h
        .doc()
        .sequences()
        .values()
        .flat_map(|s| s.lanes.iter())
        .flat_map(|l| l.takes.iter())
        .flat_map(|tk| tk.events.values())
        .filter_map(|e| match e.body {
            EventBody::Automation {
                target: AutomationTarget::SendLevel(s, _),
                value,
                shape,
            } if s == i.bass_strip && value == 0.75 => Some(shape),
            _ => None,
        })
        .collect();
    assert_eq!(
        shapes,
        vec![SegmentShape::EaseIn { bend: 500 }],
        "a moved point keeps its shape"
    );
    let on_bass: usize = h
        .doc()
        .sequences()
        .values()
        .flat_map(|s| s.lanes.iter())
        .flat_map(|l| l.takes.iter())
        .flat_map(|tk| tk.events.values())
        .filter(|e| {
            matches!(
                e.body,
                EventBody::Automation {
                    target: AutomationTarget::SendLevel(s, _),
                    ..
                } if s == i.bass_strip
            )
        })
        .count();
    assert_eq!(on_bass, 2, "only Delay's two points drive a send of Bass");
    assert_eq!(h.undo_depth(), 1);
    assert!(rules::validate(h.doc()).is_empty());
    // Merging again changes nothing.
    let json = to_json(h.doc()).unwrap();
    let again = plan(
        t.snapshot.clone(),
        theirs_doc(&t, &theirs_doc_),
        h.doc(),
        chosen(),
        &never(),
    )
    .expect("plans");
    let (h, _) = apply_history(h, &again, DATE);
    assert_eq!(h.undo_depth(), 1, "{:#?}", again.decisions);
    assert_eq!(to_json(h.doc()).unwrap(), json);
}

/// Keys' audio part's strip (its audio path) in `doc`.
fn keys_audio_strip(doc: &Document, seq: SeqId) -> StripId {
    let path = lane(doc, seq, "Keys").audio_out.expect("an audio path");
    doc.mixer().find_kind(StripKind::AudioPath(path)).unwrap()
}

/// The fader points of `strip` in `doc`, by tick.
fn fader_points(doc: &Document, seq: SeqId, strip: StripId) -> Vec<(i64, f64)> {
    let mut out: Vec<(i64, f64)> = doc
        .sequence(seq)
        .unwrap()
        .lanes
        .iter()
        .filter_map(|l| l.active())
        .flat_map(|tk| tk.events.values())
        .filter_map(|e| match e.body {
            EventBody::Automation {
                target: AutomationTarget::StripFader(s),
                value,
                ..
            } if s == strip => Some((e.tick.0, value)),
            _ => None,
        })
        .collect();
    out.sort_by(|a, b| a.partial_cmp(b).unwrap());
    out
}

/// The fixture with a fader curve on Keys' audio part's strip, on Keys
/// (a split track: notes and crossfaded regions).
fn with_keys_audio_curve() -> (Document, SeqId, StripId) {
    let (doc, seq) = fixture();
    let mut h = History::new(doc);
    let keys = lane(h.doc(), seq, "Keys").id;
    let strip = keys_audio_strip(h.doc(), seq);
    let point = |tick: i64, value: f64| {
        EventSpec::new(
            Tick(tick),
            EventBody::automation(AutomationTarget::StripFader(strip), value),
        )
    };
    run(
        &mut h,
        Command::Event(EventCmd::Insert {
            seq,
            lane: keys,
            events: vec![point(0, 0.9), point(BAR, 0.9)],
        }),
    );
    (h.doc().clone(), seq, strip)
}

/// Task 7 case B re-review, N1 (the reviewer's probe): a split track's
/// curve that drives its audio part's strip is projected on the audio
/// part, once.
#[test]
fn a_split_tracks_audio_strip_curve_is_on_its_audio_part() {
    let (doc, seq, _) = with_keys_audio_curve();
    let p = projection(&doc, seq).unwrap();
    let audio = p
        .tracks
        .iter()
        .find(|t| t.name == "Keys audio")
        .expect("Keys' audio part");
    let notes = p.tracks.iter().find(|t| t.name == "Keys").unwrap();
    let c = audio.strip.unwrap();
    let key = format!("fader {c}");
    let on = |t: &PTrack| t.automation.iter().filter(|(n, _)| *n == key).count();
    assert_eq!(on(audio), 1, "{:?}", audio.automation);
    assert_eq!(on(notes), 0, "{:?}", notes.automation);
    let curve = &audio.automation.iter().find(|(n, _)| *n == key).unwrap().1;
    assert_eq!(curve.len(), 2);
}

/// Task 7 case B re-review, N1: theirs edits the curve on Keys' audio
/// strip (Keys is split). It lands as theirs' points exactly, ours' not
/// left beside them, and merging again changes nothing.
#[test]
fn theirs_edit_of_a_split_tracks_audio_strip_curve_replaces_ours() {
    let (doc, seq, _) = with_keys_audio_curve();
    let t = trip(&doc, seq);
    let strip = keys_audio_strip(&t.base_doc, seq);
    let theirs_doc_ = edited(&t, &t.base_doc, |h, i| {
        let events: Vec<(EventId, EventSpec)> = lane(h.doc(), i.seq, "Keys")
            .active()
            .unwrap()
            .events
            .values()
            .filter(|e| {
                matches!(e.body, EventBody::Automation {
                    target: AutomationTarget::StripFader(s), ..
                } if s == strip)
            })
            .map(|e| {
                let mut spec = e.spec();
                let value = if e.tick.0 == 0 { 0.5 } else { 0.25 };
                spec.body = EventBody::automation(AutomationTarget::StripFader(strip), value);
                (e.id, spec)
            })
            .collect();
        assert_eq!(events.len(), 2);
        for (event, spec) in events {
            run(h, Command::Event(EventCmd::Replace { event, spec }));
        }
    });
    let o = t.base_doc.clone();
    assert_eq!(fader_points(&o, seq, strip), vec![(0, 0.9), (BAR, 0.9)]);
    let p = plan_doc(&t, &theirs_doc_, &o);
    let curves: Vec<&Decision> = p
        .decisions
        .iter()
        .filter(|d| matches!(d.unit, Unit::Automation(_)))
        .collect();
    assert_eq!(curves.len(), 1, "{:#?}", p.decisions);
    assert_eq!(curves[0].outcome, Outcome::Theirs, "{:#?}", p.decisions);
    assert_eq!(curves[0].what, "Track 'Keys audio': level automation");
    let (h, report) = apply_on(&o, &p);
    assert!(
        !report.items.iter().any(|i| i.kind == ItemKind::LeftOut),
        "{:#?}",
        report.items
    );
    assert_eq!(
        fader_points(h.doc(), seq, strip),
        vec![(0, 0.5), (BAR, 0.25)],
        "theirs' points exactly, not doubled"
    );
    assert!(rules::validate(h.doc()).is_empty());
    // Merging again changes nothing.
    let (depth, json) = (h.undo_depth(), to_json(h.doc()).unwrap());
    let again = plan(
        t.snapshot.clone(),
        theirs_doc(&t, &theirs_doc_),
        h.doc(),
        chosen(),
        &never(),
    )
    .expect("plans");
    assert!(
        !again
            .decisions
            .iter()
            .any(|d| matches!(d.unit, Unit::Automation(_)) && d.outcome != Outcome::Same),
        "{:#?}",
        again.decisions
    );
    let (h, _) = apply_history(h, &again, DATE);
    assert_eq!(h.undo_depth(), depth);
    assert_eq!(to_json(h.doc()).unwrap(), json);
}

/// Task 7 case B re-review, N2: Bass sends to Reverb (0), Delay (1) and
/// Echo (2), each automated. Theirs removes the Reverb bus; ours changed
/// Bass's Reverb send and its curve, so both are kept until the bus goes.
/// The bus's removal drops the send: its curve goes with it in the same
/// transaction, listed, and Delay's and Echo's curves move down with
/// their sends, so none drives another send. Merging again changes
/// nothing.
#[test]
fn a_removed_buses_send_curves_go_with_it_and_never_drive_another() {
    let (mut doc, seq) = fixture();
    let (delay, echo) = {
        let mut h = History::new(doc.clone());
        let bass = lane(h.doc(), seq, "Bass").id;
        let dest = lane(h.doc(), seq, "Bass").midi_dest.unwrap();
        let strip = h
            .doc()
            .mixer()
            .find_kind(StripKind::Instrument(dest))
            .unwrap();
        let bus = |h: &mut History, name: &str| {
            let r = h
                .execute(
                    &Command::Mixer(MixerCmd::AddBus {
                        name: name.into(),
                        index: None,
                    }),
                    &ViewFilter::default(),
                )
                .unwrap();
            let b = created(&r, |id| match id {
                AnyId::Strip(s) => Some(*s),
                _ => None,
            });
            run(
                h,
                Command::Mixer(MixerCmd::AddSend {
                    strip,
                    send: AuxSend {
                        target: b,
                        level_db: -6.0,
                        pre_fader: false,
                        enabled: true,
                        co_producer: false,
                    },
                }),
            );
            b
        };
        let delay = bus(&mut h, "Delay");
        let echo = bus(&mut h, "Echo");
        let point = |i: u16, tick: i64, value: f64| {
            EventSpec::new(
                Tick(tick),
                EventBody::automation(AutomationTarget::SendLevel(strip, SendIndex(i)), value),
            )
        };
        run(
            &mut h,
            Command::Event(EventCmd::Insert {
                seq,
                lane: bass,
                events: vec![
                    point(0, BAR, 0.5),
                    point(1, BAR, 0.75),
                    point(1, 3 * BAR, 0.125),
                    point(2, 2 * BAR, 0.375),
                ],
            }),
        );
        doc = h.doc().clone();
        (delay, echo)
    };
    let t = trip(&doc, seq);
    let i = ids(&t);
    // Theirs as another DAW returns it: Reverb and its curve gone, the
    // other curves on their sends.
    let theirs_doc_ = edited(&t, &t.base_doc, |h, i| {
        let mut gone = Vec::new();
        let mut moved = Vec::new();
        for e in lane(h.doc(), i.seq, "Bass")
            .active()
            .unwrap()
            .events
            .values()
        {
            if let EventBody::Automation {
                target: AutomationTarget::SendLevel(s, k),
                value,
                ..
            } = e.body
                && s == i.bass_strip
            {
                if k.0 == 0 {
                    gone.push(e.id);
                } else {
                    let mut spec = e.spec();
                    spec.body = EventBody::automation(
                        AutomationTarget::SendLevel(s, SendIndex(k.0 - 1)),
                        value,
                    );
                    moved.push((e.id, spec));
                }
            }
        }
        run(h, Command::Event(EventCmd::Delete { events: gone }));
        for (event, spec) in moved {
            run(h, Command::Event(EventCmd::Replace { event, spec }));
        }
        run(h, Command::Mixer(MixerCmd::RemoveBus { strip: i.reverb }));
    });
    let o = ours(&t, |h, i| {
        run(
            h,
            Command::Mixer(MixerCmd::EditSend {
                strip: i.bass_strip,
                index: 0,
                send: AuxSend {
                    target: i.reverb,
                    level_db: -4.0,
                    pre_fader: false,
                    enabled: true,
                    co_producer: false,
                },
            }),
        );
        run(
            h,
            Command::Event(EventCmd::Insert {
                seq: i.seq,
                lane: i.bass,
                events: vec![EventSpec::new(
                    Tick(2 * BAR),
                    EventBody::automation(
                        AutomationTarget::SendLevel(i.bass_strip, SendIndex(0)),
                        0.25,
                    ),
                )],
            }),
        );
    });
    let p = plan_doc(&t, &theirs_doc_, &o);
    assert!(
        p.decisions
            .iter()
            .any(|d| d.unit == Unit::Bus && d.outcome == Outcome::Removed),
        "{:#?}",
        p.decisions
    );
    let bass_name = o.mixer().strip(i.bass_strip).unwrap().name.clone();
    let line = format!("Strip '{bass_name}': send to 'Reverb'");
    assert_eq!(
        item(&p.report, ItemKind::Changed, text::SEND_CURVES_GONE).details,
        vec![line.clone()],
        "the preview lists it"
    );
    let (h, report) = apply_on(&o, &p);
    assert_eq!(
        item(&report, ItemKind::Changed, text::SEND_CURVES_GONE).details,
        vec![line]
    );
    let sends: Vec<StripId> = h
        .doc()
        .mixer()
        .strip(i.bass_strip)
        .unwrap()
        .sends
        .iter()
        .map(|s| s.target)
        .collect();
    assert_eq!(sends, vec![delay, echo]);
    assert_eq!(
        send_points(h.doc(), seq, i.bass_strip, delay),
        vec![(BAR, 0.75), (3 * BAR, 0.125)]
    );
    assert_eq!(
        send_points(h.doc(), seq, i.bass_strip, echo),
        vec![(2 * BAR, 0.375)]
    );
    let on_bass = h
        .doc()
        .sequences()
        .values()
        .flat_map(|s| s.lanes.iter())
        .flat_map(|l| l.takes.iter())
        .flat_map(|tk| tk.events.values())
        .filter(|e| {
            matches!(e.body, EventBody::Automation {
                target: AutomationTarget::SendLevel(s, _), ..
            } if s == i.bass_strip)
        })
        .count();
    assert_eq!(
        on_bass, 3,
        "only Delay's and Echo's points drive Bass's sends"
    );
    assert!(rules::validate(h.doc()).is_empty());
    // Merging again changes nothing.
    let (depth, json) = (h.undo_depth(), to_json(h.doc()).unwrap());
    let again = plan(
        t.snapshot.clone(),
        theirs_doc(&t, &theirs_doc_),
        h.doc(),
        chosen(),
        &never(),
    )
    .expect("plans");
    let (h, _) = apply_history(h, &again, DATE);
    assert_eq!(h.undo_depth(), depth, "{:#?}", again.decisions);
    assert_eq!(to_json(h.doc()).unwrap(), json);
}

/// Bass's send to Reverb as theirs takes it away: the send, or its bus.
fn send_removed(h: &mut History, i: &Ids, bus: bool) {
    let strip = i.bass_strip;
    run(
        h,
        Command::Mixer(if bus {
            MixerCmd::RemoveBus { strip: i.reverb }
        } else {
            MixerCmd::RemoveSend { strip, index: 0 }
        }),
    );
}

/// The curve decisions of `p` that count as kept.
fn curves_kept(p: &MergePlan) -> usize {
    p.decisions
        .iter()
        .filter(|d| matches!(d.unit, Unit::Automation(_)) && d.outcome == Outcome::Ours)
        .count()
}

/// Automation drawn here on a send the other DAW removed: the send was
/// changed on both sides, so it stays as it is here, points and all, and
/// is listed so. Merging again answers the same.
#[test]
fn points_drawn_here_on_a_send_theirs_removed_keep_it() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let i = ids(&t);
    let there = edited(&t, &t.base_doc, |h, i| send_removed(h, i, false));
    let o = ours(&t, |h, i| send_curve(h, seq, i.bass, i.bass_strip, 0));
    let points = send_points(&o, seq, i.bass_strip, i.reverb);
    assert_eq!(points.len(), 2);
    let p = plan_doc(&t, &there, &o);
    let (h, report) = apply_on(&o, &p);
    assert_eq!(send_points(h.doc(), seq, i.bass_strip, i.reverb), points);
    let line = "Strip 'Bass': send to 'Reverb': here \u{2212}10.0 dB, there none".to_owned();
    for r in [&p.report, &report] {
        assert_eq!(
            item(r, ItemKind::Conflict, CONFLICT_SETTING).details,
            vec![line.clone()]
        );
        assert!(!has(r, text::SEND_CURVES_GONE));
    }
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&o).unwrap());
}

/// Automation drawn here on a send whose bus the other DAW removed goes
/// with the bus: listed in the preview and the report, and not counted as
/// kept.
#[test]
fn points_drawn_here_on_a_send_to_a_bus_theirs_removed_are_listed() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let i = ids(&t);
    let there = edited(&t, &t.base_doc, |h, i| send_removed(h, i, true));
    let o = ours(&t, |h, i| send_curve(h, seq, i.bass, i.bass_strip, 0));
    let p = plan_doc(&t, &there, &o);
    let (mut h, report) = apply_on(&o, &p);
    assert!(!has_bus(h.doc(), "Reverb"));
    let name = &o.mixer().strip(i.bass_strip).unwrap().name;
    let line = format!("Strip '{name}': send to 'Reverb'");
    for r in [&p.report, &report] {
        assert_eq!(
            item(r, ItemKind::Changed, text::SEND_CURVES_GONE).details,
            vec![line.clone()]
        );
    }
    assert_eq!(curves_kept(&p), 0, "{:#?}", p.decisions);
    assert_eq!(p.preview.kept, 0, "{:?}", p.preview);
    h.undo().unwrap();
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&o).unwrap());
}

/// Points on another take of the track, which the file does not hold, go
/// with a send the other DAW removed, or with its bus: listed either way,
/// in the preview and the report.
#[test]
fn points_on_another_take_on_a_send_theirs_removed_are_listed() {
    for bus in [false, true] {
        let (doc, seq) = fixture();
        let t = trip(&doc, seq);
        let i = ids(&t);
        let there = edited(&t, &t.base_doc, |h, i| send_removed(h, i, bus));
        let o = ours(&t, |h, i| {
            let lane = i.bass;
            let was = h.doc().lane(seq, lane).unwrap().active_take;
            let other = Command::Lane(LaneCmd::AddTake {
                seq,
                lane,
                name: "Other".into(),
            });
            let r = h.execute(&other, &ViewFilter::default()).unwrap();
            let take = created(&r, |id| match id {
                AnyId::Take(t) => Some(*t),
                _ => None,
            });
            let active = |take| Command::Lane(LaneCmd::SetActiveTake { seq, lane, take });
            run(h, active(take));
            send_curve(h, seq, lane, i.bass_strip, 0);
            run(h, active(was));
        });
        let p = plan_doc(&t, &there, &o);
        let (h, report) = apply_on(&o, &p);
        assert!(
            h.doc()
                .mixer()
                .strip(i.bass_strip)
                .unwrap()
                .sends
                .is_empty()
        );
        let name = &o.mixer().strip(i.bass_strip).unwrap().name;
        for r in [&p.report, &report] {
            assert_eq!(
                item(r, ItemKind::Changed, text::SEND_CURVES_GONE).details,
                vec![format!("Strip '{name}': send to 'Reverb'")],
                "{bus}"
            );
        }
    }
}

/// Task 7 case B re-review (Minor): Bass sends to Reverb twice, both
/// automated. Theirs edits the second send's curve; it lands on the second
/// send alone (the key names the target and which send to it), and
/// merging again changes nothing.
#[test]
fn a_curve_on_a_second_send_to_one_bus_keeps_its_send() {
    let (mut doc, seq) = fixture();
    let point = |strip: StripId, i: u16, tick: i64, value: f64| {
        EventSpec::new(
            Tick(tick),
            EventBody::automation(AutomationTarget::SendLevel(strip, SendIndex(i)), value),
        )
    };
    {
        let mut h = History::new(doc.clone());
        let bass = lane(h.doc(), seq, "Bass").id;
        let dest = lane(h.doc(), seq, "Bass").midi_dest.unwrap();
        let strip = h
            .doc()
            .mixer()
            .find_kind(StripKind::Instrument(dest))
            .unwrap();
        let reverb = h.doc().mixer().strip(strip).unwrap().sends[0].target;
        run(
            &mut h,
            Command::Mixer(MixerCmd::AddSend {
                strip,
                send: AuxSend {
                    target: reverb,
                    level_db: -3.0,
                    pre_fader: true,
                    enabled: true,
                    co_producer: false,
                },
            }),
        );
        run(
            &mut h,
            Command::Event(EventCmd::Insert {
                seq,
                lane: bass,
                events: vec![point(strip, 0, BAR, 0.5), point(strip, 1, BAR, 0.75)],
            }),
        );
        doc = h.doc().clone();
    }
    let t = trip(&doc, seq);
    let theirs_doc_ = edited(&t, &t.base_doc, |h, i| {
        let e = lane(h.doc(), i.seq, "Bass")
            .active()
            .unwrap()
            .events
            .values()
            .find(|e| {
                matches!(
                    e.body,
                    EventBody::Automation {
                        target: AutomationTarget::SendLevel(_, SendIndex(1)),
                        ..
                    }
                )
            })
            .unwrap()
            .id;
        run(
            h,
            Command::Event(EventCmd::Replace {
                event: e,
                spec: point(i.bass_strip, 1, BAR, 0.125),
            }),
        );
    });
    let o = t.base_doc.clone();
    let i = ids(&t);
    let p = plan_doc(&t, &theirs_doc_, &o);
    let curves: Vec<&Decision> = p
        .decisions
        .iter()
        .filter(|d| matches!(d.unit, Unit::Automation(_)))
        .collect();
    assert_eq!(curves.len(), 1, "{:#?}", p.decisions);
    let (h, _) = apply_on(&o, &p);
    let at = |k: u16| -> Vec<(i64, f64)> {
        h.doc()
            .sequence(seq)
            .unwrap()
            .lanes
            .iter()
            .filter_map(|l| l.active())
            .flat_map(|tk| tk.events.values())
            .filter_map(|e| match e.body {
                EventBody::Automation {
                    target: AutomationTarget::SendLevel(s, SendIndex(x)),
                    value,
                    ..
                } if s == i.bass_strip && x == k => Some((e.tick.0, value)),
                _ => None,
            })
            .collect()
    };
    assert_eq!(at(0), vec![(BAR, 0.5)], "the first send's curve stays");
    let second = if guessed() { 0.75 } else { 0.125 };
    assert_eq!(at(1), vec![(BAR, second)]);
    if guessed() {
        assert_eq!(curves[0].outcome, Outcome::Conflict);
    } else {
        assert_eq!(curves[0].outcome, Outcome::Theirs);
    }
    let (depth, json) = (h.undo_depth(), to_json(h.doc()).unwrap());
    let again = plan(
        t.snapshot.clone(),
        theirs_doc(&t, &theirs_doc_),
        h.doc(),
        chosen(),
        &never(),
    )
    .expect("plans");
    let (h, _) = apply_history(h, &again, DATE);
    assert_eq!(h.undo_depth(), depth, "{:#?}", again.decisions);
    assert_eq!(to_json(h.doc()).unwrap(), json);
}

/// Task 7 fix round 2 (layout 2, from the 4096 run's seed): theirs sets
/// 450 BPM, so Keys' regions (in beats in the file) come back shorter.
/// Placed under ours' 120 BPM before the tempo map is theirs, the pair
/// overlaps less than its fade in, which the model shortens; once the
/// tempo is theirs the fade in is set again as theirs has it.
#[test]
fn a_crossfade_shortened_before_theirs_tempo_lands_is_set_again() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let path = return_file(&t, strip(), |p, _| {
        p.tempo.as_mut().expect("a tempo").value = Some(450.0);
    });
    let p = plan_of(&t, &path, &t.base_doc);
    let theirs: Vec<(i64, bool, u64)> = p
        .theirs
        .projection
        .tracks
        .iter()
        .find(|x| x.audio)
        .expect("Keys' audio")
        .regions
        .iter()
        .map(|r| (r.tick, r.crossfade, r.fade_in))
        .collect();
    assert!(theirs[1].1 && theirs[1].2 > 0, "{theirs:?}");
    let (h, report) = apply_on(&t.base_doc, &p);
    let merged: Vec<(bool, u64)> = keys_fades(h.doc(), seq)
        .iter()
        .map(|f| (f.1, f.2))
        .collect();
    let want: Vec<(bool, u64)> = theirs.iter().map(|f| (f.1, f.2)).collect();
    assert_eq!(merged, want, "{:#?}", report.items);
    assert!(rules::validate(h.doc()).is_empty());
    let json = to_json(h.doc()).unwrap();
    let again = plan_of(&t, &path, h.doc());
    let (h2, _) = apply_on(h.doc(), &again);
    assert_eq!(h2.undo_depth(), 0, "{:#?}", again.decisions);
    assert_eq!(to_json(h2.doc()).unwrap(), json);
}

/// Task 7: as above, with ours' first Keys region trimmed, so the regions
/// conflict: theirs' pair goes on the take "Returned 2026-11-13", which
/// keeps its crossfade, so the same file merged again finds the take.
#[test]
fn a_faster_tempo_keeps_theirs_crossfades_on_the_take() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let [first, _] = keys_regions(&t.base_doc, seq);
    let ours = trimmed(&t.base_doc, first);
    let path = return_file(&t, strip(), |p, _| {
        p.tempo.as_mut().expect("a tempo").value = Some(600.0);
    });
    let p = plan_of(&t, &path, &ours);
    let (h, _) = apply_on(&ours, &p);
    let returned = take(lane(h.doc(), seq, "Keys"), "Returned 2026-11-13");
    let flags: Vec<bool> = returned
        .events
        .values()
        .filter_map(|e| match e.body {
            EventBody::AudioRegion { crossfade, .. } => Some(crossfade),
            _ => None,
        })
        .collect();
    assert_eq!(flags, vec![false, true]);
    let json = to_json(h.doc()).unwrap();
    let again = plan_of(&t, &path, h.doc());
    let (h2, _) = apply_on(h.doc(), &again);
    assert_eq!(h2.undo_depth(), 0, "{:#?}", again.decisions);
    assert_eq!(to_json(h2.doc()).unwrap(), json);
}

/// Minor: theirs moves region A on a track with its own length. The
/// regions are a take conflict: ours' track is untouched and theirs' A is
/// on the take "Returned 2026-11-13".
#[test]
fn regions_on_a_track_with_its_own_length_become_a_take() {
    let (doc, seq, [a, _, _]) = regions_fixture();
    let doc = changed(&doc, |h| {
        let keys = lane(h.doc(), seq, "Keys").id;
        run(
            h,
            Command::Lane(LaneCmd::SetLength {
                seq,
                lane: keys,
                length: Some(Tick(8 * BAR)),
                looped: false,
                locked: false,
            }),
        )
    });
    let t = trip(&doc, seq);
    let p = plan_doc_any(&t, &moved(&t, &[a], BAR), &t.base_doc);
    let d = p
        .decisions
        .iter()
        .find(|d| d.unit == Unit::Regions)
        .unwrap_or_else(|| panic!("{:#?}", p.decisions));
    assert_eq!(d.outcome, Outcome::Conflict);
    assert_eq!(p.preview.applied, 0);
    let before = lane(&t.base_doc, seq, "Keys").clone();
    let (h, report) = apply_on(&t.base_doc, &p);
    let after = lane(h.doc(), seq, "Keys");
    assert_eq!(after.active(), before.active());
    let returned = take(after, "Returned 2026-11-13");
    assert!(
        returned
            .events
            .values()
            .any(|e| e.tick.0 == BAR && matches!(e.body, EventBody::AudioRegion { .. })),
        "{returned:#?}"
    );
    assert_eq!(
        item(&report, ItemKind::Conflict, THEIRS_TAKE).details,
        vec!["Keys: take \u{201c}Returned 2026-11-13\u{201d}".to_owned()]
    );
}

/// `plan_doc` for a project other than the fixture.
fn plan_doc_any(t: &Trip, doc: &Document, ours: &Document) -> MergePlan {
    plan(
        t.snapshot.clone(),
        theirs_doc(t, doc),
        ours,
        chosen(),
        &never(),
    )
    .expect("plans")
}

/// Minor: theirs adds a level curve to "Loop", a track with its own
/// length. It is not applied: listed under `NOT_APPLIED` with the reason.
#[test]
fn automation_on_a_track_with_its_own_length_is_listed_with_the_reason() {
    let notes = [(0, 60), (BAR, 60)];
    let (doc, seq) = with_loop_track(&notes, |h, seq, lane| {
        run(
            h,
            Command::Lane(LaneCmd::SetLength {
                seq,
                lane,
                length: Some(Tick(6 * BAR)),
                looped: false,
                locked: false,
            }),
        )
    });
    let t = trip(&doc, seq);
    let theirs_doc_ = changed(&t.base_doc, |h| {
        let l = lane(h.doc(), seq, "Loop");
        let (id, dest) = (l.id, l.midi_dest.unwrap());
        let strip = h
            .doc()
            .mixer()
            .find_kind(StripKind::Instrument(dest))
            .unwrap();
        let point = |tick: i64, value: f64| {
            EventSpec::new(
                Tick(tick),
                EventBody::automation(AutomationTarget::StripFader(strip), value),
            )
        };
        run(
            h,
            Command::Event(EventCmd::Insert {
                seq,
                lane: id,
                events: vec![point(0, 0.5), point(BAR, 0.25)],
            }),
        );
    });
    let p = plan_doc_any(&t, &theirs_doc_, &t.base_doc);
    let d = p
        .decisions
        .iter()
        .find(|d| matches!(d.unit, Unit::Automation(_)))
        .unwrap_or_else(|| panic!("{:#?}", p.decisions));
    assert_eq!(d.outcome, Outcome::Conflict);
    assert_eq!(p.preview.applied, 0, "{:#?}", p.decisions);
    let detail = &item(&p.report, ItemKind::Conflict, NOT_APPLIED).details;
    assert_eq!(
        detail,
        &vec![
            "Track 'Loop': level automation (the track plays its own length): \
             here 0 points, there 2 points"
                .to_owned()
        ]
    );
    let (h, _) = apply_on(&t.base_doc, &p);
    assert_eq!(h.undo_depth(), 0);
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&t.base_doc).unwrap());
}

// ------------------------------------------------- Task 6b: shared sequences (Ruling 8)

/// The sequence named `name`.
#[track_caller]
fn seq_named(doc: &Document, name: &str) -> SeqId {
    doc.sequences()
        .values()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("no sequence {name}"))
        .id
}

/// Sequence `s`'s first lane's active-take notes: (event, tick, key).
fn seq_notes(doc: &Document, s: SeqId) -> Vec<(EventId, i64, u8)> {
    doc.sequence(s).unwrap().lanes[0]
        .active()
        .unwrap()
        .events
        .values()
        .filter_map(|e| match e.body {
            EventBody::Note { pitch, .. } => Some((e.id, e.tick.0, pitch)),
            _ => None,
        })
        .collect()
}

/// [`seq_notes`] without the events.
fn seq_keys(doc: &Document, s: SeqId) -> Vec<(i64, u8)> {
    seq_notes(doc, s)
        .into_iter()
        .map(|(_, t, k)| (t, k))
        .collect()
}

/// The reference uses on track `name` of `seq`: (event, tick, target).
fn uses_on(doc: &Document, seq: SeqId, name: &str) -> Vec<(EventId, i64, SeqId)> {
    lane(doc, seq, name)
        .active()
        .unwrap()
        .events
        .values()
        .filter_map(|e| match e.body {
            EventBody::Reference { seq, .. } => Some((e.id, e.tick.0, seq)),
            _ => None,
        })
        .collect()
}

/// Track `track`'s played notes in `p`: (tick, key), sorted.
fn played_on(p: &Projection, track: usize) -> Vec<(i64, u8)> {
    let mut n: Vec<(i64, u8)> = p.tracks[track]
        .notes_played
        .iter()
        .map(|n| (n.tick, n.pitch))
        .collect();
    n.sort();
    n
}

/// The detail list of the report line `what` (kind `kind`).
#[track_caller]
fn details(r: &Report, kind: ItemKind, what: &str) -> Vec<String> {
    item(r, kind, what).details.clone()
}

/// Riff's second note (Q, key 43) moved `delta` later, in `doc`'s
/// sequence `riff`.
fn move_riff_note(h: &mut History, riff: SeqId, index: usize, delta: i64) {
    let e = seq_notes(h.doc(), riff)[index].0;
    run(
        h,
        Command::Event(EventCmd::Move {
            events: vec![e],
            delta: Tick(delta),
            to_lane: None,
        }),
    );
}

/// `doc` with Bass's second use of "Riff" (bar 4) set to `loops` passes
/// and `transpose`.
fn with_second_use(doc: Document, seq: SeqId, loops: u32, transpose: i8) -> Document {
    changed(&doc, |h| {
        let (u, _, _) = uses_on(h.doc(), seq, "Bass")[1];
        run(
            h,
            Command::Reference(ReferenceCmd::SetParams {
                event: u,
                length: None,
                loop_count: LoopCount::Count(loops),
                transpose,
            }),
        );
    })
}

/// The Ruling 8 lines of `r` (private copies, uses unrolled, edits that
/// play elsewhere), with their counts and details.
fn applied_lines(r: &Report) -> Vec<(ItemKind, String, u64, Vec<String>)> {
    r.items
        .iter()
        .filter(|i| {
            [
                text::PRIVATE_COPIES,
                text::LOOPS_UNROLLED,
                text::USES_AS_NOTES,
                text::SHARED_ELSEWHERE,
            ]
            .contains(&i.what.as_str())
        })
        .map(|i| (i.kind, i.what.clone(), i.count, i.details.clone()))
        .collect()
}

/// Fix round 1 (I1): the preview (the plan's report) lists the same
/// Ruling 8 lines as the merge's report, and at least one.
#[track_caller]
fn preview_lists_them(p: &MergePlan, report: &Report) {
    let planned = applied_lines(&p.report);
    assert!(!planned.is_empty(), "the preview lists the Ruling 8 lines");
    assert_eq!(planned, applied_lines(report));
}

/// The same file merged a second time changes nothing and adds no step.
fn merges_twice_to_nothing(t: &Trip, theirs_doc_: &Document, h: History) {
    let label = h.undo_label().map(str::to_owned);
    let depth = h.undo_depth();
    let json = to_json(h.doc()).unwrap();
    let p = plan(
        t.snapshot.clone(),
        theirs_doc(t, theirs_doc_),
        h.doc(),
        chosen(),
        &never(),
    )
    .expect("plans");
    assert!(
        p.decisions
            .iter()
            .all(|d| matches!(d.outcome, Outcome::Same | Outcome::Ours)),
        "{:#?}",
        p.decisions
    );
    let (h, _) = apply_history(h, &p, DATE);
    assert_eq!(h.undo_label().map(str::to_owned), label);
    assert_eq!(h.undo_depth(), depth);
    assert_eq!(to_json(h.doc()).unwrap(), json);
}

/// Ruling 8: theirs moves Riff's second note in both of its uses (bar 2
/// once, bar 4 twice). The edit goes into Riff, once: the note keeps its
/// event, no sequence is made and both uses stay uses of Riff. Riff also
/// plays from a keyboard slot, so `SHARED_ELSEWHERE` names it.
#[test]
fn shared_sequence_edited_the_same_way_edits_the_sequence() {
    let (doc, seq) = fixture();
    let doc = changed(&doc, |h| {
        let riff = seq_named(h.doc(), "Riff");
        run(
            h,
            Command::Sequence(SequenceCmd::SetKeyboardSlot {
                seq: riff,
                slot: Some(KeySlot {
                    key: "a".into(),
                    modifiers: 0,
                }),
            }),
        );
    });
    let t = trip(&doc, seq);
    let riff = seq_named(&t.base_doc, "Riff");
    let theirs_doc_ = changed(&t.base_doc, |h| move_riff_note(h, riff, 1, Q / 2));
    let th = theirs_doc(&t, &theirs_doc_);
    let want = played_on(&th.projection, 0);
    let p = plan(t.snapshot.clone(), th, &t.base_doc, chosen(), &never()).expect("plans");
    let (h, report) = apply_on(&t.base_doc, &p);
    preview_lists_them(&p, &report);
    assert_eq!(h.undo_depth(), 1, "one undo step");
    assert_eq!(h.undo_label(), Some(LABEL));

    assert_eq!(h.doc().sequences().len(), t.base_doc.sequences().len());
    let before = seq_notes(&t.base_doc, riff);
    let after = seq_notes(h.doc(), riff);
    assert_eq!(
        after.iter().map(|n| n.0).collect::<Vec<_>>(),
        before.iter().map(|n| n.0).collect::<Vec<_>>(),
        "one edit: the note keeps its event"
    );
    assert_eq!(seq_keys(h.doc(), riff), vec![(0, 40), (Q + Q / 2, 43)]);
    let uses = uses_on(h.doc(), seq, "Bass");
    assert_eq!(uses, uses_on(&t.base_doc, seq, "Bass"), "both uses stay");
    assert!(uses.iter().all(|u| u.2 == riff));
    assert_eq!(played_on(&projection(h.doc(), seq).unwrap(), 0), want);
    assert_eq!(
        details(&report, ItemKind::Note, text::SHARED_ELSEWHERE),
        vec!["Sequence 'Riff'".to_owned()]
    );
    assert!(!has(&report, text::PRIVATE_COPIES));
    assert!(!has(&report, text::LOOPS_UNROLLED));
    merges_twice_to_nothing(&t, &theirs_doc_, h);
}

/// Ruling 8: theirs edits only Riff's second use (bar 4, two passes), as
/// a private copy of its own. That use now plays a new sequence made by
/// `MakePrivateCopy` ("Riff (copy)") holding the edit; the first use and
/// Riff itself are unchanged, and `PRIVATE_COPIES` names Riff.
#[test]
fn shared_uses_edited_differently_become_private_copies() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let riff = seq_named(&t.base_doc, "Riff");
    let theirs_doc_ = changed(&t.base_doc, |h| {
        let (u, _, _) = uses_on(h.doc(), seq, "Bass")[1];
        run(
            h,
            Command::Reference(ReferenceCmd::MakePrivateCopy { event: u }),
        );
        let copy = seq_named(h.doc(), "Riff (copy)");
        move_riff_note(h, copy, 1, Q / 2);
    });
    let th = theirs_doc(&t, &theirs_doc_);
    let want = played_on(&th.projection, 0);
    let p = plan(t.snapshot.clone(), th, &t.base_doc, chosen(), &never()).expect("plans");
    let (h, report) = apply_on(&t.base_doc, &p);
    preview_lists_them(&p, &report);

    let before = uses_on(&t.base_doc, seq, "Bass");
    let after = uses_on(h.doc(), seq, "Bass");
    assert_eq!(after.len(), 2);
    assert_eq!(after[0], before[0], "the first use is unchanged");
    assert_eq!((after[1].0, after[1].1), (before[1].0, before[1].1));
    let copy = after[1].2;
    assert_ne!(copy, riff, "the second use plays a private copy");
    assert_eq!(h.doc().sequence(copy).unwrap().name, "Riff (copy)");
    assert_eq!(seq_keys(h.doc(), copy), vec![(0, 40), (Q + Q / 2, 43)]);
    assert_eq!(
        seq_notes(h.doc(), riff),
        seq_notes(&t.base_doc, riff),
        "Riff is unchanged"
    );
    assert_eq!(played_on(&projection(h.doc(), seq).unwrap(), 0), want);
    assert_eq!(
        details(&report, ItemKind::Changed, text::PRIVATE_COPIES),
        vec!["Sequence 'Riff'".to_owned()]
    );
    assert!(!has(&report, text::SHARED_ELSEWHERE));
    assert!(!has(&report, text::LOOPS_UNROLLED));
    merges_twice_to_nothing(&t, &theirs_doc_, h);
}

/// Ruling 8: Riff's second use loops 4 times (bars 4–7) and theirs moves
/// its second note in pass 3 only. The use cannot stay a use: it is
/// replaced by theirs' notes on the track, `LOOPS_UNROLLED` names it, and
/// Bass plays exactly as theirs' projection. Riff is unchanged.
#[test]
fn looped_use_edited_on_one_pass_becomes_notes() {
    let (doc, seq) = fixture();
    let doc = with_second_use(doc, seq, 4, 0);
    let t = trip(&doc, seq);
    let riff = seq_named(&t.base_doc, "Riff");
    let (u, at, _) = uses_on(&t.base_doc, seq, "Bass")[1];
    let theirs_doc_ = changed(&t.base_doc, |h| {
        run(h, Command::Reference(ReferenceCmd::Flatten { event: u }));
        let pass3 = lane(h.doc(), seq, "Bass")
            .active()
            .unwrap()
            .events
            .values()
            .find(|e| e.tick.0 == at + 2 * BAR + Q)
            .expect("pass 3's second note")
            .id;
        run(
            h,
            Command::Event(EventCmd::Move {
                events: vec![pass3],
                delta: Tick(Q / 2),
                to_lane: None,
            }),
        );
    });
    let th = theirs_doc(&t, &theirs_doc_);
    let want = played_on(&th.projection, 0);
    assert!(want.contains(&(at + 2 * BAR + Q + Q / 2, 43)));
    let p = plan(t.snapshot.clone(), th, &t.base_doc, chosen(), &never()).expect("plans");
    let (h, report) = apply_on(&t.base_doc, &p);
    preview_lists_them(&p, &report);
    assert!(!has(&report, text::USES_AS_NOTES));

    let after = uses_on(h.doc(), seq, "Bass");
    assert_eq!(
        after,
        uses_on(&t.base_doc, seq, "Bass")[..1],
        "the use is gone"
    );
    assert_eq!(played_on(&projection(h.doc(), seq).unwrap(), 0), want);
    assert_eq!(
        details(&report, ItemKind::Changed, text::LOOPS_UNROLLED),
        vec!["Track 'Bass': use of 'Riff'".to_owned()]
    );
    assert_eq!(seq_notes(h.doc(), riff), seq_notes(&t.base_doc, riff));
    assert_eq!(h.doc().sequences().len(), t.base_doc.sequences().len());
    assert!(!has(&report, text::PRIVATE_COPIES));
    merges_twice_to_nothing(&t, &theirs_doc_, h);
}

/// Ruling 8: Riff's only use is transposed +2 (bar 4, twice); theirs moves
/// its first note (played at key 42). The edit goes into Riff at its own,
/// untransposed key 40.
#[test]
fn a_transposed_use_takes_its_edit_untransposed() {
    let (doc, seq) = fixture();
    let doc = changed(&with_second_use(doc, seq, 2, 2), |h| {
        let (first, _, _) = uses_on(h.doc(), seq, "Bass")[0];
        run(
            h,
            Command::Event(EventCmd::Delete {
                events: vec![first],
            }),
        );
    });
    let t = trip(&doc, seq);
    let riff = seq_named(&t.base_doc, "Riff");
    assert!(played_on(&t.snapshot.projection, 0).contains(&(3 * BAR, 42)));
    let theirs_doc_ = changed(&t.base_doc, |h| move_riff_note(h, riff, 0, Q / 2));
    let th = theirs_doc(&t, &theirs_doc_);
    let want = played_on(&th.projection, 0);
    let p = plan(t.snapshot.clone(), th, &t.base_doc, chosen(), &never()).expect("plans");
    let (h, report) = apply_on(&t.base_doc, &p);

    assert_eq!(seq_keys(h.doc(), riff), vec![(Q / 2, 40), (Q, 43)]);
    assert_eq!(
        seq_notes(h.doc(), riff)[0].0,
        seq_notes(&t.base_doc, riff)[0].0,
        "the note keeps its event"
    );
    assert_eq!(
        uses_on(h.doc(), seq, "Bass"),
        uses_on(&t.base_doc, seq, "Bass")
    );
    assert_eq!(played_on(&projection(h.doc(), seq).unwrap(), 0), want);
    assert!(!has(&report, text::SHARED_ELSEWHERE));
    assert!(!has(&report, text::PRIVATE_COPIES));
    assert!(!has(&report, text::LOOPS_UNROLLED));
    assert!(!has(&report, text::USES_AS_NOTES));
    merges_twice_to_nothing(&t, &theirs_doc_, h);
}

/// Ruling 3: with a format-1 snapshot, uses are not refined: the edit of
/// `shared_uses_edited_differently_become_private_copies` makes no
/// private copy. The edited use becomes notes (Task 6's behaviour) and
/// `OLD_EXPORT` is listed.
#[test]
fn format_one_snapshots_merge_uses_as_notes() {
    let (doc, seq) = fixture();
    let mut t = trip(&doc, seq);
    t.snapshot.format = 1;
    t.snapshot.identity = None;
    let riff = seq_named(&t.base_doc, "Riff");
    let theirs_doc_ = changed(&t.base_doc, |h| {
        let (u, _, _) = uses_on(h.doc(), seq, "Bass")[1];
        run(
            h,
            Command::Reference(ReferenceCmd::MakePrivateCopy { event: u }),
        );
        let copy = seq_named(h.doc(), "Riff (copy)");
        move_riff_note(h, copy, 1, Q / 2);
    });
    let th = theirs_doc(&t, &theirs_doc_);
    let want = played_on(&th.projection, 0);
    let p = plan(t.snapshot.clone(), th, &t.base_doc, chosen(), &never()).expect("plans");
    assert!(has(&p.report, text::OLD_EXPORT));
    let (h, report) = apply_on(&t.base_doc, &p);

    assert!(has(&report, text::OLD_EXPORT));
    assert_eq!(h.doc().sequences().len(), t.base_doc.sequences().len());
    assert!(!has(&report, text::PRIVATE_COPIES));
    let before = uses_on(&t.base_doc, seq, "Bass");
    assert_eq!(uses_on(h.doc(), seq, "Bass"), before[..1]);
    assert_eq!(seq_notes(h.doc(), riff), seq_notes(&t.base_doc, riff));
    assert_eq!(played_on(&projection(h.doc(), seq).unwrap(), 0), want);
    // A use that plays twice, edited the same on both passes: not a loop
    // edited on some passes (fix round 1, I4).
    assert_eq!(
        details(&report, ItemKind::Changed, text::USES_AS_NOTES),
        vec!["Track 'Bass': use of 'Riff'".to_owned()]
    );
    assert!(!has(&report, text::LOOPS_UNROLLED));
    preview_lists_them(&p, &report);
    merges_twice_to_nothing(&t, &theirs_doc_, h);
}

/// Task 7 carry-over (Task 6b re-review): with more uses than a line
/// keeps details for, the preview counts them all, as the merge's report
/// does. A format-1 snapshot turns each of the 52 uses theirs edited into
/// notes.
#[test]
fn preview_counts_past_the_details_kept() {
    use core_io::limits::MAX_DETAILS;
    let uses = MAX_DETAILS + 2;
    let mut b = Builder::new();
    let (dest, _) = b
        .plugin_dest("Bass Synth", common::merge::clap("org.example.Bass"))
        .unwrap();
    let (seq, bass) = b.sequence("Song", "Bass", Some(dest)).unwrap();
    let (riff, rl) = b.sequence("Riff", "Riff", Some(dest)).unwrap();
    b.notes(riff, rl, &[(0, 40, 0x8000, Q), (Q, 43, 0x9000, Q)])
        .unwrap();
    b.run(Command::Sequence(SequenceCmd::SetLength {
        seq: riff,
        length: SeqLength::Locked(Tick(BAR)),
    }))
    .unwrap();
    for k in 0..uses {
        b.reference(seq, bass, i64::try_from(k).unwrap() * BAR, riff, 1, 0)
            .unwrap();
    }
    let doc = b.finish();
    let mut t = trip(&doc, seq);
    t.snapshot.format = 1;
    t.snapshot.identity = None;
    let theirs_doc_ = changed(&t.base_doc, |h| move_riff_note(h, riff, 1, Q / 2));
    let th = theirs_doc(&t, &theirs_doc_);
    let p = plan(t.snapshot.clone(), th, &t.base_doc, chosen(), &never()).expect("plans");
    let (_, report) = apply_on(&t.base_doc, &p);
    let real = item(&report, ItemKind::Changed, text::USES_AS_NOTES);
    assert_eq!(real.count, u64::try_from(uses).unwrap());
    assert_eq!(real.details.len(), MAX_DETAILS);
    preview_lists_them(&p, &report);
}

/// Task 7: theirs renames "Bass" to "Low" and moves marker "Chorus" by a
/// beat. With its tags or trusted IDs the track is renamed and the marker
/// moved. Without either, a renamed track still pairs by order (the only
/// note track left of its kind) and is renamed, but the marker, matched by
/// name and tick, is new plus deleted (Ruling 4), which lands it at the
/// same place.
#[test]
fn a_renamed_track_and_a_moved_marker() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let path = return_file(&t, strip(), |p, _| {
        tracks(p)
            .find(|x| x.named.name.as_deref() == Some("Bass"))
            .expect("Bass")
            .named
            .name = Some("Low".into());
        p.arrangement
            .as_mut()
            .expect("an arrangement")
            .markers
            .iter_mut()
            .find(|m| m.named.name.as_deref() == Some("Chorus"))
            .expect("Chorus")
            .time += 1.0;
    });
    let p = plan_of(&t, &path, &t.base_doc);
    let markers: Vec<Outcome> = p
        .decisions
        .iter()
        .filter(|d| d.unit == Unit::Marker)
        .map(|d| d.outcome)
        .collect();
    if tagged() {
        assert_eq!(markers, vec![Outcome::Theirs], "{:#?}", p.decisions);
    } else {
        assert_eq!(
            markers,
            vec![Outcome::Removed, Outcome::Added],
            "{:#?}",
            p.decisions
        );
    }
    let (h, _) = apply_on(&t.base_doc, &p);
    assert!(has_lane(h.doc(), seq, "Low"), "renamed");
    assert!(!has_lane(h.doc(), seq, "Bass"));
    assert_eq!(
        markers_of(h.doc(), seq),
        vec![(0, "Verse".to_owned()), (2 * BAR + Q, "Chorus".to_owned())]
    );
    assert!(rules::validate(h.doc()).is_empty());
    // Task 7 fix round (review I3): the same file merged again adds no
    // marker. Without tags, ours' moved Chorus is an echo of theirs' new
    // one (matching.rs), not base's Chorus moved here.
    let depth = h.undo_depth();
    let json = to_json(h.doc()).unwrap();
    let again = plan_of(&t, &path, h.doc());
    assert!(
        again
            .decisions
            .iter()
            .all(|d| matches!(d.outcome, Outcome::Same | Outcome::Ours)),
        "{:#?}",
        again.decisions
    );
    let (h, _) = apply_history(h, &again, DATE);
    assert_eq!(h.undo_depth(), depth, "no step");
    assert_eq!(to_json(h.doc()).unwrap(), json, "no marker added");
}

/// Task 7 carry-over (Task 6b re-review): the apply (and so the preview's
/// dry run of it) stops at its next track once cancelled; aborting then
/// restores the project.
#[test]
fn a_cancelled_apply_stops_and_aborts_cleanly() {
    use core_io::dawproject::merge::apply::{CANCELLED, apply_merge_until};
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let path = return_file(&t, strip(), |p, _| owners_check(p));
    let p = plan_of(&t, &path, &t.base_doc);
    let before = to_json(&t.base_doc).unwrap();
    let mut h = History::new(t.base_doc.clone());
    h.begin(LABEL).unwrap();
    let e = apply_merge_until(
        &mut h,
        &p,
        DATE,
        &mut Report::default(),
        &AtomicBool::new(true),
    )
    .expect_err("cancelled");
    assert!(e.to_string().contains(CANCELLED), "{e}");
    h.abort().unwrap();
    assert_eq!(to_json(h.doc()).unwrap(), before);

    // A plan cancelled from the start answers so.
    let r = plan(
        t.snapshot.clone(),
        theirs_of(&t, &path),
        &t.base_doc,
        chosen(),
        &AtomicBool::new(true),
    );
    assert!(matches!(r, Err(core_io::IoError::Cancelled)));
}

/// Stops at its `at`-th check (counting from 1); never when `at` is 0.
struct StopAt {
    at: usize,
    seen: std::cell::Cell<usize>,
}

impl core_io::dawproject::merge::apply::Stop for StopAt {
    fn stopped(&self) -> bool {
        let n = self.seen.get().saturating_add(1);
        self.seen.set(n);
        self.at != 0 && n >= self.at
    }
}

/// Task 7 fix round (review Minor, cancel): a cancel at any of the apply's
/// checks, from the first to the last (after the edits of every step but
/// the deletions), stops it; aborting then leaves the project unchanged.
#[test]
fn a_merge_cancelled_partway_aborts_to_ours() {
    use core_io::dawproject::merge::apply::{CANCELLED, apply_merge_until};
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    // Every step has work: a bus and a track added (steps 1 and 2), a
    // note moved (3), a level (4), and Keys deleted (6).
    let theirs_doc_ = edited(&t, &t.base_doc, |h, i| {
        let r = h
            .execute(
                &Command::Lane(LaneCmd::Add {
                    seq: i.seq,
                    name: "Lead".into(),
                    index: None,
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let lead = created(&r, |id| match id {
            AnyId::Lane(l) => Some(*l),
            _ => None,
        });
        add_note(h, i.seq, lead, 0, 72);
        run(
            h,
            Command::Mixer(MixerCmd::AddBus {
                name: "Hall".into(),
                index: None,
            }),
        );
        set_gain(h, i.bass_strip, -3.0);
        set_pitch(h, i.keys_note, 63);
        run(
            h,
            Command::Lane(LaneCmd::Remove {
                seq: i.seq,
                lane: i.keys,
            }),
        );
    });
    let th = theirs_doc(&t, &theirs_doc_);
    let p = plan(t.snapshot.clone(), th, &t.base_doc, chosen(), &never()).expect("plans");
    assert!(p.decisions.len() >= 4, "{:#?}", p.decisions);
    let before = to_json(&t.base_doc).unwrap();
    // The checks an uncancelled run makes.
    let count = StopAt {
        at: 0,
        seen: std::cell::Cell::new(0),
    };
    let mut h = History::new(t.base_doc.clone());
    h.begin(LABEL).unwrap();
    apply_merge_until(&mut h, &p, DATE, &mut Report::default(), &count).expect("applies");
    h.abort().unwrap();
    let checks = count.seen.get();
    // At least one check per decision in each of steps 3, 4 and 6.
    assert!(
        checks >= 3 * p.decisions.len(),
        "{checks} checks for {} decisions",
        p.decisions.len()
    );
    let mut changed = 0;
    for at in 1..=checks {
        let stop = StopAt {
            at,
            seen: std::cell::Cell::new(0),
        };
        let mut h = History::new(t.base_doc.clone());
        h.begin(LABEL).unwrap();
        let e = apply_merge_until(&mut h, &p, DATE, &mut Report::default(), &stop)
            .expect_err("cancelled");
        assert!(e.to_string().contains(CANCELLED), "check {at}: {e}");
        if to_json(h.doc()).unwrap() != before {
            changed += 1;
        }
        h.abort().unwrap();
        assert_eq!(to_json(h.doc()).unwrap(), before, "check {at}");
        assert_eq!(h.undo_depth(), 0, "check {at}");
    }
    // Most cancels stop a merge that had already changed something.
    assert!(changed > checks / 2, "{changed} of {checks}");
}

/// Task 6 carry-over: theirs moves region C inside "Clip" (its only use,
/// at bar 5). The region is edited in Clip, in place: it keeps its event
/// and ours' media, and the use stays a use (nothing unrolled).
#[test]
fn a_changed_region_inside_a_use_edits_its_sequence() {
    let (doc, seq, [_, _, u]) = regions_fixture();
    let t = trip(&doc, seq);
    let clip = seq_named(&t.base_doc, "Clip");
    let c = t.base_doc.sequence(clip).unwrap().lanes[0]
        .active()
        .unwrap()
        .events
        .values()
        .next()
        .unwrap()
        .id;
    if !tagged() {
        // Only the tags pair resampled, renamed audio: the use's region is
        // new plus deleted, so the use becomes theirs' region.
        return same_resampled_file_twice(&t, &moved(&t, &[c], Q), "Keys", &[]);
    }
    let th = theirs_resampled(&t, &moved(&t, &[c], Q));
    let p = plan(t.snapshot.clone(), th, &t.base_doc, chosen(), &never()).expect("plans");
    let media_before = t.base_doc.media().len();
    let (h, report) = apply_on(&t.base_doc, &p);

    let keys = lane(h.doc(), seq, "Keys").active().unwrap();
    let use_ = keys.events.values().find(|e| e.id == u).expect("the use");
    assert!(matches!(use_.body, EventBody::Reference { seq: s, .. } if s == clip));
    let (tick, media, _) = region_at(h.doc(), c);
    assert_eq!(tick, Q, "C is edited in Clip, in place");
    assert_eq!(media, region_at(&t.base_doc, c).1, "ours' media");
    assert_eq!(h.doc().media().len(), media_before, "no media added");
    assert_eq!(h.doc().sequences().len(), t.base_doc.sequences().len());
    assert!(!has(&report, text::LOOPS_UNROLLED));
    assert!(!has(&report, text::PRIVATE_COPIES));
}

/// Ruling 8 with a nested use: sequence "Verse" uses Riff and is used on
/// Bass at bar 6, beside Riff's own two uses. Theirs edits Riff's second
/// note, so every play of it changes. Riff also plays inside Verse's use,
/// so it is not edited itself: its own uses get private copies, and
/// Verse's use (whose notes are Riff's, nested) becomes notes, under
/// `USES_AS_NOTES` (it plays once). Bass plays
/// exactly as theirs; Riff and Verse are unchanged.
#[test]
fn a_sequence_played_inside_another_use_is_not_edited_itself() {
    let (doc, seq) = fixture();
    let doc = changed(&doc, |h| {
        let riff = seq_named(h.doc(), "Riff");
        let r = h
            .execute(
                &Command::Sequence(SequenceCmd::New {
                    name: "Verse".into(),
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let verse = created(&r, |id| match id {
            AnyId::Seq(s) => Some(*s),
            _ => None,
        });
        let r = h
            .execute(
                &Command::Lane(LaneCmd::Add {
                    seq: verse,
                    name: "Verse".into(),
                    index: None,
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        let vl = created(&r, |id| match id {
            AnyId::Lane(l) => Some(*l),
            _ => None,
        });
        for (s, l, tick, target) in [
            (verse, vl, 0, riff),
            (seq, lane(h.doc(), seq, "Bass").id, 5 * BAR, verse),
        ] {
            run(
                h,
                Command::Reference(ReferenceCmd::Insert {
                    seq: s,
                    lane: l,
                    tick: Tick(tick),
                    target,
                    length: None,
                    loop_count: LoopCount::Count(1),
                    transpose: 0,
                }),
            );
        }
    });
    let t = trip(&doc, seq);
    let riff = seq_named(&t.base_doc, "Riff");
    let verse = seq_named(&t.base_doc, "Verse");
    let theirs_doc_ = changed(&t.base_doc, |h| move_riff_note(h, riff, 1, Q / 2));
    let th = theirs_doc(&t, &theirs_doc_);
    let want = played_on(&th.projection, 0);
    assert!(want.contains(&(5 * BAR + Q + Q / 2, 43)), "{want:?}");
    let p = plan(t.snapshot.clone(), th, &t.base_doc, chosen(), &never()).expect("plans");
    let (h, report) = apply_on(&t.base_doc, &p);

    assert_eq!(played_on(&projection(h.doc(), seq).unwrap(), 0), want);
    assert_eq!(seq_notes(h.doc(), riff), seq_notes(&t.base_doc, riff));
    let copies = h
        .doc()
        .sequences()
        .values()
        .filter(|s| s.name == "Riff (copy)")
        .count();
    assert_eq!(copies, 2, "each of Riff's own uses gets a private copy");
    assert_eq!(
        h.doc().sequence(verse).unwrap(),
        t.base_doc.sequence(verse).unwrap()
    );
    let uses = uses_on(h.doc(), seq, "Bass");
    assert_eq!(uses.len(), 2, "Verse's use became notes: {uses:?}");
    assert!(uses.iter().all(|u| u.2 != riff && u.2 != verse));
    assert_eq!(
        details(&report, ItemKind::Changed, text::PRIVATE_COPIES),
        vec!["Sequence 'Riff'".to_owned()]
    );
    assert_eq!(
        details(&report, ItemKind::Changed, text::USES_AS_NOTES),
        vec!["Track 'Bass': use of 'Verse'".to_owned()]
    );
    assert!(!has(&report, text::LOOPS_UNROLLED));
    // Riff is used by Verse, outside the exported uses, but it is not
    // edited itself, so nothing plays elsewhere.
    assert!(!has(&report, text::SHARED_ELSEWHERE));
    preview_lists_them(&p, &report);
    merges_twice_to_nothing(&t, &theirs_doc_, h);
}

/// Fix round 1 (I2): Bass's inactive take "Take 2" also uses Riff. Theirs
/// edits Riff the same way in both exported uses, so Riff is edited
/// itself, and that take plays the edit too: `SHARED_ELSEWHERE` names it.
#[test]
fn a_use_on_an_inactive_take_counts_as_elsewhere() {
    let (doc, seq) = fixture();
    let doc = changed(&doc, |h| {
        let riff = seq_named(h.doc(), "Riff");
        let bass = lane(h.doc(), seq, "Bass");
        let (id, first) = (bass.id, bass.active_take);
        run(
            h,
            Command::Lane(LaneCmd::AddTake {
                seq,
                lane: id,
                name: "Take 2".into(),
            }),
        );
        run(
            h,
            Command::Reference(ReferenceCmd::Insert {
                seq,
                lane: id,
                tick: Tick(0),
                target: riff,
                length: None,
                loop_count: LoopCount::Count(1),
                transpose: 0,
            }),
        );
        run(
            h,
            Command::Lane(LaneCmd::SetActiveTake {
                seq,
                lane: id,
                take: first,
            }),
        );
    });
    let t = trip(&doc, seq);
    let riff = seq_named(&t.base_doc, "Riff");
    let theirs_doc_ = changed(&t.base_doc, |h| move_riff_note(h, riff, 1, Q / 2));
    let th = theirs_doc(&t, &theirs_doc_);
    let want = played_on(&th.projection, 0);
    let p = plan(t.snapshot.clone(), th, &t.base_doc, chosen(), &never()).expect("plans");
    let (h, report) = apply_on(&t.base_doc, &p);

    assert_eq!(seq_keys(h.doc(), riff), vec![(0, 40), (Q + Q / 2, 43)]);
    assert_eq!(h.doc().sequences().len(), t.base_doc.sequences().len());
    assert_eq!(played_on(&projection(h.doc(), seq).unwrap(), 0), want);
    assert_eq!(
        details(&report, ItemKind::Note, text::SHARED_ELSEWHERE),
        vec!["Sequence 'Riff'".to_owned()]
    );
    preview_lists_them(&p, &report);
}

/// Fix round 1 (I3): Riff's length is derived (two bars: its third note
/// is in bar 2). Theirs deletes that note in both uses, keeping their
/// two-bar passes. Editing Riff would shrink it to one bar and move every
/// pass, so Riff is left as it is: each use gets a private copy, locked to
/// the two bars its use played, and Bass plays exactly as theirs.
///
/// The song is from before MIDI regions ([`loose`]): a region holds a
/// derived length to its end, so deleting notes inside one changes no
/// length (see the next test).
#[test]
fn an_edit_that_would_change_a_sequence_length_makes_private_copies() {
    let (doc, seq) = fixture();
    let doc = loose(&third_riff_note(&doc));
    let t = trip(&doc, seq);
    let riff = seq_named(&t.base_doc, "Riff");
    assert_eq!(
        core_model::query::seq_length(&t.base_doc, riff).unwrap(),
        Tick(2 * BAR)
    );
    let theirs_doc_ = changed(&t.base_doc, |h| {
        let third = seq_notes(h.doc(), riff)[2].0;
        run(
            h,
            Command::Sequence(SequenceCmd::SetLength {
                seq: riff,
                length: SeqLength::Locked(Tick(2 * BAR)),
            }),
        );
        run(
            h,
            Command::Event(EventCmd::Delete {
                events: vec![third],
            }),
        );
    });
    let th = theirs_doc(&t, &theirs_doc_);
    let want = played_on(&th.projection, 0);
    let p = plan(t.snapshot.clone(), th, &t.base_doc, chosen(), &never()).expect("plans");
    let (h, report) = apply_on(&t.base_doc, &p);

    assert_eq!(seq_notes(h.doc(), riff), seq_notes(&t.base_doc, riff));
    assert_eq!(h.doc().sequence(riff).unwrap().length, SeqLength::Derived);
    let uses = uses_on(h.doc(), seq, "Bass");
    assert_eq!(uses.len(), 2);
    for (_, _, s) in &uses {
        assert_ne!(*s, riff);
        let copy = h.doc().sequence(*s).unwrap();
        assert_eq!(copy.name, "Riff (copy)");
        assert_eq!(copy.length, SeqLength::Locked(Tick(2 * BAR)));
        assert_eq!(seq_keys(h.doc(), *s), vec![(0, 40), (Q, 43)]);
    }
    assert_eq!(played_on(&projection(h.doc(), seq).unwrap(), 0), want);
    assert_eq!(
        details(&report, ItemKind::Changed, text::PRIVATE_COPIES),
        vec!["Sequence 'Riff'".to_owned()]
    );
    assert!(!has(&report, text::SHARED_ELSEWHERE));
    preview_lists_them(&p, &report);
    merges_twice_to_nothing(&t, &theirs_doc_, h);
}

/// `doc` with a third note in Riff, in bar 2 (pitch 45), and Riff's length
/// derived: two bars.
fn third_riff_note(doc: &Document) -> Document {
    changed(doc, |h| {
        let riff = seq_named(h.doc(), "Riff");
        let rl = h.doc().sequence(riff).unwrap().lanes[0].id;
        add_note(h, riff, rl, BAR + Q, 45);
        run(
            h,
            Command::Sequence(SequenceCmd::SetLength {
                seq: riff,
                length: SeqLength::Derived,
            }),
        );
    })
}

/// Task 20: the previous test's edit on a song with MIDI regions. Riff's
/// third note is in its own region, which holds Riff's derived length at
/// two bars when the note goes: the edit changes no length, so it goes
/// into Riff itself, and Bass plays exactly as theirs.
#[test]
fn deleting_notes_inside_a_region_changes_no_sequence_length() {
    let (doc, seq) = fixture();
    let doc = third_riff_note(&doc);
    let t = trip(&doc, seq);
    let riff = seq_named(&t.base_doc, "Riff");
    let two_bars = Tick(2 * BAR);
    assert_eq!(
        core_model::query::seq_length(&t.base_doc, riff).unwrap(),
        two_bars
    );
    let theirs_doc_ = changed(&t.base_doc, |h| {
        let third = seq_notes(h.doc(), riff)[2].0;
        run(
            h,
            Command::Event(EventCmd::Delete {
                events: vec![third],
            }),
        );
    });
    let th = theirs_doc(&t, &theirs_doc_);
    let want = played_on(&th.projection, 0);
    let p = plan(t.snapshot.clone(), th, &t.base_doc, chosen(), &never()).expect("plans");
    let (h, report) = apply_on(&t.base_doc, &p);

    assert_eq!(seq_keys(h.doc(), riff), vec![(0, 40), (Q, 43)]);
    assert_eq!(h.doc().sequence(riff).unwrap().length, SeqLength::Derived);
    assert_eq!(
        core_model::query::seq_length(h.doc(), riff).unwrap(),
        two_bars
    );
    assert_eq!(h.doc().sequences().len(), t.base_doc.sequences().len());
    let uses = uses_on(h.doc(), seq, "Bass");
    assert_eq!(uses.len(), 2);
    assert!(uses.iter().all(|(_, _, s)| *s == riff));
    assert_eq!(played_on(&projection(h.doc(), seq).unwrap(), 0), want);
    assert!(!has(&report, text::PRIVATE_COPIES));
    // No Ruling 8 lines here; the preview still matches what was applied.
    assert_eq!(applied_lines(&p.report), applied_lines(&report));
    merges_twice_to_nothing(&t, &theirs_doc_, h);
}

/// Sequence "Song" with one instrument track "Lead": key 60 at 0 in
/// region A `[0, BAR)` and key 62 at `BAR` in region B `[BAR, 2·BAR)`,
/// both drawn by the insert.
fn two_regions() -> (Document, SeqId) {
    let mut b = Builder::new();
    let (dest, _) = b
        .plugin_dest("Lead Synth", clap("org.example.Lead"))
        .unwrap();
    let (seq, lead) = b.sequence("Song", "Lead", Some(dest)).unwrap();
    b.notes(seq, lead, &[(0, 60, 0x8000, Q), (BAR, 62, 0x8000, Q)])
        .unwrap();
    (b.finish(), seq)
}

/// Lane `lead`'s MIDI regions in `doc`: (event, start, length).
fn midi_regions(doc: &Document, seq: SeqId, name: &str) -> Vec<(EventId, i64, i64)> {
    lane(doc, seq, name)
        .active()
        .unwrap()
        .events
        .values()
        .filter_map(|e| match e.body {
            EventBody::MidiRegion { length, .. } => Some((e.id, e.tick.0, length.0)),
            _ => None,
        })
        .collect()
}

/// Track `track`'s played notes in `p` with their played lengths:
/// (tick, key, duration), sorted.
fn played_lengths(p: &Projection, track: usize) -> Vec<(i64, u8, i64)> {
    let mut n: Vec<(i64, u8, i64)> = p.tracks[track]
        .notes_played
        .iter()
        .map(|n| (n.tick, n.pitch, n.duration))
        .collect();
    n.sort();
    n
}

/// The note of key `pitch` on track `name` of `seq`, with its owner.
#[track_caller]
fn note_owner(doc: &Document, seq: SeqId, name: &str, pitch: u8) -> Option<EventId> {
    lane(doc, seq, name)
        .active()
        .unwrap()
        .events
        .values()
        .find(|e| matches!(e.body, EventBody::Note { pitch: p, .. } if p == pitch))
        .unwrap_or_else(|| panic!("no note {pitch}"))
        .region
}

/// Task 20 follow-up (the fuzz case of a region of ours blocking a
/// merged note's region): theirs lengthens clip A over B to two bars and
/// adds a bar-long note at Q in it, and a note in B. Drawn into ours' A,
/// the long note would be cut at the bar line, since A cannot grow over
/// B. It goes in a region with theirs' clip window instead and plays
/// uncut; the note in B joins ours' B (same window). One undo restores
/// ours, and the same file merges twice to nothing.
#[test]
fn a_merged_note_keeps_theirs_clip_and_plays_uncut() {
    let (doc, seq) = two_regions();
    let t = trip(&doc, seq);
    let [(a, _, _), (b, _, _)] = midi_regions(&t.base_doc, seq, "Lead")[..] else {
        panic!("two regions");
    };
    let theirs_doc_ = changed(&t.base_doc, |h| {
        run(
            h,
            Command::Region(RegionCmd::Trim {
                region: a,
                start: Tick(0),
                length: Tick(2 * BAR),
            }),
        );
        let lead = lane(h.doc(), seq, "Lead").id;
        let note = |tick: i64, pitch: u8, duration: i64| {
            EventSpec::new(
                Tick(tick),
                EventBody::Note {
                    pitch,
                    velocity: 0x8000,
                    release_velocity: 0x8000,
                    duration: Tick(duration),
                    per_note: Default::default(),
                    attribute: None,
                },
            )
        };
        run(
            h,
            Command::Event(EventCmd::Insert {
                seq,
                lane: lead,
                events: vec![note(Q, 64, BAR), note(BAR + Q, 65, Q)],
            }),
        );
    });
    let th = theirs_doc(&t, &theirs_doc_);
    let want = played_lengths(&th.projection, 0);
    assert!(
        want.contains(&(Q, 64, BAR)),
        "theirs plays it uncut: {want:?}"
    );
    let ours = t.base_doc.clone();
    let p = plan(t.snapshot.clone(), th, &ours, chosen(), &never()).expect("plans");
    let (mut h, _) = apply_on(&ours, &p);

    assert_eq!(played_lengths(&projection(h.doc(), seq).unwrap(), 0), want);
    let regions = midi_regions(h.doc(), seq, "Lead");
    let long = note_owner(h.doc(), seq, "Lead", 64).expect("owned");
    assert!(
        regions.contains(&(long, 0, 2 * BAR)),
        "theirs' clip window: {regions:?}"
    );
    assert_eq!(note_owner(h.doc(), seq, "Lead", 65), Some(b), "ours' B");
    assert_eq!(note_owner(h.doc(), seq, "Lead", 60), Some(a), "untouched");
    assert!(rules::validate(h.doc()).is_empty());

    let merged = h.clone();
    h.undo().expect("undoes");
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&ours).unwrap());
    merges_twice_to_nothing(&t, &theirs_doc_, merged);
}

/// Task 20 follow-up: theirs deletes region B and its note. The merge
/// deletes the note, and B with it, now that it owns nothing; a region
/// ours left empty before the merge (C) stays. One undo restores ours.
#[test]
fn a_region_the_merge_empties_goes_with_its_notes() {
    let (doc, seq) = two_regions();
    let t = trip(&doc, seq);
    let [(a, _, _), (b, _, _)] = midi_regions(&t.base_doc, seq, "Lead")[..] else {
        panic!("two regions");
    };
    let theirs_doc_ = changed(&t.base_doc, |h| {
        run(h, Command::Event(EventCmd::Delete { events: vec![b] }));
    });
    let ours = changed(&t.base_doc, |h| {
        let lead = lane(h.doc(), seq, "Lead").id;
        run(
            h,
            Command::Region(RegionCmd::Insert {
                seq,
                lane: lead,
                tick: Tick(4 * BAR),
                length: Tick(BAR),
                name: Some("C".into()),
                events: Vec::new(),
            }),
        );
    });
    let c = midi_regions(&ours, seq, "Lead")
        .into_iter()
        .find(|r| r.1 == 4 * BAR)
        .expect("C")
        .0;
    let th = theirs_doc(&t, &theirs_doc_);
    let want = played_on(&th.projection, 0);
    let p = plan(t.snapshot.clone(), th, &ours, chosen(), &never()).expect("plans");
    let (mut h, _) = apply_on(&ours, &p);

    assert_eq!(played_on(&projection(h.doc(), seq).unwrap(), 0), want);
    assert_eq!(
        midi_regions(h.doc(), seq, "Lead"),
        vec![(a, 0, BAR), (c, 4 * BAR, BAR)],
        "B goes, C stays"
    );
    assert!(rules::validate(h.doc()).is_empty());

    let merged = h.clone();
    h.undo().expect("undoes");
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&ours).unwrap());
    let label = merged.undo_label().map(str::to_owned);
    let json = to_json(merged.doc()).unwrap();
    let again = plan(
        t.snapshot.clone(),
        theirs_doc(&t, &theirs_doc_),
        merged.doc(),
        chosen(),
        &never(),
    )
    .expect("plans");
    let (h2, _) = apply_history(merged, &again, DATE);
    assert_eq!(h2.undo_label().map(str::to_owned), label);
    assert_eq!(to_json(h2.doc()).unwrap(), json);
}

// ------------------------------------------------- built-in effects

/// The built-in effect `id`, which no DAWproject file holds.
fn builtin(id: &str) -> PluginRef {
    PluginRef {
        format: PluginFormat::Builtin,
        id: id.into(),
        name: id.into(),
        vendor: "VizDAW".into(),
        version: "1".into(),
    }
}

/// The effect a letter stands for: a capital is a plug-in the file holds,
/// a small letter a built-in effect.
fn effect(c: char) -> PluginRef {
    if c.is_lowercase() {
        builtin(&format!("builtin-{c}"))
    } else {
        clap(&format!("org.example.{c}"))
    }
}

/// `plugin`'s letter ([`effect`]).
fn letter(p: &PluginRef) -> char {
    p.id.chars().last().expect("an ID")
}

/// The letters of `strip`'s inserts, in order.
fn chain(doc: &Document, strip: StripId) -> String {
    let s = doc.mixer().strip(strip).unwrap();
    s.inserts.iter().map(|x| letter(&x.plugin)).collect()
}

fn insert(h: &mut History, strip: StripId, c: char) -> PluginInstanceId {
    let r = h
        .execute(
            &Command::Mixer(MixerCmd::AddInsert {
                strip,
                index: None,
                plugin: effect(c),
            }),
            &ViewFilter::default(),
        )
        .unwrap();
    created(&r, |id| match id {
        AnyId::Plugin(p) => Some(*p),
        _ => None,
    })
}

fn set_eq(h: &mut History, strip: StripId, c: Option<char>) {
    run(
        h,
        Command::Mixer(MixerCmd::SetEq {
            strip,
            plugin: c.map(effect),
        }),
    );
}

/// Every built-in slot of `strip`, whole: its ID, bypass, settings and
/// sidechain.
fn builtins(doc: &Document, strip: StripId) -> Vec<PluginSlot> {
    let s = doc.mixer().strip(strip).unwrap();
    let mut out: Vec<PluginSlot> =
        s.eq.iter()
            .chain(s.inserts.iter())
            .filter(|x| x.plugin.format == PluginFormat::Builtin)
            .cloned()
            .collect();
    out.sort_by_key(|x| x.id);
    out
}

/// The points of the parameter-7 curves on slot `slot`, by tick.
fn slot_points(doc: &Document, seq: SeqId, slot: PluginInstanceId) -> Vec<(i64, f64)> {
    doc.sequence(seq)
        .unwrap()
        .lanes
        .iter()
        .filter_map(|l| l.active())
        .flat_map(|tk| tk.events.values())
        .filter_map(|e| match e.body {
            EventBody::Automation {
                target: AutomationTarget::PluginParam(s, ParamId(7)),
                value,
                ..
            } if s == slot => Some((e.tick.0, value)),
            _ => None,
        })
        .collect()
}

/// The strips the plug-in list tests use.
#[derive(Clone, Copy, Debug, PartialEq)]
enum On {
    Bass,
    Bus,
    Master,
}

/// [`with_effects_on`] Bass's strip.
fn with_effects(eq: Option<char>, list: &str) -> (Document, SeqId, StripId) {
    with_effects_on(On::Bass, eq, list)
}

/// The fixture with a strip holding EQ `eq` and the inserts `list`
/// ([`effect`]); every built-in is bypassed and has a changed setting, a
/// captured state, a sidechain from Keys and a curve on Bass's track.
fn with_effects_on(on: On, eq: Option<char>, list: &str) -> (Document, SeqId, StripId) {
    let (doc, seq) = fixture();
    let i = ids(&trip(&doc, seq));
    let strip = match on {
        On::Bass => i.bass_strip,
        On::Bus => i.reverb,
        On::Master => doc.mixer().master(),
    };
    let keys = keys_strip(&doc, seq);
    let mut h = History::new(doc);
    run(
        &mut h,
        Command::Mixer(MixerCmd::RemoveInsert { slot: i.comp }),
    );
    if eq.is_some() {
        set_eq(&mut h, strip, eq);
    }
    for c in list.chars() {
        insert(&mut h, strip, c);
    }
    for s in builtins(h.doc(), strip) {
        let slot = s.id;
        for cmd in [
            MixerCmd::SetBypass { slot, bypass: true },
            MixerCmd::SetSidechain {
                slot,
                source: Some(keys),
            },
        ] {
            run(&mut h, Command::Mixer(cmd));
        }
        h.capture_state(slot, format!("settings of {}", s.plugin.id).as_bytes())
            .unwrap();
        run(
            &mut h,
            Command::Mixer(MixerCmd::SetPluginParams {
                slot,
                params: vec![(ParamId(3), 0.75)],
            }),
        );
        param_curve(&mut h, seq, i.bass, slot);
    }
    (h.doc().clone(), seq, strip)
}

/// As the other program: `strip`'s plug-ins become `list`, one it had
/// keeping its slot (and so its tag in the file).
fn set_plugins(h: &mut History, strip: StripId, list: &str) {
    let had: Vec<PluginSlot> = h
        .doc()
        .mixer()
        .strip(strip)
        .unwrap()
        .inserts
        .iter()
        .filter(|s| s.plugin.format != PluginFormat::Builtin)
        .cloned()
        .collect();
    for s in had.iter().filter(|s| !list.contains(letter(&s.plugin))) {
        run(h, Command::Mixer(MixerCmd::RemoveInsert { slot: s.id }));
    }
    for c in list.chars() {
        match had.iter().find(|s| letter(&s.plugin) == c) {
            Some(s) => run(
                h,
                Command::Mixer(MixerCmd::MoveInsert {
                    slot: s.id,
                    strip,
                    index: usize::MAX,
                }),
            ),
            None => {
                insert(h, strip, c);
            }
        }
    }
}

/// Merges theirs `doc` into `t`'s project: the device list is theirs', no
/// line names a built-in, every built-in of `strip` is as it was with its
/// curve, one undo takes the merge back, and merging again adds nothing.
fn merge_keeps_builtins(t: &Trip, doc: &Document, strip: StripId, case: &str) -> Document {
    let p = plan_doc(t, doc, &t.base_doc);
    let d = p
        .decisions
        .iter()
        .find(|d| d.unit == Unit::Devices)
        .unwrap_or_else(|| panic!("{case}: {:#?}", p.decisions));
    assert_eq!(d.outcome, Outcome::Theirs, "{case}");
    let (h, report) = apply_on(&t.base_doc, &p);
    for text in [
        format!("{:?}", p.decisions),
        format!("{:?}", p.preview),
        format!("{:?}", p.report),
        format!("{report:?}"),
    ] {
        assert!(!text.contains("builtin-"), "{case}: {text}");
    }
    let before = builtins(&t.base_doc, strip);
    assert_eq!(builtins(h.doc(), strip), before, "{case}");
    for s in &before {
        assert_eq!(
            slot_points(h.doc(), t.seq, s.id),
            [(BAR, 0.5), (2 * BAR, 0.25)],
            "{case}: {}",
            s.plugin.id
        );
    }
    assert!(rules::validate(h.doc()).is_empty(), "{case}");
    let merged = h.doc().clone();
    let mut undone = h.clone();
    undone.undo().expect("undoes");
    assert_eq!(
        to_json(undone.doc()).unwrap(),
        to_json(&t.base_doc).unwrap(),
        "{case}"
    );
    merges_twice_to_nothing(t, doc, h);
    merged
}

/// The file holds no built-in effect, so a changed plug-in list says
/// nothing about them: each stays after the plug-in it followed, else after
/// the nearest earlier one still there, else first. The plug-ins both lists
/// start with keep their slots.
#[test]
fn builtin_effects_stay_when_theirs_changes_the_plugins() {
    // Ours, the plug-ins theirs has, the merged strip.
    let cases = [
        // Between two plug-ins: removed after, before and on both sides.
        ("AxB", "A", "Ax"),
        ("AxB", "B", "xB"),
        ("AxB", "", "x"),
        // Before and after them.
        ("xAB", "A", "xA"),
        ("xAB", "B", "xB"),
        ("ABx", "A", "Ax"),
        ("ABx", "B", "Bx"),
        // Added at the end, first and between.
        ("Ax", "AB", "AxB"),
        ("xA", "AB", "xAB"),
        ("Ax", "BA", "BAx"),
        ("AxBy", "ACB", "AxCBy"),
        // Replaced.
        ("AxB", "AC", "AxC"),
        ("AxB", "CB", "xCB"),
        ("AxByC", "ADC", "AxyDC"),
        // Reordered.
        ("AxB", "BA", "BAx"),
        ("AxBy", "BA", "ByAx"),
        ("xAyBzC", "CAB", "xCAyBz"),
        // Two in a row.
        ("AxyB", "A", "Axy"),
        ("AxyB", "B", "xyB"),
        ("AxyB", "BA", "BAxy"),
        // Only built-ins.
        ("x", "A", "xA"),
        ("xy", "AB", "xyAB"),
    ];
    let on_bass = cases.iter().map(|c| (On::Bass, *c));
    // A bus and the master as a track's strip.
    let others = [On::Bus, On::Master]
        .into_iter()
        .flat_map(|on| cases.iter().step_by(3).map(move |c| (on, *c)));
    for (on, (ours, theirs, want)) in on_bass.chain(others) {
        let case = format!("{on:?}: {ours} with {theirs:?}");
        let (doc, seq, strip) = with_effects_on(on, None, ours);
        let t = trip(&doc, seq);
        let theirs_doc_ = changed(&t.base_doc, |h| set_plugins(h, strip, theirs));
        let merged = merge_keeps_builtins(&t, &theirs_doc_, strip, &case);
        assert_eq!(chain(&merged, strip), want, "{case}");
        // The common start keeps its slots.
        let slots = |doc: &Document| -> Vec<(char, PluginInstanceId)> {
            let s = doc.mixer().strip(strip).unwrap();
            s.inserts
                .iter()
                .filter(|x| x.plugin.format != PluginFormat::Builtin)
                .map(|x| (letter(&x.plugin), x.id))
                .collect()
        };
        for (a, b) in slots(&t.base_doc)
            .into_iter()
            .zip(slots(&merged))
            .take_while(|(a, b)| a.0 == b.0)
        {
            assert_eq!(a, b, "{case}");
        }
    }
}

/// Two slots of one plug-in, the first removed there: the file's tags or
/// IDs say which one stayed, so each built-in keeps its place by that one;
/// without either the first is taken to have stayed.
#[test]
fn builtin_effects_follow_the_slot_the_tags_name() {
    let (doc, seq, strip) = with_effects(None, "AxAy");
    let t = trip(&doc, seq);
    let first = t.base_doc.mixer().strip(strip).unwrap().inserts[0].id;
    let theirs_doc_ = changed(&t.base_doc, |h| {
        run(h, Command::Mixer(MixerCmd::RemoveInsert { slot: first }));
    });
    let merged = merge_keeps_builtins(&t, &theirs_doc_, strip, "AxAy");
    let want = if chosen() { "Axy" } else { "xAy" };
    assert_eq!(chain(&merged, strip), want);
}

/// A built-in in the EQ slot stays there. An EQ theirs adds then goes in
/// as the first plug-in after it, and the plug-ins both have keep their
/// slots; theirs' EQ that ours has as an insert is not added again.
#[test]
fn a_builtin_eq_stays_in_its_slot() {
    let slot = |doc: &Document, strip: StripId, c: char| {
        let s = doc.mixer().strip(strip).unwrap();
        s.inserts
            .iter()
            .find(|x| letter(&x.plugin) == c)
            .map(|x| x.id)
            .unwrap_or_else(|| panic!("no {c}"))
    };
    let cases: [(&str, Option<char>, &str, &str); 6] = [
        ("A", None, "AB", "AB"),
        ("AxB", None, "A", "Ax"),
        ("A", None, "", ""),
        ("", None, "A", "A"),
        ("A", Some('E'), "A", "EA"),
        ("EA", Some('E'), "AB", "EAB"),
    ];
    for (n, (ours, eq, theirs, want)) in cases.into_iter().cycle().take(18).enumerate() {
        let on = [On::Bass, On::Bus, On::Master][n / 6];
        let case = format!("{on:?}: EQ e, {ours} with {eq:?} {theirs:?}");
        let (doc, seq, strip) = with_effects_on(on, Some('e'), ours);
        let t = trip(&doc, seq);
        let theirs_doc_ = changed(&t.base_doc, |h| {
            set_plugins(h, strip, theirs);
            if eq.is_some() {
                set_eq(h, strip, eq);
            }
        });
        let merged = merge_keeps_builtins(&t, &theirs_doc_, strip, &case);
        let s = merged.mixer().strip(strip).unwrap();
        assert_eq!(
            s.eq,
            t.base_doc.mixer().strip(strip).unwrap().eq,
            "{case}: the EQ slot"
        );
        assert_eq!(chain(&merged, strip), want, "{case}");
        // Without tags theirs' EQ is an insert like any other.
        if eq.is_some() && tagged() {
            assert_eq!(
                slot(&merged, strip, 'A'),
                slot(&t.base_doc, strip, 'A'),
                "{case}"
            );
        }
    }
}

/// A plug-in in the EQ slot counts as the one before the first insert:
/// theirs removing or replacing it leaves the built-in after it in place.
#[test]
fn builtin_effects_stay_when_theirs_changes_a_plugin_eq() {
    for (eq, want) in [(None, "xA"), (Some('F'), "xA")] {
        let (doc, seq, strip) = with_effects(Some('E'), "xA");
        let t = trip(&doc, seq);
        let theirs_doc_ = changed(&t.base_doc, |h| set_eq(h, strip, eq));
        let merged = merge_keeps_builtins(&t, &theirs_doc_, strip, &format!("E to {eq:?}"));
        let s = merged.mixer().strip(strip).unwrap();
        // Without its tag theirs' EQ comes back as the first insert.
        let (eq, want) = match eq {
            Some(_) if !tagged() => (None, "xFA"),
            eq => (eq, want),
        };
        assert_eq!(s.eq.as_ref().map(|e| letter(&e.plugin)), eq);
        assert_eq!(chain(&merged, strip), want);
    }
}

/// With built-ins between the plug-ins, theirs' bypass and settings land
/// on the plug-ins they name, with and without a changed plug-in list, and
/// so does a curve on the track's instrument.
#[test]
fn bypass_and_settings_pass_over_builtin_effects() {
    for replaced in [false, true] {
        let (doc, seq, strip) = with_effects(Some('e'), "xAyBzC");
        let t = trip(&doc, seq);
        let at = |c: char| {
            let s = t.base_doc.mixer().strip(strip).unwrap();
            s.inserts
                .iter()
                .find(|x| letter(&x.plugin) == c)
                .unwrap()
                .id
        };
        let synth =
            PluginInstanceId(t.snapshot.identity.as_ref().expect("format 2").strips[0].devices[0]);
        let theirs_doc_ = edited(&t, &t.base_doc, |h, i| {
            h.capture_state(at('A'), b"A theirs").unwrap();
            run(
                h,
                Command::Mixer(MixerCmd::SetBypass {
                    slot: at('C'),
                    bypass: true,
                }),
            );
            param_curve(h, i.seq, i.bass, synth);
            if replaced {
                set_plugins(h, strip, "ADC");
            }
        });
        let p = plan_doc(&t, &theirs_doc_, &t.base_doc);
        // Places in the file's list: the instrument, A, B (or D), C.
        for unit in [Unit::State(1), Unit::Bypass(3)] {
            assert!(
                p.decisions
                    .iter()
                    .any(|d| d.unit == unit && d.outcome == Outcome::Theirs),
                "{unit:?}: {:#?}",
                p.decisions
            );
        }
        let (h, report) = apply_on(&t.base_doc, &p);
        let doc = h.doc();
        assert_eq!(builtins(doc, strip), builtins(&t.base_doc, strip));
        let s = doc.mixer().strip(strip).unwrap();
        assert_eq!(
            chain(doc, strip),
            if replaced { "xAyzDC" } else { "xAyBzC" }
        );
        for x in s
            .inserts
            .iter()
            .filter(|x| x.plugin.format != PluginFormat::Builtin)
        {
            let c = letter(&x.plugin);
            assert_eq!(x.bypass, c == 'C', "{c}");
            let state = x.state.map(|b| doc.state_blob(b).unwrap().to_vec());
            assert_eq!(state, (c == 'A').then(|| b"A theirs".to_vec()), "{c}");
        }
        // Matched without tags, the curve is listed instead.
        assert_eq!(has(&report, NOT_APPLIED), guessed(), "{:#?}", report.items);
        let points = slot_points(doc, seq, synth);
        assert_eq!(points.len(), if guessed() { 0 } else { 2 });
    }
}

// ------------------------------------------------- plug-ins both sides have

/// A parameter-7 curve on `slot` at `value`, on `lane`.
fn curve_at(h: &mut History, seq: SeqId, lane: LaneId, slot: PluginInstanceId, value: f64) {
    let body = EventBody::automation(AutomationTarget::PluginParam(slot, ParamId(7)), value);
    run(
        h,
        Command::Event(EventCmd::Insert {
            seq,
            lane,
            events: vec![EventSpec::new(Tick(BAR), body)],
        }),
    );
}

/// Whether the plug-ins of `on`'s strip are matched without tags: the
/// master has none, so only the record's IDs say it is the same.
fn guessed_on(on: On) -> bool {
    guessed() || (on == On::Master && strip() == Strip::Record)
}

/// The slots of `strip` a file holds, in order: the EQ slot, the inserts.
fn plugins(doc: &Document, strip: StripId) -> Vec<PluginSlot> {
    let s = doc.mixer().strip(strip).unwrap();
    s.eq.iter()
        .chain(s.inserts.iter())
        .filter(|x| x.plugin.format != PluginFormat::Builtin)
        .cloned()
        .collect()
}

/// [`plugins`]' letters.
fn names(doc: &Document, strip: StripId) -> String {
    plugins(doc, strip)
        .iter()
        .map(|x| letter(&x.plugin))
        .collect()
}

/// [`with_effects_on`], each plug-in of the strip (the `n`-th) with state
/// "ours n", a sidechain from Keys and a curve at `n`/16.
fn with_settings(on: On, eq: Option<char>, list: &str) -> (Document, SeqId, StripId) {
    let (doc, seq, strip) = with_effects_on(on, eq, list);
    let lane = lane(&doc, seq, "Bass").id;
    let keys = keys_strip(&doc, seq);
    let doc = changed(&doc, |h| {
        for (n, s) in plugins(h.doc(), strip).iter().enumerate() {
            h.capture_state(s.id, format!("ours {n}").as_bytes())
                .unwrap();
            run(
                h,
                Command::Mixer(MixerCmd::SetSidechain {
                    slot: s.id,
                    source: Some(keys),
                }),
            );
            curve_at(h, seq, lane, s.id, n as f64 / 16.0);
        }
    });
    (doc, seq, strip)
}

fn settings(doc: &Document, s: &PluginSlot) -> String {
    let bytes = s.state.and_then(|b| doc.state_blob(b)).map(|b| b.to_vec());
    String::from_utf8(bytes.unwrap_or_default()).unwrap()
}

fn bypass(h: &mut History, slot: PluginInstanceId, bypass: bool) {
    run(h, Command::Mixer(MixerCmd::SetBypass { slot, bypass }));
}

fn remove(h: &mut History, slot: PluginInstanceId) {
    run(h, Command::Mixer(MixerCmd::RemoveInsert { slot }));
}

/// The decision on `unit`, if any.
fn outcome_on(p: &MergePlan, unit: &Unit) -> Option<Outcome> {
    p.decisions
        .iter()
        .find(|d| d.unit == *unit)
        .map(|d| d.outcome)
}

/// Applies `p` on `ours`: the preview lists what the merge's report lists,
/// the project is valid and one undo takes the whole merge back.
fn apply_checked(ours: &Document, p: &MergePlan, case: &str) -> (History, Report) {
    let (h, report) = apply_on(ours, p);
    let lines = |r: &Report| {
        let mut v: Vec<String> = r.items.iter().map(|i| format!("{i:?}")).collect();
        v.sort();
        v
    };
    assert_eq!(lines(&p.report), lines(&report), "{case}");
    assert!(rules::validate(h.doc()).is_empty(), "{case}");
    let mut undone = h.clone();
    if undone.undo_depth() > 0 {
        undone.undo().expect("undoes");
    }
    assert_eq!(
        to_json(undone.doc()).unwrap(),
        to_json(ours).unwrap(),
        "{case}"
    );
    (h, report)
}

/// A plug-in both sides have keeps its slot when theirs changes the list
/// around it: its ID, settings, sidechain and curve stay. A plug-in theirs
/// removed goes with its curve.
#[test]
fn plugins_theirs_keeps_keep_their_slots() {
    let cases = [
        // Removed.
        ("AB", "B"),
        ("ABC", "AC"),
        ("AxB", "B"),
        // Inserted.
        ("AB", "NAB"),
        ("AB", "ANB"),
        ("AxBy", "NAB"),
        // Reordered.
        ("AB", "BA"),
        ("ABC", "CAB"),
        ("AxByC", "CBA"),
        // Replaced.
        ("AB", "NB"),
        ("AxBC", "ANC"),
    ];
    for (n, (ours, theirs)) in cases.into_iter().cycle().take(33).enumerate() {
        let on = [On::Bass, On::Bus, On::Master][n / 11];
        let case = format!("{on:?}: {ours} with {theirs}");
        let (doc, seq, strip) = with_settings(on, None, ours);
        let t = trip(&doc, seq);
        let theirs_doc_ = changed(&t.base_doc, |h| {
            let bass = lane(h.doc(), seq, "Bass").id;
            for s in plugins(h.doc(), strip) {
                // The other program drops the curves of what it removes.
                if !theirs.contains(letter(&s.plugin)) {
                    delete_curves(h, seq, bass, s.id);
                }
            }
            set_plugins(h, strip, theirs);
        });
        let p = plan_doc(&t, &theirs_doc_, &t.base_doc);
        assert_eq!(outcome_on(&p, &Unit::Devices), Some(Outcome::Theirs));
        let (h, report) = apply_checked(&t.base_doc, &p, &case);
        assert_eq!(names(h.doc(), strip), theirs, "{case}");
        assert_eq!(
            builtins(h.doc(), strip),
            builtins(&t.base_doc, strip),
            "{case}"
        );
        let now = plugins(h.doc(), strip);
        for s in plugins(&t.base_doc, strip) {
            let curve = slot_points(h.doc(), seq, s.id);
            match now.iter().find(|x| x.plugin == s.plugin) {
                Some(x) => {
                    assert_eq!(*x, s, "{case}");
                    assert_eq!(curve, slot_points(&t.base_doc, seq, s.id), "{case}");
                }
                // Without tags its curve is listed, not removed.
                None => assert_eq!(curve.is_empty(), !guessed_on(on), "{case}"),
            }
        }
        assert_eq!(
            has(&report, NOT_APPLIED),
            guessed_on(on)
                && ours
                    .chars()
                    .any(|c| c.is_uppercase() && !theirs.contains(c)),
            "{case}"
        );
        if !guessed_on(on) {
            merges_twice_to_nothing(&t, &theirs_doc_, h);
        }
    }
}

/// Deletes the parameter-7 curve on `slot`.
fn delete_curves(h: &mut History, seq: SeqId, lane: LaneId, slot: PluginInstanceId) {
    let events: Vec<EventId> = h
        .doc()
        .lane(seq, lane)
        .unwrap()
        .active()
        .unwrap()
        .events
        .values()
        .filter(|e| {
            matches!(e.body, EventBody::Automation {
                target: AutomationTarget::PluginParam(s, _), ..
            } if s == slot)
        })
        .map(|e| e.id)
        .collect();
    if !events.is_empty() {
        run(h, Command::Event(EventCmd::Delete { events }));
    }
}

/// One plug-in twice on a strip, the first removed there: the file's tags
/// or IDs name the one that stays, which keeps its own settings, sidechain
/// and curve, also when both curves are alike and when ours moved the
/// curve meanwhile. Without either the first slot stays, with theirs'
/// settings.
#[test]
fn the_slot_the_tags_name_keeps_its_own_curve() {
    for (alike, ours_moves) in [(false, false), (true, false), (false, true)] {
        let case = format!("alike {alike}, ours moves {ours_moves}");
        let (doc, seq, strip) = with_settings(On::Bass, None, "AxA");
        let bass = lane(&doc, seq, "Bass").id;
        let slots: Vec<PluginInstanceId> = plugins(&doc, strip).iter().map(|s| s.id).collect();
        let (first, second) = (slots[0], slots[1]);
        let doc = changed(&doc, |h| {
            if alike {
                delete_curves(h, seq, bass, second);
                curve_at(h, seq, bass, second, 0.0);
            }
        });
        let t = trip(&doc, seq);
        let theirs_doc_ = changed(&t.base_doc, |h| {
            delete_curves(h, seq, bass, first);
            remove(h, first);
        });
        let o = changed(&t.base_doc, |h| {
            if ours_moves {
                delete_curves(h, seq, bass, second);
                curve_at(h, seq, bass, second, 0.75);
            }
        });
        let p = plan_doc(&t, &theirs_doc_, &o);
        let (h, _) = apply_checked(&o, &p, &case);
        let now = plugins(h.doc(), strip);
        assert_eq!(now.len(), 1, "{case}");
        assert_eq!(settings(h.doc(), &now[0]), "ours 1", "{case}");
        assert!(now[0].sidechain.is_some(), "{case}");
        if guessed() {
            assert_eq!(now[0].id, first, "{case}");
            continue;
        }
        assert_eq!(now[0], plugins(&o, strip)[1], "{case}");
        assert_eq!(
            slot_points(h.doc(), seq, second),
            slot_points(&o, seq, second),
            "{case}"
        );
        assert!(slot_points(h.doc(), seq, first).is_empty(), "{case}");
        if !ours_moves {
            merges_twice_to_nothing(&t, &theirs_doc_, h);
        }
    }
}

/// Theirs adds a second slot of a plug-in before ours', with its own
/// settings and curve: ours' slot keeps its own, and theirs' lands on the
/// new one.
#[test]
fn a_second_slot_of_a_plugin_lands_beside_the_first() {
    let (doc, seq, strip) = with_settings(On::Bass, None, "BA");
    let t = trip(&doc, seq);
    let bass = lane(&doc, seq, "Bass").id;
    let theirs_doc_ = changed(&t.base_doc, |h| {
        let new = insert(h, strip, 'A');
        run(
            h,
            Command::Mixer(MixerCmd::MoveInsert {
                slot: new,
                strip,
                index: 0,
            }),
        );
        h.capture_state(new, b"theirs").unwrap();
        curve_at(h, seq, bass, new, 0.75);
    });
    let p = plan_doc(&t, &theirs_doc_, &t.base_doc);
    let (h, _) = apply_checked(&t.base_doc, &p, "ABA");
    assert_eq!(names(h.doc(), strip), "ABA");
    let now = plugins(h.doc(), strip);
    let was = plugins(&t.base_doc, strip);
    if guessed() {
        return;
    }
    assert_eq!(now[1..], was[..]);
    assert_eq!(settings(h.doc(), &now[0]), "theirs");
    assert_eq!(slot_points(h.doc(), seq, now[0].id), [(BAR, 0.75)]);
    for s in &was {
        assert_eq!(
            slot_points(h.doc(), seq, s.id),
            slot_points(&t.base_doc, seq, s.id)
        );
    }
    merges_twice_to_nothing(&t, &theirs_doc_, h);
}

/// Theirs adds, removes or replaces the EQ and changes a later plug-in's
/// bypass and settings: both land, each decided at the plug-in's place in
/// theirs' list, on the slot ours has.
#[test]
fn slot_changes_land_beside_a_changed_eq() {
    for (n, (ours, theirs)) in [(None, Some('E')), (Some('E'), None), (Some('E'), Some('F'))]
        .into_iter()
        .cycle()
        .take(9)
        .enumerate()
    {
        let on = [On::Bass, On::Bus, On::Master][n / 3];
        let case = format!("{on:?}: EQ {ours:?} to {theirs:?}");
        let (doc, seq, strip) = with_settings(on, ours, "AxB");
        let t = trip(&doc, seq);
        let at = |c: char| {
            plugins(&t.base_doc, strip)
                .into_iter()
                .find(|s| letter(&s.plugin) == c)
                .unwrap()
        };
        let theirs_doc_ = changed(&t.base_doc, |h| {
            let bass = lane(h.doc(), seq, "Bass").id;
            if ours.is_some() {
                delete_curves(h, seq, bass, at('E').id);
            }
            set_eq(h, strip, theirs);
            bypass(h, at('A').id, true);
            h.capture_state(at('B').id, b"theirs").unwrap();
        });
        let p = plan_doc(&t, &theirs_doc_, &t.base_doc);
        let first = usize::from(on == On::Bass) + usize::from(theirs.is_some());
        for unit in [Unit::Devices, Unit::Bypass(first), Unit::State(first + 1)] {
            assert_eq!(
                outcome_on(&p, &unit),
                Some(Outcome::Theirs),
                "{case}: {unit:?} in {:#?}",
                p.decisions
            );
        }
        let (h, _) = apply_checked(&t.base_doc, &p, &case);
        let want = format!("{}AB", theirs.map(String::from).unwrap_or_default());
        assert_eq!(names(h.doc(), strip), want, "{case}");
        let now = plugins(h.doc(), strip);
        let [a, b] = &now[now.len() - 2..] else {
            panic!("{case}")
        };
        assert_eq!(
            *a,
            PluginSlot {
                bypass: true,
                ..at('A')
            },
            "{case}"
        );
        assert_eq!((b.id, b.sidechain), (at('B').id, at('B').sidechain));
        assert_eq!(settings(h.doc(), b), "theirs", "{case}");
        assert_eq!(builtins(h.doc(), strip), builtins(&t.base_doc, strip));
        if !guessed_on(on) {
            merges_twice_to_nothing(&t, &theirs_doc_, h);
        }
    }
}

/// Ours changed the plug-in list, theirs a later plug-in's bypass and
/// settings (and, in the other cases, the list too: the same way, or
/// differently, which keeps ours' list and lists it). The bypass and
/// settings land on ours' slot in each.
#[test]
fn slot_changes_land_on_a_list_ours_changed() {
    for (theirs, list) in [
        ("AB", Outcome::Ours),
        ("NAB", Outcome::Same),
        ("AMB", Outcome::Conflict),
    ] {
        let case = format!("NAB with {theirs}");
        let (doc, seq, strip) = with_settings(On::Bass, None, "AB");
        let t = trip(&doc, seq);
        let b = plugins(&t.base_doc, strip)[1].clone();
        let o = changed(&t.base_doc, |h| set_plugins(h, strip, "NAB"));
        let theirs_doc_ = changed(&t.base_doc, |h| {
            set_plugins(h, strip, theirs);
            bypass(h, b.id, true);
            h.capture_state(b.id, b"theirs").unwrap();
        });
        let p = plan_doc(&t, &theirs_doc_, &o);
        assert_eq!(outcome_on(&p, &Unit::Devices), Some(list), "{case}");
        let (h, report) = apply_checked(&o, &p, &case);
        assert_eq!(names(h.doc(), strip), "NAB", "{case}");
        let now = plugins(h.doc(), strip);
        assert_eq!(now[..2], plugins(&o, strip)[..2], "{case}");
        assert_eq!((now[2].id, now[2].bypass), (b.id, true), "{case}");
        assert_eq!(settings(h.doc(), &now[2]), "theirs", "{case}");
        assert_eq!(
            has(&report, CONFLICT_SETTING),
            list == Outcome::Conflict,
            "{case}"
        );
    }
}

/// Theirs moves a plug-in both sides changed the settings of, and one whose
/// settings it dropped: ours' stay on their slots, each listed; a bypass
/// theirs took off comes off.
#[test]
fn a_moved_plugins_settings_are_decided_as_any_other() {
    let (doc, seq, strip) = with_settings(On::Bass, None, "ABC");
    let doc = changed(&doc, |h| {
        let b = plugins(h.doc(), strip)[1].id;
        bypass(h, b, true);
    });
    let t = trip(&doc, seq);
    let was = plugins(&t.base_doc, strip);
    let o = changed(&t.base_doc, |h| {
        h.capture_state(was[2].id, b"ours new").unwrap();
    });
    let theirs_doc_ = changed(&t.base_doc, |h| {
        let bass = lane(h.doc(), seq, "Bass").id;
        set_plugins(h, strip, "CAB");
        h.capture_state(was[2].id, b"theirs").unwrap();
        // B again, fresh: no settings, not bypassed, no tag of ours.
        delete_curves(h, seq, bass, was[1].id);
        remove(h, was[1].id);
        insert(h, strip, 'B');
    });
    let p = plan_doc(&t, &theirs_doc_, &o);
    let (h, report) = apply_checked(&o, &p, "CAB");
    assert_eq!(names(h.doc(), strip), "CAB");
    let now = plugins(h.doc(), strip);
    let ours_now = plugins(&o, strip);
    assert_eq!(now[0], ours_now[2]);
    assert_eq!(now[1], ours_now[0]);
    assert_eq!(
        now[2],
        PluginSlot {
            bypass: false,
            ..ours_now[1].clone()
        }
    );
    let listed = |what: &str, plugin: &str| {
        let line = format!("Strip 'Bass': settings of org.example.{plugin}: here ");
        item(&report, ItemKind::Conflict, what)
            .details
            .iter()
            .any(|d| d.starts_with(&line))
    };
    assert!(listed(CONFLICT_SETTING, "C"), "{:#?}", report.items);
    assert!(listed(NOT_APPLIED, "B"), "{:#?}", report.items);
}

/// A plug-in in the EQ slot theirs leaves on the strip: it keeps its slot
/// when the list after it changes, also in a file whose tags are gone (it
/// then comes back as an insert). Moved behind another there, it becomes an
/// insert with everything it had; with its tag it stays the EQ.
#[test]
fn an_eq_slots_plugin_keeps_what_it_has() {
    let files = strip();
    let (doc, seq, strip) = with_settings(On::Bass, None, "xAB");
    // A plug-in Co-Producer added, with a learned control.
    let doc = changed(&doc, |h| {
        h.set_acting(true).unwrap();
        set_eq(h, strip, Some('E'));
        h.set_acting(false).unwrap();
        let slot = plugins(h.doc(), strip)[0].id;
        h.capture_state(slot, b"ours E").unwrap();
        let bass = lane(h.doc(), seq, "Bass").id;
        curve_at(h, seq, bass, slot, 0.0);
        learn_param(h, slot);
    });
    let t = trip(&doc, seq);
    let was = plugins(&t.base_doc, strip);
    assert!(was[0].co_producer);
    let theirs_doc_ = changed(&t.base_doc, |h| {
        let bass = lane(h.doc(), seq, "Bass").id;
        delete_curves(h, seq, bass, was[1].id);
        remove(h, was[1].id);
    });
    let p = plan_doc(&t, &theirs_doc_, &t.base_doc);
    let (h, _) = apply_checked(&t.base_doc, &p, "E, B");
    let s = h.doc().mixer().strip(strip).unwrap();
    assert_eq!(s.eq.as_ref(), Some(&was[0]));
    assert_eq!(chain(h.doc(), strip), "xB");
    assert_eq!(s.inserts[1], was[2]);
    assert_eq!(slot_points(h.doc(), seq, was[0].id), [(BAR, 0.0)]);

    // Instrument, E, A, B to instrument, A, E, B.
    let path = return_file(&t, files, |p, _| {
        channel(p, "c1").devices.swap(1, 2);
    });
    let p = plan_of(&t, &path, &t.base_doc);
    if tagged() {
        assert!(p.decisions.is_empty(), "{:#?}", p.decisions);
        return;
    }
    let (h, _) = apply_checked(&t.base_doc, &p, "A, E, B");
    let now = plugins(h.doc(), strip);
    assert_eq!(names(h.doc(), strip), "AEB");
    assert_eq!(h.doc().mixer().strip(strip).unwrap().eq, None);
    assert_eq!([&now[0], &now[2]], [&was[1], &was[2]]);
    assert_eq!(now[1], was[0]);
    assert_eq!(slot_points(h.doc(), seq, was[0].id), [(BAR, 0.0)]);
    assert_eq!(h.doc().settings().learn, t.base_doc.settings().learn);
}

/// `strip`'s plug-in slot `slot` moved to `index` in its inserts.
fn move_to(h: &mut History, strip: StripId, slot: PluginInstanceId, index: usize) {
    run(
        h,
        Command::Mixer(MixerCmd::MoveInsert { slot, strip, index }),
    );
}

/// One plug-in twice, each side removing another of the two: the slot ours
/// kept is not the one theirs kept, so nothing of theirs' lands on it. The
/// two lists are listed as a conflict.
#[test]
fn a_slot_never_takes_another_slots_settings() {
    // The strip, theirs removes, ours removes, theirs bypasses.
    let cases = [
        ("AA", 1, 0, None),
        ("AA", 0, 1, None),
        ("ABA", 2, 0, None),
        ("ABA", 2, 0, Some(0)),
        ("AxA", 1, 0, Some(0)),
    ];
    for (list, there, here, bypassed) in cases {
        let case = format!("{list}: {there} there, {here} here, {bypassed:?}");
        let (doc, seq, strip) = with_settings(On::Bass, None, list);
        let t = trip(&doc, seq);
        let bass = lane(&doc, seq, "Bass").id;
        let was = plugins(&t.base_doc, strip);
        let without = |k: usize| {
            changed(&t.base_doc, |h| {
                delete_curves(h, seq, bass, was[k].id);
                remove(h, was[k].id);
            })
        };
        let theirs_doc_ = changed(&without(there), |h| {
            if let Some(k) = bypassed {
                bypass(h, was[k].id, true);
            }
        });
        let o = without(here);
        let p = plan_doc(&t, &theirs_doc_, &o);
        let (h, _) = apply_checked(&o, &p, &case);
        // Without tags the plug-ins are all there is to go by.
        if guessed() {
            continue;
        }
        assert_eq!(
            outcome_on(&p, &Unit::Devices),
            Some(Outcome::Conflict),
            "{case}: {:#?}",
            p.decisions
        );
        assert_eq!(plugins(h.doc(), strip), plugins(&o, strip), "{case}");
        for s in &was {
            assert_eq!(
                slot_points(h.doc(), seq, s.id),
                slot_points(&o, seq, s.id),
                "{case}"
            );
        }
    }
}

/// Both sides changed the list, so ours' stays; theirs' second slot of a
/// plug-in before the first does not take the first one's curve away.
#[test]
fn a_list_conflict_keeps_ours_curves() {
    for index in [0, 1] {
        let (doc, seq, strip) = with_settings(On::Bass, None, "BA");
        let t = trip(&doc, seq);
        let bass = lane(&doc, seq, "Bass").id;
        let theirs_doc_ = changed(&t.base_doc, |h| {
            let new = insert(h, strip, 'A');
            move_to(h, strip, new, index);
            curve_at(h, seq, bass, new, 0.75);
        });
        let o = changed(&t.base_doc, |h| {
            insert(h, strip, 'C');
        });
        let p = plan_doc(&t, &theirs_doc_, &o);
        assert_eq!(outcome_on(&p, &Unit::Devices), Some(Outcome::Conflict));
        let (h, _) = apply_checked(&o, &p, "BAC");
        assert_eq!(plugins(h.doc(), strip), plugins(&o, strip));
        for s in plugins(&o, strip) {
            assert_eq!(
                slot_points(h.doc(), seq, s.id),
                slot_points(&o, seq, s.id),
                "{index}"
            );
        }
    }
}

/// Two slots of one plug-in in another order are a changed list, on either
/// side: the plug-ins' names alone do not show it, the file's tags do.
#[test]
fn a_new_order_of_one_plugins_slots_is_a_change() {
    let (doc, seq, strip) = with_settings(On::Bass, None, "AA");
    let t = trip(&doc, seq);
    let was = plugins(&t.base_doc, strip);
    let swapped = changed(&t.base_doc, |h| move_to(h, strip, was[0].id, 1));
    let bypassed = changed(&t.base_doc, |h| bypass(h, was[0].id, true));

    // Theirs.
    let p = plan_doc(&t, &swapped, &t.base_doc);
    let (h, _) = apply_checked(&t.base_doc, &p, "theirs");
    if !guessed() {
        assert_eq!(outcome_on(&p, &Unit::Devices), Some(Outcome::Theirs));
        assert_eq!(p.decisions.len(), 1, "{:#?}", p.decisions);
        assert_eq!(
            plugins(h.doc(), strip),
            [was[1].clone(), was[0].clone()],
            "whole slots"
        );
        for s in &was {
            assert_eq!(
                slot_points(h.doc(), seq, s.id),
                slot_points(&t.base_doc, seq, s.id)
            );
        }
        merges_twice_to_nothing(&t, &swapped, h);
    }

    // Ours, while theirs bypasses the first.
    let p = plan_doc(&t, &bypassed, &swapped);
    let (h, _) = apply_checked(&swapped, &p, "ours");
    if !guessed() {
        assert_eq!(outcome_on(&p, &Unit::Devices), Some(Outcome::Ours));
        let first = PluginSlot {
            bypass: true,
            ..was[0].clone()
        };
        assert_eq!(plugins(h.doc(), strip), [was[1].clone(), first]);
    }

    // Both.
    let p = plan_doc(&t, &swapped, &swapped);
    let (h, _) = apply_checked(&swapped, &p, "both");
    if !guessed() {
        assert_eq!(to_json(h.doc()).unwrap(), to_json(&swapped).unwrap());
    }
}

/// Parameter 7 of `slot` learned from a knob.
fn learn_param(h: &mut History, slot: PluginInstanceId) {
    let map = LearnMap {
        source: LearnSource {
            port: "Knobs".into(),
            kind: LearnKind::Cc7 { channel: 0, cc: 7 },
        },
        target: AutomationTarget::PluginParam(slot, ParamId(7)),
        mode: LearnMode::Absolute,
        pickup: true,
    };
    run(h, Command::Settings(SettingsCmd::SetLearn { map }));
}

/// A small seeded generator (the same songs every run).
struct Seeded(u64);

impl Seeded {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        usize::try_from((z ^ (z >> 31)) % n as u64).unwrap()
    }
}

/// Up to three random list changes, a bypass and settings `tag`.
fn random_edits(h: &mut History, r: &mut Seeded, strip: StripId, lists: bool, tag: &str) {
    let (seq, bass) = {
        let (seq, s) = h.doc().sequences().iter().next().unwrap();
        (*seq, s.lanes.iter().find(|l| l.name == "Bass").unwrap().id)
    };
    for _ in 0..if lists { 1 + r.below(3) } else { 0 } {
        let now = plugins(h.doc(), strip);
        let all = h.doc().mixer().strip(strip).unwrap().inserts.len();
        match r.below(3) {
            0 if !now.is_empty() => {
                let slot = now[r.below(now.len())].id;
                delete_curves(h, seq, bass, slot);
                remove(h, slot);
            }
            1 if !now.is_empty() => {
                let slot = now[r.below(now.len())].id;
                move_to(h, strip, slot, r.below(all));
            }
            _ => {
                let slot = insert(h, strip, ['A', 'B'][r.below(2)]);
                h.capture_state(slot, format!("{tag} new").as_bytes())
                    .unwrap();
                move_to(h, strip, slot, r.below(all + 1));
            }
        }
    }
    for s in plugins(h.doc(), strip) {
        if r.below(4) == 0 {
            bypass(h, s.id, !s.bypass);
        }
        if r.below(4) == 0 {
            h.capture_state(s.id, format!("{tag} {}", s.id.0).as_bytes())
                .unwrap();
        }
    }
}

/// Random lists of two plug-ins, each there several times, changed on one
/// or both sides: every slot base, theirs and ours have merges by itself
/// and no curve stays without its slot; ours' list stays whole unless
/// theirs' lands, which is then in theirs' order.
#[test]
fn random_lists_of_doubled_plugins_merge_slot_by_slot() {
    let mut landed = 0;
    for case in 0..60 {
        let mut r = Seeded(case * 7919 + 5);
        let list: String = (0..2 + r.below(4))
            .map(|_| ['A', 'A', 'B', 'x'][r.below(4)])
            .collect();
        let (doc, seq, strip) = with_settings(On::Bass, None, &list);
        let t = trip(&doc, seq);
        let ours_lists = r.below(2) == 0;
        let there = changed(&t.base_doc, |h| {
            random_edits(h, &mut r, strip, true, "theirs")
        });
        let o = changed(&t.base_doc, |h| {
            random_edits(h, &mut r, strip, ours_lists, "ours")
        });
        let p = plan_doc(&t, &there, &o);
        let case = format!(
            "{case}: {list}, there {}, here {}",
            names(&there, strip),
            names(&o, strip)
        );
        let (h, _) = apply_checked(&o, &p, &case);
        let merged = h.doc();
        assert_eq!(builtins(merged, strip), builtins(&o, strip), "{case}");
        if guessed() {
            continue;
        }
        let ids = |d: &Document| -> Vec<PluginInstanceId> {
            plugins(d, strip).iter().map(|s| s.id).collect()
        };
        let known = |id: &PluginInstanceId| t.base_doc.plugin_slot(*id).is_some();
        let lands = outcome_on(&p, &Unit::Devices) == Some(Outcome::Theirs);
        if lands {
            landed += 1;
            assert_eq!(names(merged, strip), names(&there, strip), "{case}");
            for (now, want) in ids(merged).into_iter().zip(ids(&there)) {
                if known(&want) && o.plugin_slot(want).is_some() {
                    assert_eq!(now, want, "{case}");
                } else {
                    // Theirs' new one, or one of the same plug-in that no
                    // tag of theirs names.
                    assert!(!ids(&there).contains(&now) || !known(&now), "{case}");
                }
            }
        } else {
            assert_eq!(ids(merged), ids(&o), "{case}");
        }
        // A new slot there may stand for one theirs removed.
        let fresh = ids(&there).iter().any(|id| !known(id));
        for s in plugins(&o, strip) {
            let points = slot_points(merged, seq, s.id);
            let Some(now) = merged.plugin_slot(s.id) else {
                assert!(!known(&s.id) || there.plugin_slot(s.id).is_none(), "{case}");
                assert!(points.is_empty(), "{case}");
                continue;
            };
            assert_eq!(now.sidechain, s.sidechain, "{case}");
            if fresh && there.plugin_slot(s.id).is_none() {
                continue;
            }
            assert_eq!(points, slot_points(&o, seq, s.id), "{case}");
            // Three ways, each value by itself.
            let Some(b) = t.base_doc.plugin_slot(s.id) else {
                // One ours added may stand for one ours removed.
                continue;
            };
            let Some(th) = there.plugin_slot(s.id) else {
                assert_eq!(*now, s, "{case}");
                continue;
            };
            let want = if s.bypass == b.bypass { th } else { &s };
            assert_eq!(now.bypass, want.bypass, "{case}: {:?}", s.id);
            let (sb, st, so) = (
                settings(&t.base_doc, b),
                settings(&there, th),
                settings(&o, &s),
            );
            let want = if so == sb { st } else { so };
            assert_eq!(settings(merged, now), want, "{case}: {:?}", s.id);
        }
    }
    assert!(landed > 10 || guessed(), "{landed}");
}

/// Theirs puts an insert in the EQ slot and the EQ behind the inserts:
/// each moves whole. The first insert put in an empty EQ slot leaves the
/// order as it was, so the list is not changed and it stays an insert.
#[test]
fn an_insert_theirs_makes_the_eq_moves_whole() {
    for eq in [None, Some('E')] {
        let (doc, seq, strip) = with_settings(On::Bass, eq, "xAB");
        let t = trip(&doc, seq);
        let was = plugins(&t.base_doc, strip);
        let a = was[was.len() - 2].clone();
        let doc = changed(&t.base_doc, |h| learn_param(h, a.id));
        let theirs_doc_ = changed(&t.base_doc, |h| {
            if eq.is_some() {
                let index = usize::MAX;
                run(h, Command::Mixer(MixerCmd::EqToInsert { strip, index }));
            }
            run(h, Command::Mixer(MixerCmd::InsertToEq { slot: a.id }));
        });
        let p = plan_doc(&t, &theirs_doc_, &doc);
        let case = format!("{eq:?}");
        let (h, _) = apply_checked(&doc, &p, &case);
        assert_eq!(names(h.doc(), strip), names(&theirs_doc_, strip), "{case}");
        for s in &was {
            assert_eq!(h.doc().plugin_slot(s.id), Some(s), "{case}");
            assert_eq!(
                slot_points(h.doc(), seq, s.id),
                slot_points(&doc, seq, s.id),
                "{case}"
            );
        }
        assert_eq!(h.doc().settings().learn, doc.settings().learn, "{case}");
        if tagged() {
            let s = h.doc().mixer().strip(strip).unwrap();
            assert_eq!(s.eq.as_ref(), eq.map(|_| &a), "{case}");
        }
    }
}

/// A bus or an audio track theirs deleted takes its built-in effects with
/// it: the report and the preview name the strip. One without them adds no
/// line.
#[test]
fn deleted_strips_with_builtin_effects_are_named() {
    for (bus, held) in [(true, true), (true, false), (false, true), (false, false)] {
        let case = format!("bus {bus}, built-in {held}");
        let (doc, seq) = fixture();
        let reverb = ids(&trip(&doc, seq)).reverb;
        let keys = lane(&doc, seq, "Keys");
        let (keys, out) = (keys.id, keys.audio_out.expect("an output path"));
        let vox = doc.mixer().find_kind(StripKind::AudioPath(out)).unwrap();
        let gone = if bus { reverb } else { vox };
        let doc = changed(&doc, |h| {
            insert(h, gone, if held { 'x' } else { 'A' });
        });
        let name = doc.mixer().strip(gone).unwrap().name.clone();
        let t = trip(&doc, seq);
        let theirs_doc_ = changed(&t.base_doc, |h| {
            run(
                h,
                if bus {
                    Command::Mixer(MixerCmd::RemoveBus { strip: gone })
                } else {
                    Command::Lane(LaneCmd::Remove { seq, lane: keys })
                },
            )
        });
        let p = plan_doc(&t, &theirs_doc_, &t.base_doc);
        let (h, report) = apply_checked(&t.base_doc, &p, &case);
        assert!(h.doc().mixer().strip(gone).is_err(), "{case}");
        assert_eq!(has(&report, text::BUILTINS_GONE), held, "{case}");
        if held {
            assert_eq!(
                item(&report, ItemKind::Changed, text::BUILTINS_GONE).details,
                [if bus {
                    "Strip 'Reverb'".to_owned()
                } else {
                    format!("Strip '{name}' (track 'Keys')")
                }],
                "{case}"
            );
        }
    }
}

// ---------------------------------------------------------------- locked tracks

/// `doc` with the tracks `lanes` of `seq` locked.
fn locked(doc: &Document, seq: SeqId, lanes: &[LaneId]) -> Document {
    changed(doc, |h| {
        run(
            h,
            Command::Lane(LaneCmd::SetLocked {
                seq,
                lanes: lanes.to_vec(),
                locked: true,
            }),
        )
    })
}

/// The fixture with a region on Bass (at bar 2) and a level curve on Bass
/// and on Keys, and that region.
fn lock_fixture() -> (Document, SeqId, EventId) {
    let (doc, seq) = fixture();
    let mut at = None;
    let doc = changed(&doc, |h| {
        let media = *h.doc().media().keys().next().unwrap();
        let bass = lane(h.doc(), seq, "Bass").id;
        let r = h
            .execute(
                &Command::Event(EventCmd::Insert {
                    seq,
                    lane: bass,
                    events: vec![region(media, 2 * BAR)],
                }),
                &ViewFilter::default(),
            )
            .unwrap();
        at = Some(created(&r, |i| match i {
            AnyId::Event(e) => Some(*e),
            _ => None,
        }));
        for name in ["Bass", "Keys"] {
            level_curve(h, seq, name, &[(0, 0.5)]);
        }
    });
    (doc, seq, at.unwrap())
}

/// Points on track `name` for its instrument's level.
fn level_curve(h: &mut History, seq: SeqId, name: &str, points: &[(i64, f64)]) {
    let l = lane(h.doc(), seq, name);
    let (id, dest) = (l.id, l.midi_dest.unwrap());
    let strip = h
        .doc()
        .mixer()
        .strips()
        .values()
        .find(|s| s.kind == StripKind::Instrument(dest))
        .unwrap()
        .id;
    let events = points
        .iter()
        .map(|&(t, v)| {
            EventSpec::new(
                Tick(t),
                EventBody::automation(AutomationTarget::StripFader(strip), v),
            )
        })
        .collect();
    run(
        h,
        Command::Event(EventCmd::Insert {
            seq,
            lane: id,
            events,
        }),
    );
}

/// Theirs' changes to Bass and to Keys: a note, a name, a moved region
/// and a curve.
fn bass_and_keys_changed(t: &Trip, bass_region: EventId) -> Document {
    let [_, second] = keys_regions(&t.base_doc, t.seq);
    let moved = moved(t, &[bass_region, second], Q / 2);
    changed(&moved, |h| {
        for (name, to) in [("Bass", "Low"), ("Keys", "Piano")] {
            let id = lane(h.doc(), t.seq, name).id;
            add_note(h, t.seq, id, 6 * BAR, 50);
            level_curve(h, t.seq, name, &[(BAR, 0.25)]);
            run(
                h,
                Command::Lane(LaneCmd::Rename {
                    seq: t.seq,
                    lane: id,
                    name: to.into(),
                }),
            );
        }
    })
}

/// A locked track keeps everything of ours, whether ours changed it too (a
/// take otherwise) or theirs deleted it; Keys has theirs' changes.
#[test]
fn a_locked_track_keeps_ours() {
    let (doc, seq, bass_region) = lock_fixture();
    let t = trip(&doc, seq);
    let bass_before = lane(&t.base_doc, seq, "Bass");
    let keys_before = lane(&t.base_doc, seq, "Keys");
    let (bass, keys) = (bass_before.id, keys_before.id);
    let notes = bass_before.active().unwrap().events.values();
    let note = notes
        .filter(|e| matches!(e.body, EventBody::Note { .. }))
        .map(|e| e.id)
        .next()
        .unwrap();
    let theirs_ = bass_and_keys_changed(&t, bass_region);
    let edited = changed(&t.base_doc, |h| {
        set_pitch(h, note, 38);
        run(
            h,
            Command::Event(EventCmd::Move {
                events: vec![bass_region],
                delta: Tick(Q),
                to_lane: None,
            }),
        );
    });
    let deleted = changed(&theirs_, |h| {
        run(h, Command::Lane(LaneCmd::Remove { seq, lane: bass }));
        // Without tags only the name still finds it.
        run(
            h,
            Command::Lane(LaneCmd::Rename {
                seq,
                lane: keys,
                name: "Keys".into(),
            }),
        );
    });
    for (what, ours, theirs_, name) in [
        ("only theirs", &t.base_doc, &theirs_, "Piano"),
        ("both", &edited, &theirs_, "Piano"),
        ("deleted there", &t.base_doc, &deleted, "Keys"),
    ] {
        let ours = locked(ours, seq, &[bass]);
        let p = plan_doc(&t, theirs_, &ours);
        let (h, report) = apply_on(&ours, &p);
        let now = h.doc().lane(seq, bass).unwrap();
        assert_eq!(now, ours.lane(seq, bass).unwrap(), "{what}");
        assert!(!has(&report, CONFLICT_TAKE), "{what}: {:#?}", report.items);
        assert!(!has(&report, text::TAKE_PARTS), "{what}");

        let keys = h.doc().lane(seq, keys).unwrap();
        // Its audio part's name in the file ("Piano audio") lands last: a
        // fault, in docs/feature-backlog.md.
        assert!(keys.name.starts_with(name), "{what}: {}", keys.name);
        assert!(notes_of(keys).contains(&(6 * BAR, 50)), "{what}");
        assert_ne!(
            keys_regions_of(keys),
            keys_regions_of(keys_before),
            "{what}"
        );
        let points = |l: &Lane| {
            let e = l.active().unwrap().events.values();
            e.filter(|e| matches!(e.body, EventBody::Automation { .. }))
                .count()
        };
        assert_eq!(points(keys), 2, "{what}");
        assert!(rules::validate(h.doc()).is_empty());
    }
}

/// The ticks of `l`'s regions.
fn keys_regions_of(l: &Lane) -> Vec<i64> {
    let e = l.active().unwrap().events.values();
    e.filter(|e| matches!(e.body, EventBody::AudioRegion { .. }))
        .map(|e| e.tick.0)
        .collect()
}

/// Theirs' tempo may shorten or remove a crossfade on a locked track, as
/// setting the tempo here does: no reason to refuse the merge.
#[test]
fn a_tempo_from_the_file_settles_a_locked_crossfade() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let i = ids(&t);
    let ours = locked(&t.base_doc, seq, &[i.keys]);
    for bpm in [450.0, 600.0, 20.0] {
        let path = return_file(&t, strip(), |p, _| {
            p.tempo.as_mut().expect("a tempo").value = Some(bpm);
        });
        let p = plan_of(&t, &path, &ours);
        let (h, _) = apply_on(&ours, &p);
        let tempo = h.doc().sequence(seq).unwrap().tempo.clone();
        assert_ne!(tempo, ours.sequence(seq).unwrap().tempo);
        let by_hand = changed(&ours, |h| {
            run(h, Command::Sequence(SequenceCmd::SetTempo { seq, tempo }))
        });
        assert_eq!(
            h.doc().lane(seq, i.keys).unwrap(),
            by_hand.lane(seq, i.keys).unwrap(),
            "{bpm}"
        );
    }
}

/// What a merge says when it would change a locked track inside "Riff".
const RIFF_LOCKED: &str = "The other DAW changed \u{201c}Riff\u{201d}, which has a locked track. \
     Unlock it and merge again.";

/// An edit theirs made inside a use goes into the used sequence; a track
/// locked there refuses the whole merge, in the preview too, and the song is
/// as it was. Whether Riff's length is its own or its notes'.
#[test]
fn a_locked_track_inside_a_shared_sequence_refuses_the_merge() {
    let (doc, seq) = fixture();
    let open_ended = changed(&doc, |h| {
        let riff = seq_named(h.doc(), "Riff");
        run(
            h,
            Command::Sequence(SequenceCmd::SetLength {
                seq: riff,
                length: SeqLength::Derived,
            }),
        );
    });
    for doc in [doc, open_ended] {
        let t = trip(&doc, seq);
        let riff = seq_named(&t.base_doc, "Riff");
        let inner = t.base_doc.sequence(riff).unwrap().lanes[0].id;
        let theirs_ = changed(&t.base_doc, |h| move_riff_note(h, riff, 0, Q / 2));
        let ours = locked(&t.base_doc, riff, &[inner]);
        let e = plan(
            t.snapshot.clone(),
            theirs_doc(&t, &theirs_),
            &ours,
            chosen(),
            &never(),
        )
        .err()
        .expect("the preview refuses");
        assert_eq!(e.to_string(), RIFF_LOCKED);

        // Locked after the preview.
        let p = plan_doc(&t, &theirs_, &t.base_doc);
        let mut h = History::new(ours.clone());
        h.begin(LABEL).unwrap();
        let e = apply_merge(&mut h, &p, DATE, &mut Report::default()).unwrap_err();
        assert_eq!(e.to_string(), RIFF_LOCKED);
        h.abort().unwrap();
        assert_eq!(to_json(h.doc()).unwrap(), to_json(&ours).unwrap());
        assert_eq!(h.undo_depth(), 0);
    }
}

/// Theirs edited one of two uses of a sequence with a locked track: the
/// private copy made for that use takes the edit and is locked as well, and
/// the sequence stays as it is.
#[test]
fn a_private_copy_of_a_locked_track_takes_the_edit() {
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let riff = seq_named(&t.base_doc, "Riff");
    let inner = t.base_doc.sequence(riff).unwrap().lanes[0].id;
    let theirs_ = changed(&t.base_doc, |h| {
        let (u, _, _) = uses_on(h.doc(), seq, "Bass")[1];
        run(
            h,
            Command::Reference(ReferenceCmd::MakePrivateCopy { event: u }),
        );
        let copy = seq_named(h.doc(), "Riff (copy)");
        move_riff_note(h, copy, 1, Q / 2);
    });
    let ours = locked(&t.base_doc, riff, &[inner]);
    let p = plan_doc(&t, &theirs_, &ours);
    let (h, report) = apply_on(&ours, &p);
    preview_lists_them(&p, &report);
    let copy = uses_on(h.doc(), seq, "Bass")[1].2;
    assert_ne!(copy, riff);
    assert_eq!(seq_keys(h.doc(), copy), [(0, 40), (Q + Q / 2, 43)]);
    assert!(h.doc().sequence(copy).unwrap().lanes[0].locked);
    assert_eq!(
        h.doc().sequence(riff).unwrap(),
        ours.sequence(riff).unwrap()
    );
    merges_twice_to_nothing(&t, &theirs_, h);
}

/// Reading a song unmutes its regions on a copy; a lock on a muted region's
/// track is no reason to refuse a merge that leaves the track alone.
#[test]
fn a_muted_region_on_a_locked_track_does_not_stop_a_merge() {
    let (doc, seq) = fixture();
    let doc = changed(&doc, |h| {
        let [_, second] = keys_regions(h.doc(), seq);
        run(
            h,
            Command::Event(EventCmd::SetMute {
                events: vec![second],
                mute: true,
            }),
        );
    });
    let t = trip(&doc, seq);
    let i = ids(&t);
    let theirs_ = changed(&t.base_doc, |h| add_note(h, seq, i.bass, 6 * BAR, 50));
    let ours = locked(&t.base_doc, seq, &[i.keys]);
    let (h, _) = apply_on(&ours, &plan_doc(&t, &theirs_, &ours));
    let bass = h.doc().lane(seq, i.bass).unwrap();
    assert!(notes_of(bass).contains(&(6 * BAR, 50)));
    assert_eq!(
        h.doc().lane(seq, i.keys).unwrap(),
        ours.lane(seq, i.keys).unwrap()
    );
}

/// Bass's sends by target, in order.
fn targets_of(doc: &Document, strip: StripId) -> Vec<StripId> {
    let s = doc.mixer().strip(strip).unwrap();
    s.sends.iter().map(|s| s.target).collect()
}

/// Theirs removed a send, or its bus. That would delete the points on it and
/// renumber those on the strip's later sends; when a locked track holds one,
/// in any sequence and take, the send and the bus stay and are listed, and
/// the rest merges. The first send is to Reverb, the second to Room.
#[test]
fn a_send_or_bus_a_locked_track_automates_is_kept() {
    let (doc, seq) = fixture();
    let doc = changed(&doc, |h| {
        let mut strips = h.doc().mixer().strips().values();
        let reverb = strips.find(|s| s.name == "Reverb").unwrap().id;
        let dest = lane(h.doc(), seq, "Bass").midi_dest.unwrap();
        let mixer = h.doc().mixer();
        let bass = mixer.find_kind(StripKind::Instrument(dest)).unwrap();
        assert_eq!(targets_of(h.doc(), bass), [reverb]);
        let add = MixerCmd::AddBus {
            name: "Room".into(),
            index: None,
        };
        let r = h.execute(&Command::Mixer(add), &ViewFilter::default());
        let room = created(&r.unwrap(), |i| match i {
            AnyId::Strip(s) => Some(*s),
            _ => None,
        });
        let send = AuxSend::new(room);
        run(h, Command::Mixer(MixerCmd::AddSend { strip: bass, send }));
    });
    let t = trip(&doc, seq);
    let i = ids(&t);
    let strip = i.bass_strip;
    let riff = seq_named(&t.base_doc, "Riff");
    let inner = t.base_doc.sequence(riff).unwrap().lanes[0].id;
    let both = targets_of(&t.base_doc, strip);
    let (reverb, room) = (both[0], both[1]);

    // Which track holds points on which send, in the active take or not.
    let holders = [
        ("Bass", seq, i.bass, 0, true),
        ("Bass", seq, i.bass, 1, true),
        ("Bass", seq, i.bass, 0, false),
        ("Keys", seq, i.keys, 0, true),
        ("Riff", riff, inner, 0, true),
    ];
    for (name, on, held, index, active) in holders {
        let ours = changed(&t.base_doc, |h| {
            let take = h.doc().lane(on, held).unwrap().active_take;
            if !active {
                let name = "Other".into();
                let add = LaneCmd::AddTake {
                    seq: on,
                    lane: held,
                    name,
                };
                run(h, Command::Lane(add));
            }
            send_curve(h, on, held, strip, index);
            let lane = held;
            run(
                h,
                Command::Lane(LaneCmd::SetActiveTake {
                    seq: on,
                    lane,
                    take,
                }),
            );
        });
        let ours = locked(&ours, on, &[held]);
        for bus in [false, true] {
            let what = format!("{name}, send {index}, active {active}, bus {bus}");
            let theirs_ = changed(&t.base_doc, |h| {
                run(
                    h,
                    Command::Mixer(if bus {
                        MixerCmd::RemoveBus { strip: reverb }
                    } else {
                        MixerCmd::RemoveSend { strip, index: 0 }
                    }),
                );
                let pan = MixerCmd::SetPan { strip, pan: 0.5 };
                run(h, Command::Mixer(pan));
            });
            let mut want = vec![format!(
                "Strip 'Bass': send to 'Reverb' ({name} is locked): \
                 here \u{2212}10.0 dB, there none"
            )];
            if bus {
                want.push(format!(
                    "Bus 'Reverb': deleted in the other DAW ({name} is locked)"
                ));
            }
            let p = plan_doc(&t, &theirs_, &ours);
            let mut lines = details(&p.report, ItemKind::Conflict, NOT_APPLIED);
            lines.sort_by_key(|l| l.starts_with("Bus"));
            assert_eq!(lines, want, "{what}");
            assert_eq!(p.preview.removed, 0, "{what}");
            assert_eq!(p.preview.conflicts as usize, want.len(), "{what}");

            let (h, _) = apply_on(&ours, &p);
            assert_eq!(targets_of(h.doc(), strip), both, "{what}");
            assert!(has_bus(h.doc(), "Reverb"), "{what}");
            assert_eq!(
                h.doc().lane(on, held).unwrap(),
                ours.lane(on, held).unwrap(),
                "{what}"
            );
            let pan = h.doc().mixer().strip(strip).unwrap().pan;
            assert!((pan - 0.5).abs() < 1e-6, "{what}: {pan}");
            assert!(rules::validate(h.doc()).is_empty(), "{what}");

            // Merging it again changes nothing.
            let json = to_json(h.doc()).unwrap();
            let again = plan_doc(&t, &theirs_, h.doc());
            let (h, _) = apply_history(h, &again, DATE);
            assert_eq!(to_json(h.doc()).unwrap(), json, "{what}");
        }
    }

    // Points on an earlier send are not touched: the later one goes.
    let ours = changed(&t.base_doc, |h| send_curve(h, seq, i.bass, strip, 0));
    let ours = locked(&ours, seq, &[i.bass]);
    let theirs_ = changed(&t.base_doc, |h| {
        run(h, Command::Mixer(MixerCmd::RemoveBus { strip: room }));
    });
    let p = plan_doc(&t, &theirs_, &ours);
    assert!(!has(&p.report, NOT_APPLIED), "{:#?}", p.report.items);
    let (h, _) = apply_on(&ours, &p);
    assert_eq!(targets_of(h.doc(), strip), [reverb]);
    assert_eq!(
        h.doc().lane(seq, i.bass).unwrap(),
        ours.lane(seq, i.bass).unwrap()
    );
}

// ------------------------------------------------- patterns

/// A row of quarters on `note`: `x` a hit, `.` off.
fn pattern_row(note: u8, steps: &str) -> StepRow {
    let step = |c| Step {
        velocity: if c == 'x' { NEW_HIT } else { 0 },
        repeats: 1,
    };
    StepRow {
        id: StepRowId(u64::from(note)),
        name: format!("Row {note}"),
        note,
        dest: None,
        mute: false,
        size: StepSize::Quarter,
        hit_len: 50,
        steps: steps.chars().map(step).collect(),
    }
}

/// Region "Beat" of one bar at `tick` with the pattern `rows`.
fn pattern_spec(tick: i64, rows: Vec<StepRow>) -> EventSpec {
    let pattern = StepPattern {
        phase: Tick(0),
        swing: 50,
        rows,
    };
    let body = EventBody::MidiRegion {
        length: Tick(BAR),
        name: Some("Beat".into()),
        loop_count: LoopCount::Count(1),
        fill_cap: None,
        pattern: Some(Arc::new(pattern)),
    };
    EventSpec::new(Tick(tick), body)
}

fn beat_rows() -> Vec<StepRow> {
    vec![pattern_row(36, "x.x."), pattern_row(42, "xxxx")]
}

fn insert_events(h: &mut History, seq: SeqId, lane: LaneId, specs: Vec<EventSpec>) {
    let events = specs;
    run(h, Command::Event(EventCmd::Insert { seq, lane, events }));
}

/// The song with track "Loop": a note at tick 0 and pattern "Beat" at
/// bar 2, then `more`.
fn with_pattern(more: impl FnOnce(&mut History, SeqId, LaneId)) -> (Document, SeqId) {
    with_loop_track(&[(0, 60)], |h, seq, lane| {
        insert_events(h, seq, lane, vec![pattern_spec(BAR, beat_rows())]);
        more(h, seq, lane);
    })
}

/// The song with track "Loop": a note at tick 0, and at bar 2 a use of
/// "Groove", which holds pattern "Beat".
fn with_pattern_in_a_use() -> (Document, SeqId) {
    with_loop_track(&[(0, 60)], |h, seq, lane| {
        let new = SequenceCmd::New {
            name: "Groove".into(),
        };
        let r = h
            .execute(&Command::Sequence(new), &ViewFilter::default())
            .unwrap();
        let groove = created(&r, |id| match id {
            AnyId::Seq(s) => Some(*s),
            _ => None,
        });
        let inner = h.doc().sequence(groove).unwrap().lanes.front().unwrap().id;
        insert_events(h, groove, inner, vec![pattern_spec(0, beat_rows())]);
        let body = EventBody::Reference {
            seq: groove,
            length: None,
            loop_count: LoopCount::Count(1),
            transpose: 0,
        };
        insert_events(h, seq, lane, vec![EventSpec::new(Tick(BAR), body)]);
    })
}

/// Every pattern of `doc`, in every sequence and take: its whole event.
fn patterns(doc: &Document) -> Vec<core_model::event::Event> {
    let lanes = doc.sequences().values().flat_map(|s| s.lanes.iter());
    let takes = lanes.flat_map(|l| l.takes.iter());
    let events = takes.flat_map(|t| t.events.values());
    events.filter(|e| e.pattern().is_some()).cloned().collect()
}

/// `edit` made to the file of `doc`, merged into `doc`: every pattern is
/// as before, the undo restores the project, and the same file merged
/// again leaves the patterns alone too and adds no take.
fn merged_beside_patterns(
    (doc, seq): (Document, SeqId),
    edit: impl FnOnce(&mut DpProject),
) -> (History, Report, MergePlan) {
    let before = patterns(&doc);
    assert!(!before.is_empty());
    let t = trip(&doc, seq);
    let path = return_file(&t, strip(), |p, _| edit(p));
    let p = plan_of(&t, &path, &doc);
    let (mut h, report) = apply_on(&doc, &p);
    assert_eq!(patterns(h.doc()), before, "{:#?}", p.decisions);
    assert!(rules::validate(h.doc()).is_empty());

    let takes = |d: &Document| -> usize {
        let lanes = &d.sequence(seq).unwrap().lanes;
        lanes.iter().map(|l| l.takes.len()).sum()
    };
    let again = plan_of(&t, &path, h.doc());
    let (twice, _) = apply_on(h.doc(), &again);
    assert_eq!(patterns(twice.doc()), before, "merged twice");
    assert_eq!(takes(twice.doc()), takes(h.doc()), "merged twice");

    if h.undo_depth() > 0 {
        h.undo().unwrap();
        assert_eq!(to_json(h.doc()).unwrap(), to_json(&doc).unwrap());
        h.redo().unwrap();
    }
    (h, report, p)
}

const PATTERN_TAKE: &str =
    "Loop: take \u{201c}Returned 2026-11-13\u{201d} (the track plays with a pattern)";

/// Track "Loop" plays what it played in `doc`, and theirs' version is the
/// take "Returned …", listed with the reason as changed there only.
/// Returns the take's notes.
fn kept_with_a_take(h: &History, report: &Report, doc: &Document, seq: SeqId) -> Vec<(i64, u8)> {
    kept_with_a_take_under(THEIRS_TAKE, h, report, doc, seq)
}

/// [`kept_with_a_take`], listed under `heading` and not under the other one.
fn kept_with_a_take_under(
    heading: &str,
    h: &History,
    report: &Report,
    doc: &Document,
    seq: SeqId,
) -> Vec<(i64, u8)> {
    let (was, now) = (lane(doc, seq, "Loop"), lane(h.doc(), seq, "Loop"));
    assert_eq!(now.active_take, was.active_take);
    assert_eq!(now.active(), was.active());
    assert_eq!(details(report, ItemKind::Conflict, heading), [PATTERN_TAKE]);
    let headings = [CONFLICT_TAKE, THEIRS_TAKE];
    let listed = |i: &&core_io::report::Item| headings.contains(&i.what.as_str());
    assert_eq!(report.items.iter().filter(listed).count(), 1);
    let events = &take(now, "Returned 2026-11-13").events;
    assert!(events.values().all(|e| e.pattern().is_none()));
    let mut notes: Vec<(i64, u8)> = events
        .values()
        .filter_map(|e| match e.body {
            EventBody::Note { pitch, .. } => Some((e.tick.0, pitch)),
            _ => None,
        })
        .collect();
    notes.sort_unstable();
    notes
}

/// The clip "Beat" of the file's track "Loop".
fn beat_clip(p: &mut DpProject) -> &mut DpClip {
    let id = track_id(p, "Loop");
    clips(p, &id)
        .iter_mut()
        .find(|c| c.time == 4.0)
        .expect("the pattern's clip")
}

fn clip_notes(c: &mut DpClip) -> &mut Vec<DpNote> {
    match c.content.as_deref_mut() {
        Some(DpTimeline::Notes(n)) => &mut n.notes,
        other => panic!("not notes: {other:?}"),
    }
}

/// What "Loop" plays in the song: its note and the pattern's hits.
const BEAT: [(i64, u8); 7] = [
    (0, 60),
    (BAR, 36),
    (BAR, 42),
    (BAR + Q, 42),
    (BAR + 2 * Q, 36),
    (BAR + 2 * Q, 42),
    (BAR + 3 * Q, 42),
];

#[test]
fn an_unchanged_song_merges_to_the_same_song() {
    let region = |h: &History, seq, lane| {
        let take = h.doc().lane(seq, lane).unwrap().active().unwrap();
        let mut all = take.events.values();
        all.find(|e| e.pattern().is_some()).unwrap().id
    };
    let muted = with_pattern(|h, seq, lane| {
        let events = vec![region(h, seq, lane)];
        run(h, Command::Event(EventCmd::SetMute { events, mute: true }));
    });
    let looped = with_pattern(|h, seq, lane| {
        let regions = vec![region(h, seq, lane)];
        let loop_count = LoopCount::Count(3);
        run(
            h,
            Command::Region(RegionCmd::SetLoop {
                regions,
                loop_count,
            }),
        );
    });
    let quantized = with_pattern(|h, seq, lane| {
        let quantize = Some(QuantizeSpec::grid(Tick(BAR), 100));
        run(
            h,
            Command::Lane(LaneCmd::SetPlayQuantize {
                seq,
                lane,
                quantize,
            }),
        );
    });
    let silent = with_loop_track(&[(0, 60)], |h, seq, lane| {
        let mut rows = beat_rows();
        rows.iter_mut().for_each(|r| r.mute = true);
        insert_events(h, seq, lane, vec![pattern_spec(BAR, rows)]);
    });
    let songs = [
        with_pattern(|_, _, _| {}),
        muted,
        looped,
        quantized,
        silent,
        with_pattern_in_a_use(),
    ];
    for (n, (doc, seq)) in songs.into_iter().enumerate() {
        let t = trip(&doc, seq);
        let path = return_file(&t, strip(), |_, _| {});
        let p = plan_of(&t, &path, &doc);
        assert_eq!(summary(&p.preview), NOTHING, "song {n}: {:#?}", p.decisions);
        let (h, _) = apply_on(&doc, &p);
        assert_eq!(h.undo_depth(), 0, "song {n}");
        assert_eq!(to_json(h.doc()).unwrap(), to_json(&doc).unwrap());
    }
}

#[test]
fn their_edits_on_a_pattern_track_become_a_take() {
    for song in [with_pattern(|_, _, _| {}), with_pattern_in_a_use()] {
        let (doc, seq) = song.clone();
        let (h, report, p) = merged_beside_patterns(song, |p| {
            let notes = clip_notes(beat_clip(p));
            notes[0].key = 50;
            notes.last_mut().unwrap().key = 51;
        });
        let notes = p.decisions.iter().find(|d| d.unit == Unit::Notes).unwrap();
        assert_eq!(notes.outcome, Outcome::Conflict);
        assert_eq!(
            notes.what,
            "Track 'Loop': notes, changed only in the other DAW (the track plays with a pattern)"
        );
        assert_eq!(p.preview.conflict_lines, std::slice::from_ref(&notes.what));
        assert_eq!(p.preview.applied, 0);
        let theirs = kept_with_a_take(&h, &report, &doc, seq);
        assert_eq!(theirs.len(), BEAT.len());
        assert!(theirs.contains(&(BAR, 50)) && theirs.contains(&(BAR + 3 * Q, 51)));
    }
}

/// `edit` made to the file of `doc`, merged into `ours`.
fn merged_into(
    doc: &Document,
    seq: SeqId,
    ours: &Document,
    edit: impl FnOnce(&mut DpProject),
) -> (History, Report, MergePlan) {
    let t = trip(doc, seq);
    let path = return_file(&t, strip(), |p, _| edit(p));
    let p = plan_of(&t, &path, ours);
    let (h, report) = apply_on(ours, &p);
    (h, report, p)
}

/// The report says that the track was changed here too, so the take lacks
/// those changes: a note added here beside the pattern, or the pattern
/// itself changed.
#[test]
fn a_pattern_track_changed_on_both_sides_says_so() {
    let (doc, seq) = with_pattern(|_, _, _| {});
    let id = lane(&doc, seq, "Loop").id;
    let mut with_a_note = History::new(doc.clone());
    add_note(&mut with_a_note, seq, id, 4 * BAR, 62);
    let mut with_a_pattern = History::new(doc.clone());
    let more = pattern_spec(5 * BAR, beat_rows());
    insert_events(&mut with_a_pattern, seq, id, vec![more]);
    for ours in [with_a_note.doc(), with_a_pattern.doc()] {
        let (h, report, p) = merged_into(&doc, seq, ours, |p| {
            clip_notes(beat_clip(p))[0].key = 50;
        });
        assert_eq!(patterns(h.doc()), patterns(ours));
        assert_eq!(
            p.preview.conflict_lines,
            ["Track 'Loop': notes (the track plays with a pattern)"]
        );
        let theirs = kept_with_a_take_under(CONFLICT_TAKE, &h, &report, ours, seq);
        assert_eq!(theirs.len(), BEAT.len(), "without what was added here");
    }
}

/// Theirs changed the notes of a split track and ours its audio: the track
/// was changed here too.
#[test]
fn a_split_track_changed_here_in_its_other_half_says_so() {
    let (doc, seq) = with_pattern(|_, _, _| {});
    let id = lane(&doc, seq, "Loop").id;
    let doc = with_audio(&doc, seq, id, 0);
    let ours = with_audio(&doc, seq, id, 4 * BAR);
    let (h, report, p) = merged_into(&doc, seq, &ours, |p| {
        clip_notes(beat_clip(p))[0].key = 50;
    });
    assert_eq!(
        p.preview.conflict_lines,
        ["Track 'Loop': notes, changed only in the other DAW (the track plays with a pattern)"]
    );
    kept_with_a_take_under(CONFLICT_TAKE, &h, &report, &ours, seq);
}

#[test]
fn their_deleted_clip_does_not_delete_a_pattern() {
    for song in [with_pattern(|_, _, _| {}), with_pattern_in_a_use()] {
        let (doc, seq) = song.clone();
        let (h, report, _) = merged_beside_patterns(song, |p| {
            let id = track_id(p, "Loop");
            clips(p, &id).retain(|c| c.time != 4.0);
        });
        let theirs = kept_with_a_take(&h, &report, &doc, seq);
        assert_eq!(theirs, [(0, 60)]);
    }
}

#[test]
fn new_notes_never_go_into_a_pattern() {
    // One in the pattern's clip, and one in a second clip with the
    // pattern's exact window.
    let song = with_pattern(|_, _, _| {});
    let (doc, seq) = song.clone();
    let (h, report, _) = merged_beside_patterns(song, |p| {
        let mut new = beat_clip(p).clone();
        let notes = clip_notes(beat_clip(p));
        let mut one = notes[0].clone();
        (one.time, one.key) = (1.5, 70);
        notes.push(one.clone());
        one.key = 71;
        *clip_notes(&mut new) = vec![one];
        let id = track_id(p, "Loop");
        clips(p, &id).push(new);
    });
    let theirs = kept_with_a_take(&h, &report, &doc, seq);
    let at = BAR + Q + Q / 2;
    assert!(theirs.contains(&(at, 70)) && theirs.contains(&(at, 71)));
    assert_eq!(theirs.len(), BEAT.len() + 2);
}

#[test]
fn another_tracks_edits_still_merge() {
    let song = with_pattern(|_, _, _| {});
    let seq = song.1;
    let (h, report, p) = merged_beside_patterns(song, |p| {
        first_note(p, "t0").key = 38;
        set_db(p, "c1", -3.0);
    });
    assert_eq!(p.preview.conflicts, 0, "{:#?}", report.items);
    assert_eq!(p.preview.applied, 2);
    assert!(notes_of(lane(h.doc(), seq, "Bass")).contains(&(0, 38)));
    assert_eq!(lane(h.doc(), seq, "Loop").takes.len(), 1);
}

/// Whatever else the other program does to a pattern's clip.
#[test]
fn no_change_to_a_patterns_clip_changes_the_pattern() {
    let song = || with_pattern(|_, _, _| {});
    let (doc, seq) = song();

    // Moved a bar later.
    let (h, report, _) = merged_beside_patterns(song(), |p| beat_clip(p).time = 8.0);
    let theirs = kept_with_a_take(&h, &report, &doc, seq);
    let moved: Vec<(i64, u8)> = BEAT
        .iter()
        .map(|&(t, k)| (if t == 0 { 0 } else { t + BAR }, k))
        .collect();
    assert_eq!(theirs, moved);

    // Looped: played twice.
    let (h, report, _) = merged_beside_patterns(song(), |p| {
        let c = beat_clip(p);
        c.duration = Some(8.0);
        (c.play_start, c.play_stop) = (Some(0.0), None);
        (c.loop_start, c.loop_end) = (Some(0.0), Some(4.0));
    });
    kept_with_a_take(&h, &report, &doc, seq);

    // Disabled: nothing of it plays.
    let (h, report, _) = merged_beside_patterns(song(), |p| beat_clip(p).enable = Some(false));
    kept_with_a_take(&h, &report, &doc, seq);

    // Renamed, and cut in two at its middle: the notes are the same, so
    // there is nothing to merge.
    let edits: [fn(&mut DpProject); 2] = [
        |p| beat_clip(p).named.name = Some("Other".into()),
        |p| {
            let mut second = beat_clip(p).clone();
            let first = beat_clip(p);
            (first.duration, first.play_stop) = (Some(2.0), None);
            clip_notes(first).retain(|n| n.time < 2.0);
            (second.time, second.duration, second.play_stop) = (6.0, Some(2.0), None);
            let late = clip_notes(&mut second);
            late.retain(|n| n.time >= 2.0);
            late.iter_mut().for_each(|n| n.time -= 2.0);
            let id = track_id(p, "Loop");
            clips(p, &id).push(second);
        },
    ];
    for edit in edits {
        let (h, _, p) = merged_beside_patterns(song(), edit);
        assert_eq!(summary(&p.preview), NOTHING, "{:#?}", p.decisions);
        assert_eq!(h.undo_depth(), 0);
    }
}

/// Ruling 7 empties a track the other program deleted when it holds what
/// the file cannot carry: of all but its patterns.
#[test]
fn their_deleted_track_keeps_its_patterns() {
    for song in [with_pattern(|_, _, _| {}), with_pattern_in_a_use()] {
        let (doc, seq) = song.clone();
        let (h, report, _) = merged_beside_patterns(song, |p| {
            let id = track_id(p, "Loop");
            remove_track(p, &id);
        });
        assert_eq!(
            details(&report, ItemKind::Conflict, KEPT_EMPTY),
            ["Track 'Loop' (its patterns stay)"]
        );
        let l = lane(h.doc(), seq, "Loop");
        assert_eq!(notes_of(l), [], "the ordinary note is gone");
        let was = lane(&doc, seq, "Loop").active().unwrap();
        let now = l.active().unwrap();
        assert_eq!(now.events.len(), 1);
        assert!(
            now.events
                .values()
                .all(|e| was.events.values().any(|w| w == e))
        );
        assert_eq!(l.midi_dest, lane(&doc, seq, "Loop").midi_dest);
    }
}

#[test]
fn their_copied_or_moved_track_leaves_the_pattern() {
    use core_io::dawproject::DpStructureItem;
    let song = || with_pattern(|_, _, _| {});
    let seq = song().1;
    // The tracks in the opposite order.
    let (h, report, p) = merged_beside_patterns(song(), |p| p.structure.reverse());
    assert_eq!(p.preview.conflicts, 0, "{:#?}", report.items);
    assert_eq!(lane(h.doc(), seq, "Loop").takes.len(), 1);

    // A copy of the track, with IDs of its own.
    let (h, _, _) = merged_beside_patterns(song(), |p| {
        let id = track_id(p, "Loop");
        let mut copy = tracks(p)
            .find(|t| t.named.id.as_deref() == Some(&id))
            .unwrap()
            .clone();
        copy.named.id = Some("copy".into());
        copy.named.name = Some("Loop copy".into());
        copy.named.comment = None;
        copy.channel = None;
        p.structure.push(DpStructureItem::Track(copy));
        let lanes = p.arrangement.as_mut().unwrap().lanes.as_mut().unwrap();
        let mut mine = lanes
            .items
            .iter()
            .find_map(|i| match i {
                DpTimeline::Lanes(l) if l.head.track.as_deref() == Some(&id) => Some(l.clone()),
                _ => None,
            })
            .unwrap();
        mine.head.track = Some("copy".into());
        mine.items.retain(|i| matches!(i, DpTimeline::Clips(_)));
        lanes.items.push(DpTimeline::Lanes(mine));
    });
    // In a file without tags each clip comes in as a use, so: as it plays.
    let played = projection(h.doc(), seq).unwrap();
    let copy = played.tracks.iter().find(|t| t.name == "Loop copy");
    let notes = copy.unwrap().notes_played.iter();
    let mut copied: Vec<(i64, u8)> = notes.map(|n| (n.tick, n.pitch)).collect();
    copied.sort_unstable();
    assert_eq!(copied, BEAT, "the copy has the notes");
    assert_eq!(lane(h.doc(), seq, "Loop").takes.len(), 1);
}

/// The track's automation cannot be edited either: it is listed with the
/// reason.
#[test]
fn their_automation_on_a_pattern_track_is_listed() {
    let (doc, seq) = with_pattern(|h, seq, lane| {
        let dest = h.doc().lane(seq, lane).unwrap().midi_dest.unwrap();
        let mixer = h.doc().mixer();
        let strip = mixer.find_kind(StripKind::Instrument(dest)).unwrap();
        let point = |tick, value| {
            let target = AutomationTarget::StripFader(strip);
            EventSpec::new(Tick(tick), EventBody::automation(target, value))
        };
        insert_events(h, seq, lane, vec![point(0, 0.5), point(BAR, 0.7)]);
    });
    let t = trip(&doc, seq);
    let theirs = changed(&doc, |h| {
        let take = lane(h.doc(), seq, "Loop").active().unwrap();
        let mut all = take.events.values();
        let last = all
            .rfind(|e| matches!(e.body, EventBody::Automation { .. }))
            .unwrap()
            .id;
        let events = vec![last];
        run(h, Command::Event(EventCmd::Delete { events }));
    });
    let p = plan_doc(&t, &theirs, &doc);
    let (h, report) = apply_on(&doc, &p);
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&doc).unwrap());
    let lines = details(&report, ItemKind::Conflict, NOT_APPLIED);
    assert!(
        lines[0].starts_with("Track 'Loop': level automation (the track plays with a pattern)"),
        "{lines:?}"
    );
}

/// The other program deletes the clip of pattern "Beat" on the active take
/// "Second", whose stored notes are `own`; the hidden "Take 1" has the same
/// notes and another pattern. What is left gets a take of its own.
fn beside_a_hidden_pattern(own: &[(i64, u8)]) {
    let (doc, seq) = with_loop_track(own, |h, seq, lane| {
        let other = pattern_spec(BAR, vec![pattern_row(38, "x...")]);
        insert_events(h, seq, lane, vec![other]);
        let name = "Second".into();
        run(h, Command::Lane(LaneCmd::AddTake { seq, lane, name }));
        for &(tick, key) in own {
            add_note(h, seq, lane, tick, key);
        }
        insert_events(h, seq, lane, vec![pattern_spec(BAR, beat_rows())]);
    });
    let (h, report, _) = merged_beside_patterns((doc.clone(), seq), |p| {
        let id = track_id(p, "Loop");
        clips(p, &id).retain(|c| c.time != 4.0);
    });
    assert_eq!(kept_with_a_take(&h, &report, &doc, seq), own);
    assert_eq!(lane(h.doc(), seq, "Loop").takes.len(), 3);
}

#[test]
fn a_hidden_take_with_a_pattern_and_their_notes_is_not_theirs() {
    beside_a_hidden_pattern(&[(0, 60)]);
}

#[test]
fn a_hidden_take_with_only_a_pattern_is_not_theirs() {
    beside_a_hidden_pattern(&[]);
}

/// `doc` with an audio region at `tick` of `lane`.
fn with_audio(doc: &Document, seq: SeqId, lane: LaneId, tick: i64) -> Document {
    let mut b = Builder::from_doc(doc.clone());
    let media = *b.doc().media().keys().next().unwrap();
    b.region(seq, lane, tick, media, 0, 48_000, 0.0, no_fade(), no_fade())
        .unwrap();
    b.finish()
}

/// Of a split track, only the half that holds a pattern is said to keep
/// it.
#[test]
fn only_the_half_with_the_pattern_says_it_stays() {
    let without = |doc: Document, seq, names: &[&str]| {
        let (_, report, _) = merged_beside_patterns((doc, seq), |p| {
            for name in names {
                let id = track_id(p, name);
                remove_track(p, &id);
            }
        });
        details(&report, ItemKind::Conflict, KEPT_EMPTY)
    };
    let (doc, seq) = with_pattern(|_, _, _| {});
    let doc = with_audio(&doc, seq, lane(&doc, seq, "Loop").id, 0);
    let (notes, audio) = ("Track 'Loop' (its patterns stay)", "Track 'Loop audio'");
    assert_eq!(without(doc.clone(), seq, &["Loop audio"]), [audio]);
    assert_eq!(without(doc.clone(), seq, &["Loop"]), [notes]);
    assert_eq!(without(doc, seq, &["Loop", "Loop audio"]), [notes, audio]);

    // The audio of a use that plays a pattern stays with the use.
    let (doc, seq) = with_pattern_in_a_use();
    let mut all = doc.sequences().values();
    let groove = all.find(|s| s.name == "Groove").unwrap();
    let (inner, at) = (groove.id, groove.lanes.front().unwrap().id);
    let doc = with_audio(&doc, inner, at, 0);
    let audio = "Track 'Loop audio' (its patterns stay)";
    assert_eq!(without(doc, seq, &["Loop audio"]), [audio]);
}

/// A locked track keeps a bus theirs removed. The automation that was drawn
/// here on sends to it stays too, on any track, as it does when only a send was
/// removed: none of it is listed as gone, and each send says what it is.
#[test]
fn points_on_an_unlocked_track_stay_with_a_bus_a_locked_track_keeps() {
    let (doc, seq) = fixture();
    let doc = changed(&doc, |h| {
        let mut strips = h.doc().mixer().strips().values();
        let reverb = strips.find(|s| s.name == "Reverb").unwrap().id;
        let strip = keys_strip(h.doc(), seq);
        let send = AuxSend::new(reverb);
        run(h, Command::Mixer(MixerCmd::AddSend { strip, send }));
    });
    let t = trip(&doc, seq);
    let i = ids(&t);
    let keys = keys_strip(&t.base_doc, seq);
    let there = edited(&t, &t.base_doc, |h, i| send_removed(h, i, true));
    let o = ours(&t, |h, i| {
        send_curve(h, seq, i.bass, i.bass_strip, 0);
        send_curve(h, seq, i.keys, keys, 0);
    });
    let o = locked(&o, seq, &[i.bass]);
    let p = plan_doc(&t, &there, &o);
    assert_eq!(p.preview.removed, 0, "{:#?}", p.decisions);
    assert_eq!(curves_kept(&p), 2, "{:#?}", p.decisions);
    let (h, report) = apply_on(&o, &p);
    for r in [&p.report, &report] {
        let mut lines = details(r, ItemKind::Conflict, NOT_APPLIED);
        lines.sort();
        assert_eq!(
            lines,
            [
                "Bus 'Reverb': deleted in the other DAW (Bass is locked)",
                "Strip 'Bass': send to 'Reverb' (Bass is locked): \
                 here \u{2212}10.0 dB, there none",
            ]
        );
        assert_eq!(details(r, ItemKind::Conflict, CONFLICT_SETTING).len(), 1);
        assert!(!has(r, text::SEND_CURVES_GONE));
    }
    for strip in [i.bass_strip, keys] {
        let points = send_points(&o, seq, strip, i.reverb);
        assert_eq!(points.len(), 2);
        assert_eq!(send_points(h.doc(), seq, strip, i.reverb), points);
    }
}

// ---------------------------------------------------------------- stripped variants (Task 7)

thread_local! {
    /// What this test's returned files lose ([`with_strip`]).
    static STRIP: std::cell::Cell<Strip> = const { std::cell::Cell::new(Strip::Nothing) };
}

/// What this test's returned files lose: [`Strip::Nothing`] for the plain
/// tests, else the variant's.
fn strip() -> Strip {
    STRIP.with(std::cell::Cell::get)
}

/// Whether the user chose the snapshot: the file lost its export ID
/// ([`Strip::Both`]).
fn chosen() -> bool {
    strip() == Strip::Both
}

/// Whether the file still has its `vz:` tags.
fn tagged() -> bool {
    matches!(strip(), Strip::Nothing | Strip::Record)
}

/// Runs `test` with its returned files stripped as `s` says.
fn with_strip(s: Strip, test: fn()) {
    STRIP.with(|c| c.set(s));
    test();
    // Only for checks after the test (its thread ends with it).
    STRIP.with(|c| c.set(Strip::Nothing));
}

/// Every test above, once per [`Strip`] other than `Nothing` (spec §12:
/// the same cases without the record, without the tags, and without both,
/// with the snapshot chosen). Where a case relies on a tag the test says
/// so, per case.
macro_rules! stripped {
    ($($name:ident),* $(,)?) => {
        mod without_record {
            $( #[test] fn $name() { super::with_strip(super::Strip::Record, super::$name) } )*
        }
        mod without_tags {
            $( #[test] fn $name() { super::with_strip(super::Strip::Tags, super::$name) } )*
        }
        mod without_either {
            $( #[test] fn $name() { super::with_strip(super::Strip::Both, super::$name) } )*
        }
    };
}

stripped!(
    a_hidden_take_with_a_pattern_and_their_notes_is_not_theirs,
    a_hidden_take_with_only_a_pattern_is_not_theirs,
    only_the_half_with_the_pattern_says_it_stays,
    an_unchanged_song_merges_to_the_same_song,
    their_edits_on_a_pattern_track_become_a_take,
    a_pattern_track_changed_on_both_sides_says_so,
    a_split_track_changed_here_in_its_other_half_says_so,
    their_deleted_clip_does_not_delete_a_pattern,
    new_notes_never_go_into_a_pattern,
    another_tracks_edits_still_merge,
    no_change_to_a_patterns_clip_changes_the_pattern,
    their_deleted_track_keeps_its_patterns,
    their_copied_or_moved_track_leaves_the_pattern,
    their_automation_on_a_pattern_track_is_listed,
    a_faster_tempo_keeps_theirs_crossfades_on_the_take,
    a_faster_tempo_keeps_theirs_crossfades,
    a_moved_crossfaded_region_keeps_its_crossfade,
    a_renamed_track_and_a_moved_marker,
    a_merge_cancelled_partway_aborts_to_ours,
    theirs_crossfade_that_ours_tempo_cannot_hold_is_listed_and_merges_twice_to_nothing,
    a_crossfade_shortened_before_theirs_tempo_lands_is_set_again,
    a_track_theirs_adds_with_a_crossfade_ours_tempo_cannot_hold,
    ours_tempo_never_makes_theirs_untouched_regions_look_edited,
    a_new_tracks_curve_on_an_existing_tracks_level_lands,
    a_new_tracks_curve_on_a_level_ours_changed_keeps_ours,
    a_new_tracks_curve_on_a_level_its_track_already_automates_is_listed,
    a_curve_on_a_send_theirs_adds_lands_with_it,
    a_curve_on_a_send_ours_removed_is_listed,
    a_curve_on_a_plugin_ours_swapped_is_listed,
    a_removed_sends_curves_go_with_it_and_never_drive_another,
    theirs_edit_of_a_split_tracks_audio_strip_curve_replaces_ours,
    a_split_tracks_audio_strip_curve_is_on_its_audio_part,
    a_removed_buses_send_curves_go_with_it_and_never_drive_another,
    a_curve_on_a_second_send_to_one_bus_keeps_its_send,
    a_curve_on_a_plugin_theirs_adds_lands_and_merges_twice_to_nothing,
    theirs_only_edits_are_applied,
    ours_only_edits_are_kept,
    both_changed_notes_become_an_alternate_take,
    take_names_count_up_on_the_same_day,
    both_changed_settings_keep_ours_and_list_theirs,
    deletions_follow_the_table,
    deleted_track_with_vizdaw_only_state_is_kept_empty,
    vizdaw_only_state_is_byte_equal,
    one_undo_restores_the_project_exactly,
    new_tracks_and_buses_are_added_as_an_import_would,
    crossfaded_pair_added_in_one_insert,
    plugin_state_from_theirs_is_one_step,
    nothing_to_merge_adds_no_step,
    merging_the_same_file_twice_changes_nothing_the_second_time,
    edits_inside_a_use_play_as_theirs,
    looped_track_edit_becomes_a_take,
    own_length_track_edit_becomes_a_take,
    play_quantized_track_edit_becomes_a_take,
    device_list_and_slot_changes_on_one_strip_all_land,
    instrument_swap_is_kept_and_listed,
    instrument_swapped_for_a_vst3_is_kept_and_listed,
    dropped_state_is_kept_and_listed,
    send_and_output_to_a_bus_deleted_here_are_listed,
    new_track_needing_a_bus_deleted_here_plays_into_the_master,
    untouched_regions_and_uses_keep_their_events,
    second_merge_pairs_regions_by_their_original_events,
    an_error_midway_then_abort_restores_the_project,
    offline_regions_conflict_take_is_not_made_twice,
    matched_output_to_a_bus_deleted_here_keeps_ours,
    a_moved_region_merged_twice_from_resampled_audio_adds_nothing,
    crossfaded_pair_with_its_earlier_member_changed_merges_twice_to_nothing,
    crossfaded_pair_with_its_later_member_changed_merges_twice_to_nothing,
    regions_on_a_track_with_its_own_length_become_a_take,
    automation_on_a_track_with_its_own_length_is_listed_with_the_reason,
    shared_sequence_edited_the_same_way_edits_the_sequence,
    shared_uses_edited_differently_become_private_copies,
    looped_use_edited_on_one_pass_becomes_notes,
    a_transposed_use_takes_its_edit_untransposed,
    format_one_snapshots_merge_uses_as_notes,
    preview_counts_past_the_details_kept,
    a_cancelled_apply_stops_and_aborts_cleanly,
    a_changed_region_inside_a_use_edits_its_sequence,
    a_sequence_played_inside_another_use_is_not_edited_itself,
    a_use_on_an_inactive_take_counts_as_elsewhere,
    an_edit_that_would_change_a_sequence_length_makes_private_copies,
    deleting_notes_inside_a_region_changes_no_sequence_length,
    a_merged_note_keeps_theirs_clip_and_plays_uncut,
    a_region_the_merge_empties_goes_with_its_notes,
    the_demo_songs_own_export_merges_nothing,
    a_drum_tracks_main_channel_theirs_changes_lands,
    a_drum_tracks_note_channel_and_program_theirs_changes_land,
    an_external_destinations_mix_is_not_theirs_change,
    an_external_destinations_own_export_merges_nothing,
    a_volume_cc_theirs_changes_lands,
    an_edit_inside_a_use_plays_on_the_channel_theirs_has,
    builtin_effects_stay_when_theirs_changes_the_plugins,
    builtin_effects_follow_the_slot_the_tags_name,
    a_builtin_eq_stays_in_its_slot,
    builtin_effects_stay_when_theirs_changes_a_plugin_eq,
    bypass_and_settings_pass_over_builtin_effects,
    plugins_theirs_keeps_keep_their_slots,
    the_slot_the_tags_name_keeps_its_own_curve,
    a_second_slot_of_a_plugin_lands_beside_the_first,
    slot_changes_land_beside_a_changed_eq,
    slot_changes_land_on_a_list_ours_changed,
    a_moved_plugins_settings_are_decided_as_any_other,
    an_eq_slots_plugin_keeps_what_it_has,
    deleted_strips_with_builtin_effects_are_named,
    a_slot_never_takes_another_slots_settings,
    a_list_conflict_keeps_ours_curves,
    an_insert_theirs_makes_the_eq_moves_whole,
    a_new_order_of_one_plugins_slots_is_a_change,
    random_lists_of_doubled_plugins_merge_slot_by_slot,
    a_locked_track_keeps_ours,
    a_tempo_from_the_file_settles_a_locked_crossfade,
    a_locked_track_inside_a_shared_sequence_refuses_the_merge,
    a_private_copy_of_a_locked_track_takes_the_edit,
    a_muted_region_on_a_locked_track_does_not_stop_a_merge,
    a_send_or_bus_a_locked_track_automates_is_kept,
    points_drawn_here_on_a_send_theirs_removed_keep_it,
    points_drawn_here_on_a_send_to_a_bus_theirs_removed_are_listed,
    points_on_another_take_on_a_send_theirs_removed_are_listed,
    points_on_an_unlocked_track_stay_with_a_bus_a_locked_track_keeps,
);

/// Task 7 fix round (review Minor): every test of this file runs in the
/// stripped variants too, so a new test cannot be left out of the list.
#[test]
fn every_test_runs_stripped() {
    let src = include_str!("dawproject_merge.rs");
    let at = src.rfind("\nstripped!(").expect("the list");
    let list: std::collections::BTreeSet<&str> = src[at..]
        .split(['(', ')', ',', '\n', ' ', ';'])
        .filter(|w| !w.is_empty() && *w != "stripped!" && !w.starts_with('/'))
        .collect();
    let mut missing = Vec::new();
    let mut rest = src;
    while let Some(i) = rest.find("#[test]\nfn ") {
        rest = &rest[i + "#[test]\nfn ".len()..];
        let name = rest.split('(').next().unwrap_or_default();
        if name != "every_test_runs_stripped" && !list.contains(name) {
            missing.push(name.to_owned());
        }
    }
    assert!(missing.is_empty(), "not in `stripped!`: {missing:?}");
}

/// Ruling 6 on the demo song (plan 6e Task 11, found by the e2e
/// `dawproject_merge_over_the_channel`): merging a sequence's own unchanged
/// export finds nothing to merge, adds no step and leaves the project
/// byte-identical. Each of the demo's sequences plays the built-in synth on
/// channel 10 ("Built-in Drums", with a program), which the import moves
/// onto the instrument's channel, with the program as an event.
#[test]
fn the_demo_songs_own_export_merges_nothing() {
    let doc = core_engine::fixtures::demo_document().unwrap();
    for seq in doc.sequences().keys().copied().collect::<Vec<_>>() {
        let t = trip(&doc, seq);
        let path = return_file(&t, strip(), |_, _| {});
        let p = plan_of(&t, &path, &t.base_doc);
        assert_eq!(
            summary(&p.preview),
            NOTHING,
            "{seq:?}: {:?}",
            p.decisions
                .iter()
                .filter(|d| d.outcome != Outcome::Same)
                .collect::<Vec<_>>()
        );
        let (h, _) = apply_on(&t.base_doc, &p);
        assert_eq!(h.undo_depth(), 0, "{seq:?}");
        assert_eq!(to_json(h.doc()).unwrap(), to_json(&t.base_doc).unwrap());
        assert_eq!(
            projection(h.doc(), seq).unwrap(),
            projection(&t.base_doc, seq).unwrap()
        );
    }
}

/// The demo's "Beat": one track, "Drums", on the built-in synth on
/// channel 10 with a program.
fn demo_beat() -> (Document, SeqId) {
    let doc = core_engine::fixtures::demo_document().unwrap();
    let seq = doc
        .sequences()
        .values()
        .find(|s| s.name == "Beat")
        .map(|s| s.id)
        .expect("Beat");
    (doc, seq)
}

/// Every note of the file's track `name`.
fn notes_on<'a>(p: &'a mut DpProject, name: &str) -> Vec<&'a mut DpNote> {
    let id = track_id(p, name);
    clips(p, &id)
        .iter_mut()
        .filter_map(|c| match c.content.as_deref_mut() {
            Some(DpTimeline::Notes(n)) => Some(n.notes.iter_mut()),
            _ => None,
        })
        .flatten()
        .collect()
}

/// The program-change points on the file's track `name`.
fn program_points<'a>(p: &'a mut DpProject, name: &str) -> &'a mut DpPoints {
    let id = track_id(p, name);
    let lanes = p.arrangement.as_mut().unwrap().lanes.as_mut().unwrap();
    for item in &mut lanes.items {
        if let DpTimeline::Lanes(l) = item
            && l.head.track.as_deref() == Some(id.as_str())
        {
            for inner in &mut l.items {
                if let DpTimeline::Points(x) = inner
                    && x.target.expression == Some(DpExpression::ProgramChange)
                {
                    return x;
                }
            }
        }
    }
    panic!("no program points on {name}")
}

/// The channels `name`'s notes play on, and its other MIDI events.
fn played_channels(doc: &Document, seq: SeqId, name: &str) -> (Vec<u8>, Vec<(i64, String)>) {
    let p = projection(doc, seq).unwrap();
    let t = p.tracks.iter().find(|t| t.name == name).expect("the track");
    (
        t.notes_played.iter().map(|n| n.channel).collect(),
        t.midi.clone(),
    )
}

/// Theirs moves every note of a channel-10 track to channel 3 (the
/// instrument's program stays on channel 10): its main channel changed, so
/// the change lands, and merging again adds nothing.
#[test]
fn a_drum_tracks_main_channel_theirs_changes_lands() {
    let (doc, seq) = demo_beat();
    let t = trip(&doc, seq);
    let path = return_file(&t, strip(), |p, _| {
        for n in notes_on(p, "Drums") {
            assert_eq!(n.channel, 9);
            n.channel = 2;
        }
    });
    let p = plan_of(&t, &path, &t.base_doc);
    assert_eq!(
        p.preview,
        MergePreview {
            applied: 1,
            ..MergePreview::default()
        },
        "{:#?}",
        p.decisions
    );
    let (h, _) = apply_on(&t.base_doc, &p);
    let (channels, midi) = played_channels(h.doc(), seq, "Drums");
    assert_eq!(channels, vec![2; 12]);
    assert!(midi.is_empty(), "{midi:?}");
    let once = to_json(h.doc()).unwrap();
    let again = plan_of(&t, &path, h.doc());
    assert!(
        again.decisions.iter().all(|d| d.outcome == Outcome::Same),
        "{:#?}",
        again.decisions
    );
    let (h2, _) = apply_on(h.doc(), &again);
    assert_eq!(h2.undo_depth(), 0);
    assert_eq!(to_json(h2.doc()).unwrap(), once);
}

/// A project whose track plays an external MIDI destination on channel 3
/// with a MIDI mix (volume 100, pan 40): the export writes the mix as CC 7
/// and CC 10 at file time 0.
fn external_mix() -> (Document, SeqId) {
    let mut b = Builder::new();
    let synth = b.dest("Synth", "port:Out 1", 2).unwrap();
    b.run(Command::Routing(RoutingCmd::SetMidiMix {
        dest: synth,
        mix: core_model::document::MidiMix {
            volume: Some(100),
            pan: Some(40),
            mute: false,
        },
    }))
    .unwrap();
    let (seq, lane) = b.sequence("Song", "Synth", Some(synth)).unwrap();
    b.notes(seq, lane, &[(0, 60, 0x8000, Q), (Q, 62, 0x8000, Q)])
        .unwrap();
    (b.finish(), seq)
}

/// The controller points on the file's track `name` for CC `cc`.
fn cc_points<'a>(p: &'a mut DpProject, name: &str, cc: i32) -> &'a mut DpPoints {
    let id = track_id(p, name);
    let lanes = p.arrangement.as_mut().unwrap().lanes.as_mut().unwrap();
    for item in &mut lanes.items {
        if let DpTimeline::Lanes(l) = item
            && l.head.track.as_deref() == Some(id.as_str())
        {
            for inner in &mut l.items {
                if let DpTimeline::Points(x) = inner
                    && x.target.expression == Some(DpExpression::ChannelController)
                    && x.target.controller == Some(cc)
                {
                    return x;
                }
            }
        }
    }
    panic!("no CC {cc} points on {name}")
}

/// The decisions on the external track's notes and MIDI events.
fn notes_decisions(p: &MergePlan) -> Vec<&Decision> {
    p.decisions
        .iter()
        .filter(|d| d.unit == Unit::Notes)
        .collect()
}

/// An external destination's MIDI mix: the CC 7 and CC 10 the export
/// writes come back as events, and are not theirs' change to the track.
#[test]
fn an_external_destinations_mix_is_not_theirs_change() {
    let (doc, seq) = external_mix();
    let t = trip(&doc, seq);
    let path = return_file(&t, strip(), |p, _| {
        assert_eq!(cc_points(p, "Synth", 7).points.len(), 1);
        assert_eq!(cc_points(p, "Synth", 10).points.len(), 1);
    });
    let p = plan_of(&t, &path, &t.base_doc);
    assert!(notes_decisions(&p).is_empty(), "{:#?}", p.decisions);
}

/// Ruling 6 with an external destination: its own unchanged export merges
/// to nothing. The import plays its track on the built-in synth, whose
/// strip it names itself: that name is never theirs' change (Task 11
/// ruling).
#[test]
fn an_external_destinations_own_export_merges_nothing() {
    let (doc, seq) = external_mix();
    let t = trip(&doc, seq);
    let path = return_file(&t, strip(), |_, _| {});
    let p = plan_of(&t, &path, &t.base_doc);
    assert_eq!(summary(&p.preview), NOTHING, "{:#?}", p.decisions);
    let (h, _) = apply_on(&t.base_doc, &p);
    assert_eq!(h.undo_depth(), 0);
    assert_eq!(to_json(h.doc()).unwrap(), to_json(&t.base_doc).unwrap());
}

/// Theirs changes the external destination's volume CC at file time 0:
/// a real change, so it lands as a CC 7 event; merging again adds
/// nothing.
#[test]
fn a_volume_cc_theirs_changes_lands() {
    let (doc, seq) = external_mix();
    let t = trip(&doc, seq);
    let path = return_file(&t, strip(), |p, _| {
        let x = cc_points(p, "Synth", 7);
        x.points[0].value = DpPointValue::Real(0.5, None);
    });
    let p = plan_of(&t, &path, &t.base_doc);
    assert_eq!(
        p.preview,
        MergePreview {
            applied: 1,
            ..MergePreview::default()
        },
        "{:#?}",
        p.decisions
    );
    let (h, _) = apply_on(&t.base_doc, &p);
    let (_, midi) = played_channels(h.doc(), seq, "Synth");
    assert_eq!(midi.len(), 1, "{midi:?}");
    assert_eq!(midi[0].0, 0);
    assert!(midi[0].1.starts_with("cc 2 7 "), "{midi:?}");
    let once = to_json(h.doc()).unwrap();
    let again = plan_of(&t, &path, h.doc());
    assert!(
        again.decisions.iter().all(|d| d.outcome == Outcome::Same),
        "{:#?}",
        again.decisions
    );
    let (h2, _) = apply_on(h.doc(), &again);
    assert_eq!(h2.undo_depth(), 0);
    assert_eq!(to_json(h2.doc()).unwrap(), once);
}

/// A use whose sequence's track plays on another channel than the track
/// that uses it: "Song"'s track "Drums" (on channel 10) plays "Beat",
/// whose track "Kit" is on a piano (channel 1) with every note on channel
/// 10 of its own.
fn drums_through_a_use() -> (Document, SeqId) {
    let mut b = Builder::new();
    let drums = b.dest("Drums", "builtin:synth", 9).unwrap();
    let piano = b.dest("Piano", "builtin:synth", 0).unwrap();
    let (beat, kit) = b.sequence("Beat", "Kit", Some(piano)).unwrap();
    let specs = [(0, 36), (Q, 38), (2 * Q, 36), (3 * Q, 38)]
        .into_iter()
        .map(|(tick, key)| {
            let mut e = EventSpec::new(Tick(tick), EventBody::note(key, 0x9000, Tick(Q / 4)));
            e.group_channel = Some((0, 9));
            e
        })
        .collect();
    b.events(beat, kit, specs).unwrap();
    let (song, lane) = b.sequence("Song", "Drums", Some(drums)).unwrap();
    b.reference(song, lane, 0, beat, 1, 0).unwrap();
    (b.finish(), song)
}

/// Theirs moves a note inside the use: the edit is written into "Beat"'s
/// track and plays on channel 10 there, as theirs has it, not on that
/// track's piano channel.
#[test]
fn an_edit_inside_a_use_plays_on_the_channel_theirs_has() {
    let (doc, seq) = drums_through_a_use();
    let t = trip(&doc, seq);
    let path = return_file(&t, strip(), |p, _| {
        let notes = notes_on(p, "Drums");
        assert_eq!(notes.len(), 4);
        for n in notes.into_iter().filter(|n| n.time == 1.0) {
            n.time = 1.5;
        }
    });
    let p = plan_of(&t, &path, &t.base_doc);
    assert_eq!(
        p.preview,
        MergePreview {
            applied: 1,
            ..MergePreview::default()
        },
        "{:#?}",
        p.decisions
    );
    let (h, _) = apply_on(&t.base_doc, &p);
    let song = projection(h.doc(), seq).unwrap();
    let played: Vec<(i64, u8)> = song.tracks[0]
        .notes_played
        .iter()
        .map(|n| (n.tick - song.origin, n.channel))
        .collect();
    assert!(played.contains(&(Q * 3 / 2, 9)), "{played:?}");
    assert!(played.iter().all(|(_, c)| *c == 9), "{played:?}");
    let once = to_json(h.doc()).unwrap();
    let again = plan_of(&t, &path, h.doc());
    assert!(
        again.decisions.iter().all(|d| d.outcome == Outcome::Same),
        "{:#?}",
        again.decisions
    );
    let (h2, _) = apply_on(h.doc(), &again);
    assert_eq!(h2.undo_depth(), 0);
    assert_eq!(to_json(h2.doc()).unwrap(), once);
}

/// Theirs moves one note of a channel-10 track to channel 6 and changes
/// the instrument's program to 6: both land as the other DAW wrote them.
#[test]
fn a_drum_tracks_note_channel_and_program_theirs_changes_land() {
    let (doc, seq) = demo_beat();
    let t = trip(&doc, seq);
    let path = return_file(&t, strip(), |p, _| {
        notes_on(p, "Drums")[0].channel = 5;
        let x = program_points(p, "Drums");
        assert_eq!(x.points.len(), 1);
        x.points[0].value = DpPointValue::Integer(5);
    });
    let p = plan_of(&t, &path, &t.base_doc);
    assert_eq!(
        p.preview,
        MergePreview {
            applied: 1,
            ..MergePreview::default()
        },
        "{:#?}",
        p.decisions
    );
    let (h, _) = apply_on(&t.base_doc, &p);
    let (channels, midi) = played_channels(h.doc(), seq, "Drums");
    assert_eq!(channels.iter().filter(|c| **c == 5).count(), 1);
    assert_eq!(channels.iter().filter(|c| **c == 9).count(), 11);
    assert_eq!(midi, vec![(0, "program 9 5 none".to_owned())]);
    let once = to_json(h.doc()).unwrap();
    let again = plan_of(&t, &path, h.doc());
    assert!(
        again.decisions.iter().all(|d| d.outcome == Outcome::Same),
        "{:#?}",
        again.decisions
    );
    let (h2, _) = apply_on(h.doc(), &again);
    assert_eq!(h2.undo_depth(), 0);
    assert_eq!(to_json(h2.doc()).unwrap(), once);
}

/// A merge makes no VCAs (preflight F17): theirs' VCA channel is left out
/// as 6e always listed it ("VCA channels", a count), its volume curve is a
/// part VizDAW does not hold, and the merged project has no VCA.
#[test]
fn merge_still_leaves_vcas_out() {
    use core_io::dawproject::import::VCA;
    use core_model::automation::{AutomationTarget, fader_norm};
    use core_model::command::GroupCmd;
    use core_model::mixer::Swatch;
    let (doc, seq) = fixture();
    let t = trip(&doc, seq);
    let with_vca = edited(&t, &t.base_doc, |h, i| {
        let r = h
            .execute(
                &Command::Groups(GroupCmd::NewVca {
                    name: "Kit".into(),
                    colour: Swatch::Teal,
                    members: vec![i.bass_strip],
                }),
                &ViewFilter::default(),
            )
            .expect("makes a VCA");
        let Some(AnyId::Vca(vca)) = r.created.first().copied() else {
            panic!("no VCA");
        };
        run(
            h,
            Command::Groups(GroupCmd::SetVcaLevel { vca, gain_db: -6.0 }),
        );
        run(
            h,
            Command::Event(EventCmd::Insert {
                seq: i.seq,
                lane: i.bass,
                events: vec![EventSpec::new(
                    Tick(Q),
                    EventBody::automation(AutomationTarget::VcaFader(vca), fader_norm(-6.0)),
                )],
            }),
        );
    });
    let theirs = theirs_doc(&t, &with_vca);
    assert!(theirs.doc.mixer().vcas().is_empty(), "no VCA is made");
    let line = item(&theirs.report, ItemKind::LeftOut, VCA);
    assert_eq!((line.count, line.details.len()), (1, 0));
    assert!(
        theirs
            .report
            .items
            .iter()
            .all(|i| !i.what.starts_with("VCA channels came in")),
        "{:#?}",
        theirs.report.items
    );
    let curve = item(
        &theirs.report,
        ItemKind::LeftOut,
        core_io::dawproject::import::UNPLACED,
    );
    assert_eq!(curve.count, 1, "{:#?}", theirs.report.items);
    // The merge itself changes nothing of ours' VCAs (it has none).
    let p = plan_doc(&t, &with_vca, &t.base_doc);
    let (h, _) = apply_on(&t.base_doc, &p);
    assert!(h.doc().mixer().vcas().is_empty());
}

/// B-001: a merge of a file whose VCA-only track came back as trackless
/// VCA curves makes no lane for them (it makes no VCAs), so an unchanged
/// return changes no tracks.
#[test]
fn a_vca_only_lane_merges_without_an_extra_track() {
    use core_model::automation::{AutomationTarget, fader_norm};
    use core_model::command::GroupCmd;
    use core_model::mixer::Swatch;
    let (doc, seq) = fixture();
    let mut b = core_engine::fixtures::Builder::from_doc(doc);
    let r = b
        .run(Command::Groups(GroupCmd::NewVca {
            name: "VCA 1".into(),
            colour: Swatch::Teal,
            members: vec![],
        }))
        .unwrap();
    let Some(AnyId::Vca(vca)) = r.created.first().copied() else {
        panic!("no VCA");
    };
    let lane = b.lane(seq, "VCA 1 Fader", None).unwrap();
    b.events(
        seq,
        lane,
        vec![EventSpec::new(
            Tick(Q),
            EventBody::automation(AutomationTarget::VcaFader(vca), fader_norm(-6.0)),
        )],
    )
    .unwrap();
    let t = trip(&b.finish(), seq);
    let p = plan_doc(&t, &t.base_doc, &t.base_doc);
    let (h, _) = apply_on(&t.base_doc, &p);
    let names = |d: &Document| -> Vec<String> {
        d.sequence(seq)
            .unwrap()
            .lanes
            .iter()
            .map(|l| l.name.clone())
            .collect()
    };
    assert_eq!(names(h.doc()), names(&t.base_doc));
    assert_eq!(names(h.doc()), ["Bass", "Keys", "VCA 1 Fader"]);
}

/// A looper holding a loop on the main output of `doc`, and that slot.
fn with_a_loop(doc: &Document, seq: SeqId) -> (Document, PluginInstanceId) {
    let mut slot = None;
    let doc = changed(doc, |h| {
        let strip = h.doc().mixer().master();
        let plugin = PluginRef {
            format: PluginFormat::Builtin,
            id: "looper".into(),
            name: "Looper".into(),
            vendor: String::new(),
            version: "1".into(),
        };
        let add = MixerCmd::AddInsert {
            strip,
            index: None,
            plugin,
        };
        let r = h
            .execute(&Command::Mixer(add), &ViewFilter::default())
            .unwrap();
        let id = created(&r, |i| match i {
            AnyId::Plugin(p) => Some(*p),
            _ => None,
        });
        let media = NewMedia {
            path: "Media/looper 1.caf".into(),
            sample_rate: 48_000,
            channels: 2,
            length_frames: 96_000,
            content_hash: "loop".into(),
            name: "Loop 1".into(),
        };
        run(
            h,
            Command::Looper(LooperCmd::AddLayer {
                slot: id,
                seq,
                loop_: 0,
                media,
                row: NewLoop {
                    unit: LoopUnit::Beats,
                    count: 0,
                    beats: Some(4),
                    frames_exact: 96_000.0,
                    rate: 48_000.0,
                    bpm: 120.0,
                    beats_per_bar: 4,
                    offset_beats: 0.0,
                    on: true,
                    speed: 1.0,
                    reversed: false,
                },
            }),
        );
        slot = Some(id);
    });
    (doc, slot.unwrap())
}

/// The song made ready for the whole exchange: patterns, a track that is
/// hidden and locked, and a looper with a loop. What the file cannot hold is
/// said, and a merge of the file leaves all of it as it was.
#[test]
fn patterns_flags_and_loops_survive_the_exchange_together() {
    let (doc, seq) = with_pattern(|_, _, _| {});
    let (doc, slot) = with_a_loop(&doc, seq);
    let id = lane(&doc, seq, "Loop").id;
    let keys = lane(&doc, seq, "Keys").id;
    let flagged = changed(&locked(&doc, seq, &[id]), |h| {
        let lanes = vec![id];
        let hidden = true;
        run(h, Command::Lane(LaneCmd::SetHidden { seq, lanes, hidden }));
    });
    let loops = |d: &Document| {
        let all = d.mixer().strips().values().flat_map(|s| s.chain());
        let found = all.filter(|p| p.id == slot);
        found.map(|p| p.looper.clone()).collect::<Vec<_>>()
    };
    assert!(loops(&flagged)[0].as_deref().is_some_and(|l| !l.is_empty()));

    // Unchanged, it is the same song.
    let (h, _, p) = merged_into(&flagged, seq, &flagged, |_| {});
    assert_eq!(summary(&p.preview), NOTHING, "{:#?}", p.decisions);
    assert_eq!(h.undo_depth(), 0);

    // Theirs changed the pattern's notes, and Keys.
    let t = trip(&flagged, seq);
    let path = return_file(&t, strip(), |p, _| {
        clip_notes(beat_clip(p))[0].key = 50;
    });
    let p = plan_of(&t, &path, &flagged);
    assert_eq!(
        p.preview.conflict_lines,
        [
            "Track 'Loop': notes, changed only in the other DAW (Loop is locked): \
             here 7 notes, there 7 notes"
        ]
    );
    let (h, report) = apply_on(&flagged, &p);
    assert_eq!(
        h.doc().lane(seq, id).unwrap(),
        flagged.lane(seq, id).unwrap(),
        "no take on a locked track"
    );
    for what in [CONFLICT_TAKE, THEIRS_TAKE] {
        assert!(!has(&report, what), "{:#?}", report.items);
    }
    assert!(has(&report, NOT_APPLIED), "{:#?}", report.items);
    assert_eq!(loops(h.doc()), loops(&flagged));

    // Theirs deleted the track.
    let gone = return_file(&t, strip(), |p, _| {
        let id = track_id(p, "Loop");
        remove_track(p, &id);
    });
    let p = plan_of(&t, &gone, &flagged);
    assert_eq!(
        p.preview.conflict_lines,
        ["Track 'Loop': deleted in the other DAW (Loop is locked)"]
    );
    let (h, _) = apply_on(&flagged, &p);
    assert_eq!(
        h.doc().lane(seq, id).unwrap(),
        flagged.lane(seq, id).unwrap()
    );

    // An edit elsewhere comes in beside them.
    let theirs_ = changed(&t.base_doc, |h| add_note(h, seq, keys, 6 * BAR, 50));
    let p = plan_doc(&t, &theirs_, &flagged);
    let (h, _) = apply_on(&flagged, &p);
    assert!(notes_of(h.doc().lane(seq, keys).unwrap()).contains(&(6 * BAR, 50)));
    assert_eq!(
        h.doc().lane(seq, id).unwrap(),
        flagged.lane(seq, id).unwrap()
    );
    assert_eq!(patterns(h.doc()), patterns(&flagged));
    assert_eq!(loops(h.doc()), loops(&flagged));
}

/// A bus theirs deleted sends ours' loops back to their channel: the report
/// and the preview name each loop. Loops that go elsewhere add no line.
#[test]
fn loops_to_a_bus_deleted_there_are_named() {
    for routed in [true, false] {
        let (doc, seq) = fixture();
        let reverb = ids(&trip(&doc, seq)).reverb;
        let keys = keys_strip(&doc, seq);
        let mut slot = PluginInstanceId(0);
        let doc = changed(&doc, |h| {
            let looper = Command::Mixer(MixerCmd::AddInsert {
                strip: keys,
                index: None,
                plugin: PluginRef {
                    format: PluginFormat::Builtin,
                    id: "looper".into(),
                    name: "Looper".into(),
                    vendor: "VizDAW".into(),
                    version: "1".into(),
                },
            });
            let r = h.execute(&looper, &ViewFilter::default()).expect("runs");
            slot = created(&r, |c| match c {
                AnyId::Plugin(p) => Some(*p),
                _ => None,
            });
            let to = if routed {
                Output::Bus(reverb)
            } else {
                Output::Master
            };
            for (loop_, to) in [(0, Output::Master), (1, to)] {
                run(
                    h,
                    Command::Looper(LooperCmd::Set {
                        slot,
                        loop_,
                        change: LoopChange::Output(Some(to)),
                    }),
                );
            }
        });
        let t = trip(&doc, seq);
        let theirs_doc_ = changed(&t.base_doc, |h| {
            run(h, Command::Mixer(MixerCmd::RemoveBus { strip: reverb }))
        });
        let p = plan_doc(&t, &theirs_doc_, &t.base_doc);
        let (h, report) = apply_checked(&t.base_doc, &p, &format!("routed {routed}"));
        assert!(!has_bus(h.doc(), "Reverb"));
        let set = h.doc().plugin_slot(slot).unwrap().looper.clone().unwrap();
        let second = (!routed).then_some(Output::Master);
        assert_eq!(
            set.loops.each_ref().map(|l| l.output),
            [Some(Output::Master), second]
        );
        for r in [&p.report, &report] {
            assert_eq!(has(r, text::LOOPS_BACK), routed);
            if routed {
                assert_eq!(
                    item(r, ItemKind::Changed, text::LOOPS_BACK).details,
                    ["Strip 'Keys Synth': Loop 2 to 'Reverb'"]
                );
            }
        }
    }
}

/// A looper on `strip` whose Loop 1 goes to bus `to`.
fn routed_looper(h: &mut History, strip: StripId, to: StripId) {
    let looper = Command::Mixer(MixerCmd::AddInsert {
        strip,
        index: None,
        plugin: PluginRef {
            format: PluginFormat::Builtin,
            id: "looper".into(),
            name: "Looper".into(),
            vendor: "VizDAW".into(),
            version: "1".into(),
        },
    });
    let r = h.execute(&looper, &ViewFilter::default()).expect("runs");
    let slot = created(&r, |c| match c {
        AnyId::Plugin(p) => Some(*p),
        _ => None,
    });
    let change = LoopChange::Output(Some(Output::Bus(to)));
    run(
        h,
        Command::Looper(LooperCmd::Set {
            slot,
            loop_: 0,
            change,
        }),
    );
}

/// A loop whose own bus theirs deleted too went with it: it is not back on
/// any channel, whichever bus goes first.
#[test]
fn a_loop_deleted_with_its_own_bus_is_not_back() {
    for reverb_first in [true, false] {
        let (doc, seq) = fixture();
        let reverb = ids(&trip(&doc, seq)).reverb;
        let mut hall = reverb;
        let doc = changed(&doc, |h| {
            let add = Command::Mixer(MixerCmd::AddBus {
                name: "Hall".into(),
                index: None,
            });
            let r = h.execute(&add, &ViewFilter::default()).expect("runs");
            hall = created(&r, |c| match c {
                AnyId::Strip(s) => Some(*s),
                _ => None,
            });
            let (on, to) = if reverb_first {
                (hall, reverb)
            } else {
                (reverb, hall)
            };
            routed_looper(h, on, to);
        });
        let t = trip(&doc, seq);
        let theirs_doc_ = changed(&t.base_doc, |h| {
            for strip in [reverb, hall] {
                run(h, Command::Mixer(MixerCmd::RemoveBus { strip }));
            }
        });
        let p = plan_doc(&t, &theirs_doc_, &t.base_doc);
        let case = format!("reverb first {reverb_first}");
        let (h, report) = apply_checked(&t.base_doc, &p, &case);
        assert!(!has_bus(h.doc(), "Reverb") && !has_bus(h.doc(), "Hall"));
        for r in [&p.report, &report] {
            assert!(!has(r, text::LOOPS_BACK), "{case}: {:#?}", r.items);
            assert!(has(r, text::BUILTINS_GONE), "{case}");
        }
    }
}

/// A bus that a locked track keeps keeps the loops that go to it, and the
/// report does not send them back. Without that, the loop of a locked track's
/// own channel goes back as any other: an output is free on a locked track.
#[test]
fn a_loop_stays_on_a_bus_that_a_locked_track_keeps() {
    for keeps in [true, false] {
        let (doc, seq) = fixture();
        let i = ids(&trip(&doc, seq));
        let doc = changed(&doc, |h| routed_looper(h, i.bass_strip, i.reverb));
        let t = trip(&doc, seq);
        let there = changed(&t.base_doc, |h| {
            run(h, Command::Mixer(MixerCmd::RemoveBus { strip: i.reverb }))
        });
        let o = ours(&t, |h, i| {
            if keeps {
                send_curve(h, seq, i.bass, i.bass_strip, 0);
            }
        });
        let o = locked(&o, seq, &[i.bass]);
        let p = plan_doc(&t, &there, &o);
        let (h, report) = apply_on(&o, &p);
        assert_eq!(has_bus(h.doc(), "Reverb"), keeps);
        let set = h.doc().mixer().slots().find_map(|(_, p)| p.looper.clone());
        let on = keeps.then_some(Output::Bus(i.reverb));
        assert_eq!(set.unwrap().loops[0].output, on);
        for r in [&p.report, &report] {
            assert_eq!(has(r, text::LOOPS_BACK), !keeps, "{:#?}", r.items);
        }
    }
}

/// The bus "Hall" with a looper whose Loop 1 goes to "Reverb", and "Side",
/// which plays into Hall. Bass plays into Hall too.
fn hall_to_reverb() -> (Document, SeqId, [StripId; 3]) {
    let (doc, seq) = fixture();
    let i = ids(&trip(&doc, seq));
    let (mut hall, mut side) = (i.reverb, i.reverb);
    let doc = changed(&doc, |h| {
        for (name, id) in [("Hall", &mut hall), ("Side", &mut side)] {
            let name = name.into();
            let add = Command::Mixer(MixerCmd::AddBus { name, index: None });
            let r = h.execute(&add, &ViewFilter::default()).expect("runs");
            *id = created(&r, |c| match c {
                AnyId::Strip(s) => Some(*s),
                _ => None,
            });
        }
        for strip in [side, i.bass_strip] {
            let output = Output::Bus(hall);
            run(h, Command::Mixer(MixerCmd::SetOutput { strip, output }));
        }
        routed_looper(h, hall, i.reverb);
    });
    (doc, seq, [i.reverb, hall, side])
}

/// Where Loop 1 of the song's looper goes.
fn loop_1_output(doc: &Document) -> Option<Output> {
    let found = doc.mixer().slots().find_map(|(_, p)| p.looper.clone());
    found.unwrap().loops[0].output
}

/// The song without the loop's output, which the other program never sees, and
/// `edit` made on it there.
fn without_the_output(doc: &Document, edit: impl FnOnce(&mut History)) -> Document {
    let mut slots = doc.mixer().slots();
    let (_, slot) = slots.find(|(_, p)| p.looper.is_some()).unwrap();
    let set = LooperCmd::Set {
        slot: slot.id,
        loop_: 0,
        change: LoopChange::Output(None),
    };
    changed(doc, |h| {
        run(h, Command::Looper(set));
        edit(h);
    })
}

/// Theirs sends Reverb to Hall, by output or by send, and does not know that a
/// loop goes the other way: theirs is applied, and the loop goes back to its
/// channel and is named, in the preview too. That a track of Hall is locked
/// changes nothing: an output is free on a locked track.
#[test]
fn a_loop_that_would_close_a_circle_goes_back() {
    for (by_send, lock) in [(false, false), (true, false), (false, true), (true, true)] {
        let case = format!("by send {by_send}, locked {lock}");
        let (doc, seq, [reverb, hall, _]) = hall_to_reverb();
        let t = trip(&doc, seq);
        let theirs_ = without_the_output(&t.base_doc, |h| {
            let strip = reverb;
            let cmd = if by_send {
                let send = AuxSend::new(hall);
                MixerCmd::AddSend { strip, send }
            } else {
                let output = Output::Bus(hall);
                MixerCmd::SetOutput { strip, output }
            };
            run(h, Command::Mixer(cmd));
        });
        let bass = ids(&t).bass;
        let mut ours_ = t.base_doc.clone();
        if lock {
            ours_ = locked(&ours_, seq, &[bass]);
        }
        let p = plan_doc(&t, &theirs_, &ours_);
        let (h, report) = apply_checked(&ours_, &p, &case);
        let m = h.doc().mixer();
        let from = m.strip(reverb).unwrap();
        if by_send {
            assert_eq!(from.sends.back().unwrap().target, hall, "{case}");
        } else {
            assert_eq!(from.output, Output::Bus(hall), "{case}");
        }
        assert_eq!(loop_1_output(h.doc()), None, "{case}");
        for r in [&p.report, &report] {
            let line = item(r, ItemKind::Changed, text::LOOPS_BACK);
            assert_eq!(line.details, ["Strip 'Hall': Loop 1 to 'Reverb'"], "{case}");
        }
    }
}

/// Only what the merged song is counts: theirs sends Reverb to Side, and Side
/// no longer to Hall. There is a circle between the two edits and none after
/// them, so the loop keeps its output.
#[test]
fn a_loop_keeps_its_output_when_no_circle_is_left() {
    let (doc, seq, [reverb, _, side]) = hall_to_reverb();
    let t = trip(&doc, seq);
    let theirs_ = without_the_output(&t.base_doc, |h| {
        for (strip, output) in [(side, Output::Master), (reverb, Output::Bus(side))] {
            run(h, Command::Mixer(MixerCmd::SetOutput { strip, output }));
        }
    });
    let p = plan_doc(&t, &theirs_, &t.base_doc);
    let (h, report) = apply_checked(&t.base_doc, &p, "no circle");
    let m = h.doc().mixer();
    assert_eq!(m.strip(reverb).unwrap().output, Output::Bus(side));
    assert_eq!(m.strip(side).unwrap().output, Output::Master);
    assert_eq!(loop_1_output(h.doc()), Some(Output::Bus(reverb)));
    for r in [&p.report, &report] {
        assert!(!has(r, text::LOOPS_BACK), "{:#?}", r.items);
    }
}

/// Channels of one name are still two channels: each one's loop counts.
#[test]
fn loops_of_channels_with_one_name_are_told_apart() {
    let (doc, seq) = fixture();
    let i = ids(&trip(&doc, seq));
    let strips = [i.bass_strip, keys_strip(&doc, seq)];
    let doc = changed(&doc, |h| {
        for strip in strips {
            let name = "Vox".into();
            run(h, Command::Mixer(MixerCmd::RenameStrip { strip, name }));
            routed_looper(h, strip, i.reverb);
        }
    });
    let t = trip(&doc, seq);
    let theirs_doc_ = changed(&t.base_doc, |h| {
        run(h, Command::Mixer(MixerCmd::RemoveBus { strip: i.reverb }))
    });
    let p = plan_doc(&t, &theirs_doc_, &t.base_doc);
    let (_, report) = apply_checked(&t.base_doc, &p, "one name");
    for r in [&p.report, &report] {
        let line = item(r, ItemKind::Changed, text::LOOPS_BACK);
        assert_eq!(line.count, 2);
        assert_eq!(line.details, ["Strip 'Vox': Loop 1 to 'Reverb'"; 2]);
    }
}
