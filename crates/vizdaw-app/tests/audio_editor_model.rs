//! The Audio Editor's model (slice 10f Task 3): Swift
//! `T/AudioEditorModelTests.swift`, ported by name with every assertion,
//! plus the per-document, read-only and write-count checks of 10e.

use std::sync::Arc;

use vizdaw_app::DocumentModel;
use vizdaw_app::audio_editor::{
    AudioBox, AudioEditorEntry, DEFAULT_PEAK_DB, EMPTY_MESSAGE, FrameAxis, REGION_BUSY,
};
use vizdaw_app::testing::{AudioFakeOptions, FakeSession, audio_fake, audio_fake_with};
use vizdaw_ffi::VizError;
use vizdaw_ffi::control::AudioEditorBoxRow;
use vizdaw_ffi::edit::{AudioEdit, CrossfadeLengthRow, EditCommand};
use vizdaw_ffi::events::{FadeRow, FadeShapeRow};
use vizdaw_ffi::selection::SelectionRow;

const DASH: &str = "\u{2013}";

fn doc(f: &Arc<FakeSession>) -> DocumentModel {
    DocumentModel::new(f.clone()).unwrap()
}

fn make() -> (Arc<FakeSession>, DocumentModel) {
    make_with(AudioFakeOptions::default())
}

fn make_with(o: AudioFakeOptions) -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(audio_fake_with(o));
    let m = doc(&f);
    (f, m)
}

/// Runs the waiting Normalize on this thread and lands it (slice 10g
/// Task 2).
fn run_normalize(m: &mut DocumentModel) {
    let req = m.take_normalize_read().expect("a Normalize waits");
    assert!(m.land_normalize(req.run()));
}

fn select(m: &mut DocumentModel, events: &[u64]) {
    m.set_selection(SelectionRow {
        time_range: None,
        lanes: vec![],
        events: events.to_vec(),
    });
}

fn audio(edit: AudioEdit) -> EditCommand {
    EditCommand::Audio { edit }
}

fn trim(front: i64, back: i64) -> EditCommand {
    audio(AudioEdit::Trim {
        event: 71,
        front_frames: front,
        back_frames: back,
    })
}

fn gain(db: f32) -> EditCommand {
    audio(AudioEdit::SetGain {
        event: 71,
        gain_db: db,
    })
}

fn fade(length: i64, shape: FadeShapeRow) -> FadeRow {
    FadeRow { length, shape }
}

fn fades(fade_in: FadeRow, fade_out: FadeRow) -> EditCommand {
    audio(AudioEdit::SetFades {
        event: 71,
        fade_in,
        fade_out,
    })
}

fn xfade(frames: u64, shape: FadeShapeRow) -> EditCommand {
    audio(AudioEdit::Crossfade {
        event: 71,
        length: CrossfadeLengthRow::Frames { frames },
        shape,
    })
}

fn busy(message: &str) -> VizError {
    VizError::Busy {
        message: message.into(),
    }
}

/// `StripEntry::clean`, as `NumberBox` commits its text: trimmed, U+2212
/// read as "-".
fn clean(s: &str) -> String {
    s.trim().replace('\u{2212}', "-")
}

fn fit71() -> FrameAxis {
    FrameAxis::fit(24_000, 48_000, 600., 96_000)
}

/// Bumps the snapshot through `idle`, lane (3, 30)'s revision with it.
fn next_snapshot_on_idle(f: &FakeSession, m: &mut DocumentModel) {
    let mut s = f.snap();
    s.version += 1;
    for r in &mut s.lane_revs {
        if (r.seq, r.lane) == (3, 30) {
            r.rev = s.version;
        }
    }
    f.set_idle(Some(s));
    m.idle();
}

