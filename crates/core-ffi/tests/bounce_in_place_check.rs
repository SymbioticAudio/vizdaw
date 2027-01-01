//! Bounce in Place through a session: what the check says. The renders that are
//! planned are tested in `src/bounce_in_place/tests.rs`, and the files that the
//! job makes in `bounce_in_place.rs`.
//!
//! One test at a time: the engine host is process-wide.

mod common;
#[path = "common/in_place.rs"]
mod in_place;

use core_engine::offline::FakeInput;
use core_model::command::{Command, LaneCmd, MixerCmd};
use core_model::ids::{EventId, LaneId};
use core_model::lane::{InputChannels, LaneInput};
use core_model::mixer::{Output, StripKind};
use in_place::*;
use vizdaw_ffi::co_producer::ChangeItemRow;
use vizdaw_ffi::host::set_fake_input;
use vizdaw_ffi::{
    BitDepthRow, BounceRangeRow, BounceRequestRow, BounceSourceRow, ContainerRow, EditCommand,
    JobStateRow, LaneEdit, RecordSpecRow, Session,
};

/// What it will do, as a preview shows it.
fn said(will: &[ChangeItemRow]) -> Vec<String> {
    assert!(will.iter().all(|i| i.composers_work));
    let line = |i: &ChangeItemRow| format!("{}: {}", i.thing, i.change);
    will.iter().map(line).collect()
}

