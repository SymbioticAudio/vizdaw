use core_model::command::{
    Command, EventCmd, MixerCmd, RoutingCmd, SequenceCmd, SettingsCmd, apply,
};
use core_model::document::{DestKind, Document};
use core_model::event::{EventBody, EventSpec};
use core_model::history::History;
use core_model::ids::{EventId, LaneId, PluginInstanceId, SeqId};
use core_model::mixer::ParamId;
use core_model::modify::{Modify, Transpose};
use core_model::rule::{Rule, SelectMode};
use core_model::selection::{Selection, ViewFilter};
use core_model::time::{PPQ, Tick};

fn f() -> ViewFilter {
    ViewFilter::default()
}

fn new_seq(name: &str) -> Command {
    Command::Sequence(SequenceCmd::New { name: name.into() })
}

fn rename(name: &str) -> Command {
    Command::Sequence(SequenceCmd::Rename {
        seq: SeqId(0),
        name: name.into(),
    })
}

fn insert_note(pitch: u8) -> Command {
    Command::Event(EventCmd::Insert {
        seq: SeqId(0),
        lane: LaneId(0),
        events: vec![EventSpec::new(
            Tick(0),
            EventBody::note(pitch, 100, Tick(PPQ)),
        )],
    })
}

fn name(h: &History) -> String {
    h.doc().sequence(SeqId(0)).unwrap().name.clone()
}

/// History whose present has seq0 "S" and nothing to undo.
fn hist() -> History {
    let mut h = History::new(Document::new());
    h.execute(&new_seq("S"), &f()).unwrap();
    History::new(h.doc().clone())
}

#[test]
fn undo_and_redo_walk_versions_with_labels() {
    let mut h = hist();
    let original = h.doc().clone();
    h.execute(&rename("A"), &f()).unwrap();
    h.execute(&rename("B"), &f()).unwrap();
    assert_eq!(h.undo_label(), Some("Rename Sequence"));
    h.undo().unwrap();
    assert_eq!(name(&h), "A");
    assert_eq!(h.redo_label(), Some("Rename Sequence"));
    h.undo().unwrap();
    assert_eq!(h.doc(), &original);
    assert!(h.undo().is_err());
    h.redo().unwrap();
    h.redo().unwrap();
    assert_eq!(name(&h), "B");
    assert!(h.redo().is_err());
}

#[test]
fn new_command_clears_redo() {
    let mut h = hist();
    h.execute(&rename("A"), &f()).unwrap();
    h.undo().unwrap();
    h.execute(&rename("C"), &f()).unwrap();
    assert!(h.redo().is_err());
}

#[test]
fn failed_command_changes_nothing() {
    let mut h = hist();
    let before = h.doc().clone();
    assert!(h.execute(&insert_note(200), &f()).is_err());
    assert_eq!(h.doc(), &before);
    assert_eq!(h.undo_depth(), 0);
}

#[test]
fn depth_limit_drops_oldest() {
    let mut h = hist();
    h.execute(
        &Command::Settings(SettingsCmd::SetHistoryDepth { depth: 3 }),
        &f(),
    )
    .unwrap();
    for i in 0..5 {
        h.execute(&rename(&format!("n{i}")), &f()).unwrap();
    }
    assert_eq!(h.undo_depth(), 3);
    for _ in 0..3 {
        h.undo().unwrap();
    }
    assert_eq!(name(&h), "n1");
    assert!(h.undo().is_err());
}

/// A history with one plug-in instrument (instance 0) and a budget of
/// 1 MiB for distinct state blobs.
fn plugin_hist() -> History {
    let d = apply(
        &Document::new(),
        &Command::Routing(RoutingCmd::AddDestination {
            name: "Pad".into(),
            kind: DestKind::plugin("au:pad"),
            default_patch: None,
        }),
    )
    .unwrap()
    .doc;
    let mut h = History::new(d);
    h.set_blob_budget_for_tests(1024 * 1024);
    h
}

fn set_state(bytes: Vec<u8>) -> Command {
    Command::Mixer(MixerCmd::SetPluginState {
        slot: PluginInstanceId(0),
        bytes: std::sync::Arc::from(bytes),
    })
}

