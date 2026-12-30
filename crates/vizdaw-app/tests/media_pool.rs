//! The Media Pool's rows, actions and Compact's copies offer (slice 10j
//! Task 1): Swift `T/MediaModelTests.swift` and `T/CopiesOfferTests.swift`,
//! ported by name with every assertion, plus the re-checked Delete, the
//! drag guard, hostile channel input and a second document.

use std::collections::BTreeSet;
use std::sync::Arc;

use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use vizdaw_app::DocumentModel;
use vizdaw_app::commands::{self, Ran};
use vizdaw_app::editor::GESTURE_OPEN;
use vizdaw_app::media_pool::{
    self, BAD_MEDIA, BAD_NAME, CompactOutcome, CopiesOffer, EMPTY_NAME, MEDIA_POOL_COMMANDS,
    NO_USERS, PoolRow,
};
use vizdaw_app::session::DocSession;
use vizdaw_app::testing::{FakeSession, media_fake};
use vizdaw_ffi::edit::LaneRef;
use vizdaw_ffi::session::CopyRow;
use vizdaw_ffi::{MediaOriginRow, MediaRow, MediaUseRow, OfflineReasonRow, VizError};

type Args = Vec<(String, ArgValue)>;
type Refusal = Option<(ErrorCode, String)>;

const CHORDS: (u64, u64) = (3, 31);

fn model(f: FakeSession) -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(f);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.select(Some(3));
    (f, m)
}

fn media_row(id: u64, name: &str) -> MediaRow {
    MediaRow {
        id,
        name: name.into(),
        path: format!("Media/{name}.caf"),
        channels: 2,
        frames: 96_000,
        sample_rate: 48_000,
        origin: MediaOriginRow::Imported,
        original_name: None,
        offline: None,
        uses: 0,
        used_percent: 0.0,
        peak: None,
    }
}

fn user(seq: u64, lane: u64, event: u64, tick: i64, sequence: &str, track: &str) -> MediaUseRow {
    MediaUseRow {
        seq,
        lane,
        event,
        tick,
        sequence: sequence.into(),
        lane_name: track.into(),
    }
}

fn refused(message: &str) -> VizError {
    VizError::Model {
        message: message.into(),
    }
}

fn int(name: &str, v: i64) -> (String, ArgValue) {
    (name.into(), ArgValue::Int(v))
}

fn text(name: &str, v: &str) -> (String, ArgValue) {
    (name.into(), ArgValue::Text(v.into()))
}

fn failure(r: Result<Ran, ControlError>) -> Option<(ErrorCode, String)> {
    r.err().map(|e| (e.code, e.message))
}

fn count(f: &FakeSession, prefix: &str) -> usize {
    f.calls().iter().filter(|c| c.starts_with(prefix)).count()
}

fn two() -> Vec<CopyRow> {
    vec![
        CopyRow {
            name: "2026-11-14 15-02 before Drum Bus.vizdaw".into(),
            path: "/x/a".into(),
            bytes: 1_200_000,
        },
        CopyRow {
            name: "2026-11-15 09-30 before Strings.vizdaw".into(),
            path: "/x/b".into(),
            bytes: 1_249_999,
        },
    ]
}

// ---- T/MediaModelTests.swift ----

#[test]
fn a_failed_read_keeps_the_rows() {
    let (f, mut m) = model(media_fake());
    f.set_media(vec![media_row(1, "kick")]);
    bump(&f, &mut m);
    assert_eq!(ids(&m), vec![1]);
    let reads = f.media_reads();
    assert_eq!(ids(&m), vec![1]);
    assert_eq!(
        f.media_reads(),
        reads,
        "two reads at one version, one session read"
    );
    f.set_media(vec![media_row(1, "kick"), media_row(2, "snare")]);
    f.set_call_error(
        "media",
        Some(VizError::Io {
            message: "busy disk".into(),
        }),
    );
    bump(&f, &mut m);
    assert_eq!(ids(&m), vec![1], "the last rows while the read fails");
    f.set_call_error("media", None);
    assert_eq!(ids(&m), vec![1, 2], "read again, no version bump needed");
}

/// The media version moves (a recheck found changes).
fn bump(f: &FakeSession, m: &mut DocumentModel) {
    f.set_recheck_media(true);
    assert!(m.recheck_media());
}

fn ids(m: &DocumentModel) -> Vec<u64> {
    m.media_rows().iter().map(|r| r.id).collect()
}