#[test]
fn the_editor_follows_the_selected_region() {
    let (_f, mut m) = make();
    select(&mut m, &[71]);
    // A first sync before the pane has a width must not leave a sliver.
    m.audio_editor_sync(0.);
    // Nor does Fit Region at width 0.
    m.audio_fit();
    assert_eq!(m.audio_axis(), FrameAxis::default());
    assert_eq!(m.audio_shown_region(), None);
    m.audio_editor_sync(600.);
    assert_eq!(m.audio_axis(), fit71());
    let r = m.edited_region().expect("region 71");
    assert_eq!(r.row.id, 71);
    assert_eq!(r.lane, (3, 30));
    assert_eq!(r.media.as_ref().map(|x| x.id), Some(5));
    m.audio_editor_sync(600.);
    assert_eq!(m.audio_axis(), fit71());
    assert_eq!(m.audio_shown_region(), Some(71));
    m.audio_zoom_in();
    let zoomed = m.audio_axis();
    m.audio_editor_sync(600.);
    assert_eq!(m.audio_axis(), zoomed);
    assert_ne!(m.audio_axis(), fit71());
    select(&mut m, &[1]);
    assert!(m.edited_region().is_none());
    m.audio_editor_sync(600.);
    assert_eq!(m.audio_shown_region(), None);
    select(&mut m, &[71, 72]);
    assert!(m.edited_region().is_none());
    m.audio_editor_sync(600.);
    assert_eq!(m.audio_shown_region(), None);
    select(&mut m, &[71]);
    m.audio_editor_sync(600.);
    assert_eq!(m.audio_axis(), fit71());
    assert_eq!(m.audio_shown_region(), Some(71));
}

#[test]
fn a_vanished_region_shows_the_message() {
    let (f, mut m) = make();
    select(&mut m, &[71]);
    m.audio_editor_sync(600.);
    f.set_events(3, 30, vec![]);
    next_snapshot_on_idle(&f, &mut m);
    assert!(m.edited_region().is_none());
    let before = f.edits().len();
    assert!(!m.audio_editor_type(AudioBox::Gain, "-3"));
    assert_eq!(f.edits().len(), before);
    assert_eq!(m.status(), Some(EMPTY_MESSAGE));
    m.audio_editor_sync(600.);
    assert_eq!(m.audio_shown_region(), None);
    // No region: every box shows the dash, the Peak box too.
    for b in AudioBox::ALL {
        assert_eq!(m.audio_box_text(b), DASH, "{b:?}");
    }
    // Normalize with no region: refused, and nothing is measured.
    assert_eq!(m.audio_normalize(), Err(EMPTY_MESSAGE.to_owned()));
    assert!(f.normalizations().is_empty());
}

/// Return on any untouched box, a negative gain that is not a tenth
/// included, sends nothing.
#[test]
fn an_untouched_return_sends_nothing() {
    let (f, mut m) = make_with(AudioFakeOptions {
        gain_db: -0.63,
        fade_in: 100,
        fade_out: 12_000,
        ..Default::default()
    });
    select(&mut m, &[71]);
    assert_eq!(m.audio_box_text(AudioBox::Gain), "\u{2212}0.6 dB");
    assert_eq!(m.audio_box_text(AudioBox::Peak), "\u{2212}0.3 dB");
    for b in AudioBox::ALL {
        let shown = m.audio_box_text(b);
        let committed = clean(&shown);
        assert!(m.audio_editor_type(b, &committed), "{b:?} {committed}");
        assert!(m.audio_editor_type(b, &shown), "{b:?} {shown}");
    }
    assert!(f.edits().is_empty());
    assert_eq!(m.edited_region().unwrap().row.gain_db, -0.63);
    assert_eq!(m.audio_peak_db(), DEFAULT_PEAK_DB);
    // A typed value still commits.
    assert!(m.audio_editor_type(AudioBox::Gain, "-0.6 dB "));
    assert!(f.edits().is_empty(), "the same text, trimmed");
    assert!(m.audio_editor_type(AudioBox::Gain, "-0.7"));
    assert_eq!(f.edits(), vec![gain(-0.7)]);
}

#[test]
fn typed_gain_is_one_undo_step_and_a_refusal_sends_nothing() {
    let (f, mut m) = make();
    select(&mut m, &[71]);
    assert!(m.audio_editor_type(AudioBox::Gain, "-4.2"));
    assert_eq!(f.edits(), vec![gain(-4.2)]);
    assert!(!m.audio_editor_type(AudioBox::Gain, "abc"));
    assert_eq!(f.edits().len(), 1);
    assert_eq!(m.status(), Some(AudioEditorEntry::GAIN_HINT));
    assert!(m.audio_editor_type(AudioBox::Gain, "0"));
    assert_eq!(f.edits().len(), 1, "equal to the row's gain: nothing sent");
}

