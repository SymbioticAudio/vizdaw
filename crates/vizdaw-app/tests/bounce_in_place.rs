//! Bounce in Place in the app: what the two commands bounce, what they ask,
//! and what the user sees until the new tracks are there.

use std::sync::Arc;

use core_control::ErrorCode;
use core_control::co_producer::Planned;
use core_control::registry::ArgValue;
use vizdaw_app::DocumentModel;
use vizdaw_app::bounce_in_place::{self as bounce, REGION, TITLE, TRACK};
use vizdaw_app::commands;
use vizdaw_app::normalize::NORMALIZE_RUNNING;
use vizdaw_app::session::DocSession;
use vizdaw_app::testing::{
    FakeSession, JobRequest, JobScript, audio_fake, block_row, crossfade_fake, demo_fake, lane_row,
};
use vizdaw_ffi::blocks::{BlockKind, BlockRow};
use vizdaw_ffi::edit::LaneRef;
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_ffi::{InPlaceCheckRow, InPlaceReportRow, InPlaceRequestRow, JobKindRow, VizError};

const SEQ: u64 = 3;
const GROOVE: u64 = 30;
const CHORDS: u64 = 31;
const NEW: u64 = 32;
const SAID: &str = "Bounced Groove to “Groove (bounced)”. Groove is muted. Undo brings it back.";

fn model(f: FakeSession) -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(f);
    let m = DocumentModel::new(f.clone()).unwrap();
    (f, m)
}

fn song() -> (Arc<FakeSession>, DocumentModel) {
    model(demo_fake())
}

fn select(m: &mut DocumentModel, lanes: &[u64], events: &[u64]) {
    m.set_selection(SelectionRow {
        time_range: None,
        lanes: lanes
            .iter()
            .map(|&lane| LaneRef { seq: SEQ, lane })
            .collect(),
        events: events.to_vec(),
    });
}

/// Every bounce that was started.
fn asked(f: &FakeSession) -> Vec<InPlaceRequestRow> {
    let jobs = f.jobs_started().into_iter();
    jobs.filter_map(|j| match j.request {
        JobRequest::BounceInPlace(r) => Some(r),
        _ => None,
    })
    .collect()
}

fn tracks(lanes: &[u64]) -> InPlaceRequestRow {
    InPlaceRequestRow {
        seq: SEQ,
        lanes: lanes.to_vec(),
        regions: vec![],
    }
}

fn regions(regions: &[u64]) -> InPlaceRequestRow {
    InPlaceRequestRow {
        seq: SEQ,
        lanes: vec![],
        regions: regions.to_vec(),
    }
}

/// The next bounce of Groove runs for a poll, and then its track is there.
fn lands(f: &FakeSession) {
    f.script_job(JobScript::done().steps(&[0.5]));
    f.set_in_place_report(InPlaceReportRow {
        new_lanes: vec![NEW],
        sentences: vec![SAID.into()],
    });
}

/// The poll that lands it.
fn land(f: &FakeSession, m: &mut DocumentModel) {
    let row = |id, name| lane_row(id, name, false);
    f.set_lanes(
        SEQ,
        vec![
            row(GROOVE, "Groove"),
            row(NEW, "Groove (bounced)"),
            row(CHORDS, "Chords"),
        ],
    );
    f.changed();
    m.poll_jobs();
    assert!(m.jobs().is_empty());
}

fn banner(m: &DocumentModel) -> String {
    m.banners()[0].text()
}

fn text(name: &str, value: &str) -> (String, ArgValue) {
    (name.into(), ArgValue::Text(value.into()))
}

fn int(name: &str, value: u64) -> (String, ArgValue) {
    (name.into(), ArgValue::Int(value as i64))
}