#[test]
fn pool_rows_say_what_the_window_shows() {
    assert_eq!(media_pool::duration(96_000, 48_000), "0:02.0");
    assert_eq!(media_pool::duration(48_000 * 61 + 2_400, 48_000), "1:01.1");
    assert_eq!(media_pool::duration(48_000 * 3_725, 48_000), "1:02:05.0");
    assert_eq!(media_pool::duration(10, 0), "0:10.0");
    let r = media_pool::pool_row(&MediaRow {
        uses: 2,
        offline: Some(OfflineReasonRow::Changed),
        used_percent: 74.6,
        ..media_row(3, "pad")
    });
    assert!(r.name == "pad" && r.channels == "Stereo" && r.origin == "Imported");
    assert!(r.uses == 2 && r.used == "75 %" && r.offline == "Changed");
    assert_eq!(media_pool::pool_row(&media_row(4, "x")).offline, "");
    assert_eq!(
        vizdaw_app::relink::reason_text(OfflineReasonRow::Missing),
        "Missing"
    );
    assert_eq!(
        vizdaw_app::relink::reason_text(OfflineReasonRow::Length),
        "Changed length"
    );
    // The rest of the window's words.
    let mono = MediaRow {
        channels: 1,
        ..media_row(5, "m")
    };
    assert_eq!(media_pool::pool_row(&mono).channels, "Mono");
    let six = MediaRow {
        channels: 6,
        ..media_row(6, "s")
    };
    assert_eq!(media_pool::pool_row(&six).channels, "6 channels");
    assert_eq!(
        media_pool::origin_text(MediaOriginRow::Recorded),
        "Recorded"
    );
    assert_eq!(media_pool::origin_text(MediaOriginRow::Bounced), "Bounced");
    assert_eq!(
        media_pool::origin_text(MediaOriginRow::ExternalEdit),
        "External Edit"
    );
    let (_, m) = model(media_fake());
    let rows: Vec<PoolRow> = m.media_rows().iter().map(media_pool::pool_row).collect();
    assert_eq!(
        rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["kick", "spare", "pad"]
    );
    assert_eq!(rows[0].duration, "0:02.0");
    assert_eq!(rows[1].channels, "Mono");
    assert_eq!(rows[1].origin, "Recorded");
    assert_eq!(rows[2].offline, "Changed");
}

#[test]
fn rename_trims_and_skips_blank_or_unchanged_names() {
    let (f, mut m) = model(media_fake());
    let version = m.media_version();
    assert!(media_pool::rename(&mut m, 3, "  Kick 2 "));
    assert_eq!(count(&f, "rename_media"), 1);
    assert!(f.calls().contains(&"rename_media(3,Kick 2)".to_string()));
    assert_eq!(m.media_version(), version + 1);
    assert_eq!(m.snapshot().undo_label.as_deref(), Some("Rename Media"));
    assert!(!media_pool::rename(&mut m, 3, "   "));
    assert!(!media_pool::rename(&mut m, 3, "Kick 2"));
    assert_eq!(count(&f, "rename_media"), 1);
    f.set_pool_error(Some(refused("nope")));
    assert!(!media_pool::rename(&mut m, 3, "Other"));
    assert_eq!(
        m.alert.as_ref().map(|a| a.title.as_str()),
        Some(media_pool::RENAME_FAILED)
    );
    assert_eq!(media_pool::RENAME_FAILED, "Rename Failed");
    // Ruling 8: a control or zero-width character is refused, nothing called.
    f.set_pool_error(None);
    for bad in ["Ki\u{0}ck", "Ki\nck", "Ki\u{200B}ck"] {
        let before = f.calls();
        assert!(!media_pool::rename(&mut m, 3, bad));
        assert_eq!(f.calls(), before, "{bad:?}");
        assert_eq!(m.status(), Some(BAD_NAME));
    }
}

