//! The Audio Editor's waveform and envelope reads (slice 10f Task 4,
//! plan 7c Ruling 2): both reads ask the same span, run off the UI
//! thread through the store, one at a time per document; a held want
//! asks nothing; `Pending` rows are asked again once after overview news;
//! a reply for an old span, an old region or a closed document is dropped.

use std::sync::Arc;
use std::time::Duration;

use vizdaw_app::audio_editor::FrameAxis;
use vizdaw_app::audio_editor::geometry::span;
use vizdaw_app::audio_editor::waves::AudioWant;
use vizdaw_app::testing::{FakeSession, ScriptedWave, audio_fake, audio_media_row};
use vizdaw_app::{DocId, DocumentModel, DocumentStore};
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_ffi::{MediaRow, OfflineReasonRow, OverviewStateRow};

fn select(m: &mut DocumentModel, events: &[u64]) {
    m.set_selection(SelectionRow {
        time_range: None,
        lanes: vec![],
        events: events.to_vec(),
    });
}

fn wave(state: OverviewStateRow, max: f32) -> ScriptedWave {
    ScriptedWave {
        state,
        channels: 2,
        min: -max,
        max,
    }
}

/// A document over `f` showing region 71 at a width of 600.
fn shown(f: &Arc<FakeSession>) -> DocumentModel {
    let mut m = DocumentModel::new(f.clone()).unwrap();
    select(&mut m, &[71]);
    m.audio_editor_sync(600.);
    m
}

fn want_of(m: &DocumentModel) -> AudioWant {
    m.audio_want().expect("region 71 shown")
}

/// Runs the waiting read on another thread and lands it.
fn run_off(m: &mut DocumentModel) -> bool {
    let r = m.take_audio_wave_read().expect("a read waiting");
    let reply = std::thread::spawn(move || r.run()).join().unwrap();
    m.land_audio_wave(reply)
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

/// Plan 7c Ruling 10's example: the fit of region 71 at 600 points,
/// `T/AudioEditorViewTests.swift:49-54`.
#[test]
fn the_waveform_and_the_envelope_ask_the_same_span() {
    let f = Arc::new(audio_fake());
    f.set_overview(5, wave(OverviewStateRow::Ready, 0.5));
    let mut m = shown(&f);
    let w = want_of(&m);
    let expected = span(&FrameAxis::fit(24_000, 48_000, 600., 96_000), 600., 96_000).unwrap();
    assert_eq!(w.span, expected);
    assert_eq!((w.event, w.media), (71, Some(5)));
    assert!(m.want_audio_wave(w.clone()));
    assert!(f.overview_asks().is_empty(), "no read in the call");
    assert!(run_off(&mut m), "kept");
    assert_eq!(f.overview_asks(), vec![(5, 21_600, 74_400, 600)]);
    assert_eq!(f.envelope_asks(), vec![(71, 21_600, 74_400, 600)]);
    let look = m.audio_wave(&w);
    assert_eq!(look.overview.as_ref().map(|r| r.columns), Some(600));
    assert_eq!(look.envelope.as_ref().map(|e| e.len()), Some(600));
    assert!(!look.needs);
}

/// A held want, or one in flight, asks nothing; the look reads only.
#[test]
fn a_held_want_asks_nothing() {
    let f = Arc::new(audio_fake());
    f.set_overview(5, wave(OverviewStateRow::Ready, 0.5));
    let mut m = shown(&f);
    let w = want_of(&m);
    assert!(m.audio_wave(&w).needs, "nothing held yet");
    assert!(m.want_audio_wave(w.clone()));
    // In flight: render does not ask, so nothing notifies per frame.
    assert!(!m.audio_wave(&w).needs, "in flight");
    assert!(!m.want_audio_wave(w.clone()), "queued once");
    assert!(run_off(&mut m));
    assert!(!m.want_audio_wave(w.clone()));
    assert!(m.take_audio_wave_read().is_none());
    assert!(!m.audio_wave(&w).needs);
    // Steady frames: the look writes nothing and asks nothing.
    let writes = m.audio_editor_writes();
    for _ in 0..3 {
        let _ = m.audio_wave(&w);
        assert!(!m.want_audio_wave(want_of(&m)));
    }
    assert_eq!(m.audio_editor_writes(), writes);
    assert_eq!(f.overview_asks().len(), 1);
    assert_eq!(f.envelope_asks().len(), 1);
}

/// A store over `f` with its document open.
fn store_with(f: &Arc<FakeSession>) -> (DocumentStore, DocId) {
    let shared = f.clone();
    let mut store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || Ok(shared.clone())),
        Box::new(|_| Ok(Arc::new(audio_fake()))),
    );
    let id = store.new_demo().unwrap();
    let m = store.document_mut(id).unwrap();
    select(m, &[71]);
    m.audio_editor_sync(600.);
    (store, id)
}

