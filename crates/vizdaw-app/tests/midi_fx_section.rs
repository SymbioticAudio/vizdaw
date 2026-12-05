//! The strip's MIDI FX section (Swift `MidiFxSectionTests`): which strips
//! have it, which track it edits when one strip serves several, that a
//! control-channel click opens nothing, that a slot moves within its own
//! track's chain, and that a slider's draft shows in the slot and is
//! committed once when the popover closes.

mod support;

use std::sync::Arc;

use support::{FakeSession, dest_row, editor_fake, lane_row, mixer_fake, strip_row};
use vizdaw_app::DocumentModel;
use vizdaw_app::input_fx::{self, SECTION_ON_CHANNEL, SettingsSlot};
use vizdaw_app::mixer::{MixerModel, MixerPlacement as P, midi_fx_key};
use vizdaw_ffi::edit::{EditCommand, LaneEdit};
use vizdaw_ffi::input_fx::{InputFxKindRow, InputFxRow};
use vizdaw_ffi::mixer::{StripKindRow, StripRow};
use vizdaw_ffi::snapshot::PluginRefRow;
use vizdaw_ffi::tracks::TrackKindRow;

fn transpose(semitones: i8) -> InputFxRow {
    InputFxRow {
        kind: InputFxKindRow::Transpose { semitones },
        bypass: false,
    }
}

/// Song (3): Keys A (30) and Keys B (31) play the built-in synth
/// (destination 4, strip 1); Piano (32) plays a plug-in instrument
/// (destination 7, strip 5); Vocal (33) plays audio path 8 (strip 6).
fn fixture(arm_b: bool) -> (Arc<FakeSession>, DocumentModel) {
    let f = mixer_fake();
    let mut piano_dest = dest_row(7, "Piano");
    piano_dest.plugin = Some(PluginRefRow {
        format: vizdaw_ffi::snapshot::PluginFormatTag::Clap,
        id: "x.piano".into(),
        name: "Piano".into(),
        vendor: "V".into(),
        version: "1".into(),
    });
    f.set_destinations(vec![dest_row(4, "Built-in Synth"), piano_dest]);
    f.edit_mixer(|m| {
        m.strips.insert(
            1,
            strip_row(5, "Piano", StripKindRow::Instrument { dest: 7 }),
        );
        m.strips.insert(
            2,
            strip_row(6, "Vocal", StripKindRow::AudioPath { path: 8 }),
        );
    });
    let mut a = lane_row(30, "Keys A", false);
    a.midi_dest = Some(4);
    let mut b = lane_row(31, "Keys B", false);
    b.kind = TrackKindRow::Instrument;
    b.midi_dest = Some(4);
    b.arm = arm_b;
    let mut p = lane_row(32, "Piano", false);
    p.midi_dest = Some(7);
    let mut v = lane_row(33, "Vocal", false);
    v.kind = TrackKindRow::Audio;
    v.audio_out = Some(8);
    f.set_lanes(3, vec![a, b, p, v]);
    let f = Arc::new(f);
    let mut d = DocumentModel::new(f.clone()).unwrap();
    d.select(Some(3));
    assert!(d.ensure_mixer());
    (f, d)
}

fn strip(d: &DocumentModel, id: u64) -> StripRow {
    d.mixer()
        .unwrap()
        .snapshot()
        .strips
        .iter()
        .find(|s| s.id == id)
        .cloned()
        .unwrap()
}

fn lane_id(m: &MixerModel, d: &DocumentModel, s: &StripRow, p: P) -> Option<u64> {
    m.midi_fx_lane(d, s, p).map(|l| l.id)
}

#[test]
fn a_strip_two_tracks_share_edits_the_armed_one_in_the_mix_view() {
    let (_, d0) = fixture(false);
    let m0 = d0.mixer().unwrap();
    assert_eq!(
        lane_id(m0, &d0, &strip(&d0, 1), P::View),
        Some(30),
        "none armed: the first"
    );
    let (f, mut d) = fixture(true);
    let synth = strip(&d, 1);
    for p in [P::View, P::Pane, P::Window] {
        let m = d.mixer().unwrap();
        assert_eq!(lane_id(m, &d, &synth, p), Some(31), "{p:?}: the armed one");
    }
    let m = d.mixer().unwrap();
    assert_eq!(
        lane_id(m, &d, &strip(&d, 5), P::View),
        Some(32),
        "a plug-in instrument's own track"
    );
    let mut lanes = f.lanes_of(3);
    lanes[1].input_fx = vec![transpose(12)];
    f.set_lanes(3, lanes);
    let mut s = f.snap();
    s.version += 1;
    d.apply(s);
    let m = d.mixer().unwrap();
    let edited = m.midi_fx_lane(&d, &synth, P::View).unwrap();
    assert!(input_fx::is_lit(edited), "the section lights for its track");
}

