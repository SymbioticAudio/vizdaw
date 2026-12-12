//! Curves in the interchange formats (automation-curves Task 6): the files
//! hold no curve shapes, so an export writes straight points that sound the
//! same, and a file that returns unchanged leaves the project's curves be.
//!
//! **Tolerances.** Automation values within 0.005 (of the 0 to 1 range) at
//! 2 000 frames across the curve; tempo within 0.1 BPM. The curves are
//! compared as the lane's points define them (each segment's shape applied
//! over its span in frames), not by running the engine.

mod common;

use common::generators::{audio_track, media, song};
use common::merge::{Strip, fixture, return_file, theirs_of, trip as merge_trip};
use common::package::{TestPlist, media_of, write_package};
use core_engine::fixtures::{BAR, Builder, Q};
use core_io::aaf::export::{AafOptions, ExportEnv as AafEnvOut, Fps, Stereo, export as aaf_export};
use core_io::aaf::import::{AafEnv, AafPlace, LABEL as AAF_LABEL, map as aaf_map, pairs};
use core_io::aaf::import::{apply as aaf_apply, tempo_and_start};
use core_io::aaf::timeline::AafFile;
use core_io::dawproject::export::{ClipRule, ExportEnv, ExportOptions, RegionGain, export};
use core_io::dawproject::import::{ImportEnv, MediaSource, apply, map};
use core_io::dawproject::merge::apply::{LABEL, apply_merge};
use core_io::dawproject::merge::decide::plan;
use core_io::dawproject::package::{AudioPackage, open};
use core_io::dawproject::{DpPoints, DpProject, DpTimeline};
use core_io::limits::{AafLimits, Limits, PackageLimits};
use core_io::midi_in::{ImportOptions, parse};
use core_io::midi_out::{SmfOptions, to_smf};
use core_io::report::Report;
use core_io::smf::SmfEvent;
use core_media::import::Imported;
use core_model::automation::AutomationTarget;
use core_model::command::{Command, EventCmd, GroupCmd, LaneCmd, SequenceCmd};

use core_model::document::Document;
use core_model::event::{EventBody, EventSpec, Fade};
use core_model::format::BitDepth;
use core_model::history::History;
use core_model::ids::{AnyId, LaneId, SeqId, StripId};
use core_model::mixer::{PluginFormat, StripKind, Swatch};
use core_model::selection::ViewFilter;
use core_model::shape::{SegmentShape, interpolate};
use core_model::tempo::{Bpm, TempoMap, TempoPoint};
use core_model::time::Tick;
use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;

const RATE: f64 = 48_000.0;

fn never() -> AtomicBool {
    AtomicBool::new(false)
}

fn run(h: &mut History, cmd: Command) {
    h.execute(&cmd, &ViewFilter::default()).expect("runs");
}

fn shaped(strip: StripId, tick: i64, value: f64, shape: SegmentShape) -> EventSpec {
    EventSpec::new(
        Tick(tick),
        EventBody::automation_shaped(AutomationTarget::StripFader(strip), value, shape),
    )
}

/// A new project: one sequence with no tracks.
fn new_project() -> (Document, SeqId) {
    let mut h = History::new(Document::new());
    let r = h
        .execute(
            &Command::Sequence(SequenceCmd::New {
                name: "Sequence 1".into(),
            }),
            &ViewFilter::default(),
        )
        .unwrap();
    let seq = r
        .created
        .iter()
        .find_map(|id| match id {
            AnyId::Seq(s) => Some(*s),
            _ => None,
        })
        .unwrap();
    let lane = h.doc().sequence(seq).unwrap().lanes.front().unwrap().id;
    run(&mut h, Command::Lane(LaneCmd::Remove { seq, lane }));
    (h.doc().clone(), seq)
}

/// The points of every fader or VCA curve in `seq`, in tick order, with shapes.
fn fader_points(doc: &Document, seq: SeqId) -> Vec<(Tick, f64, SegmentShape)> {
    let mut out: Vec<(Tick, f64, SegmentShape)> = doc
        .sequence(seq)
        .unwrap()
        .lanes
        .iter()
        .filter_map(|l| l.active())
        .flat_map(|t| t.events.values())
        .filter_map(|e| match e.body {
            EventBody::Automation {
                target: AutomationTarget::StripFader(_) | AutomationTarget::VcaFader(_),
                value,
                shape,
            } => Some((e.tick, value, shape)),
            _ => None,
        })
        .collect();
    out.sort_by_key(|p| p.0);
    out
}