/// No read runs on the calling thread; one read at a time per document,
/// the newest want replacing a waiting one; a reply for an old span is
/// dropped and the waiting read starts when it lands.
#[test]
fn reads_never_run_on_the_calling_thread() {
    let f = Arc::new(audio_fake());
    f.set_overview(5, wave(OverviewStateRow::Ready, 0.5));
    let (mut store, id) = store_with(&f);
    let first = want_of(store.document(id).unwrap());
    let hold = f.hold_region_envelope();
    assert!(store.want_audio_wave(id, first.clone()));
    assert_eq!(f.count("region_envelope"), 0, "no read in the call");
    let older = store.take_reads().pop().expect("a read to run");
    let older = std::thread::spawn(move || older.run());
    assert!(hold.wait_started(Duration::from_secs(5)));
    let look = |s: &DocumentStore, w: &AudioWant| s.document(id).unwrap().audio_wave(w);
    assert!(!look(&store, &first).needs, "in flight");
    assert!(!store.want_audio_wave(id, first.clone()));
    // Zoomed while the read runs: queued, not started (one at a time).
    let d = store.document_mut(id).unwrap();
    d.audio_zoom_in();
    let second = want_of(d);
    assert_ne!(second, first);
    assert!(store.want_audio_wave(id, second.clone()));
    let third = {
        let d = store.document_mut(id).unwrap();
        d.audio_zoom_in();
        want_of(d)
    };
    assert!(store.want_audio_wave(id, third.clone()), "replaces it");
    assert!(store.take_reads().is_empty(), "one read at a time");
    hold.release();
    assert!(
        !store.land(older.join().unwrap()),
        "the old span's reply is dropped"
    );
    assert!(look(&store, &third).overview.is_none());
    let newer = store.take_reads();
    assert_eq!(newer.len(), 1, "the newest want, once");
    let newer = newer.into_iter().next().unwrap();
    let landed = std::thread::spawn(move || newer.run()).join().unwrap();
    assert!(store.land(landed));
    assert!(look(&store, &third).overview.is_some());
    assert!(!look(&store, &third).needs);
    assert!(!store.reading());
    let me = std::thread::current().id();
    let threads = f.audio_read_threads();
    assert_eq!(threads.len(), 4, "two overviews, two envelopes");
    assert!(threads.iter().all(|t| *t != me), "read off the UI thread");
    assert_eq!(f.envelope_asks().len(), 2, "the second want never ran");
}

/// Closing the document while its read runs: the read finishes on its
/// thread and its reply is dropped; nothing stays waiting.
#[test]
fn closing_the_document_mid_read_drops_the_reply() {
    let f = Arc::new(audio_fake());
    let (mut store, id) = store_with(&f);
    let w = want_of(store.document(id).unwrap());
    let hold = f.hold_region_envelope();
    assert!(store.want_audio_wave(id, w.clone()));
    let read = store.take_reads().pop().unwrap();
    let read = std::thread::spawn(move || read.run());
    assert!(hold.wait_started(Duration::from_secs(5)));
    store.close(id);
    hold.release();
    assert!(!store.land(read.join().unwrap()), "no redraw");
    assert!(store.document(id).is_none());
    assert!(!store.reading());
    assert!(store.take_reads().is_empty());
    assert!(!store.want_audio_wave(id, w), "no document: nothing asked");
}

/// A read that can never land (its work panicked) counts as a failed
/// one: the editor stays quiet until news or a snapshot, then asks again
/// (no want → panic → cancel → notify loop).
#[test]
fn a_lost_read_asks_again() {
    let f = Arc::new(audio_fake());
    let (mut store, id) = store_with(&f);
    let w = want_of(store.document(id).unwrap());
    let lose = |store: &mut DocumentStore| {
        let read = store.take_reads().pop().expect("a read");
        store.cancel_read(read.ticket());
        drop(read);
    };
    assert!(store.want_audio_wave(id, w.clone()));
    lose(&mut store);
    assert!(!store.document(id).unwrap().audio_wave(&w).needs, "quiet");
    assert!(!store.want_audio_wave(id, w.clone()), "never before news");
    assert!(store.take_reads().is_empty());
    // Overview news: asked again, once.
    f.set_idle_overviews_changed();
    store.document_mut(id).unwrap().idle();
    assert!(store.document(id).unwrap().audio_wave(&w).needs);
    assert!(store.want_audio_wave(id, w.clone()));
    lose(&mut store);
    assert!(!store.want_audio_wave(id, w.clone()), "lost again: quiet");
    // A new snapshot asks again too.
    next_snapshot_on_idle(&f, store.document_mut(id).unwrap());
    assert!(store.document(id).unwrap().audio_wave(&w).needs);
    assert!(store.want_audio_wave(id, w.clone()));
    assert_eq!(store.take_reads().len(), 1);
}