fn set_param(value: f64) -> Command {
    Command::Mixer(MixerCmd::SetPluginParams {
        slot: PluginInstanceId(0),
        params: vec![(ParamId(1), value)],
    })
}

fn blob(fill: u8, len: usize) -> Vec<u8> {
    vec![fill; len]
}

#[test]
fn distinct_state_blobs_past_the_budget_drop_the_oldest_steps() {
    let mut h = plugin_hist();
    for i in 0..10u8 {
        h.execute(&set_state(blob(i + 1, 300 * 1024)), &f())
            .unwrap();
    }
    assert!(h.undo_depth() <= 3, "depth {}", h.undo_depth());
    assert!(h.undo_depth() >= 1);
    let depth = h.undo_depth();
    for _ in 0..depth {
        h.undo().unwrap();
    }
    assert!(h.undo().is_err());
    // Redo still walks back to the last step.
    for _ in 0..depth {
        h.redo().unwrap();
    }
    assert!(h.redo().is_err());
}

#[test]
fn shared_blobs_count_once() {
    let mut h = plugin_hist();
    h.execute(&set_state(blob(9, 600 * 1024)), &f()).unwrap();
    let base = h.undo_depth();
    for i in 0..10 {
        h.execute(&new_seq(&format!("s{i}")), &f()).unwrap();
    }
    assert_eq!(h.undo_depth(), base + 10);
}

/// What a plug-in changed without a step goes also into the version undo of
/// the open group goes back to; the budget counts the bytes once.
#[test]
fn a_state_goes_into_the_version_before_an_open_group() {
    let pad = PluginInstanceId(0);
    let keep = std::collections::BTreeMap::from([(ParamId(1), 0.25)]);
    let slot = |h: &History| {
        let s = h.doc().plugin_slot(pad).unwrap();
        let bytes = s.state.and_then(|id| h.doc().state_blob(id)).unwrap()[0];
        let params: Vec<(u64, f64)> = s.params.iter().map(|(p, v)| (p.0, *v)).collect();
        (bytes, params)
    };
    let mut h = plugin_hist();
    h.execute(&set_state(blob(1, 400 * 1024)), &f()).unwrap();
    h.execute(&new_seq("before"), &f()).unwrap();
    let depth = h.undo_depth();
    h.begin_group().unwrap();
    h.execute(&new_seq("one"), &f()).unwrap();
    h.execute(&new_seq("two"), &f()).unwrap();
    // A drag that is rolled back, with the plug-in's knob in it.
    h.begin("Drag").unwrap();
    h.execute(&set_param(0.9), &f()).unwrap();
    assert!(h.capture_state(pad, b"no").is_err());
    h.abort().unwrap();
    h.capture_state_keeping(pad, &blob(2, 400 * 1024), &keep)
        .unwrap();
    assert_eq!(h.undo_depth(), depth + 2, "no step");
    // Stored again, as a save after it does.
    h.capture_state_keeping(pad, &blob(3, 400 * 1024), &keep)
        .unwrap();
    h.end_group("Record").unwrap();
    // 400 KiB of each state: all fits in 1 MiB, so no step was dropped.
    assert_eq!(h.undo_depth(), depth + 1);
    let new = (3, vec![(1, 0.25)]);
    assert_eq!(slot(&h), new);
    h.undo().unwrap();
    assert_eq!(slot(&h), new);
    h.undo().unwrap();
    assert_eq!(slot(&h), (1, vec![]), "older versions keep theirs");
    h.redo().unwrap();
    assert_eq!(slot(&h), new);
}

/// Its own settings stay in that version when a step of the group changed
/// them, and when the group has no step yet the present one is that version.
#[test]
fn a_version_before_a_group_keeps_settings_a_step_changed() {
    let pad = PluginInstanceId(0);
    let state = |h: &History| {
        let s = h.doc().plugin_slot(pad).unwrap();
        s.state.and_then(|id| h.doc().state_blob(id)).unwrap()[0]
    };
    for step in [set_param(0.9), set_state(vec![9])] {
        let mut h = plugin_hist();
        h.execute(&set_state(vec![1]), &f()).unwrap();
        h.begin_group().unwrap();
        h.capture_state(pad, &[2]).unwrap();
        h.execute(&step, &f()).unwrap();
        h.capture_state(pad, &[3]).unwrap();
        h.capture_state(pad, &[4]).unwrap();
        h.end_group("Record").unwrap();
        assert_eq!(state(&h), 4);
        h.undo().unwrap();
        assert_eq!(state(&h), 2);
    }
}