#[test]
fn it_bounces_the_selected_tracks() {
    let (f, mut m) = song();
    assert!(!commands::enabled(TRACK, &m));
    let e = commands::perform_from_menu(TRACK, &mut m).unwrap_err();
    assert_eq!(e.message, "Select a track in the arrangement first.");
    assert_eq!(m.status(), Some(e.message.as_str()));
    // From the top, however they were chosen.
    select(&mut m, &[CHORDS, GROOVE], &[]);
    assert!(commands::enabled(TRACK, &m));
    f.script_job(JobScript::done().steps(&[0.5]));
    let ran = commands::perform_from_menu(TRACK, &mut m).unwrap();
    assert_eq!(asked(&f), [tracks(&[GROOVE, CHORDS])]);
    assert_eq!(ran.job, Some(m.jobs()[0].id));
    assert_eq!(m.jobs()[0].kind, JobKindRow::BounceInPlace);
    assert_eq!(banner(&m), "Bouncing 2 tracks in place…");
    assert_eq!(m.banners()[0].button().as_deref(), Some("Cancel"));
}

/// It would hear the old gain, and add nothing once the new one is there.
#[test]
fn it_waits_for_a_normalize() {
    let (f, mut m) = model(audio_fake());
    let plan = |id: &str| {
        [Planned {
            id: id.into(),
            args: vec![],
        }]
    };
    select(&mut m, &[GROOVE], &[]);
    assert_eq!(bounce::preview_refusal(&m, &plan(TRACK)), None);
    m.normalize_events(&[71], -1.).unwrap();
    let refused = |m: &mut DocumentModel| {
        let e = commands::perform_from_menu(TRACK, m).unwrap_err();
        assert_eq!(e.code, ErrorCode::Busy);
        assert_eq!(e.message, NORMALIZE_RUNNING);
        assert_eq!(m.status(), Some(NORMALIZE_RUNNING));
        assert_eq!(bounce::preview_refusal(m, &plan(REGION)), Some(e));
        assert_eq!(bounce::preview_refusal(m, &plan("track.delete")), None);
        assert!(asked(&f).is_empty());
    };
    // While it waits for its thread, and while it runs.
    refused(&mut m);
    let normalize = m.take_normalize_read().unwrap();
    refused(&mut m);
    m.land_normalize(normalize.run());
    f.script_job(JobScript::done().steps(&[0.5]));
    commands::perform_from_menu(TRACK, &mut m).unwrap();
    assert_eq!(asked(&f), [tracks(&[GROOVE])]);
}

#[test]
fn regions_on_two_tracks_make_two_tracks() {
    let (f, mut m) = model(crossfade_fake());
    assert!(!commands::enabled(REGION, &m));
    let e = commands::perform_from_menu(REGION, &mut m).unwrap_err();
    assert_eq!(e.message, "Select a region first.");
    select(&mut m, &[GROOVE, CHORDS], &[12, 10]);
    assert!(commands::enabled(REGION, &m));
    f.script_job(JobScript::done().steps(&[0.5]));
    commands::perform_from_menu(REGION, &mut m).unwrap();
    assert_eq!(asked(&f), [regions(&[10, 12])]);
    assert_eq!(banner(&m), "Bouncing 2 tracks in place…");
}

/// The header's and the region menu's item acts on its own track or region,
/// and on the others only if it is one of them.
#[test]
fn a_menu_item_acts_on_the_selection_it_is_in() {
    let (_, mut m) = model(crossfade_fake());
    select(&mut m, &[GROOVE], &[]);
    assert_eq!(bounce::from_track(&m, CHORDS), Some(tracks(&[CHORDS])));
    select(&mut m, &[GROOVE, CHORDS], &[10, 12]);
    let both = Some(tracks(&[GROOVE, CHORDS]));
    assert_eq!(bounce::from_track(&m, CHORDS), both);
    assert_eq!(bounce::from_region(&m, 12), Some(regions(&[10, 12])));
    assert_eq!(bounce::from_region(&m, 11), Some(regions(&[11])));
}

/// A reference is bounced with the regions beside it.
#[test]
fn a_selected_reference_goes_along() {
    let f = crossfade_fake();
    f.set_blocks(
        SEQ,
        CHORDS,
        vec![BlockRow {
            kind: BlockKind::Reference,
            ..block_row(122_880, 184_320, &[50])
        }],
    );
    let (f, mut m) = model(f);
    select(&mut m, &[GROOVE, CHORDS], &[10, 50]);
    commands::perform_from_menu(REGION, &mut m).unwrap();
    assert_eq!(asked(&f), [regions(&[10, 50])]);
}