#[test]
fn an_offline_region_asks_only_its_envelope() {
    let f = Arc::new(audio_fake());
    f.set_media(vec![MediaRow {
        offline: Some(OfflineReasonRow::Missing),
        ..audio_media_row()
    }]);
    let mut m = shown(&f);
    let w = want_of(&m);
    assert_eq!(w.media, None, "offline: no overview to ask");
    assert!(m.want_audio_wave(w.clone()));
    assert!(run_off(&mut m));
    assert!(f.overview_asks().is_empty());
    assert_eq!(f.envelope_asks().len(), 1);
    let look = m.audio_wave(&w);
    assert!(look.overview.is_none());
    assert!(look.envelope.is_some(), "the envelope is still drawn");
    assert!(!look.needs);
    // Overview news asks nothing of an offline region.
    f.set_idle_overviews_changed();
    m.idle();
    assert!(!m.want_audio_wave(w));
}

/// A `Pending` overview is not held and waits for news; once news comes
/// it is asked once; `Coarse` rows are held and asked again after news.
#[test]
fn pending_rows_are_asked_again_once_after_news() {
    let f = Arc::new(audio_fake());
    let mut m = shown(&f);
    let w = want_of(&m);
    assert!(m.want_audio_wave(w.clone()));
    assert!(run_off(&mut m));
    let look = m.audio_wave(&w);
    assert!(look.overview.is_none(), "Pending is not held");
    assert!(look.envelope.is_some());
    assert!(!look.needs, "never before news");
    assert!(!m.want_audio_wave(w.clone()));
    f.set_overview(5, wave(OverviewStateRow::Coarse, 0.5));
    f.set_idle_overviews_changed();
    m.idle();
    assert!(m.audio_wave(&w).needs);
    assert!(m.want_audio_wave(w.clone()), "asked again");
    assert!(!m.want_audio_wave(w.clone()), "once");
    assert!(run_off(&mut m));
    assert!(!m.want_audio_wave(w.clone()));
    assert_eq!(f.overview_asks().len(), 2);
    let look = m.audio_wave(&w);
    assert_eq!(
        look.overview.as_ref().map(|r| r.state),
        Some(OverviewStateRow::Coarse)
    );
    // Coarse rows: drawn, and asked again once after the next news.
    f.set_overview(5, wave(OverviewStateRow::Ready, 0.5));
    f.set_idle_overviews_changed();
    m.idle();
    let look = m.audio_wave(&w);
    assert!(look.overview.is_some(), "still drawn");
    assert!(look.needs);
    assert!(m.want_audio_wave(w.clone()));
    assert!(run_off(&mut m));
    // Ready: news asks nothing more.
    f.set_idle_overviews_changed();
    m.idle();
    assert!(!m.want_audio_wave(w));
    assert_eq!(f.overview_asks().len(), 3);
}

/// A failed read waits for news too.
#[test]
fn a_failed_read_waits_for_news() {
    let f = Arc::new(audio_fake());
    f.set_overview(5, wave(OverviewStateRow::Ready, 0.5));
    let mut m = shown(&f);
    let w = want_of(&m);
    f.fail_next(
        "region_envelope",
        vizdaw_ffi::VizError::Model {
            message: "nope".into(),
        },
    );
    assert!(m.want_audio_wave(w.clone()));
    assert!(run_off(&mut m));
    assert!(m.audio_wave(&w).envelope.is_none());
    assert!(!m.want_audio_wave(w.clone()), "never before news");
    f.set_idle_overviews_changed();
    m.idle();
    assert!(m.want_audio_wave(w.clone()));
    assert!(run_off(&mut m));
    assert!(m.audio_wave(&w).envelope.is_some());
    assert_eq!(f.envelope_asks().len(), 2);
}

/// Two wants (zoomed in between); the replies land in reverse order and
/// the second want's rows are held.
#[test]
fn a_reply_for_an_old_span_is_dropped() {
    let f = Arc::new(audio_fake());
    let mut m = shown(&f);
    let first = want_of(&m);
    assert!(m.want_audio_wave(first.clone()));
    let r1 = m.take_audio_wave_read().unwrap();
    m.audio_zoom_in();
    let second = want_of(&m);
    assert_ne!(second.span, first.span);
    assert!(m.want_audio_wave(second.clone()));
    let r2 = m.take_audio_wave_read().unwrap();
    f.set_overview(5, wave(OverviewStateRow::Ready, 0.1));
    let reply1 = std::thread::spawn(move || r1.run()).join().unwrap();
    f.set_overview(5, wave(OverviewStateRow::Ready, 0.9));
    let reply2 = std::thread::spawn(move || r2.run()).join().unwrap();
    assert!(m.land_audio_wave(reply2));
    assert!(!m.land_audio_wave(reply1), "older: dropped");
    let look = m.audio_wave(&second);
    assert_eq!(look.overview.as_ref().map(|r| r.max[0]), Some(0.9));
    assert!(!look.needs);
    assert!(m.audio_wave(&first).needs, "the old span is not held");
}