/// A plug-in the version before the group does not have.
#[test]
fn a_plugin_added_in_the_group_is_not_in_the_version_before_it() {
    let mut h = History::new(Document::new());
    h.begin_group().unwrap();
    h.execute(
        &Command::Routing(RoutingCmd::AddDestination {
            name: "Pad".into(),
            kind: DestKind::plugin("au:pad"),
            default_patch: None,
        }),
        &f(),
    )
    .unwrap();
    h.capture_state(PluginInstanceId(0), b"new").unwrap();
    h.end_group("Record").unwrap();
    h.undo().unwrap();
    assert_eq!(h.doc(), &Document::new());
}

#[test]
fn the_last_step_is_kept_even_over_budget() {
    let mut h = plugin_hist();
    h.execute(&set_state(blob(7, 2 * 1024 * 1024)), &f())
        .unwrap();
    assert_eq!(h.undo_depth(), 1);
    h.undo().unwrap();
}

#[test]
fn the_budget_never_drops_redo_steps() {
    let mut h = plugin_hist();
    for i in 0..4u8 {
        h.execute(&set_state(blob(i + 1, 300 * 1024)), &f())
            .unwrap();
    }
    let depth = h.undo_depth();
    assert!(depth >= 2);
    for _ in 0..depth {
        h.undo().unwrap();
    }
    // Redo steps survive a tiny budget: only past steps are dropped for it.
    h.set_blob_budget_for_tests(1);
    for _ in 0..depth {
        h.redo().unwrap();
    }
    assert!(h.redo().is_err());
}

#[test]
fn transaction_is_one_undo_step() {
    let mut h = hist();
    let before = h.doc().clone();
    h.begin("Record").unwrap();
    h.execute(&insert_note(60), &f()).unwrap();
    h.execute(&insert_note(62), &f()).unwrap();
    // Inside the pass, steps undo individually.
    h.undo().unwrap();
    // Redo is refused inside a transaction; re-do the edit instead.
    assert!(h.redo().is_err());
    h.execute(&insert_note(62), &f()).unwrap();
    h.commit().unwrap();
    assert_eq!(h.undo_label(), Some("Record"));
    let after = h.doc().clone();
    h.undo().unwrap();
    assert_eq!(h.doc(), &before);
    h.redo().unwrap();
    assert_eq!(h.doc(), &after);
}

// Review focus #5: undo after a failed command inside a transaction.
#[test]
fn undo_after_failed_command_in_transaction() {
    let mut h = hist();
    let before = h.doc().clone();
    h.begin("Drag").unwrap();
    h.execute(&insert_note(60), &f()).unwrap();
    let mid = h.doc().clone();
    assert!(h.execute(&insert_note(255), &f()).is_err());
    assert_eq!(h.doc(), &mid);
    h.commit().unwrap();
    assert_eq!(h.undo_depth(), 1);
    h.undo().unwrap();
    assert_eq!(h.doc(), &before);
    h.redo().unwrap();
    assert_eq!(h.doc(), &mid);
}

#[test]
fn undo_cannot_cross_transaction_start_and_abort_restores() {
    let mut h = hist();
    h.execute(&rename("A"), &f()).unwrap();
    let before = h.doc().clone();
    h.begin("Gesture").unwrap();
    assert!(h.begin("Nested").is_err());
    assert!(h.undo().is_err());
    h.execute(&rename("B"), &f()).unwrap();
    h.abort().unwrap();
    assert_eq!(h.doc(), &before);
    assert_eq!(h.undo_label(), Some("Rename Sequence"));
    assert!(h.commit().is_err());
    // An empty transaction adds no step.
    h.begin("Empty").unwrap();
    h.commit().unwrap();
    assert_eq!(h.undo_depth(), 1);
}