#[test]
fn delete_asks_first_when_regions_use_the_item() {
    let (f, mut m) = model(media_fake());
    let q = media_pool::delete_question(&m, 3).expect("a question");
    assert!(q.text.contains("used by 2 regions"));
    assert!(q.text.contains("Song \u{203A} Chords, bar 1"));
    assert!(q.text.contains("Song \u{203A} Chords, bar 2"));
    assert_eq!(
        q.text,
        "\u{201C}kick\u{201D} is used by 2 regions:\nSong \u{203A} Chords, bar 1\n\
         Song \u{203A} Chords, bar 2\nDelete the item and these regions?"
    );
    assert_eq!(q.media, 3);
    assert_eq!(q.users, vec![9, 10]);
    assert!(media_pool::delete_question(&m, 4).is_none());
    assert!(media_pool::remove(&mut m, 3));
    assert!(f.calls().contains(&"remove_media(3)".to_string()));
    assert_eq!(m.snapshot().undo_label.as_deref(), Some("Remove Media"));
    // Ruling 4: the selection is the caller's; the item has left the rows.
    assert!(!m.media_rows().iter().any(|r| r.id == 3));
    f.set_pool_error(Some(refused("no")));
    assert!(!media_pool::remove(&mut m, 4));
    assert_eq!(
        m.alert.as_ref().map(|a| a.title.as_str()),
        Some("Delete Failed")
    );
}

#[test]
fn a_long_delete_question_lists_eight_places() {
    let (f, m) = model(media_fake());
    let many: Vec<MediaUseRow> = (0..10)
        .map(|i| user(3, 31, 100 + i, i as i64 * 61_440, "Song", "Chords"))
        .collect();
    f.set_media_users(3, many);
    let q = media_pool::delete_question(&m, 3).unwrap();
    assert!(
        q.text
            .starts_with("\u{201C}kick\u{201D} is used by 10 regions:\n")
    );
    assert!(
        q.text
            .contains("Song \u{203A} Chords, bar 8\n\u{2026} and 2 more\n")
    );
    assert!(!q.text.contains("bar 9"));
    assert_eq!(q.users.len(), 10);
    f.set_media_users(3, vec![user(3, 31, 9, 0, "Song", "Chords")]);
    let one = media_pool::delete_question(&m, 3).unwrap();
    assert!(one.text.contains("is used by 1 region:\n"));
}

#[test]
fn selecting_users_shows_their_sequence() {
    let (f, mut m) = model(media_fake());
    f.set_media_users(
        3,
        vec![
            user(2, 20, 9, 0, "Groove", "Bass"),
            user(3, 31, 10, 0, "Song", "Chords"),
        ],
    );
    media_pool::select_users(&mut m, 3);
    assert_eq!(m.selected_seq(), Some(2));
    assert_eq!(m.selection().events, vec![9]);
    assert_eq!(m.selection().lanes, vec![LaneRef { seq: 2, lane: 20 }]);
    media_pool::select_users(&mut m, 99);
    assert_eq!(m.status(), Some(NO_USERS));
    assert_eq!(NO_USERS, "No region uses this item.");
}

#[test]
fn an_item_that_a_looper_uses_says_so() {
    let (f, mut m) = model(media_fake());
    f.set_media(vec![MediaRow {
        origin: MediaOriginRow::Looped,
        uses: 1,
        ..media_row(1, "Loop 1")
    }]);
    bump(&f, &mut m);
    media_pool::select_users(&mut m, 1);
    assert_eq!(m.status(), Some("A looper uses this item."));
}

#[test]
fn select_unused_picks_items_without_regions() {
    let rows: Vec<PoolRow> = [
        MediaRow {
            uses: 1,
            ..media_row(1, "a")
        },
        media_row(2, "b"),
        media_row(3, "c"),
    ]
    .iter()
    .map(media_pool::pool_row)
    .collect();
    assert_eq!(media_pool::unused(&rows), BTreeSet::from([2, 3]));
}

#[test]
fn users_file_and_import_into_the_pool() {
    let (f, mut m) = model(media_fake());
    assert_eq!(media_pool::users(&m, 3).len(), 2);
    assert!(f.calls().contains(&"media_users(3)".to_string()));
    f.set_call_error("media_users", Some(refused("gone")));
    assert!(media_pool::users(&m, 3).is_empty());
    assert!(media_pool::file(&m, 3).is_some());
    assert!(f.calls().contains(&"media_file(3)".to_string()));
    f.set_call_error("media_file", Some(refused("gone")));
    assert_eq!(media_pool::file(&m, 3), None);
    media_pool::import_into_pool(&mut m, vec!["/b.wav".into()]);
    assert!(
        f.calls().iter().any(|c| c.starts_with("import_audio")),
        "{:?}",
        f.calls()
    );
}

// ---- Review Focus 1 ----