#[test]
fn the_left_pane_edits_the_focused_track() {
    let (_, mut d) = fixture(true);
    let synth = strip(&d, 1);
    let m = d.mixer().unwrap();
    assert_eq!(
        lane_id(m, &d, &synth, P::Strip),
        Some(31),
        "nothing selected: the armed track is followed"
    );
    d.select_track(30, false);
    let m = d.mixer().unwrap();
    assert_eq!(
        lane_id(m, &d, &synth, P::Strip),
        Some(30),
        "the selected track, though another is armed"
    );
    assert_eq!(
        lane_id(m, &d, &synth, P::View),
        Some(31),
        "the Mix view still edits the armed one"
    );
    d.select_track(32, false);
    let m = d.mixer().unwrap();
    assert_eq!(
        lane_id(m, &d, &synth, P::Strip),
        None,
        "the focused track plays another strip"
    );
    assert_eq!(lane_id(m, &d, &strip(&d, 5), P::Strip), Some(32));
}

#[test]
fn audio_strips_and_buses_have_no_section() {
    let (_, mut d) = fixture(false);
    for id in [6, 2, 0] {
        let s = strip(&d, id);
        let m = d.mixer().unwrap();
        assert!(!m.shows_midi_fx(&s), "{}", s.name);
        assert!(m.midi_fx_lane(&d, &s, P::View).is_none(), "{}", s.name);
        assert!(m.midi_fx_lane(&d, &s, P::Strip).is_none(), "{}", s.name);
    }
    let extra = strip_row(
        9,
        "Piano 2",
        StripKindRow::InstrumentOutput { dest: 7, index: 1 },
    );
    assert!(!d.mixer().unwrap().shows_midi_fx(&extra), "an extra output");
    // An instrument strip no track of the shown sequence plays: the
    // section is there, with nothing to edit.
    d.select(Some(2));
    let synth = strip(&d, 1);
    let m = d.mixer().unwrap();
    assert!(m.shows_midi_fx(&synth));
    assert!(m.midi_fx_lane(&d, &synth, P::View).is_none());
}

#[test]
fn a_click_from_the_channel_opens_nothing() {
    let f = editor_fake();
    let mut lanes = f.lanes_of(3);
    lanes[1].input_fx = vec![transpose(12)];
    f.set_lanes(3, lanes);
    let f = Arc::new(f);
    let mut d = DocumentModel::new(f.clone()).unwrap();
    d.select(Some(3));
    let before = f.edits().len();
    assert!(!d.midi_fx_click_empty(31, true), "no effect menu");
    assert_eq!(d.status(), Some(SECTION_ON_CHANNEL));
    assert_eq!(d.input_fx().lane(), Some(31));
    d.midi_fx_click_slot(0, 31, 1, P::View, true);
    assert_eq!(d.input_fx().settings(), None, "no settings popover");
    assert_eq!(d.input_fx().selected(), Some(0));
    assert_eq!(f.edits().len(), before, "a click edits nothing");
    // The bypass dot is a plain toggle: the channel may press it.
    d.midi_fx_toggle_bypass(0, 31);
    assert_eq!(f.edits().len(), before + 1);
    let Some(EditCommand::Lane {
        edit:
            LaneEdit::SetInputFx {
                seq: 3,
                lane: 31,
                chain,
            },
    }) = f.edits().last().cloned()
    else {
        panic!("no chain edit: {:?}", f.edits());
    };
    assert_eq!(
        chain,
        vec![InputFxRow {
            kind: transpose(12).kind,
            bypass: true
        }]
    );
}