/// The curve's value at `frame`: each segment's shape over its frames.
fn value_at(doc: &Document, seq: SeqId, frame: f64) -> f64 {
    let tempo = &doc.sequence(seq).unwrap().tempo;
    let pts = fader_points(doc, seq);
    let at = |t: Tick| tempo.tick_to_seconds(t) * RATE;
    let first = pts.first().expect("points");
    if frame <= at(first.0) {
        return first.1;
    }
    for w in pts.windows(2) {
        let (fa, fb) = (at(w[0].0), at(w[1].0));
        if frame < fb {
            let x = (frame - fa) / (fb - fa);
            return interpolate(w[0].2, x, w[0].1, w[1].1);
        }
    }
    pts.last().expect("points").1
}

/// The worst difference between two docs' curves over 2 000 frames across
/// the original's span.
fn worst(original: &Document, o_seq: SeqId, other: &Document, x_seq: SeqId) -> f64 {
    let tempo = &original.sequence(o_seq).unwrap().tempo;
    let pts = fader_points(original, o_seq);
    let start = tempo.tick_to_seconds(pts.first().unwrap().0) * RATE;
    let end = tempo.tick_to_seconds(pts.last().unwrap().0) * RATE;
    (0..2_000)
        .map(|k| {
            let f = start + (end - start) * f64::from(k) / 1_999.0;
            (value_at(original, o_seq, f) - value_at(other, x_seq, f)).abs()
        })
        .fold(0.0, f64::max)
}

/// The fixture with a fader curve on Bass's strip, and Bass's lane.
fn curved_fixture(points: &[(i64, f64, SegmentShape)]) -> (Document, SeqId, LaneId, StripId) {
    let (doc, seq) = fixture();
    let mut h = History::new(doc);
    let l = h
        .doc()
        .sequence(seq)
        .unwrap()
        .lanes
        .iter()
        .find(|l| l.name == "Bass")
        .unwrap()
        .clone();
    let strip = h
        .doc()
        .mixer()
        .find_kind(StripKind::Instrument(l.midi_dest.unwrap()))
        .unwrap();
    run(
        &mut h,
        Command::Event(EventCmd::Insert {
            seq,
            lane: l.id,
            events: points
                .iter()
                .map(|p| shaped(strip, p.0, p.1, p.2))
                .collect(),
        }),
    );
    (h.doc().clone(), seq, l.id, strip)
}

/// `doc` exported as a DAWproject, written, opened, mapped and applied to a
/// new project.
fn dawproject_back(doc: &Document, seq: SeqId) -> (Document, SeqId) {
    let env = ExportEnv {
        plist: &TestPlist,
        app_version: "1.2.3",
        project_id: "00000000-0000-4000-8000-000000000001",
        export_id: "E1",
        exported_at: 1_700_000_000,
    };
    let o = ExportOptions {
        seq,
        region_gain: RegionGain::Apply,
        clips: ClipRule::SilenceGap(Tick(4 * Q)),
        left_out: Default::default(),
    };
    let x = export(doc, &o, &env, &never()).expect("exports");
    let dir = tempfile::tempdir().unwrap();
    let path = write_package(dir.path(), "Trip", &x);
    let pkg = open(&path, &PackageLimits::default(), &never()).expect("opens");
    let media = media_of(&pkg, &x, doc);
    let installed = |_: PluginFormat, _: &str| true;
    let imp = map(
        &pkg,
        &media,
        &ImportEnv {
            installed: &installed,
            plist: &TestPlist,
            rate: 48_000,
            ids: None,
            eq_plugin: None,
        },
        &never(),
    )
    .expect("maps");
    let (new, nseq) = new_project();
    let mut h = History::new(new);
    let mut report = Report::default();
    h.begin("Import DAWproject").unwrap();
    let states = apply(&mut h, &imp, nseq, &mut report).expect("applies");
    h.commit().unwrap();
    let mut out = h.doc().clone();
    for (slot, bytes) in states {
        out = core_model::state::capture(&out, slot, &bytes)
            .expect("captures")
            .0;
    }
    (out, nseq)
}

#[test]
fn dawproject_export_bakes_curve_within_half_percent() {
    let (doc, seq, _, _) = curved_fixture(&[
        (0, 0.0, SegmentShape::EaseIn { bend: 1000 }),
        (2 * BAR, 1.0, SegmentShape::Straight),
    ]);
    let (back, bseq) = dawproject_back(&doc, seq);
    let n = fader_points(&back, bseq).len();
    assert!(n > 2, "the curve came back as {n} points");
    assert!(fader_points(&back, bseq).iter().all(|p| p.2.is_straight()));
    let w = worst(&doc, seq, &back, bseq);
    println!("dawproject EaseIn{{1000}} worst error {w}");
    assert!(w <= 0.005, "worst error {w}");
}