#[test]
fn typed_fades_clamp_to_what_the_other_leaves() {
    let (f, mut m) = make_with(AudioFakeOptions {
        fade_out: 12_000,
        ..Default::default()
    });
    select(&mut m, &[71]);
    assert!(m.audio_editor_type(AudioBox::FadeIn, "10 s"));
    assert_eq!(
        f.edits(),
        vec![fades(
            fade(36_000, FadeShapeRow::Linear),
            fade(12_000, FadeShapeRow::Linear)
        )]
    );
    assert!(m.audio_editor_type(AudioBox::FadeOut, "250"));
    assert_eq!(f.edits().len(), 1, "the fade out is 12 000 already");
    assert!(!m.audio_editor_type(AudioBox::FadeIn, "-5"));
    assert_eq!(m.status(), Some(AudioEditorEntry::FADE_HINT));
    assert_eq!(f.edits().len(), 1);
    // A fade that is not a whole ms shows rounded; committing the
    // unchanged text moves nothing.
    let (g, mut n) = make_with(AudioFakeOptions {
        fade_in: 100,
        ..Default::default()
    });
    select(&mut n, &[71]);
    assert_eq!(n.audio_box_text(AudioBox::FadeIn), "2 ms");
    assert!(n.audio_editor_type(AudioBox::FadeIn, "2 ms"));
    assert!(g.edits().is_empty());
}

/// A typed start or length snaps its new edge to a zero crossing (3 ms at
/// the media's rate), held to the same bounds; off, it does not ask.
#[test]
fn typed_trims_snap_to_zero_crossings() {
    let (f, mut m) = make();
    select(&mut m, &[71]);
    f.set_crossing(Some(|_, frame, _| frame / 1000 * 1000));
    // 0.26 s is media frame 12 480, snapped to 12 000.
    assert!(m.audio_editor_type(AudioBox::Start, "0.26"));
    assert_eq!(f.edits().last(), Some(&trim(-12_000, 0)));
    let last = *f.crossing_calls().last().expect("asked");
    assert_eq!((last.0, last.2), (5, 144));
    // 1.26 s long ends at 84 480, snapped to 84 000: 60 000 frames.
    assert!(m.audio_editor_type(AudioBox::Length, "1.26"));
    assert_eq!(f.edits().last(), Some(&trim(0, -12_000)));
    // A snap past the file is held to it.
    f.set_crossing(Some(|_, _, _| 500_000));
    assert!(m.audio_editor_type(AudioBox::Length, "1.26"));
    assert_eq!(f.edits().last(), Some(&trim(0, -24_000)));
    // Off: the typed frame as it is.
    m.set_zero_crossings(false);
    let asked = f.crossing_calls().len();
    assert!(m.audio_editor_type(AudioBox::Start, "0.26"));
    assert_eq!(f.edits().last(), Some(&trim(-11_520, 0)));
    assert_eq!(f.crossing_calls().len(), asked);
}

#[test]
fn typed_start_and_length_clamp() {
    let (f, mut m) = make();
    select(&mut m, &[71]);
    let trims = |m: &mut DocumentModel, b: AudioBox, text: &str| -> Option<EditCommand> {
        let before = f.edits().len();
        assert!(m.audio_editor_type(b, text), "{b:?} {text}");
        (f.edits().len() > before).then(|| f.edits().last().cloned().unwrap())
    };
    assert_eq!(
        trims(&mut m, AudioBox::Start, "0.25"),
        Some(trim(-12_000, 0))
    );
    assert_eq!(trims(&mut m, AudioBox::Start, "0"), Some(trim(-24_000, 0)));
    assert_eq!(trims(&mut m, AudioBox::Start, "10"), Some(trim(47_999, 0)));
    assert_eq!(
        trims(&mut m, AudioBox::Length, "1.25"),
        Some(trim(0, -12_000))
    );
    assert_eq!(
        trims(&mut m, AudioBox::Length, "10"),
        Some(trim(0, -24_000))
    );
    assert_eq!(trims(&mut m, AudioBox::Length, "0"), Some(trim(0, 47_999)));
    assert_eq!(m.audio_start_room(), 75_000);
    // An unreadable time is no room.
    f.set_seconds_at_error(Some(busy("busy")));
    assert_eq!(m.audio_start_room(), 0);
    assert_eq!(trims(&mut m, AudioBox::Start, "0"), None);
    f.set_seconds_at_error(None);

    // The sequence start: region 73 is at tick 0.
    select(&mut m, &[73]);
    assert_eq!(m.audio_start_room(), 0);
    assert_eq!(trims(&mut m, AudioBox::Start, "0"), None);
    assert_eq!(trims(&mut m, AudioBox::Start, "0.25"), None);

    let (g, mut n) = make_with(AudioFakeOptions {
        media: false,
        ..Default::default()
    });
    select(&mut n, &[71]);
    assert!(!n.audio_editor_type(AudioBox::Start, "1"));
    assert_eq!(n.status(), Some(AudioEditorEntry::NO_MEDIA_HINT));
    assert_eq!(n.audio_box_text(AudioBox::Start), DASH);
    assert_eq!(n.audio_start_room(), 0);
    assert!(g.edits().is_empty());
}

