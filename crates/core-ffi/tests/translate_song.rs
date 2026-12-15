//! The media, song info and click edits of the gap slice (Task 15: M3,
//! M6, L1, and the media pool's rename by ID), on the fixture song: each
//! does what it says through the translator table
//! (`Session::run_translated`), every one asks (they are the song's own),
//! removing media never touches the audio file, and hostile input is a
//! `Model` error that changes nothing.

use std::sync::{Arc, Mutex, MutexGuard};
use vizdaw_ffi::co_producer::{PlannedRow, PreviewRow};
use vizdaw_ffi::co_producer_fixture::{self, Fixture, flag, int, text};
use vizdaw_ffi::control::ControlArg;
use vizdaw_ffi::events::EventKindRow;
use vizdaw_ffi::{ClickModeRow, Session, VizError};

static SERIAL: Mutex<()> = Mutex::new(());

/// One test at a time; offline; the test plug-ins in the catalog.
fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    vizdaw_ffi::host::force_offline();
    vizdaw_ffi::host::set_offline_rate(48_000.0);
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    g
}

fn fixture() -> (Arc<Session>, Fixture) {
    co_producer_fixture::build().expect("the fixture song")
}

fn planned(id: &str, args: Vec<ControlArg>) -> Vec<PlannedRow> {
    vec![PlannedRow {
        id: id.into(),
        args,
    }]
}

fn preview(s: &Session, plan: Vec<PlannedRow>) -> PreviewRow {
    s.co_producer_preview(plan).expect("the preview")
}

fn run(s: &Session, plan: Vec<PlannedRow>) {
    let row = plan.into_iter().next().unwrap();
    s.run_translated(row.id.clone(), row.args.clone())
        .unwrap_or_else(|e| panic!("{}: {e:?}", row.id));
}

fn media_remove(media: u64) -> Vec<PlannedRow> {
    planned("media.remove", vec![int("media", media)])
}

fn media_rename(media: u64, name: &str) -> Vec<PlannedRow> {
    planned(
        "media.rename",
        vec![int("media", media), text("name", name)],
    )
}

fn song_info(fields: &[(&str, &str)]) -> Vec<PlannedRow> {
    planned(
        "file.set_song_info",
        fields.iter().map(|(n, v)| text(n, v)).collect(),
    )
}

fn undo_label(s: &Session) -> Option<String> {
    s.snapshot().unwrap().undo_label
}

fn media_name(s: &Session, media: u64) -> Option<String> {
    s.media()
        .unwrap()
        .into_iter()
        .find(|m| m.id == media)
        .map(|m| m.name)
}

/// Whether `event` is on `lane` of `seq`.
fn has_region(s: &Session, seq: u64, lane: u64, event: u64) -> bool {
    s.lane_events(seq, lane)
        .unwrap()
        .events
        .iter()
        .any(|e| e.kind == EventKindRow::AudioRegion && e.id == event)
}

#[test]
fn renaming_media_changes_only_its_name_and_asks() {
    let _g = serial();
    let (s, fx) = fixture();
    let p = preview(&s, media_rename(fx.own_media, "Lead"));
    assert!(p.needs_yes, "{p:?}");
    assert_eq!(p.items.len(), 1, "{p:?}");
    assert_eq!(p.items[0].thing, "Media \"loop\"");
    assert_eq!(p.items[0].change, "renamed to \"Lead\"");
    assert!(p.items[0].composers_work);
    run(&s, media_rename(fx.own_media, " Lead "));
    assert_eq!(media_name(&s, fx.own_media).as_deref(), Some("Lead"));
    assert_eq!(undo_label(&s).as_deref(), Some("Rename Media"));
    s.undo().unwrap();
    assert_eq!(media_name(&s, fx.own_media).as_deref(), Some("loop"));
    // The same name changes nothing.
    let before = s.debug_document_json();
    run(&s, media_rename(fx.own_media, "loop"));
    assert_eq!(s.debug_document_json(), before);
}