#[test]
fn selection_changes_are_not_undo_steps_and_modify_again_replays() {
    let mut h = hist();
    h.execute(&insert_note(60), &f()).unwrap();
    let depth = h.undo_depth();
    h.set_selection(Selection {
        time_range: None,
        lanes: [(SeqId(0), LaneId(0))].into_iter().collect(),
        events: Default::default(),
    });
    h.execute(
        &Command::SelectAndModify {
            rule: Some(Rule::All(vec![])),
            mode: SelectMode::Select,
            modify: None,
            to_copy: false,
        },
        &f(),
    )
    .unwrap();
    assert_eq!(h.undo_depth(), depth);
    // The note, not the MIDI region it was drawn into: a rule never
    // chooses a region.
    assert_eq!(h.selection().events.len(), 1);
    let up = Modify::Transpose(Transpose::Interval { semitones: 1 });
    h.execute(
        &Command::SelectAndModify {
            rule: None,
            mode: SelectMode::Select,
            modify: Some(up.clone()),
            to_copy: false,
        },
        &f(),
    )
    .unwrap();
    assert_eq!(h.last_modify(), Some(&up));
    h.modify_again(&f()).unwrap();
    assert_eq!(
        h.doc().event(EventId(0)).unwrap().0.body,
        EventBody::note(62, 100, Tick(PPQ))
    );
    assert_eq!(h.undo_label(), Some("Transpose"));
    // Undoing past the insert drops the vanished event from the selection.
    h.undo().unwrap();
    h.undo().unwrap();
    h.undo().unwrap();
    assert!(h.selection().events.is_empty());
}

#[test]
fn modify_again_without_history_is_invalid() {
    let mut h = hist();
    assert!(h.modify_again(&f()).is_err());
}

#[test]
fn undo_inside_a_transaction_then_commit_leaves_nothing_to_redo() {
    let mut h = hist();
    h.begin("Gesture").unwrap();
    h.execute(&rename("A"), &f()).unwrap();
    h.execute(&rename("B"), &f()).unwrap();
    h.undo().unwrap();
    h.commit().unwrap();
    assert_eq!(name(&h), "A");
    // B was an intra-transaction state; it must not be reachable by redo.
    assert!(h.redo().is_err());
    h.undo().unwrap();
    assert_eq!(name(&h), "S");
    h.redo().unwrap();
    assert_eq!(name(&h), "A");
}

#[test]
fn empty_transaction_keeps_the_redo_stack() {
    let mut h = hist();
    h.execute(&rename("A"), &f()).unwrap();
    h.undo().unwrap();
    h.begin("Nothing").unwrap();
    h.commit().unwrap();
    h.redo().unwrap();
    assert_eq!(name(&h), "A");
}

#[test]
fn no_op_command_adds_no_undo_step() {
    let mut h = hist();
    h.execute(&insert_note(60), &f()).unwrap();
    h.execute(&rename("A"), &f()).unwrap();
    h.undo().unwrap();
    let depth = h.undo_depth();
    // Nothing is selected, so the transpose changes nothing.
    let up = Modify::Transpose(Transpose::Interval { semitones: 1 });
    h.execute(
        &Command::SelectAndModify {
            rule: None,
            mode: SelectMode::Select,
            modify: Some(up.clone()),
            to_copy: false,
        },
        &f(),
    )
    .unwrap();
    assert_eq!(h.undo_depth(), depth);
    assert_eq!(h.last_modify(), Some(&up));
    // A no-op does not discard the redo stack either.
    h.redo().unwrap();
    assert_eq!(name(&h), "A");
}

#[test]
fn redo_is_refused_inside_an_open_transaction() {
    let mut h = hist();
    h.execute(&rename("A"), &f()).unwrap();
    h.undo().unwrap();
    h.begin("T").unwrap();
    assert!(h.redo().is_err());
    assert_eq!(name(&h), "S");
    h.commit().unwrap();
    assert_eq!(h.undo_depth(), 0);
    // The redo stack of an empty transaction is intact.
    h.redo().unwrap();
    assert_eq!(name(&h), "A");
    assert_eq!(h.undo_depth(), 1);
}