#[test]
fn it_bounces_what_is_named() {
    let (f, mut m) = song();
    for (id, args, want) in [
        (TRACK, vec![int("lane", CHORDS)], tracks(&[CHORDS])),
        (
            TRACK,
            vec![int("seq", SEQ), text("lanes", "30, 31")],
            tracks(&[GROOVE, CHORDS]),
        ),
        (REGION, vec![text("events", "0,7")], regions(&[0, 7])),
    ] {
        commands::run(id, &args, &mut m).unwrap();
        assert_eq!(asked(&f).last(), Some(&want), "{args:?}");
        while !m.jobs().is_empty() {
            m.poll_jobs();
        }
    }
    let before = asked(&f).len();
    for args in [
        vec![int("lane", GROOVE), text("lanes", "31")],
        vec![text("lanes", "x")],
        vec![text("events", "7")],
        vec![int("without_missing", 1)],
    ] {
        let e = commands::run(TRACK, &args, &mut m).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidParams, "{args:?}");
    }
    assert_eq!(asked(&f).len(), before);
}

const QUESTION: &str = "Reverb X is missing. Bounce Groove without it?";

fn missing(f: &FakeSession) {
    f.set_in_place_check(InPlaceCheckRow {
        question: Some(QUESTION.into()),
        ..Default::default()
    });
}

#[test]
fn a_missing_plug_in_asks_first() {
    let (f, mut m) = song();
    missing(&f);
    select(&mut m, &[GROOVE], &[]);
    let e = commands::perform_from_menu(TRACK, &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::DialogRequired);
    assert_eq!(e.dialog.as_deref(), Some(TITLE));
    // On the control channel there is no dialog: the error says it all.
    assert!(e.message.starts_with(QUESTION), "{}", e.message);
    assert!(e.message.contains("`without_missing`"), "{}", e.message);
    assert_eq!(m.status(), None);
    let (r, question) = m.take_bounce_question().expect("a question");
    assert_eq!((&r, question.as_str()), (&tracks(&[GROOVE]), QUESTION));
    assert_eq!(asked(&f), []);
    // Bounce, whatever is selected by now.
    select(&mut m, &[CHORDS], &[]);
    bounce::start(&mut m, r, true).unwrap();
    assert_eq!(asked(&f), [tracks(&[GROOVE])]);
    let yes = "bounce_in_place without_missing=true".to_string();
    assert!(f.calls().contains(&yes));
    // Or answered from the first.
    let args = [
        int("lane", CHORDS),
        ("without_missing".into(), ArgValue::Flag(true)),
    ];
    commands::run(TRACK, &args, &mut m).unwrap();
    assert_eq!(asked(&f).len(), 2);
}

#[test]
fn cancel_starts_nothing() {
    let (f, mut m) = song();
    missing(&f);
    select(&mut m, &[GROOVE], &[]);
    commands::perform_from_menu(TRACK, &mut m).unwrap_err();
    // Cancel drops the question, and it is asked anew the next time.
    assert!(m.take_bounce_question().is_some());
    assert_eq!(m.take_bounce_question(), None);
    m.poll_jobs();
    assert_eq!((asked(&f), m.jobs().len()), (vec![], 0));
    commands::perform_from_menu(TRACK, &mut m).unwrap_err();
    assert!(m.take_bounce_question().is_some());
}

#[test]
fn a_refusal_is_in_the_status_line() {
    let (f, mut m) = song();
    let why = "Groove plays an external instrument. Use Track Synth… to record it.";
    f.set_in_place_check(InPlaceCheckRow {
        refusal: Some(why.into()),
        ..Default::default()
    });
    select(&mut m, &[GROOVE], &[]);
    let e = commands::perform_from_menu(TRACK, &mut m).unwrap_err();
    assert_eq!((e.dialog, e.message.as_str()), (None, why));
    assert_eq!(m.status(), Some(why));
    // As is one that comes only at the start.
    f.set_in_place_check(InPlaceCheckRow::default());
    let busy = VizError::Busy {
        message: "A bounce is running.".into(),
    };
    f.fail_next("bounce_in_place", busy);
    let e = commands::perform_from_menu(TRACK, &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::Busy);
    assert_eq!(m.status(), Some("A bounce is running."));
    assert!(m.jobs().is_empty());
}