#[test]
fn removing_media_takes_its_regions_and_never_the_file() {
    let _g = serial();
    let (s, fx) = fixture();
    let file = std::path::PathBuf::from(s.media_file(fx.own_media).unwrap());
    assert!(file.is_file(), "{file:?}");
    let before = s.debug_document_json();
    // The preview counts the regions that go with it.
    let p = preview(&s, media_remove(fx.own_media));
    assert!(p.needs_yes, "{p:?}");
    let item = p
        .items
        .iter()
        .find(|i| i.thing == "Media \"loop\"")
        .unwrap_or_else(|| panic!("{p:?}"));
    assert_eq!(item.change, "removed, with 1 region");
    assert!(item.composers_work);
    assert_eq!(s.debug_document_json(), before, "the preview changed it");
    // The run takes the item and its region in one step.
    run(&s, media_remove(fx.own_media));
    assert_eq!(media_name(&s, fx.own_media), None);
    assert!(!has_region(&s, fx.seq, fx.own_audio, fx.own_region));
    assert_eq!(undo_label(&s).as_deref(), Some("Remove Media"));
    // The file stays where it was.
    assert!(file.is_file(), "{file:?} went");
    // Another item's regions stay.
    assert!(has_region(
        &s,
        fx.seq,
        fx.composers_audio,
        fx.composers_region
    ));
    // One undo brings the item and the region back.
    s.undo().unwrap();
    assert_eq!(s.debug_document_json(), before);
    assert!(file.is_file(), "{file:?} went");
    // The pool's own Delete leaves the same file and the same song.
    s.remove_media(fx.own_media).unwrap();
    let pooled = s.debug_document_json();
    s.undo().unwrap();
    run(&s, media_remove(fx.own_media));
    assert_eq!(s.debug_document_json(), pooled);
}

#[test]
fn song_wide_settings_always_ask() {
    let _g = serial();
    let (s, fx) = fixture();
    for (plan, thing, change) in [
        (
            song_info(&[("title", "Night Drive"), ("artist", "The Band")]),
            "The song",
            "song info changed (title, artist)",
        ),
        (
            planned(
                "transport.set_click",
                vec![
                    flag("on", true),
                    text("level_db", "-12"),
                    text("mode", "record_only"),
                ],
            ),
            "The song",
            "click off → on, level −6.0 dB → −12.0 dB, mode play and record → record only",
        ),
        (
            media_rename(fx.own_media, "Lead"),
            "Media \"loop\"",
            "renamed to \"Lead\"",
        ),
    ] {
        let p = preview(&s, plan);
        assert!(p.needs_yes, "{thing}: {p:?}");
        assert!(
            p.items
                .iter()
                .any(|i| i.thing == thing && i.change == change && i.composers_work),
            "{thing} / {change}: {p:?}"
        );
        assert!(p.items.iter().all(|i| i.composers_work), "{p:?}");
    }
}

#[test]
fn song_info_changes_the_fields_given_only() {
    let _g = serial();
    let (s, _fx) = fixture();
    run(&s, song_info(&[("title", "Night Drive"), ("year", "2026")]));
    let info = s.song_info().unwrap();
    assert_eq!(info.title.as_deref(), Some("Night Drive"));
    assert_eq!(info.year.as_deref(), Some("2026"));
    assert_eq!(info.artist, None);
    assert_eq!(undo_label(&s).as_deref(), Some("Set Song Info"));
    // A field not given stays; an empty one clears.
    run(&s, song_info(&[("artist", " The Band "), ("year", "")]));
    let info = s.song_info().unwrap();
    assert_eq!(info.title.as_deref(), Some("Night Drive"));
    assert_eq!(info.artist.as_deref(), Some("The Band"));
    assert_eq!(info.year, None);
    let p = preview(&s, song_info(&[("title", "Day Drive"), ("artist", "")]));
    assert!(
        p.items
            .iter()
            .any(|i| i.change == "song info changed (title, artist)"),
        "{p:?}"
    );
    // The same info changes nothing.
    let before = s.debug_document_json();
    run(&s, song_info(&[("title", "Night Drive")]));
    assert_eq!(s.debug_document_json(), before);
}