#[test]
fn a_users_click_shows_the_slots_settings_where_it_was_clicked() {
    let f = editor_fake();
    let mut lanes = f.lanes_of(3);
    lanes[1].input_fx = vec![transpose(12), transpose(-5)];
    f.set_lanes(3, lanes);
    let mut d = DocumentModel::new(Arc::new(f)).unwrap();
    d.select(Some(3));
    assert!(d.midi_fx_click_empty(31, false), "the effect menu may open");
    // A click on a filled slot shows its settings in that placement only.
    d.midi_fx_click_slot(0, 31, 1, P::View, false);
    assert_eq!(
        d.input_fx().settings(),
        Some(SettingsSlot {
            placement: P::View,
            strip: 1,
            index: 0
        })
    );
    assert!(d.midi_fx_shows_settings(1, 0, P::View));
    assert!(
        !d.midi_fx_shows_settings(1, 0, P::Strip),
        "one popover, where it was clicked"
    );
    d.midi_fx_close_settings();
    assert_eq!(d.input_fx().settings(), None);
    // Another sequence closes the popover with the editor.
    d.midi_fx_click_slot(0, 31, 1, P::View, false);
    d.select(Some(2));
    assert_eq!(d.input_fx().settings(), None);
}

/// Song's Keys B (31) with `[+12, −5]`, slot 0's settings open in the
/// Mix view, and a slider's draft of `−3` on it.
fn drafted() -> (Arc<FakeSession>, DocumentModel) {
    let f = editor_fake();
    let mut lanes = f.lanes_of(3);
    lanes[1].input_fx = vec![transpose(12), transpose(-5)];
    f.set_lanes(3, lanes);
    let f = Arc::new(f);
    let mut d = DocumentModel::new(f.clone()).unwrap();
    d.select(Some(3));
    d.midi_fx_click_slot(0, 31, 1, P::View, false);
    d.midi_fx_begin_draft();
    d.midi_fx_set_draft(InputFxKindRow::Transpose { semitones: -3 });
    (f, d)
}

#[test]
fn a_slot_moves_within_its_own_tracks_chain() {
    let f = editor_fake();
    let mut lanes = f.lanes_of(3);
    lanes[1].input_fx = vec![transpose(12), transpose(-5)];
    f.set_lanes(3, lanes);
    let f = Arc::new(f);
    let mut d = DocumentModel::new(f.clone()).unwrap();
    d.select(Some(3));
    assert!(d.midi_fx_click_empty(31, false));
    let before = f.edits().len();
    assert!(!d.midi_fx_reorder(77, 1, 0), "a track not shown");
    assert_eq!(f.edits().len(), before);
    assert!(d.midi_fx_reorder(31, 1, 0));
    let Some(EditCommand::Lane {
        edit:
            LaneEdit::SetInputFx {
                seq: 3,
                lane: 31,
                chain,
            },
    }) = f.edits().last().cloned()
    else {
        panic!("no chain edit: {:?}", f.edits());
    };
    assert_eq!(chain, vec![transpose(-5), transpose(12)]);
}

#[test]
fn the_slot_shows_the_draft() {
    let (f, d) = drafted();
    let before = f.edits().len();
    assert_eq!(
        d.midi_fx_chain(&d.lanes()[1])
            .first()
            .map(|r| r.kind.clone()),
        Some(InputFxKindRow::Transpose { semitones: -3 }),
        "the slot shows the draft"
    );
    assert!(
        d.midi_fx_chain(&d.lanes()[0]).is_empty(),
        "another track shows its own chain"
    );
    assert_eq!(f.edits().len(), before, "a draft edits nothing");
}

#[test]
fn closing_the_settings_commits_the_draft() {
    let (f, mut d) = drafted();
    let before = f.edits().len();
    d.midi_fx_close_settings();
    assert_eq!(d.input_fx().settings(), None);
    assert!(d.input_fx().draft().is_none());
    assert_eq!(f.edits().len(), before + 1);
    let Some(EditCommand::Lane {
        edit: LaneEdit::SetInputFx { chain, .. },
    }) = f.edits().last().cloned()
    else {
        panic!("no chain edit: {:?}", f.edits());
    };
    assert_eq!(chain, vec![transpose(-3), transpose(-5)]);
    d.midi_fx_close_settings();
    assert_eq!(f.edits().len(), before + 1, "once");
    // Another sequence closes the popover with the editor, and drops the
    // draft unsent.
    let (f, mut d) = drafted();
    let before = f.edits().len();
    d.select(Some(2));
    assert_eq!(d.input_fx().settings(), None);
    assert!(d.input_fx().draft().is_none());
    assert_eq!(f.edits().len(), before);
}

#[test]
fn the_popover_key_of_a_midi_strip_never_meets_an_audio_strip() {
    assert_eq!(midi_fx_key(Some(7), 31), 7 | (1 << 63));
    assert_eq!(midi_fx_key(None, 31), 31 | (3 << 62));
}