#[test]
fn dawproject_tempo_curve_within_0_1_bpm() {
    let (doc, seq) = fixture();
    let mut h = History::new(doc);
    let tempo = TempoMap::new(vec![
        TempoPoint {
            tick: Tick(0),
            bpm: Bpm::whole(100),
            shape: SegmentShape::SCurve { bend: 500 },
        },
        TempoPoint::hold(Tick(4 * BAR), Bpm::whole(160)),
    ])
    .unwrap();
    run(
        &mut h,
        Command::Sequence(SequenceCmd::SetTempo {
            seq,
            tempo: tempo.clone(),
        }),
    );
    let (back, bseq) = dawproject_back(h.doc(), seq);
    let got = &back.sequence(bseq).unwrap().tempo;
    let mut worst = 0.0f64;
    for t in (0..=4 * BAR).step_by(400) {
        worst = worst.max((tempo.bpm_at(Tick(t)) - got.bpm_at(Tick(t))).abs());
    }
    println!("dawproject tempo worst error {worst} BPM");
    assert!(worst <= 0.1, "worst {worst}");
    assert!(got.points().len() > 2);
}

/// An audio song with a fader curve, and its audio track's strip.
fn aaf_doc() -> (Document, SeqId) {
    let mut b = Builder::new();
    let (seq, lane, _, _) = song(&mut b, "Lead");
    b.notes(seq, lane, &[(0, 60, 0x8000, Q)]).unwrap();
    let (keys, strip) = audio_track(&mut b, seq, "Keys");
    let wide = media(&mut b, "wide", 480_000, 2);
    b.region(
        seq,
        keys,
        0,
        wide,
        0,
        400_000,
        0.0,
        Fade::default(),
        Fade::default(),
    )
    .unwrap();
    b.events(
        seq,
        keys,
        vec![
            shaped(strip, 0, 0.0, SegmentShape::EaseIn { bend: 1000 }),
            shaped(strip, 2 * BAR, 1.0, SegmentShape::Straight),
        ],
    )
    .unwrap();
    (b.finish(), seq)
}

#[test]
fn aaf_export_bakes_fader_curve() {
    let (doc, seq) = aaf_doc();
    let o = AafOptions {
        seq,
        embed: true,
        depth: BitDepth::Int24,
        stereo: Stereo::MonoPairs,
        hour_start: false,
        fps: Fps::F25,
        clip_gain: true,
        automation: true,
        left_out: core_io::dawproject::export::LeftOutAudio::new(),
    };
    let env = AafEnvOut {
        app_version: "1.2.3",
        export_id: "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0",
        modified: 1_700_000_000,
    };
    let x = aaf_export(&doc, &o, &env, &never()).expect("exports");
    let dir = tempfile::tempdir().unwrap();
    let p = common::aaf::write_export(&doc, &x, dir.path(), 24);
    let midi = x.midi.as_ref().map(|bytes| {
        parse(
            bytes,
            &ImportOptions {
                split_channels: None,
                mpe: true,
            },
            &Limits::default(),
            &never(),
        )
        .expect("the MIDI file parses")
    });
    let f = AafFile::open(&p, None, &AafLimits::default(), &never()).expect("opens");
    let audio = f.audio().to_vec();
    let item = |a: &core_io::dawproject::package::AudioRef, channels: u16| Imported {
        path: format!("Media/{} {}.caf", a.name, a.key),
        name: a.name.clone(),
        original_name: format!("{}.wav", a.name),
        channels,
        sample_rate: a.sample_rate,
        length_frames: a.frames,
        content_hash: format!("hash {}", a.key),
        clipped: 0,
    };
    let mut sources: BTreeMap<usize, MediaSource> = audio
        .iter()
        .map(|a| (a.key, MediaSource::Online(vec![item(a, a.channels)])))
        .collect();
    let joined = pairs(f.composition(), &sources, true);
    for p in &joined {
        for (l, _) in &p.media {
            let a = audio.iter().find(|a| a.key == *l).unwrap();
            sources.insert(*l, MediaSource::Online(vec![item(a, 2)]));
        }
    }
    let (new, nseq) = new_project();
    let (tempo, start) = tempo_and_start(midi.as_ref(), new.sequence(nseq).unwrap(), true).unwrap();
    let imp = aaf_map(
        f.composition(),
        &sources,
        &joined,
        &AafEnv {
            rate: 48_000,
            tempo: &tempo,
            start,
            join_pairs: true,
            audio: &audio,
        },
        &never(),
    )
    .expect("maps");
    let mut h = History::new(new);
    let mut report = Report::default();
    h.begin(AAF_LABEL).unwrap();
    aaf_apply(
        &mut h,
        &imp,
        midi.as_ref(),
        &AafPlace {
            seq: nseq,
            new_project: true,
        },
        &mut report,
    )
    .expect("applies");
    h.commit().unwrap();
    let back = h.doc().clone();
    let n = fader_points(&back, nseq).len();
    assert!(n > 2, "the curve came back as {n} points");
    let w = worst(&doc, seq, &back, nseq);
    println!("aaf EaseIn{{1000}} worst error {w}");
    assert!(w <= 0.005, "worst error {w}");
}