#[test]
fn the_new_track_is_selected() {
    let (f, mut m) = song();
    lands(&f);
    select(&mut m, &[GROOVE], &[]);
    commands::perform_from_menu(TRACK, &mut m).unwrap();
    assert_eq!(banner(&m), "Bouncing Groove in place…");
    assert_eq!(m.selected_lanes(), [GROOVE]);
    land(&f, &mut m);
    assert_eq!(m.status(), Some(SAID));
    assert_eq!(m.selected_lanes(), [NEW]);
}

#[test]
fn a_new_selection_is_left_alone() {
    let (f, mut m) = song();
    lands(&f);
    select(&mut m, &[GROOVE], &[]);
    commands::perform_from_menu(TRACK, &mut m).unwrap();
    select(&mut m, &[CHORDS], &[]);
    land(&f, &mut m);
    assert_eq!(m.selected_lanes(), [CHORDS]);
    assert_eq!(m.status(), Some(SAID));
    // Nor does Co-Producer's bounce change what the user selected.
    lands(&f);
    select(&mut m, &[GROOVE], &[]);
    f.co_producer_enter("2026-12-31".into()).unwrap();
    commands::perform_from_menu(TRACK, &mut m).unwrap();
    f.co_producer_leave();
    land(&f, &mut m);
    assert_eq!(m.selected_lanes(), [GROOVE]);
    // Nor is another sequence's touched.
    lands(&f);
    select(&mut m, &[GROOVE], &[]);
    commands::perform_from_menu(TRACK, &mut m).unwrap();
    m.select(Some(2));
    let before = m.selection().clone();
    land(&f, &mut m);
    assert_eq!(m.selection(), &before);
}

/// What the check remarks is told at once and again at the end.
#[test]
fn what_the_check_remarks_is_told() {
    let (f, mut m) = song();
    let note = "The loops on Groove are left out. Use To Track in the looper.";
    f.set_in_place_check(InPlaceCheckRow {
        notes: vec![note.into()],
        ..Default::default()
    });
    lands(&f);
    select(&mut m, &[GROOVE], &[]);
    commands::perform_from_menu(TRACK, &mut m).unwrap();
    assert_eq!(m.status(), Some(note));
    land(&f, &mut m);
    assert_eq!(m.status(), Some(format!("{SAID} {note}").as_str()));
}

/// What the bounce itself says at the end too is not said twice.
#[test]
fn a_remark_that_the_bounce_repeats_is_told_once() {
    let (f, mut m) = song();
    f.set_in_place_check(InPlaceCheckRow {
        notes: vec![SAID.into()],
        ..Default::default()
    });
    lands(&f);
    select(&mut m, &[GROOVE], &[]);
    commands::perform_from_menu(TRACK, &mut m).unwrap();
    land(&f, &mut m);
    assert_eq!(m.status(), Some(SAID));
}

/// A finished bounce can wait for automation that is being written.
#[test]
fn what_it_waits_for_is_shown() {
    let (f, mut m) = song();
    let waits = "Stop the song to add the bounce. It waits for the automation that is being \
                 written on Groove.";
    f.script_job(JobScript::done().steps(&[1.0]).says(waits));
    select(&mut m, &[GROOVE], &[]);
    commands::perform_from_menu(TRACK, &mut m).unwrap();
    assert_eq!(banner(&m), waits);
    // And told on the control channel when a call has waited too long.
    let told = vizdaw_app::jobs::expired_message(&m.jobs()[0]);
    assert!(
        told.ends_with(&format!("it was not cancelled. {waits}")),
        "{told}"
    );
}

#[test]
fn a_failed_job_has_a_title() {
    let (f, mut m) = song();
    let why = "Groove was changed meanwhile, so nothing was added.";
    f.script_job(JobScript::failed(why));
    select(&mut m, &[GROOVE], &[]);
    commands::perform_from_menu(TRACK, &mut m).unwrap();
    let alert = m.alert.take().expect("an alert");
    assert_eq!(alert.title, "Bounce in Place Failed");
    assert_eq!(alert.message, why);
    assert_eq!(m.selected_lanes(), [GROOVE]);
}

