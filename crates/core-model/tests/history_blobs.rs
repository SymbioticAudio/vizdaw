//! Plug-in settings in the Undo history: equal ones are held once, and
//! steps that go because of the byte limit are counted.

use core_model::command::{Command, MixerCmd, RoutingCmd, SettingsCmd, apply};
use core_model::document::{DestKind, Document};
use core_model::file::{load, save};
use core_model::history::History;
use core_model::ids::PluginInstanceId;
use core_model::selection::ViewFilter;
use core_model::state::{blob_file_name, blob_id};
use std::sync::Arc;

const SLOT: PluginInstanceId = PluginInstanceId(0);

/// A history with one plug-in instrument (`SLOT`) and room for 1000 bytes
/// of settings.
fn hist() -> History {
    let add = Command::Routing(RoutingCmd::AddDestination {
        name: "Pad".into(),
        kind: DestKind::plugin("au:pad"),
        default_patch: None,
    });
    with_budget(apply(&Document::new(), &add).unwrap().doc)
}

fn with_budget(doc: Document) -> History {
    let mut h = History::new(doc);
    h.set_blob_budget_for_tests(1000);
    h
}

/// 400 bytes of settings.
fn settings(fill: u8) -> Vec<u8> {
    vec![fill; 400]
}

/// One step that sets `bytes`, in a fresh `Arc`.
fn set(h: &mut History, bytes: &[u8]) {
    let cmd = Command::Mixer(MixerCmd::SetPluginState {
        slot: SLOT,
        bytes: Arc::from(bytes),
    });
    h.execute(&cmd, &ViewFilter::default()).unwrap();
}

/// The settings `SLOT` has now, as stored.
fn stored(h: &History) -> Option<Arc<[u8]>> {
    let id = h.doc().plugin_slot(SLOT).unwrap().state?;
    h.doc().state_arc(id)
}

#[test]
fn equal_settings_are_held_once() {
    let mut h = hist();
    for fill in *b"ABABA" {
        set(&mut h, &settings(fill));
    }
    assert_eq!(h.undo_depth(), 5);
    assert_eq!(h.take_dropped_for_size(), 0);
    for fill in *b"ABABA" {
        // Undo runs back through them; they read the same from both ends.
        assert_eq!(stored(&h).as_deref(), Some(&settings(fill)[..]));
        h.undo().unwrap();
    }
    assert_eq!(stored(&h), None);
}

/// A save, or the old sound kept before a load, stores settings without a
/// step: equal ones are shared with past and future steps too.
#[test]
fn captured_settings_are_held_once() {
    let mut h = hist();
    set(&mut h, &settings(b'A'));
    let a = stored(&h).unwrap();
    set(&mut h, &settings(b'B'));
    h.capture_state(SLOT, &settings(b'A')).unwrap();
    assert!(Arc::ptr_eq(&stored(&h).unwrap(), &a), "from the past");

    let mut h = hist();
    set(&mut h, &settings(b'A'));
    set(&mut h, &settings(b'B'));
    let b = stored(&h).unwrap();
    h.undo().unwrap();
    h.capture_state(SLOT, &settings(b'B')).unwrap();
    assert!(Arc::ptr_eq(&stored(&h).unwrap(), &b), "from the future");
}

#[test]
fn dropped_steps_are_counted_once() {
    let mut h = hist();
    for fill in *b"ABCD" {
        set(&mut h, &settings(fill));
    }
    // Two settings fit: the last step and what it undoes to.
    assert_eq!(h.undo_depth(), 1);
    assert_eq!(h.take_dropped_for_size(), 3);
    assert_eq!(h.take_dropped_for_size(), 0);
}

/// A preset load is a transaction, and may be rolled back.
#[test]
fn dropped_steps_are_counted_when_a_transaction_commits() {
    let mut h = hist();
    set(&mut h, &settings(b'A'));
    set(&mut h, &settings(b'B'));

    // Aborted: nothing goes, nothing is counted.
    h.begin("Load").unwrap();
    set(&mut h, &settings(b'C'));
    set(&mut h, &settings(b'D'));
    h.abort().unwrap();
    assert_eq!(h.undo_depth(), 2);
    assert_eq!(h.take_dropped_for_size(), 0);

    // Committed: its two steps are one, and the two before B's go.
    h.begin("Load").unwrap();
    set(&mut h, &settings(b'C'));
    set(&mut h, &settings(b'D'));
    assert_eq!(h.take_dropped_for_size(), 0, "none go while it is open");
    h.commit().unwrap();
    assert_eq!(h.undo_depth(), 1);
    assert_eq!(h.take_dropped_for_size(), 2);
}

#[test]
fn restoring_a_clone_restores_the_dropped_count() {
    let mut h = hist();
    for fill in *b"ABC" {
        set(&mut h, &settings(fill));
    }
    let before = h.clone();
    set(&mut h, &settings(b'D'));
    assert_eq!(h.take_dropped_for_size(), 3);
    h = before;
    assert_eq!(stored(&h).as_deref(), Some(&settings(b'C')[..]));
    assert_eq!(h.take_dropped_for_size(), 2);
}

#[test]
fn steps_dropped_by_the_depth_setting_are_not_counted() {
    let mut h = hist();
    let depth = Command::Settings(SettingsCmd::SetHistoryDepth { depth: 2 });
    h.execute(&depth, &ViewFilter::default()).unwrap();
    for fill in *b"ABABA" {
        set(&mut h, &settings(fill));
    }
    assert_eq!(h.undo_depth(), 2);
    assert_eq!(h.take_dropped_for_size(), 0);
}

/// The ID is a hash that is easy to collide on purpose. The collision is
/// made by a package whose blob file was edited (load trusts its name).
#[test]
fn same_id_other_bytes_are_not_shared() {
    let mut h = hist();
    set(&mut h, b"state-A");
    let pkg = std::env::temp_dir().join(format!("vizdaw-blobs-{}.vizdaw", std::process::id()));
    let _ = std::fs::remove_dir_all(&pkg);
    save(h.doc(), &pkg).unwrap();
    let file = blob_file_name(blob_id(b"state-A"));
    std::fs::write(pkg.join("PluginState").join(file), b"other bytes").unwrap();
    let tampered = load(&pkg).unwrap();
    let _ = std::fs::remove_dir_all(&pkg);

    let mut h = with_budget(tampered);
    assert_eq!(stored(&h).as_deref(), Some(&b"other bytes"[..]));
    set(&mut h, b"state-B");
    assert_eq!(h.shared_blob(b"state-A"), None);
    set(&mut h, b"state-A");
    assert_eq!(stored(&h).as_deref(), Some(&b"state-A"[..]));
    assert_eq!(h.shared_blob(b"state-A"), stored(&h));
    h.undo().unwrap();
    h.undo().unwrap();
    assert_eq!(stored(&h).as_deref(), Some(&b"other bytes"[..]));
}