#[test]
fn delete_rechecks_its_users_at_the_answer() {
    let (f, mut m) = model(media_fake());
    let q = media_pool::delete_question(&m, 3).unwrap();
    // An Undo or the channel added a region between the ask and the answer.
    f.set_media_users(
        3,
        vec![
            user(3, 31, 9, 0, "Song", "Chords"),
            user(3, 31, 10, 61_440, "Song", "Chords"),
            user(3, 31, 11, 122_880, "Song", "Chords"),
        ],
    );
    assert!(!media_pool::delete_answered(&mut m, &q));
    assert_eq!(count(&f, "remove_media"), 0);
    assert_eq!(m.status(), Some(media_pool::users_changed("kick").as_str()));
    assert_eq!(
        media_pool::users_changed("kick"),
        "The regions using \u{201C}kick\u{201D} changed; choose Delete again."
    );
    // The same users, in another order: it removes.
    f.set_media_users(
        3,
        vec![
            user(3, 31, 10, 61_440, "Song", "Chords"),
            user(3, 31, 9, 0, "Song", "Chords"),
        ],
    );
    assert!(media_pool::delete_answered(&mut m, &q));
    assert_eq!(count(&f, "remove_media(3)"), 1);
}

/// The final review's fix 1: Delete decides from the users read now, not
/// from the rows' Uses (read once per media version, which a region edit
/// does not move).
#[test]
fn delete_plan_reads_the_users_now() {
    use media_pool::DeletePlan;
    let (f, mut m) = model(media_fake());
    // The rows say kick is used twice; its regions are there: ask.
    assert_eq!(
        m.media_rows().iter().find(|r| r.id == 3).map(|r| r.uses),
        Some(2)
    );
    match media_pool::delete_plan(&mut m, 3) {
        DeletePlan::Ask(q) => assert_eq!(q, media_pool::delete_question(&m, 3).unwrap()),
        other => panic!("expected a question, got {other:?}"),
    }
    // Its regions went (the rows still say 2): now, without asking.
    f.set_media_users(3, vec![]);
    assert_eq!(
        m.media_rows().iter().find(|r| r.id == 3).map(|r| r.uses),
        Some(2)
    );
    assert_eq!(media_pool::delete_plan(&mut m, 3), DeletePlan::Now);
    // The rows say spare is unused, but a region uses it now: ask.
    f.set_media_users(4, vec![user(3, 31, 12, 0, "Song", "Chords")]);
    match media_pool::delete_plan(&mut m, 4) {
        DeletePlan::Ask(q) => {
            assert_eq!(q.users, vec![12]);
            assert!(
                q.text
                    .contains("\u{201C}spare\u{201D} is used by 1 region:")
            );
        }
        other => panic!("expected a question, got {other:?}"),
    }
    // The users cannot be read: nothing, and the status says why.
    assert_eq!(m.status(), None);
    f.set_call_error("media_users", Some(refused("gone")));
    assert_eq!(media_pool::delete_plan(&mut m, 4), DeletePlan::Nothing);
    assert_eq!(
        m.status(),
        Some("The regions using \u{201C}spare\u{201D} could not be read: gone.")
    );
    f.set_call_error("media_users", None);
    // An unknown id: nothing.
    assert_eq!(media_pool::delete_plan(&mut m, 99), DeletePlan::Nothing);
    assert_eq!(count(&f, "remove_media"), 0);
}

// ---- The gesture-serial guard ----

#[test]
fn pool_actions_wait_for_a_drag() {
    let (f, mut m) = model(media_fake());
    f.set_copies(two());
    assert!(m.begin_gesture("Move Block", vec![CHORDS]));
    assert!(!media_pool::rename(&mut m, 3, "Kick 2"));
    assert_eq!(m.status(), Some(GESTURE_OPEN));
    m.set_status(None);
    assert!(!media_pool::compact(&mut m));
    assert_eq!(m.status(), Some(GESTURE_OPEN));
    m.set_status(None);
    assert!(!media_pool::remove(&mut m, 3));
    assert_eq!(m.status(), Some(GESTURE_OPEN));
    m.set_status(None);
    assert!(matches!(
        media_pool::compact_from_menu(&mut m, false),
        CompactOutcome::Failed
    ));
    assert_eq!(m.status(), Some(GESTURE_OPEN));
    let q = media_pool::delete_question(&m, 3).unwrap();
    let asked = f.calls();
    assert!(!media_pool::delete_answered(&mut m, &q));
    assert_eq!(m.status(), Some(GESTURE_OPEN));
    assert_eq!(f.calls(), asked);
    assert!(m.alert.is_none());
    assert!(!f.calls().iter().any(|c| c.starts_with("rename_media")
        || c.starts_with("compact_media")
        || c.starts_with("remove_media")
        || c.starts_with("co_producer_copies")));
    // The channel's arms answer `unavailable` before any call.
    for args in [vec![], vec![int("media", 3), text("name", "Kick 2")]] {
        let id = if args.is_empty() {
            "media.compact"
        } else {
            "media.rename"
        };
        let before = f.calls();
        assert_eq!(
            failure(media_pool::run(id, &args, &mut m)),
            Some((ErrorCode::Unavailable, GESTURE_OPEN.into())),
            "{id}"
        );
        assert_eq!(f.calls(), before, "{id}");
    }
}