/// The merge of a file made from `t`, edited by `edit`, into `t`'s own
/// project.
fn merged(
    t: &common::merge::Trip,
    edit: impl FnOnce(&mut DpProject, &mut core_io::dawproject::DpMetaData),
) -> Document {
    let path = return_file(t, Strip::Nothing, edit);
    let plan = plan(
        t.snapshot.clone(),
        theirs_of(t, &path),
        &t.base_doc,
        false,
        &never(),
    )
    .expect("plans");
    let mut h = History::new(t.base_doc.clone());
    let mut report = Report::default();
    h.begin(LABEL).expect("begins");
    apply_merge(&mut h, &plan, "2026-12-12", &mut report).expect("applies");
    h.commit().expect("commits");
    h.doc().clone()
}

#[test]
fn round_trip_keeps_shapes_when_unchanged() {
    let (doc, seq, _, _) = curved_fixture(&[
        (0, 0.0, SegmentShape::EaseOut { bend: 500 }),
        (2 * BAR, 1.0, SegmentShape::Straight),
    ]);
    let t = merge_trip(&doc, seq);
    let after = merged(&t, |_, _| {});
    let pts = fader_points(&after, seq);
    assert_eq!(
        pts,
        vec![
            (Tick(0), 0.0, SegmentShape::EaseOut { bend: 500 }),
            (Tick(2 * BAR), 1.0, SegmentShape::Straight),
        ]
    );
    assert_eq!(
        core_model::file::to_json(&after).unwrap(),
        core_model::file::to_json(&doc).unwrap()
    );
}

/// The first fader `Points` of the file with more than two points.
fn baked_fader(p: &mut DpProject) -> &mut DpPoints {
    fn walk(items: &mut [DpTimeline]) -> Option<&mut DpPoints> {
        for i in items {
            match i {
                DpTimeline::Points(pts) if pts.points.len() > 2 => return Some(pts),
                DpTimeline::Lanes(l) => {
                    if let Some(x) = walk(&mut l.items) {
                        return Some(x);
                    }
                }
                _ => {}
            }
        }
        None
    }
    let lanes = p.arrangement.as_mut().unwrap().lanes.as_mut().unwrap();
    walk(&mut lanes.items).expect("a baked curve in the file")
}

#[test]
fn round_trip_replaces_curve_when_changed() {
    let (doc, seq, _, _) = curved_fixture(&[
        (0, 0.0, SegmentShape::EaseOut { bend: 500 }),
        (2 * BAR, 1.0, SegmentShape::Straight),
    ]);
    let t = merge_trip(&doc, seq);
    let after = merged(&t, |p, _| {
        let pts = baked_fader(p);
        let last = pts.points.last_mut().unwrap();
        if let core_io::dawproject::DpPointValue::Real(v, _) = &mut last.value {
            *v *= 0.5;
        }
    });
    let pts = fader_points(&after, seq);
    assert!(
        pts.len() > 2,
        "the file's points replace the curve: {pts:?}"
    );
    assert!(pts.iter().all(|p| p.2.is_straight()));
    assert!(pts.last().unwrap().1 < 0.9, "the edit landed: {pts:?}");
}

#[test]
fn smf_curved_tempo_steps() {
    let steps = |shape: SegmentShape| {
        let (doc, seq) = fixture();
        let mut h = History::new(doc);
        let tempo = TempoMap::new(vec![
            TempoPoint {
                tick: Tick(0),
                bpm: Bpm::whole(100),
                shape,
            },
            TempoPoint::hold(Tick(BAR), Bpm::whole(160)),
        ])
        .unwrap();
        run(
            &mut h,
            Command::Sequence(SequenceCmd::SetTempo { seq, tempo }),
        );
        let (f, _) = to_smf(
            h.doc(),
            &SmfOptions {
                seq,
                lanes: vec![],
                type0: false,
                ppq: 960,
                mpe: false,
            },
        )
        .unwrap();
        f.tracks[0]
            .events
            .iter()
            .filter(|(_, e)| matches!(e, SmfEvent::Meta { kind: 0x51, .. }))
            .count()
    };
    let straight = steps(SegmentShape::Straight);
    assert!(straight > 2);
    assert_eq!(steps(SegmentShape::SCurve { bend: 500 }), straight);
    assert_eq!(steps(SegmentShape::EaseIn { bend: 1000 }), straight);
}