/// A cancelled one ends quietly.
#[test]
fn a_cancelled_job_says_nothing() {
    let (f, mut m) = song();
    f.script_job(JobScript::done().steps(&[0.1, 0.2]));
    select(&mut m, &[GROOVE], &[]);
    commands::perform_from_menu(TRACK, &mut m).unwrap();
    m.run_banner(m.banners()[0].action().unwrap());
    m.poll_jobs();
    assert!(m.jobs().is_empty() && m.alert.is_none());
    assert_eq!(m.selected_lanes(), [GROOVE]);
    assert_eq!(f.cancelled_jobs().len(), 1);
}

/// A hidden track that an editor selected is not bounced unseen from the
/// arrangement; one that is named is.
#[test]
fn a_hidden_track_is_not_bounced_unseen() {
    let f = crossfade_fake();
    let mut hidden = lane_row(CHORDS, "Chords", false);
    hidden.hidden = true;
    f.set_lanes(SEQ, vec![lane_row(GROOVE, "Groove", false), hidden]);
    let (f, mut m) = model(f);
    select(&mut m, &[CHORDS], &[12]);
    for id in [TRACK, REGION] {
        assert!(!commands::enabled(id, &m));
        commands::perform_from_menu(id, &mut m).unwrap_err();
        assert_eq!(m.status(), Some("1 hidden track left out"), "{id}");
    }
    select(&mut m, &[GROOVE, CHORDS], &[10, 12]);
    assert_eq!(bounce::from_track(&m, GROOVE), Some(tracks(&[GROOVE])));
    assert_eq!(bounce::from_region(&m, 10), Some(regions(&[10])));
    for id in [TRACK, REGION] {
        f.script_job(JobScript::done());
        commands::perform_from_menu(id, &mut m).unwrap();
        m.poll_jobs();
    }
    f.script_job(JobScript::done());
    commands::run(TRACK, &[int("lane", CHORDS)], &mut m).unwrap();
    assert_eq!(
        asked(&f),
        [tracks(&[GROOVE]), regions(&[10]), tracks(&[CHORDS])]
    );
}

/// A hidden track that was selected too is named as left out, while the
/// bounce runs and when it has landed; not one that was not selected, nor for
/// what is named or clicked outside the selection.
#[test]
fn a_hidden_track_left_out_is_told() {
    let f = crossfade_fake();
    let hide = |id, name| {
        let mut l = lane_row(id, name, false);
        l.hidden = true;
        l
    };
    let lanes = vec![
        lane_row(GROOVE, "Groove", false),
        hide(CHORDS, "Chords"),
        hide(77, "Other"),
    ];
    f.set_lanes(SEQ, lanes);
    let (f, mut m) = model(f);
    let left = "1 hidden track left out.";
    let ends = |m: &mut DocumentModel, run: &dyn Fn(&mut DocumentModel), said: bool| {
        f.script_job(JobScript::done().steps(&[0.5]));
        f.set_in_place_report(InPlaceReportRow {
            new_lanes: vec![],
            sentences: vec![SAID.into()],
        });
        run(m);
        assert_eq!(m.status(), said.then_some(left));
        m.poll_jobs();
        let all = format!("{SAID} {left}");
        assert_eq!(m.status(), Some(if said { all.as_str() } else { SAID }));
    };
    select(&mut m, &[GROOVE, CHORDS], &[10, 12]);
    for id in [TRACK, REGION] {
        let run = |m: &mut DocumentModel| {
            commands::perform_from_menu(id, m).unwrap();
        };
        ends(&mut m, &run, true);
    }
    // The header's and the region's own menu.
    let header = |m: &mut DocumentModel| {
        let r = bounce::from_track(m, GROOVE).unwrap();
        bounce::start(m, r, false).unwrap();
    };
    ends(&mut m, &header, true);
    let region = |m: &mut DocumentModel| {
        let r = bounce::from_region(m, 10).unwrap();
        bounce::start(m, r, false).unwrap();
    };
    ends(&mut m, &region, true);
    let named = |m: &mut DocumentModel| {
        commands::run(TRACK, &[int("lane", GROOVE)], m).unwrap();
    };
    ends(&mut m, &named, false);
    select(&mut m, &[CHORDS], &[12]);
    ends(&mut m, &header, false);
    ends(&mut m, &region, false);
    select(&mut m, &[GROOVE], &[10]);
    ends(&mut m, &header, false);
}