#[test]
fn shapes_keep_their_length() {
    let (f, mut m) = make_with(AudioFakeOptions {
        fade_in: 12_000,
        ..Default::default()
    });
    select(&mut m, &[71]);
    m.audio_set_shape(AudioBox::FadeIn, FadeShapeRow::SCurve);
    assert_eq!(
        f.edits(),
        vec![fades(
            fade(12_000, FadeShapeRow::SCurve),
            fade(0, FadeShapeRow::Linear)
        )]
    );
    m.audio_set_shape(AudioBox::FadeIn, FadeShapeRow::Linear);
    assert_eq!(f.edits().len(), 1);
}

#[test]
fn normalize_uses_the_typed_peak_and_never_a_dialog() {
    let (f, mut m) = make();
    select(&mut m, &[71]);
    assert!(m.audio_editor_type(AudioBox::Peak, "-1"));
    assert!(f.edits().is_empty());
    assert_eq!(m.audio_box_text(AudioBox::Peak), "\u{2212}1.0 dB");
    assert_eq!(m.audio_normalize(), Ok(()));
    run_normalize(&mut m);
    assert_eq!(f.normalizations(), vec![(vec![71], -1.0)]);
    let message = "The waveform of tone is still being built; try again in a moment.";
    f.set_normalize_error(Some(busy(message)));
    // It runs off the UI thread (slice 10g Ruling 2): busy lands later.
    assert_eq!(m.audio_normalize(), Ok(()));
    run_normalize(&mut m);
    assert_eq!(m.status(), Some(message));
    assert!(m.alert.is_none());
    assert_eq!(f.normalizations().len(), 1);
}

#[test]
fn the_zoom_buttons_stay_in_range() {
    let (_f, mut m) = make();
    select(&mut m, &[71]);
    m.audio_editor_sync(600.);
    for _ in 0..20 {
        m.audio_zoom_in();
    }
    assert_eq!(m.audio_axis().frames_per_point, 1.);
    for _ in 0..20 {
        m.audio_zoom_out();
    }
    assert_eq!(
        m.audio_axis().frames_per_point,
        FrameAxis::max_frames_per_point(96_000, 600.)
    );
    for _ in 0..10 {
        m.audio_taller();
    }
    assert_eq!(m.audio_amplitude(), 16);
    for _ in 0..10 {
        m.audio_shorter();
    }
    assert_eq!(m.audio_amplitude(), 1);
}

// Plan 6c Task 6: the Crossfade box.

fn crossfaded() -> AudioFakeOptions {
    AudioFakeOptions {
        fade_in: 2_400,
        overlap: Some(30_000),
        ..Default::default()
    }
}

#[test]
fn crossfade_box_types_ms_and_frames() {
    let (f, mut m) = make_with(crossfaded());
    select(&mut m, &[71]);
    assert_eq!(m.audio_box_text(AudioBox::Crossfade), "50 ms");
    assert_eq!(
        m.audio_box_text(AudioBox::FadeIn),
        DASH,
        "the fade in shows as the crossfade"
    );
    let x = |n| xfade(n, FadeShapeRow::Linear);
    assert!(m.audio_editor_type(AudioBox::Crossfade, "25 ms"));
    assert_eq!(f.edits(), vec![x(1_200)]);
    assert!(m.audio_editor_type(AudioBox::Crossfade, "999999 ms"));
    assert_eq!(f.edits().last(), Some(&x(30_000)), "held to the room");
    assert!(m.audio_editor_type(AudioBox::Crossfade, "0 frames"));
    assert_eq!(f.edits().last(), Some(&x(1)), "at least one frame");
    assert!(m.audio_editor_type(AudioBox::Crossfade, "50 ms"));
    assert!(m.audio_editor_type(AudioBox::Crossfade, "2400 frames"));
    assert_eq!(
        f.edits().len(),
        3,
        "its own text, or its own length, sends nothing"
    );
    assert!(!m.audio_editor_type(AudioBox::Crossfade, "1.5 frames"));
    assert_eq!(m.status(), Some(AudioEditorEntry::FADE_HINT));
    assert_eq!(f.edits().len(), 3);
}