// ---- Review Focus 4 ----

#[test]
fn media_commands_refuse_hostile_input() {
    let (f, mut m) = model(media_fake());
    let bad_media = Some((ErrorCode::InvalidParams, BAD_MEDIA.to_string()));
    let cases: Vec<(&str, Args, Refusal)> = vec![
        (
            "media.rename",
            vec![text("media", "3"), text("name", "x")],
            bad_media.clone(),
        ),
        (
            "media.rename",
            vec![int("media", -1), text("name", "x")],
            bad_media.clone(),
        ),
        (
            "media.rename",
            vec![text("media", "1e30"), text("name", "x")],
            bad_media.clone(),
        ),
        (
            "media.rename",
            vec![int("media", i64::MAX), text("name", "x")],
            bad_media.clone(),
        ),
        (
            "media.rename",
            vec![("media".into(), ArgValue::Flag(true)), text("name", "x")],
            bad_media.clone(),
        ),
        (
            "media.rename",
            vec![int("media", 999_999), text("name", "x")],
            bad_media.clone(),
        ),
        ("media.rename", vec![text("name", "x")], bad_media.clone()),
        (
            "media.rename",
            vec![int("media", 3), text("name", "  ")],
            Some((ErrorCode::InvalidParams, EMPTY_NAME.into())),
        ),
        (
            "media.rename",
            vec![int("media", 3), text("name", "a\u{0}b")],
            Some((
                ErrorCode::InvalidParams,
                "media.rename: a media name cannot hold control characters.".into(),
            )),
        ),
        (
            "media.rename",
            vec![int("media", 3), text("name", "a\nb")],
            Some((
                ErrorCode::InvalidParams,
                "media.rename: a media name cannot hold control characters.".into(),
            )),
        ),
        (
            "media.rename",
            vec![int("media", 3), text("name", "a\u{200B}b")],
            Some((
                ErrorCode::InvalidParams,
                "media.rename: a media name cannot hold control characters.".into(),
            )),
        ),
    ];
    for (id, args, want) in cases {
        let before = f.calls();
        assert_eq!(
            failure(media_pool::run(id, &args, &mut m)),
            want,
            "{id} {args:?}"
        );
        assert_eq!(f.calls(), before, "{id} {args:?}");
    }
    assert_eq!(
        BAD_MEDIA,
        "media.rename: `media` must name a media item (see state.get media)"
    );
    assert_eq!(EMPTY_NAME, "media.rename: the name is empty");
    // Any parameter is refused by the three that take none.
    for id in ["window.media_pool", "media.compact"] {
        let before = f.calls();
        let r = media_pool::run(id, &[int("media", 1)], &mut m);
        assert_eq!(r.map_err(|e| e.code), Err(ErrorCode::InvalidParams), "{id}");
        assert_eq!(f.calls(), before, "{id}");
    }
    // No `name`: the dialog, before `media` is looked at.
    let e = media_pool::run("media.rename", &[int("media", 999_999)], &mut m).unwrap_err();
    assert_eq!(e, ControlError::dialog("Rename Media", &["name"]));
    // The good form.
    media_pool::run(
        "media.rename",
        &[int("media", 3), text("name", "Kick 2")],
        &mut m,
    )
    .unwrap();
    // Gap slice Task 15: the model edit is the translator table's, the
    // one Co-Producer's preview builds; the pool's own rename is not it.
    assert_eq!(f.translated_run().len(), 1);
    assert_eq!(f.translated_run()[0].0, "media.rename");
    assert!(
        f.calls()
            .contains(&"run_translated(media.rename)".to_string())
    );
    assert!(!f.calls().iter().any(|c| c.starts_with("rename_media")));
    // Unchanged: no new step.
    let before = f.calls();
    let version = m.snapshot().version;
    media_pool::run(
        "media.rename",
        &[int("media", 3), text("name", " kick ")],
        &mut m,
    )
    .unwrap();
    assert_eq!(f.calls(), before);
    assert_eq!(m.snapshot().version, version);
    // A core refusal is the answer, with no alert (Ruling 10).
    f.set_pool_error(Some(VizError::Busy {
        message: "busy".into(),
    }));
    let e = media_pool::run("media.compact", &[], &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::Busy);
    f.set_edit_error(Some(VizError::Busy {
        message: "busy".into(),
    }));
    let e = media_pool::run(
        "media.rename",
        &[int("media", 3), text("name", "Kick 3")],
        &mut m,
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Busy);
    assert!(m.alert.is_none());
    f.set_edit_error(None);
    f.set_pool_error(Some(refused("no")));
    let e = media_pool::run("media.compact", &[], &mut m).unwrap_err();
    assert_eq!((e.code, e.message.as_str()), (ErrorCode::Failed, "no"));
    assert!(m.alert.is_none());
}