#[test]
fn what_it_will_do() {
    let _g = serial();
    let mut s = Song::played();
    let (seq, pad) = (s.seq, s.pad);
    let vox = s.b.lane(seq, "Vox", None).unwrap();
    s.audio(vox, "vox", 0);
    let (a, b) = (s.region(pad, 4, 2), s.region(pad, 8, 2));
    let x = s.open();
    let row = x.tracks(&[vox, pad]);
    assert_eq!(row.refusal, None);
    assert_eq!(
        said(&row.will),
        [
            r#"Track Pad: bounced to a new track "Pad (bounced)", then muted"#,
            r#"Track Vox: bounced to a new track "Vox (bounced)", then muted"#,
        ]
    );
    assert_eq!(row.notes, Vec::<String>::new());
    let will = |regions: &[EventId]| said(&x.regions(regions).will);
    assert_eq!(
        will(&[a]),
        [r#"Track Pad: 1 region bounced to a new track "Pad (bounced)", then muted"#]
    );
    assert_eq!(
        will(&[a, b]),
        [r#"Track Pad: 2 regions bounced to a new track "Pad (bounced)", then muted"#]
    );
    // One who is asked about it may not see it.
    let (seq, lanes, hidden) = (seq.0, vec![pad.0], true);
    let edit = LaneEdit::SetHidden { seq, lanes, hidden };
    x.s.edit(EditCommand::Lane { edit }, None).unwrap();
    assert_eq!(
        said(&x.tracks(&[pad, vox]).will),
        [
            r#"Track Pad, hidden: bounced to a new track "Pad (bounced)", then muted"#,
            r#"Track Vox: bounced to a new track "Vox (bounced)", then muted"#,
        ]
    );
    done(x);
}

#[test]
fn several_outputs_become_several_tracks() {
    let _g = serial();
    let mut s = Song::played();
    let dest = s.synth;
    s.run(Command::Mixer(MixerCmd::AddInstrumentOutput {
        dest,
        index: 1,
        name: "Synth 2".into(),
    }));
    let pad = s.pad;
    let x = s.open();
    assert_eq!(
        said(&x.tracks(&[pad]).will),
        ["Track Pad: bounced to a new track for each of its 2 channels that sounds, then muted"]
    );
    done(x);
}

#[test]
fn an_external_instrument_is_refused() {
    let _g = serial();
    let mut s = Song::played();
    let hardware = s.b.dest("Hardware", "port:1", 0).unwrap();
    let ext = s.b.lane(s.seq, "Strings", Some(hardware)).unwrap();
    s.notes(ext, vec![note(0, 1)]);
    let pad = s.pad;
    let x = s.open();
    refusal(
        x.tracks(&[pad, ext]),
        "Strings plays an external instrument. Use Track Synth… to record it.",
    );
    done(x);
}

#[test]
fn nothing_chosen_and_nothing_to_play_are_refused() {
    let _g = serial();
    let mut s = Song::played();
    let empty = s.b.lane(s.seq, "Empty", None).unwrap();
    let bare = s.b.lane(s.seq, "Bare", Some(s.synth)).unwrap();
    let pad = s.pad;
    let x = s.open();
    refusal(x.tracks(&[]), "Choose a track or some regions to bounce.");
    refusal(x.tracks(&[empty]), "Empty has nothing to play.");
    refusal(
        x.tracks(&[bare, empty]),
        "Empty and Bare have nothing to play.",
    );
    // Beside one that plays it is only left out.
    let row = x.tracks(&[pad, empty]);
    assert_eq!(
        said(&row.will),
        [r#"Track Pad: bounced to a new track "Pad (bounced)", then muted"#]
    );
    assert_eq!(row.notes, ["Empty has nothing to play and is left out."]);
    done(x);
}

#[test]
fn what_is_not_there_is_an_error() {
    let _g = serial();
    let mut s = Song::new();
    let (seq, pad) = (s.seq, s.pad);
    s.region(pad, 0, 4);
    let take = s.b.doc().lane(seq, pad).unwrap().active().unwrap();
    let inside = take.events.values().find(|e| e.region.is_some());
    let inside = inside.unwrap().id;
    let x = s.open();
    assert!(x.ask(&[LaneId(99)], &[]).is_err());
    assert!(x.ask(&[], &[EventId(9_999)]).is_err());
    let e = x.ask(&[], &[inside]).unwrap_err();
    assert!(e.to_string().contains("is no region"), "{e}");
    done(x);
}

#[test]
fn an_open_edit_is_refused() {
    let _g = serial();
    let s = Song::played();
    let pad = s.pad;
    let x = s.open();
    x.s.begin_edit("Drag".into()).unwrap();
    refusal(x.tracks(&[pad]), "Finish the open edit first.");
    x.s.end_edit().unwrap();
    assert_eq!(x.tracks(&[pad]).refusal, None);
    done(x);
}

#[test]
fn a_running_bounce_is_refused() {
    let _g = serial();
    let s = Song::played();
    let pad = s.pad;
    let dir = tempfile::tempdir().unwrap();
    let x = s.open();
    x.s.debug_hold_jobs(true).unwrap();
    let job =
        x.s.bounce(BounceRequestRow {
            seq: x.seq.0,
            source: BounceSourceRow::Mix,
            range: BounceRangeRow::Song,
            container: ContainerRow::Wav,
            depth: BitDepthRow::Int24,
            rate: 48_000,
            dither: false,
            path: Some(dir.path().join("mix.wav").display().to_string()),
            add_to_project: false,
            replace: false,
            loudness: None,
        })
        .unwrap();
    refusal(x.tracks(&[pad]), "A bounce is running.");
    x.s.cancel_job(job).unwrap();
    x.s.debug_hold_jobs(false).unwrap();
    x.until("the bounce", || {
        x.s.job(job).unwrap().state != JobStateRow::Running
    });
    assert_eq!(x.tracks(&[pad]).refusal, None);
    done(x);
}

#[test]
fn a_recording_is_refused() {
    let _g = serial();
    set_fake_input(Some(FakeInput::Signals));
    let mut s = Song::played();
    let (seq, pad) = (s.seq, s.pad);
    let lane = s.b.lane(seq, "In", None).unwrap();
    let input = Some(LaneInput::Audio {
        channels: InputChannels::Mono(0),
        return_of: None,
    });
    s.run(Command::Lane(LaneCmd::SetInput { seq, lane, input }));
    s.run(Command::Lane(LaneCmd::SetFlags {
        seq,
        lane,
        mute: None,
        solo: None,
        arm: Some(true),
    }));
    let x = s.open();
    let spec = RecordSpecRow {
        replace: true,
        punch: None,
        looped: false,
        count_in_bars: 0,
        pre_roll_bars: 0,
        passes_as_takes: true,
    };
    x.s.record(seq.0, spec).unwrap();
    refusal(x.tracks(&[pad]), "Stop recording first.");
    x.s.stop().unwrap();
    x.until("the take", || x.tracks(&[pad]).refusal.is_none());
    done(x);
}

#[test]
fn regions_whose_effects_play_on_are_refused() {
    let _g = serial();
    let mut s = Song::new();
    let pad = s.pad;
    let a = s.region(pad, 0, 2);
    s.effect(pad, true);
    let x = s.open();
    refusal(
        x.regions(&[a]),
        "Pad's MIDI effects play on between regions. Bounce the whole track.",
    );
    assert_eq!(x.tracks(&[pad]).refusal, None);
    done(x);
}

#[test]
fn regions_with_loose_notes_in_the_chord_are_refused() {
    let _g = serial();
    let mut s = Song::new();
    let pad = s.pad;
    let a = s.region(pad, 4, 2);
    let b = s.region(pad, 8, 2);
    s.loose(pad, note(3, 2));
    s.effect(pad, false);
    let x = s.open();
    refusal(
        x.regions(&[a]),
        "Pad's MIDI effects also hear notes outside the regions. Bounce the whole track.",
    );
    assert_eq!(x.regions(&[b]).refusal, None);
    assert_eq!(x.tracks(&[pad]).refusal, None);
    done(x);
}

#[test]
fn regions_that_overlap_go_along() {
    let _g = serial();
    let mut s = Song::played();
    let vox = s.b.lane(s.seq, "Vox", None).unwrap();
    let ids: Vec<EventId> = [0, 1, 2, 8]
        .iter()
        .map(|beat| s.audio(vox, &format!("vox {beat}"), *beat))
        .collect();
    let (x, _dir) = s.open_with(&["vox 0", "vox 1", "vox 2", "vox 8"]);
    let row = x.regions(&[ids[0]]);
    // The third only touches the first, and overlaps the second.
    let along = "2 regions that overlap the chosen ones are bounced with them.";
    assert_eq!(row.notes, [along]);
    assert_eq!(
        said(&row.will),
        [r#"Track Vox: 3 regions bounced to a new track "Vox (bounced)", then muted"#]
    );
    let along = "1 region that overlaps the chosen ones is bounced with them.";
    assert_eq!(x.regions(&[ids[0], ids[1]]).notes, [along]);
    assert_eq!(x.regions(&[ids[3]]).notes, Vec::<String>::new());
    done(x);
}

#[test]
fn loops_that_are_left_out_are_told() {
    let _g = serial();
    let mut s = Song::played();
    let (pad, strip) = (s.pad, s.strip);
    s.looper(strip);
    let x = s.open();
    assert_eq!(
        x.tracks(&[pad]).notes,
        ["The loops on Synth are left out. Use To Track in the looper."]
    );
    done(x);
}

#[test]
fn a_key_from_the_same_instrument_is_told() {
    let _g = serial();
    let mut s = Song::played();
    let (pad, dest, strip) = (s.pad, s.synth, s.strip);
    s.run(Command::Mixer(MixerCmd::AddInstrumentOutput {
        dest,
        index: 1,
        name: "Synth 2".into(),
    }));
    let two = s.b.strip_of(StripKind::InstrumentOutput(dest, 1)).unwrap();
    s.key(strip, two, plugin("vizdaw.test.ducker", "Test Ducker"));
    let alone = s.b.doc().clone();
    let lead = s.b.lane(s.seq, "Lead", Some(dest)).unwrap();
    s.notes(lead, vec![note(4, 1)]);
    let x = s.open();
    assert_eq!(
        x.tracks(&[pad]).notes,
        [
            "Synth: Test Ducker listens to Synth 2, which has the same instrument. \
             It hears only what is bounced."
        ]
    );
    let seq = x.seq;
    done(x);
    // Where nothing else plays there, it hears it all.
    let s = Session::from_document(alone).unwrap();
    let x = Open { s, seq };
    assert_eq!(x.tracks(&[pad]).notes, Vec::<String>::new());
    done(x);
}

#[test]
fn a_missing_plugin_or_file_is_asked_about() {
    let _g = serial();
    let mut s = Song::played();
    let (seq, pad, strip) = (s.seq, s.pad, s.strip);
    let vox = s.b.lane(seq, "Vox", None).unwrap();
    let first = s.audio(vox, "take 1", 0);
    s.audio(vox, "take 2", 8);
    let path = s.b.doc().lane(seq, vox).unwrap().audio_out.unwrap();
    let path = s.b.strip_of(StripKind::AudioPath(path)).unwrap();
    // Nothing it needs is missing.
    let gain = plugin("vizdaw.test.gain", "Test Gain");
    s.b.insert(strip, gain).unwrap();
    let whole = s.b.doc().clone();
    let reverb = s.b.insert(strip, plugin("no.such.reverb", "Reverb X"));
    let reverb = reverb.unwrap();
    let x = Open {
        s: Session::from_document(whole).unwrap(),
        seq,
    };
    x.loaded();
    assert_eq!(x.tracks(&[pad]).question, None);
    done(x);

    let ducker = plugin("vizdaw.test.ducker", "Test Ducker");
    let duck = s.key(strip, path, ducker);
    let (x, _dir) = s.open_with(&["take 2"]);
    x.loaded();
    let question = |lanes: &[LaneId]| x.tracks(lanes).question;
    // The file is on the key.
    assert_eq!(
        question(&[pad]).as_deref(),
        Some("Reverb X and take 1 are missing. Bounce Pad without them?")
    );
    assert_eq!(
        question(&[vox]).as_deref(),
        Some("take 1 is missing. Bounce Vox without it?")
    );
    assert_eq!(
        question(&[vox, pad]).as_deref(),
        Some("Reverb X and take 1 are missing. Bounce Pad and Vox without them?")
    );
    // Nothing else plays there.
    refusal(
        x.regions(&[first]),
        "Vox cannot be bounced: take 1 is missing.",
    );
    x.s.set_bypass(duck.0, true).unwrap();
    assert_eq!(
        question(&[pad]).as_deref(),
        Some("Reverb X is missing. Bounce Pad without it?")
    );
    // What is bypassed is not heard in the song either.
    x.s.set_bypass(reverb.0, true).unwrap();
    assert_eq!(question(&[pad]), None);
    done(x);
}

#[test]
fn a_check_changes_nothing() {
    let _g = serial();
    let mut s = Song::played();
    let (pad, strip) = (s.pad, s.strip);
    let a = s.region(pad, 4, 2);
    s.looper(strip);
    let x = s.open();
    x.loaded();
    x.s.set_gain(strip.0, -3.0).unwrap();
    x.s.set_gain(strip.0, -6.0).unwrap();
    x.s.undo().unwrap();
    let before = (x.s.debug_document_json(), x.s.snapshot().unwrap());
    assert!(before.1.undo_label.is_some() && before.1.redo_label.is_some());
    assert_eq!(x.tracks(&[pad]).refusal, None);
    assert_eq!(x.regions(&[a]).refusal, None);
    let after = (x.s.debug_document_json(), x.s.snapshot().unwrap());
    assert_eq!(after, before);
    done(x);
}

#[test]
fn what_would_be_silent_without_what_is_missing_is_refused() {
    let _g = serial();
    let mut s = Song::played();
    let (seq, pad) = (s.seq, s.pad);
    let gone = s.b.plugin_dest("Keys", plugin("no.such.synth", "Synth X"));
    let keys = s.b.lane(seq, "Keys", Some(gone.unwrap().0)).unwrap();
    s.notes(keys, vec![note(0, 1)]);
    let vox = s.b.lane(seq, "Vox", None).unwrap();
    s.audio(vox, "take 1", 0);
    // What only shapes the sound is not why.
    let path = s.b.doc().lane(seq, vox).unwrap().audio_out.unwrap();
    let path = s.b.strip_of(StripKind::AudioPath(path)).unwrap();
    s.b.insert(path, plugin("no.such.reverb", "Reverb X"))
        .unwrap();
    let x = s.open();
    x.loaded();
    refusal(
        x.tracks(&[keys]),
        "Keys cannot be bounced: Synth X is missing.",
    );
    refusal(
        x.tracks(&[keys, vox]),
        "Keys and Vox cannot be bounced: Synth X and take 1 are missing.",
    );
    // Another track plays.
    let row = x.tracks(&[pad, keys]);
    assert_eq!(row.refusal, None);
    assert_eq!(
        row.question.as_deref(),
        Some("Synth X is missing. Bounce Keys without it?")
    );
    done(x);
}

#[test]
fn regions_that_are_silent_are_told_apart_from_their_track() {
    let _g = serial();
    let mut s = Song::new();
    let pad = s.pad;
    let two = s.b.lane(s.seq, "Two", Some(s.synth)).unwrap();
    let ids = [0, 4, 8, 12].map(|beat| s.region(pad, beat, 2));
    let other = s.region(two, 0, 2);
    for id in [ids[1], ids[2], other] {
        s.mute(id);
    }
    let x = s.open();
    refusal(
        x.regions(&[ids[1]]),
        "The chosen region of Pad has nothing to play.",
    );
    refusal(
        x.regions(&[ids[1], ids[2]]),
        "The chosen regions of Pad have nothing to play.",
    );
    refusal(
        x.regions(&[ids[1], other]),
        "The chosen regions of Pad and Two have nothing to play.",
    );
    // Only what sounds is counted.
    let row = x.regions(&[ids[0], ids[1], other]);
    assert_eq!(
        said(&row.will),
        [r#"Track Pad: 1 region bounced to a new track "Pad (bounced)", then muted"#]
    );
    assert_eq!(
        row.notes,
        ["The chosen region of Two has nothing to play and is left out."]
    );
    assert_eq!(
        said(&x.regions(&ids).will),
        [r#"Track Pad: 2 regions bounced to a new track "Pad (bounced)", then muted"#]
    );
    done(x);
}

#[test]
fn a_bus_with_the_same_instrument_is_told() {
    let _g = serial();
    let mut s = Song::played();
    let (pad, dest, strip) = (s.pad, s.synth, s.strip);
    s.run(Command::Mixer(MixerCmd::AddInstrumentOutput {
        dest,
        index: 1,
        name: "Synth 2".into(),
    }));
    let two = s.b.strip_of(StripKind::InstrumentOutput(dest, 1)).unwrap();
    let room = s.b.bus("Room").unwrap();
    let output = Output::Bus(room);
    s.run(Command::Mixer(MixerCmd::SetOutput { strip: two, output }));
    s.key(strip, room, plugin("vizdaw.test.ducker", "Test Ducker"));
    let lead = s.b.lane(s.seq, "Lead", Some(dest)).unwrap();
    s.notes(lead, vec![note(4, 1)]);
    let x = s.open();
    assert_eq!(
        x.tracks(&[pad]).notes,
        [
            "Synth: Test Ducker listens to Room, which carries the same instrument. \
             It hears only what is bounced."
        ]
    );
    done(x);
}

/// Muting a region changes its track, which a lock stops; muting all of the
/// track is free.
#[test]
fn regions_of_a_locked_track_are_refused() {
    let _g = serial();
    let mut s = Song::new();
    let (seq, pad) = (s.seq, s.pad);
    let on_pad = s.region(pad, 0, 2);
    let two = s.b.lane(seq, "Two", Some(s.synth)).unwrap();
    let on_two = s.region(two, 0, 2);
    s.run(Command::Lane(LaneCmd::SetLocked {
        seq,
        lanes: vec![pad],
        locked: true,
    }));
    let x = s.open();
    for regions in [&[on_pad][..], &[on_two, on_pad]] {
        refusal(x.regions(regions), "Pad is locked. Nothing was changed.");
    }
    for row in [x.regions(&[on_two]), x.tracks(&[pad, two])] {
        assert_eq!(row.refusal, None);
    }
    done(x);
}

#[test]
fn automation_of_a_sequence_that_uses_the_song_is_told() {
    let _g = serial();
    let s = Song::played().used_with_a_fader();
    let pad = s.pad;
    let x = s.open();
    assert_eq!(x.tracks(&[pad]).notes, [OWN_FADER]);
    done(x);
}