/// The fixture with a new lane "Moves" that holds only VCA fader moves
/// (such a lane is no track in the file): `points` on a new VCA.
fn vca_fixture(points: &[(i64, f64, SegmentShape)]) -> (Document, SeqId) {
    let (doc, seq) = fixture();
    let mut h = History::new(doc);
    let r = h
        .execute(
            &Command::Groups(GroupCmd::NewVca {
                name: "Moves".into(),
                colour: Swatch::Red,
                members: Vec::new(),
            }),
            &ViewFilter::default(),
        )
        .unwrap();
    let vca = r
        .created
        .iter()
        .find_map(|id| match id {
            AnyId::Vca(v) => Some(*v),
            _ => None,
        })
        .unwrap();
    let r = h
        .execute(
            &Command::Lane(LaneCmd::Add {
                seq,
                name: "Moves".into(),
                index: None,
            }),
            &ViewFilter::default(),
        )
        .unwrap();
    let lane = r
        .created
        .iter()
        .find_map(|id| match id {
            AnyId::Lane(l) => Some(*l),
            _ => None,
        })
        .unwrap();
    let events = points
        .iter()
        .map(|p| {
            EventSpec::new(
                Tick(p.0),
                EventBody::automation_shaped(AutomationTarget::VcaFader(vca), p.1, p.2),
            )
        })
        .collect();
    run(
        &mut h,
        Command::Event(EventCmd::Insert { seq, lane, events }),
    );
    (h.doc().clone(), seq)
}

#[test]
fn dawproject_export_bakes_vca_only_lane_curve() {
    let (doc, seq) = vca_fixture(&[
        (0, 0.0, SegmentShape::EaseIn { bend: 1000 }),
        (2 * BAR, 1.0, SegmentShape::Straight),
    ]);
    let (back, bseq) = dawproject_back(&doc, seq);
    assert!(fader_points(&back, bseq).len() > 2, "baked on a VCA lane");
    let w = worst(&doc, seq, &back, bseq);
    println!("vca EaseIn{{1000}} worst error {w}");
    assert!(w <= 0.005, "worst error {w}");
}

/// A hold keeps its value until just before the next point.
fn assert_holds(doc: &Document, seq: SeqId, back: &Document, bseq: SeqId) {
    let tempo = &doc.sequence(seq).unwrap().tempo;
    let at = |t: i64| tempo.tick_to_seconds(Tick(t)) * RATE;
    let (a, b) = (at(0), at(2 * BAR));
    for k in [0.0, 0.1, 0.5, 0.9, 0.99] {
        let f = a + (b - a) * k;
        let v = value_at(back, bseq, f);
        assert!((v - 0.2).abs() <= 0.005, "at {k} of the span: {v}");
    }
    let end = value_at(back, bseq, b);
    assert!((end - 0.8).abs() <= 0.005, "at the next point: {end}");
    assert!(fader_points(back, bseq).iter().all(|p| p.2.is_straight()));
}

#[test]
fn dawproject_export_bakes_hold_on_a_fader() {
    let (doc, seq, _, _) = curved_fixture(&[
        (0, 0.2, SegmentShape::Hold),
        (2 * BAR, 0.8, SegmentShape::Straight),
    ]);
    let (back, bseq) = dawproject_back(&doc, seq);
    assert_holds(&doc, seq, &back, bseq);
}

#[test]
fn dawproject_export_bakes_hold_on_a_vca_only_lane() {
    let (doc, seq) = vca_fixture(&[
        (0, 0.2, SegmentShape::Hold),
        (2 * BAR, 0.8, SegmentShape::Straight),
    ]);
    let (back, bseq) = dawproject_back(&doc, seq);
    assert_holds(&doc, seq, &back, bseq);
}

#[test]
fn round_trip_keeps_vca_shapes_when_unchanged() {
    let (doc, seq) = vca_fixture(&[
        (0, 0.0, SegmentShape::EaseIn { bend: 700 }),
        (2 * BAR, 1.0, SegmentShape::Straight),
    ]);
    let t = merge_trip(&doc, seq);
    let after = merged(&t, |_, _| {});
    assert_eq!(fader_points(&after, seq), fader_points(&doc, seq));
    assert_eq!(
        core_model::file::to_json(&after).unwrap(),
        core_model::file::to_json(&doc).unwrap()
    );
}