#[test]
fn the_window_and_menu_entries() {
    let (f, mut m) = model(media_fake());
    let before = f.calls();
    let r = media_pool::run("window.media_pool", &[], &mut m).unwrap();
    assert!(r.open_media_pool);
    let r = media_pool::perform_from_menu("window.media_pool", &mut m).unwrap();
    assert!(r.open_media_pool);
    for id in ["media.compact", "media.rename"] {
        assert_eq!(
            failure(media_pool::perform_from_menu(id, &mut m)),
            Some((ErrorCode::Unavailable, format!("There is no command {id}.")))
        );
    }
    // Song Notes is `song_notes`' (its own tests); it opens no pool.
    assert!(
        !media_pool::run("window.song_notes", &[], &mut m)
            .unwrap()
            .open_media_pool
    );
    assert!(
        !media_pool::perform_from_menu("window.song_notes", &mut m)
            .unwrap()
            .open_media_pool
    );
    let mut expected = before;
    expected.extend(["notes_path".to_owned(), "notes_path".to_owned()]);
    assert_eq!(f.calls(), expected);
    // The shared entries route here.
    assert_eq!(
        MEDIA_POOL_COMMANDS,
        [
            "window.media_pool",
            "window.song_notes",
            "media.compact",
            "media.rename"
        ]
    );
    assert!(
        commands::run("window.media_pool", &[], &mut m)
            .unwrap()
            .open_media_pool
    );
    assert!(
        commands::perform_from_menu("window.media_pool", &mut m)
            .unwrap()
            .open_media_pool
    );
    assert!(commands::enabled("window.media_pool", &m));
    assert!(!commands::is_on("window.media_pool", &m));
    let r = commands::run("media.compact", &[], &mut m).unwrap();
    assert!(!r.open_media_pool);
    assert_eq!(r.undo.as_deref(), Some("Compact Media"));
    assert_eq!(count(&f, "compact_media"), 1);
    assert!(!f.calls().iter().any(|c| c == "co_producer_copies"));
    assert_eq!(media_pool::COMPACT_FAILED, "Compact Failed");
    assert_eq!(media_pool::DELETE_FAILED, "Delete Failed");
}

// ---- A second document ----

#[test]
fn the_pool_acts_on_its_own_document() {
    let (a, mut ma) = model(media_fake());
    let (b, mut mb) = model(media_fake());
    let b_before = b.calls();
    assert!(media_pool::compact(&mut ma));
    assert_eq!(count(&a, "compact_media"), 1);
    assert_eq!(b.calls(), b_before);
    let a_before = a.calls();
    assert!(media_pool::rename(&mut mb, 3, "Kick B"));
    assert!(b.calls().contains(&"rename_media(3,Kick B)".to_string()));
    assert_eq!(a.calls(), a_before);
    assert_eq!(ma.snapshot().undo_label.as_deref(), Some("Compact Media"));
    assert_eq!(mb.snapshot().undo_label.as_deref(), Some("Rename Media"));
}

// ---- T/CopiesOfferTests.swift ----

#[test]
fn no_copies_no_offer() {
    assert!(CopiesOffer::new(&[]).is_none());
}