#[test]
fn fade_in_box_refuses_on_a_crossfade() {
    let (f, mut m) = make_with(crossfaded());
    select(&mut m, &[71]);
    assert!(!m.audio_editor_type(AudioBox::FadeIn, "10 ms"));
    assert_eq!(m.status(), Some(AudioEditorEntry::CROSSFADE_IN_HINT));
    assert!(f.edits().is_empty());
}

#[test]
fn crossfade_box_without_a_crossfade() {
    let (f, mut m) = make_with(AudioFakeOptions {
        fade_in: 2_400,
        ..Default::default()
    });
    select(&mut m, &[71]);
    assert_eq!(m.audio_box_text(AudioBox::Crossfade), DASH);
    assert!(!m.audio_editor_type(AudioBox::Crossfade, "10 ms"));
    assert_eq!(m.status(), Some(AudioEditorEntry::NO_CROSSFADE_HINT));
    assert!(f.edits().is_empty());
    // The fade boxes read frames too.
    assert!(m.audio_editor_type(AudioBox::FadeOut, "480 frames"));
    assert_eq!(
        f.edits(),
        vec![fades(
            fade(2_400, FadeShapeRow::Linear),
            fade(480, FadeShapeRow::Linear)
        )]
    );
}

#[test]
fn crossfade_shape_picker_keeps_the_length() {
    let (f, mut m) = make_with(crossfaded());
    select(&mut m, &[71]);
    m.audio_set_shape(AudioBox::Crossfade, FadeShapeRow::EqualPower);
    assert_eq!(f.edits(), vec![xfade(2_400, FadeShapeRow::EqualPower)]);
    m.audio_set_shape(AudioBox::Crossfade, FadeShapeRow::Linear);
    assert_eq!(f.edits().len(), 1, "the same shape sends nothing");
    // Without a crossfade the picker sends nothing.
    let (g, mut n) = make_with(AudioFakeOptions {
        fade_in: 2_400,
        ..Default::default()
    });
    select(&mut n, &[71]);
    n.audio_set_shape(AudioBox::Crossfade, FadeShapeRow::SCurve);
    assert!(g.edits().is_empty());
}

#[test]
fn state_row_carries_the_crossfade() {
    let (_f, mut m) = make_with(crossfaded());
    select(&mut m, &[71]);
    let s = m.audio_editor_state();
    let row = |name: &str, text: &str| AudioEditorBoxRow {
        name: name.into(),
        text: text.into(),
    };
    assert!(s.boxes.contains(&row("crossfade", "50 ms")));
    assert!(s.boxes.contains(&row("fade_in", DASH)));
    let region = s.region.expect("region");
    assert!(region.crossfade);
    assert_eq!(region.crossfade_with, Some(72));
    let (_g, mut n) = make_with(AudioFakeOptions {
        fade_in: 2_400,
        ..Default::default()
    });
    select(&mut n, &[71]);
    let region = n.audio_editor_state().region.expect("region");
    assert!(!region.crossfade);
    assert_eq!(region.crossfade_with, None);
    assert_eq!(AudioBox::Crossfade.name(), "crossfade");
    assert_eq!(AudioBox::Crossfade.label(), "Crossfade Length");
    assert_eq!(AudioBox::Crossfade.hint(), AudioEditorEntry::FADE_HINT);
}

// New in 10f.

/// Ruling 7: `state.get audio_editor` reports the fit a sync would give,
/// without writing it.
#[test]
fn the_state_is_read_only() {
    let (_f, mut m) = make();
    select(&mut m, &[71]);
    m.audio_editor_sync(600.);
    select(&mut m, &[72]);
    let writes = m.audio_editor_writes();
    let s = m.audio_editor_state();
    let fit = FrameAxis::fit(0, 24_000, 600., 96_000);
    assert_eq!(s.frames_per_point, fit.frames_per_point);
    assert_eq!(s.origin_frame, fit.origin_frame);
    assert_eq!(s.region.map(|r| r.event), Some(72));
    assert_eq!(s.message, None);
    assert!(!s.shown);
    assert_eq!(m.audio_editor_writes(), writes);
    assert_eq!(m.audio_shown_region(), Some(71));
    assert_eq!(m.audio_axis(), fit71());
    // With nothing to edit: the message, no boxes.
    select(&mut m, &[]);
    let s = m.audio_editor_state();
    assert_eq!(s.message.as_deref(), Some(EMPTY_MESSAGE));
    assert!(s.boxes.is_empty() && s.region.is_none());
    assert_eq!(m.audio_editor_writes(), writes);
}