#[test]
fn the_click_changes_what_is_given_and_undo_restores_it() {
    let _g = serial();
    let (s, _fx) = fixture();
    let was = s.click().unwrap();
    assert!(!was.on);
    run(
        &s,
        planned(
            "transport.set_click",
            vec![flag("on", true), text("level_db", "-9")],
        ),
    );
    let now = s.click().unwrap();
    assert!(now.on);
    assert_eq!(now.level_db, -9.0);
    assert_eq!(now.mode, was.mode);
    assert_eq!(undo_label(&s).as_deref(), Some("Click On"));
    run(
        &s,
        planned("transport.set_click", vec![text("mode", "record_only")]),
    );
    let now = s.click().unwrap();
    assert!(now.on);
    assert_eq!(now.level_db, -9.0);
    assert_eq!(now.mode, ClickModeRow::RecordOnly);
    s.undo().unwrap();
    s.undo().unwrap();
    assert_eq!(s.click().unwrap(), was);
    // Only what changed is named.
    let p = preview(&s, planned("transport.set_click", vec![flag("on", true)]));
    assert!(
        p.items
            .iter()
            .any(|i| i.thing == "The song" && i.change == "click off → on"),
        "{p:?}"
    );
}

#[test]
fn song_commands_refuse_hostile_input() {
    let _g = serial();
    let (s, fx) = fixture();
    let before = s.debug_document_json();
    let long = "x".repeat(4_097);
    let cases: Vec<(Vec<PlannedRow>, &str)> = vec![
        (media_remove(999_999), "`media` names no media item"),
        (media_rename(999_999, "Lead"), "`media` names no media item"),
        (media_rename(fx.own_media, "  "), "`name`"),
        (media_rename(fx.own_media, "a\u{0}b"), "`name`"),
        (
            planned("media.rename", vec![text("name", "Lead")]),
            "give `media`",
        ),
        (planned("file.set_song_info", vec![]), "give at least one"),
        (song_info(&[("title", "a\u{1}b")]), "title"),
        (song_info(&[("comment", &long)]), "comment"),
        (
            planned("transport.set_click", vec![]),
            "give at least one of `on`, `level_db` and `mode`",
        ),
        (
            planned("transport.set_click", vec![text("level_db", "-90")]),
            "`level_db`",
        ),
        (
            planned("transport.set_click", vec![text("level_db", "loud")]),
            "`level_db`",
        ),
        (
            planned("transport.set_click", vec![text("mode", "always")]),
            "`mode`",
        ),
        (planned("transport.set_click", vec![int("on", 1)]), "`on`"),
    ];
    for (plan, words) in cases {
        let row = plan.into_iter().next().unwrap();
        match s.run_translated(row.id.clone(), row.args.clone()) {
            Err(VizError::Model { message }) => {
                assert!(message.contains(words), "{row:?}: {message}")
            }
            other => panic!("{row:?}: {other:?}"),
        }
        assert_eq!(s.debug_document_json(), before, "{row:?} changed the song");
    }
}

/// A partly named form is refused and never falls back to the pool's
/// selection: the preview names what to give, and nothing changes.
#[test]
fn a_partly_named_media_form_is_refused() {
    let _g = serial();
    let (s, fx) = fixture();
    let before = s.debug_document_json();
    for (plan, words) in [
        (
            planned("media.rename", vec![text("name", "Lead")]),
            "name the media item's `media` and its new `name`",
        ),
        // The dialog's answer is missing: refused in the dialog's words.
        (
            planned("media.rename", vec![int("media", fx.own_media)]),
            "Rename Media",
        ),
        (planned("media.remove", vec![]), "missing `media`"),
    ] {
        let id = plan[0].id.clone();
        let err = s.co_producer_preview(plan).expect_err(&id);
        assert!(format!("{err:?}").contains(words), "{id}: {err:?}");
        assert_eq!(s.debug_document_json(), before, "{id} changed the song");
    }
}