#[test]
fn none_chosen_at_first() {
    let two = two();
    let mut offer = CopiesOffer::new(&two).unwrap();
    assert_eq!(
        offer
            .rows
            .iter()
            .map(|r| r.name.clone())
            .collect::<Vec<_>>(),
        two.iter().map(|c| c.name.clone()).collect::<Vec<_>>()
    );
    assert!(offer.rows.iter().all(|r| !r.chosen));
    assert!(!offer.can_remove());
    assert_eq!(
        offer
            .rows
            .iter()
            .map(|r| r.size.as_str())
            .collect::<Vec<_>>(),
        ["about 1.2 MB", "about 1.2 MB"]
    );
    assert_eq!(
        offer.message(),
        "Compact Media is done. This song also keeps 2 copies Co-Producer saved before its \
         requests. Choose any you no longer need: they go to the Trash, and the files only they \
         use go when you next save."
    );
    offer.toggle(&two[0].name);
    assert!(offer.can_remove());
    offer.toggle(&two[0].name);
    assert!(!offer.can_remove());
    // An unknown id changes nothing.
    offer.toggle("../elsewhere");
    assert!(!offer.can_remove());
    let one = CopiesOffer::new(&two[..1]).unwrap();
    assert!(one.message().contains("keeps 1 copy Co-Producer saved"));
}

#[test]
fn sizes_read_as_an_estimate() {
    assert_eq!(CopiesOffer::size(0), "about 1 KB");
    assert_eq!(CopiesOffer::size(12_400), "about 13 KB");
    assert_eq!(CopiesOffer::size(12_400_000), "about 12.4 MB");
    assert_eq!(CopiesOffer::size(3_060_000_000), "about 3.1 GB");
}

#[test]
fn remove_sends_only_the_chosen() {
    let (f, m) = model(media_fake());
    let two = two();
    f.set_copies(two.clone());
    let mut offer = CopiesOffer::new(&two).unwrap();
    offer.toggle(&two[1].name);
    let problems = offer.remove(&m);
    assert_eq!(
        f.calls()
            .into_iter()
            .filter(|c| c.starts_with("remove_co_producer_copies"))
            .collect::<Vec<_>>(),
        [format!("remove_co_producer_copies([{}])", two[1].name)]
    );
    assert!(problems.is_empty());
    // The session's problem lines come back to show.
    f.set_remove_problems(vec!["Not a copy of this song: x.".into()]);
    let mut again = CopiesOffer::new(&two[..1]).unwrap();
    again.toggle(&two[0].name);
    assert_eq!(again.remove(&m), ["Not a copy of this song: x."]);
    // None chosen: nothing is asked of the session.
    let before = count(&f, "remove_co_producer_copies");
    let none = CopiesOffer::new(&two).unwrap();
    assert!(none.remove(&m).is_empty());
    assert_eq!(count(&f, "remove_co_producer_copies"), before);
    // A refused removal is one line.
    f.set_call_error("remove_co_producer_copies", Some(refused("No Trash.")));
    let mut refused_offer = CopiesOffer::new(&two).unwrap();
    refused_offer.toggle(&two[0].name);
    assert_eq!(
        refused_offer.remove(&m),
        ["Old copies not removed: No Trash."]
    );
}

#[test]
fn keep_all_removes_nothing() {
    let (f, mut m) = model(media_fake());
    let two = two();
    f.set_copies(two.clone());
    let CompactOutcome::Offer(mut offer) = media_pool::compact_from_menu(&mut m, false) else {
        panic!("no offer");
    };
    offer.toggle(&two[0].name);
    // Keep All: the offer goes, and nothing is removed.
    drop(offer);
    assert_eq!(count(&f, "remove_co_producer_copies"), 0);
    assert_eq!(f.co_producer_copies().unwrap(), two);
}

#[test]
fn remove_selected_reports_its_problems() {
    let (f, mut m) = model(media_fake());
    let two = two();
    f.set_copies(two.clone());
    let lines =
        vec!["Copy 2026-11-14 15-02 before Drum Bus.vizdaw stayed: the Trash refused it.".into()];
    f.set_remove_problems(lines.clone());
    let CompactOutcome::Offer(mut offer) = media_pool::compact_from_menu(&mut m, false) else {
        panic!("no offer");
    };
    offer.toggle(&two[0].name);
    let report = offer.remove(&m);
    assert!(
        f.calls()
            .contains(&format!("remove_co_producer_copies([{}])", two[0].name))
    );
    assert_eq!(count(&f, "remove_co_producer_copies"), 1);
    assert_eq!(report, lines);
}