#[test]
fn sync_writes_only_on_a_change() {
    let (_f, mut m) = make();
    select(&mut m, &[71]);
    let before = m.audio_editor_writes();
    for _ in 0..3 {
        m.audio_editor_sync(600.);
    }
    assert_eq!(m.audio_editor_writes(), before + 1);
    // Reads write nothing either.
    for b in AudioBox::ALL {
        let _ = m.audio_box_text(b);
    }
    let _ = m.audio_editor_state();
    let _ = m.edited_region();
    assert_eq!(m.audio_editor_writes(), before + 1);
    // A zoom that cannot move (the closest already) writes nothing.
    for _ in 0..20 {
        m.audio_zoom_in();
    }
    let w = m.audio_editor_writes();
    m.audio_zoom_in();
    m.audio_shorter();
    assert_eq!(m.audio_editor_writes(), w);
}

/// Review Focus 2: two documents never share an axis, a Peak or an edit.
#[test]
fn two_documents_keep_their_own_editor() {
    let fa = Arc::new(audio_fake());
    let fb = Arc::new(audio_fake());
    let mut a = doc(&fa);
    let mut b = doc(&fb);
    select(&mut a, &[71]);
    select(&mut b, &[72]);
    a.audio_editor_sync(600.);
    b.audio_editor_sync(600.);
    let fit72 = FrameAxis::fit(0, 24_000, 600., 96_000);
    assert_eq!(b.audio_axis(), fit72);
    a.audio_zoom_in();
    assert_ne!(a.audio_axis(), fit71());
    assert_eq!(b.audio_axis(), fit72);
    assert!(a.audio_editor_type(AudioBox::Peak, "-1"));
    assert_eq!(b.audio_peak_db(), DEFAULT_PEAK_DB);
    assert_eq!(b.audio_box_text(AudioBox::Peak), "\u{2212}0.3 dB");
    assert!(a.audio_editor_type(AudioBox::Gain, "-3"));
    assert_eq!(fa.edits(), vec![gain(-3.)]);
    assert!(fb.edits().is_empty());
    assert_eq!(b.audio_shown_region(), Some(72));
}

#[test]
fn a_media_row_without_a_rate_refuses_the_time_boxes() {
    let (f, mut m) = make_with(AudioFakeOptions {
        media: false,
        ..Default::default()
    });
    select(&mut m, &[71]);
    for b in [
        AudioBox::Start,
        AudioBox::Length,
        AudioBox::FadeIn,
        AudioBox::FadeOut,
    ] {
        m.set_status(None);
        assert!(!m.audio_editor_type(b, "1"), "{b:?}");
        assert_eq!(m.status(), Some(AudioEditorEntry::NO_MEDIA_HINT), "{b:?}");
    }
    assert!(f.edits().is_empty());
    assert!(m.audio_editor_type(AudioBox::Gain, "-3"));
    assert_eq!(f.edits(), vec![gain(-3.)]);
}

/// A busy core answers with the older rows: a commit computed from them
/// could land on a region that changed, so it waits and sends nothing.
#[test]
fn a_commit_on_a_busy_read_sends_nothing() {
    let (f, mut m) = make_with(AudioFakeOptions {
        fade_in: 12_000,
        ..Default::default()
    });
    select(&mut m, &[71]);
    assert!(m.edited_region().is_some());
    f.set_call_error("lane_events", Some(busy("busy")));
    next_snapshot_on_idle(&f, &mut m);
    // The pane still shows the region it had.
    assert_eq!(m.edited_region().map(|r| r.row.id), Some(71));
    assert!(!m.audio_editor_type(AudioBox::Gain, "-3"));
    assert_eq!(m.status(), Some(REGION_BUSY));
    assert!(!m.audio_editor_type(AudioBox::Start, "0.25"));
    m.audio_set_shape(AudioBox::FadeIn, FadeShapeRow::SCurve);
    assert!(f.edits().is_empty());
    // Once the core answers, the commit goes through, once.
    f.set_call_error("lane_events", None);
    assert!(m.audio_editor_type(AudioBox::Gain, "-3"));
    assert_eq!(f.edits(), vec![gain(-3.)]);
    // A refused edit (busy) is not sent again on idle.
    f.set_edit_error(Some(busy("later")));
    assert!(!m.audio_editor_type(AudioBox::Gain, "-6"));
    assert_eq!(m.status(), Some("later"));
    f.set_edit_error(None);
    m.idle();
    assert_eq!(f.edits(), vec![gain(-3.)]);
}