#[test]
fn peeking_shows_what_undo_and_redo_would_bring_back() {
    let mut h = hist();
    assert!(h.peek_undo().is_none() && h.peek_redo().is_none());
    h.execute(&rename("A"), &f()).unwrap();
    let before = h.peek_undo().unwrap().clone();
    assert_eq!(before.sequence(SeqId(0)).unwrap().name, "S");
    h.undo().unwrap();
    assert_eq!(h.doc(), &before);
    assert_eq!(h.peek_redo().unwrap().sequence(SeqId(0)).unwrap().name, "A");
    // Inside a transaction: nothing to redo, and only its own steps undo.
    h.begin("T").unwrap();
    assert!(h.peek_redo().is_none());
    assert!(h.peek_undo().is_none());
    h.execute(&rename("B"), &f()).unwrap();
    assert_eq!(h.peek_undo().unwrap().sequence(SeqId(0)).unwrap().name, "S");
    h.commit().unwrap();
}

/// Plan 5e-1 Task 12: a looped pass lands at each wrap into its one undo
/// step. `amend` applies a command into the present step while that step
/// is still the present (by its serial): one Undo then reverts both, Redo
/// brings both back. Refused (nothing changes) once another step was made
/// or the step was undone, and while a transaction or group is open.
#[test]
fn amend_merges_into_the_present_step_only() {
    let mut h = hist();
    let original = h.doc().clone();
    h.execute(&rename("A"), &f()).unwrap();
    let step = h.present_serial();
    assert!(h.amend(&insert_note(60), &f(), step).unwrap().is_some());
    assert!(h.amend(&insert_note(62), &f(), step).unwrap().is_some());
    assert_eq!(h.present_serial(), step, "still the same step");
    assert_eq!(h.undo_label(), Some("Rename Sequence"));
    assert_eq!(h.undo_depth(), 1, "one step");
    let merged = h.doc().clone();
    assert_eq!(
        merged.sequence(SeqId(0)).unwrap().lanes[0]
            .active()
            .unwrap()
            .events
            .len(),
        3,
        "two notes and the MIDI region they were drawn into"
    );
    h.undo().unwrap();
    assert_eq!(
        h.doc(),
        &original,
        "one Undo reverts the step and both amends"
    );
    h.redo().unwrap();
    assert_eq!(h.doc(), &merged, "Redo brings them all back");
    assert_eq!(h.present_serial(), step, "redo keeps the serial");
    // Another step on top: the old step is no longer the present.
    h.execute(&rename("B"), &f()).unwrap();
    assert_ne!(h.present_serial(), step);
    let before = h.doc().clone();
    assert!(!h.amend(&insert_note(64), &f(), step).unwrap().is_some());
    assert_eq!(h.doc(), &before, "refused: nothing changes");
    // Undone back to it: the present is the step again.
    h.undo().unwrap();
    assert_eq!(h.present_serial(), step);
    assert!(h.amend(&insert_note(64), &f(), step).unwrap().is_some());
    assert!(h.redo().is_err(), "an amend clears the redo stack");
    // Undone past it: refused.
    h.undo().unwrap();
    assert!(!h.amend(&insert_note(65), &f(), step).unwrap().is_some());
    // Inside a transaction or a group: refused.
    h.redo().unwrap();
    h.begin("Drag").unwrap();
    assert!(!h.amend(&insert_note(66), &f(), step).unwrap().is_some());
    h.abort().unwrap();
    h.begin_group().unwrap();
    assert!(!h.amend(&insert_note(66), &f(), step).unwrap().is_some());
    h.end_group("Record").unwrap();
    // A command that fails: the error, nothing changes.
    let at = h.doc().clone();
    let bad = Command::Sequence(SequenceCmd::Rename {
        seq: SeqId(99),
        name: "Z".into(),
    });
    assert!(h.amend(&bad, &f(), step).is_err());
    assert_eq!(h.doc(), &at);
    // The first state (nothing to undo) is no step.
    let mut fresh = hist();
    let s0 = fresh.present_serial();
    assert!(!fresh.amend(&rename("X"), &f(), s0).unwrap().is_some());
}