/// A reply for a want made before the newest (an old span) is dropped
/// even when nothing newer is held.
#[test]
fn a_reply_for_another_want_is_dropped() {
    let f = Arc::new(audio_fake());
    f.set_overview(5, wave(OverviewStateRow::Ready, 0.5));
    let mut m = shown(&f);
    let first = want_of(&m);
    assert!(m.want_audio_wave(first.clone()));
    let r1 = m.take_audio_wave_read().unwrap();
    m.audio_zoom_in();
    let second = want_of(&m);
    assert!(m.want_audio_wave(second.clone()));
    let reply1 = std::thread::spawn(move || r1.run()).join().unwrap();
    assert!(!m.land_audio_wave(reply1));
    assert!(m.audio_wave(&second).overview.is_none());
    assert!(!m.audio_wave(&second).needs, "still waiting");
    assert!(run_off(&mut m));
    assert!(m.audio_wave(&second).overview.is_some());
}

/// A new snapshot whose region 71 has gain −6: the new shape asks again,
/// and the old rows stay drawn until it lands.
#[test]
fn a_gain_edit_asks_the_envelope_again() {
    let f = Arc::new(audio_fake());
    f.set_overview(5, wave(OverviewStateRow::Ready, 0.5));
    let mut m = shown(&f);
    let before = want_of(&m);
    assert!(m.want_audio_wave(before.clone()));
    assert!(run_off(&mut m));
    let mut r71 = m.edited_region().unwrap().row;
    r71.gain_db = -6.;
    f.set_events(3, 30, vec![r71]);
    next_snapshot_on_idle(&f, &mut m);
    let after = want_of(&m);
    assert_eq!(after.shape.gain_db, -6.);
    assert_ne!(after, before);
    let look = m.audio_wave(&after);
    assert!(look.needs);
    assert!(look.overview.is_some() && look.envelope.is_some(), "kept");
    f.set_envelope(71, 0.5);
    assert!(m.want_audio_wave(after.clone()));
    let look = m.audio_wave(&after);
    assert!(!look.needs);
    assert_eq!(look.envelope.as_ref().map(|e| e[0]), Some(1.0), "old rows");
    assert!(run_off(&mut m));
    let look = m.audio_wave(&after);
    assert_eq!(look.envelope.as_ref().map(|e| e[0]), Some(0.5));
    assert_eq!(f.envelope_asks().len(), 2);
}

/// A media change drops what is held; another region never draws the
/// rows of the one before.
#[test]
fn a_media_change_or_another_region_drops_the_rows() {
    let f = Arc::new(audio_fake());
    f.set_overview(5, wave(OverviewStateRow::Ready, 0.5));
    let mut m = shown(&f);
    let w = want_of(&m);
    assert!(m.want_audio_wave(w.clone()));
    // In flight across the media change: its reply is dropped.
    let r = m.take_audio_wave_read().unwrap();
    f.set_idle_media_changed();
    m.idle();
    let reply = std::thread::spawn(move || r.run()).join().unwrap();
    assert!(!m.land_audio_wave(reply));
    let look = m.audio_wave(&w);
    assert!(look.overview.is_none() && look.envelope.is_none());
    assert!(look.needs);
    assert!(m.want_audio_wave(w.clone()));
    assert!(run_off(&mut m));
    assert!(m.audio_wave(&w).overview.is_some());
    f.set_idle_media_changed();
    m.idle();
    let look = m.audio_wave(&w);
    assert!(
        look.overview.is_none() && look.envelope.is_none(),
        "dropped"
    );
    assert!(m.want_audio_wave(w.clone()));
    assert!(run_off(&mut m));
    select(&mut m, &[72]);
    m.audio_editor_sync(600.);
    let other = want_of(&m);
    assert_eq!(other.event, 72);
    let look = m.audio_wave(&other);
    assert!(look.overview.is_none() && look.envelope.is_none());
    assert!(look.needs);
}

/// Two documents hold their own rows (10e Outcome 5).
#[test]
fn two_documents_hold_their_own_rows() {
    let f = Arc::new(audio_fake());
    f.set_overview(5, wave(OverviewStateRow::Ready, 0.5));
    let mut a = shown(&f);
    let g = Arc::new(audio_fake());
    let b = shown(&g);
    let w = want_of(&a);
    assert!(a.want_audio_wave(w.clone()));
    assert!(run_off(&mut a));
    assert!(!a.audio_wave(&w).needs);
    let look = b.audio_wave(&w);
    assert!(look.needs);
    assert!(look.overview.is_none());
    assert!(g.overview_asks().is_empty());
}