#[test]
fn copies_offer_only_from_the_menu() {
    let (f, mut m) = model(media_fake());
    let two = two();
    f.set_copies(two.clone());
    // Over the channel: Compact runs, and nothing is offered.
    media_pool::run("media.compact", &[], &mut m).expect("media.compact ran");
    assert_eq!(count(&f, "compact_media"), 1);
    assert_eq!(count(&f, "co_producer_copies"), 0);
    // Programmatically: the same.
    assert!(media_pool::compact(&mut m));
    assert_eq!(count(&f, "co_producer_copies"), 0);
    // A click while the control channel is on opens no sheet either.
    assert!(matches!(
        media_pool::compact_from_menu(&mut m, true),
        CompactOutcome::Done
    ));
    assert_eq!(count(&f, "co_producer_copies"), 0);
    // From the menu: the offer, with both copies.
    let CompactOutcome::Offer(offer) = media_pool::compact_from_menu(&mut m, false) else {
        panic!("no offer");
    };
    assert_eq!(
        offer
            .rows
            .iter()
            .map(|r| r.name.clone())
            .collect::<Vec<_>>(),
        two.iter().map(|c| c.name.clone()).collect::<Vec<_>>()
    );
    assert_eq!(count(&f, "compact_media"), 4);
    // No copies: no offer.
    f.set_copies(vec![]);
    assert!(matches!(
        media_pool::compact_from_menu(&mut m, false),
        CompactOutcome::Done
    ));
    // A failed copies read is a report line.
    f.set_call_error(
        "co_producer_copies",
        Some(VizError::Io {
            message: "busy disk.".into(),
        }),
    );
    let CompactOutcome::Report(lines) = media_pool::compact_from_menu(&mut m, false) else {
        panic!("no report");
    };
    assert_eq!(
        lines,
        ["Old Co-Producer copies could not be listed: busy disk."]
    );
    f.set_call_error("co_producer_copies", None);
    // A failed Compact offers nothing.
    f.set_copies(two);
    f.set_pool_error(Some(refused("no")));
    let asked = count(&f, "co_producer_copies");
    assert!(matches!(
        media_pool::compact_from_menu(&mut m, false),
        CompactOutcome::Failed
    ));
    assert_eq!(count(&f, "co_producer_copies"), asked);
    assert_eq!(
        m.alert.as_ref().map(|a| a.title.as_str()),
        Some("Compact Failed")
    );
}

/// Gap slice Task 15: Remove Media, the song info and the click run
/// through the translator table (Co-Producer's preview builds the same),
/// and the pool's rows are read again after a media edit.
#[test]
fn media_song_info_and_click_run_through_the_table() {
    let (f, mut m) = model(media_fake());
    let version = m.media_version();
    for (id, args) in [
        ("media.remove", vec![int("media", 3)]),
        (
            "file.set_song_info",
            vec![text("title", "Night Drive"), text("artist", "The Band")],
        ),
        (
            "transport.set_click",
            vec![("on".to_owned(), ArgValue::Flag(true))],
        ),
    ] {
        let r = commands::run(id, &args, &mut m);
        assert!(r.is_ok(), "{id}: {r:?}");
    }
    let ran: Vec<String> = f.translated_run().into_iter().map(|(id, _)| id).collect();
    assert_eq!(
        ran,
        ["media.remove", "file.set_song_info", "transport.set_click"]
    );
    // Only the media edit reads the pool again.
    assert_eq!(m.media_version(), version + 1);
    // A parameter the command does not take is refused, with nothing run.
    let before = f.translated_run().len();
    let e = commands::run("media.remove", &[int("seq", 1)], &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    assert_eq!(f.translated_run().len(), before);
}

/// A rename that does not name its item or its name is refused and edits
/// nothing: it never falls back to the pool's selection.
#[test]
fn a_partly_named_media_rename_is_refused_and_edits_nothing() {
    let (f, mut m) = model(media_fake());
    let e = commands::run("media.rename", &[text("name", "Lead")], &mut m).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidParams);
    let e = commands::run("media.rename", &[int("media", 3)], &mut m).unwrap_err();
    assert_eq!(e, ControlError::dialog("Rename Media", &["name"]));
    assert!(f.translated_run().is_empty());
    assert!(!f.calls().iter().any(|c| c.starts_with("rename_media")));
}
