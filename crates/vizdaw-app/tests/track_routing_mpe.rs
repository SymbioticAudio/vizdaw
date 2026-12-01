//! MPE in the track header (slice 10h Task 3; plan 5g-2 Task 8, Ruling
//! 11): Swift `MpeMenusTests` (`T/MpeMenusTests.swift`), ported with every
//! assertion. The input and destination menus' MPE sections, one undo
//! step per choice, a stale menu applied over the setting now, and the
//! input title. Plus the input picker's MPE half (`input_menu`).

use std::sync::Arc;

use vizdaw_app::DocumentModel;
use vizdaw_app::lane_inputs::LaneInputs;
use vizdaw_app::testing::{FakeSession, dest_row, editor_fake, lane_row, routing_fake};
use vizdaw_app::track_routing::mpe::{
    MpeChoice, MpePart, choose_mpe_input, choose_mpe_output, mpe_input_sections,
    mpe_output_sections,
};
use vizdaw_app::track_routing::{self, RoutingPick, RoutingRow, destination_menu};
use vizdaw_ffi::edit::{EditCommand, LaneEdit, LaneInputRow};
use vizdaw_ffi::mixer::DestRow;
use vizdaw_ffi::mpe::{MpeRow, MpeZoneRow};
use vizdaw_ffi::snapshot::LaneRow;

const FULL: MpeRow = mpe(MpeZoneRow::Lower, 15, 48);

const fn mpe(zone: MpeZoneRow, members: u8, bend_range: u8) -> MpeRow {
    MpeRow {
        zone,
        members,
        bend_range,
    }
}

fn model(f: FakeSession) -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(f);
    let mut m = DocumentModel::new(f.clone()).unwrap();
    m.select(Some(3));
    (f, m)
}

fn lane(m: &DocumentModel, id: u64) -> LaneRow {
    m.lanes().iter().find(|l| l.id == id).cloned().unwrap()
}

fn midi(port: &str, channel: Option<u8>) -> Option<LaneInputRow> {
    Some(LaneInputRow::Midi {
        port: Some(port.into()),
        channel,
    })
}

fn synth(mpe: Option<MpeRow>) -> DestRow {
    DestRow {
        external: true,
        mpe,
        ..dest_row(4, "Synth")
    }
}

fn set_mpe(seq: u64, lane: u64, mpe: Option<MpeRow>) -> EditCommand {
    EditCommand::Lane {
        edit: LaneEdit::SetMpe { seq, lane, mpe },
    }
}

fn mpe_calls(f: &FakeSession) -> Vec<String> {
    f.calls()
        .into_iter()
        .filter(|c| c.starts_with("set_destination_mpe"))
        .collect()
}

/// Chords (31) of Song (3) takes MIDI from "MPE Keys", with `mpe`.
fn mpe_keys(f: &FakeSession, mpe: Option<MpeRow>) {
    let mut lanes = f.lanes_of(3);
    lanes[1].input = midi("MPE Keys", None);
    lanes[1].mpe = mpe;
    f.set_lanes(3, lanes);
}

fn titles<T>(items: &[T], title: impl Fn(&T) -> &str) -> Vec<String> {
    items.iter().map(|i| title(i).to_owned()).collect()
}

/// `T/MpeMenusTests.swift:14-38`.
#[test]
fn the_input_sections_follow_the_lane() {
    let mut l = lane_row(31, "Chords", false);
    assert!(mpe_input_sections(&l).is_empty(), "no MIDI input: no MPE");
    l.input = midi("MPE Keys", None);
    let off = mpe_input_sections(&l);
    assert_eq!(titles(&off, |s| &s.title), ["MPE Input"]);
    assert_eq!(
        titles(&off[0].choices, |c| &c.title),
        ["Off", "Lower Zone", "Upper Zone"]
    );
    let checked: Vec<bool> = off[0].choices.iter().map(|c| c.checked).collect();
    assert_eq!(checked, [true, false, false]);
    assert_eq!(off[0].choices[1].mpe, Some(FULL));
    l.mpe = Some(mpe(MpeZoneRow::Upper, 7, 24));
    let on = mpe_input_sections(&l);
    assert_eq!(
        titles(&on, |s| &s.title),
        ["MPE Input", "Member Channels", "Pitch Bend Range"]
    );
    let checked: Vec<bool> = on[0].choices.iter().map(|c| c.checked).collect();
    assert_eq!(checked, [false, false, true]);
    assert_eq!(on[1].choices.len(), 15);
    assert!(on[1].choices[6].checked);
    assert_eq!(on[1].choices[6].mpe, Some(mpe(MpeZoneRow::Upper, 7, 24)));
    assert_eq!(on[1].choices[0].mpe, Some(mpe(MpeZoneRow::Upper, 1, 24)));
    assert_eq!(
        titles(&on[2].choices, |c| &c.title),
        ["2", "12", "24", "48", "96"]
    );
    assert!(on[2].choices[2].checked);
    assert_eq!(LaneInputs::title_of(&l), "MPE Keys \u{00B7} MPE");
    l.input = midi("MPE Keys", Some(2));
    assert_eq!(
        LaneInputs::title_of(&l),
        "MPE Keys \u{00B7} MPE",
        "the channel is ignored under MPE"
    );
    l.mpe = None;
    assert_eq!(LaneInputs::title_of(&l), "MPE Keys \u{00B7} Ch 3");
    assert_eq!(
        LaneInputs::title_of(&l),
        LaneInputs::title(l.input.as_ref())
    );
}

/// `T/MpeMenusTests.swift:40-45`.
#[test]
fn the_output_sections_name_the_destination() {
    let s = mpe_output_sections(&synth(None));
    assert_eq!(titles(&s, |s| &s.title), ["MPE Output: Synth"]);
    assert_eq!(
        titles(&s[0].choices, |c| &c.title),
        ["Off", "Lower Zone", "Upper Zone"]
    );
}

/// `T/MpeMenusTests.swift:47-71`.
#[test]
fn choices_are_one_edit_each() {
    let f = editor_fake();
    mpe_keys(&f, None);
    f.set_destinations(vec![synth(None)]);
    let (f, mut m) = model(f);
    let edits = f.edits().len();
    let c = mpe_input_sections(&m.lanes()[1])[0].choices[2].clone();
    assert!(choose_mpe_input(&mut m, 3, 31, &c));
    assert_eq!(f.edits().len(), edits + 1);
    assert_eq!(
        f.edits().last(),
        Some(&set_mpe(3, 31, Some(mpe(MpeZoneRow::Upper, 15, 48))))
    );
    let edits = f.edits().len();
    assert!(!choose_mpe_input(&mut m, 3, 31, &c));
    assert_eq!(f.edits().len(), edits, "the checked item again is no step");
    let lower = |checked: bool| MpeChoice {
        title: "Lower Zone".into(),
        mpe: Some(FULL),
        checked,
        part: MpePart::Zone,
    };
    assert!(choose_mpe_output(&mut m, 4, &lower(false)));
    assert_eq!(mpe_calls(&f), ["set_destination_mpe(4,Some(Lower,15,48))"]);
    assert!(!choose_mpe_output(&mut m, 4, &lower(true)));
    assert_eq!(
        mpe_calls(&f).len(),
        1,
        "re-choosing the checked output item is no step"
    );
    // The header's input menu shows the section; it reads no MIDI source
    // or device.
    let (_, sections) = m.inputs().input_menu(&m.lanes()[1]);
    assert_eq!(sections[0].title, "MPE Input");
    assert!(sections[0].choices.iter().any(|c| c.title == "Upper Zone"));
}

/// `T/MpeMenusTests.swift:73-96`.
#[test]
fn a_stale_menu_applies_to_the_current_setting() {
    let f = editor_fake();
    mpe_keys(&f, Some(FULL));
    f.set_destinations(vec![synth(Some(FULL))]);
    let (f, mut m) = model(f);
    let in_sections = mpe_input_sections(&lane(&m, 31));
    let out_sections = mpe_output_sections(&synth(Some(FULL)));
    // The settings change after the menus were built.
    let moved = mpe(MpeZoneRow::Upper, 4, 12);
    mpe_keys(&f, Some(moved));
    f.edit_destinations(|d| d[0].mpe = Some(moved));
    let mut s = f.snap();
    s.version += 1;
    m.apply(s);
    let members7 = &in_sections[1].choices[6];
    assert!(choose_mpe_input(&mut m, 3, 31, members7));
    assert_eq!(
        f.edits().last(),
        Some(&set_mpe(3, 31, Some(mpe(MpeZoneRow::Upper, 7, 12))))
    );
    assert!(choose_mpe_output(&mut m, 4, &out_sections[2].choices[4]));
    assert_eq!(
        mpe_calls(&f).last().map(String::as_str),
        Some("set_destination_mpe(4,Some(Upper,4,96))")
    );
    // A zone choice keeps the current members and bend range.
    assert!(choose_mpe_output(&mut m, 4, &out_sections[0].choices[1]));
    assert_eq!(
        mpe_calls(&f).last().map(String::as_str),
        Some("set_destination_mpe(4,Some(Lower,4,96))")
    );
}

/// `T/MpeMenusTests.swift:98-115`, against Task 2's destination menu.
#[test]
fn the_destination_menu_offers_mpe_for_any_destination_the_track_plays() {
    let f = editor_fake();
    f.set_destinations(vec![dest_row(5, "Pad")]);
    let mut lanes = f.lanes_of(3);
    lanes[1].midi_dest = Some(5);
    f.set_lanes(3, lanes);
    let (f, mut m) = model(f);
    let chords = lane(&m, 31);
    let rows = destination_menu(&mut m, &chords);
    let has_title = |rows: &[RoutingRow]| {
        rows.iter()
            .any(|r| matches!(r, RoutingRow::Title(t) if t.starts_with("MPE Output")))
    };
    assert!(rows.contains(&RoutingRow::Title("MPE Output: Pad".into())));
    let lower = rows.iter().find_map(|r| match r {
        RoutingRow::Choice {
            title,
            pick: pick @ RoutingPick::DestMpe { dest: 5, .. },
            checked,
        } if title == "Lower Zone" => Some((pick.clone(), *checked)),
        _ => None,
    });
    let (lower, checked) = lower.expect("a Lower Zone row");
    assert!(!checked);
    // The section follows the destinations, after a separator.
    let at = rows
        .iter()
        .position(|r| *r == RoutingRow::Title("MPE Output: Pad".into()))
        .unwrap();
    assert_eq!(rows[at - 1], RoutingRow::Separator);
    assert_eq!(rows.len(), at + 4, "Off, Lower Zone, Upper Zone");
    // Choosing it sets the destination's MPE output.
    assert!(track_routing::pick(&mut m, 3, 31, &lower));
    assert_eq!(mpe_calls(&f), ["set_destination_mpe(5,Some(Lower,15,48))"]);

    let mut none = chords.clone();
    none.midi_dest = Some(99);
    assert!(
        !has_title(&destination_menu(&mut m, &none)),
        "no row for the track's destination: no section"
    );
    none.midi_dest = None;
    assert!(!has_title(&destination_menu(&mut m, &none)));
}

/// The input picker's MPE half (`E/LaneHeaderView.swift:566-568`): the
/// input groups, then the "MPE Input" section, on a MIDI-input track only.
#[test]
fn the_input_menu_has_the_mpe_sections() {
    let f = editor_fake();
    mpe_keys(&f, None);
    let (_f, m) = model(f);
    let chords = lane(&m, 31);
    let (groups, sections) = m.inputs().input_menu(&chords);
    assert_eq!(groups, m.inputs().groups(&chords));
    assert_eq!(sections, mpe_input_sections(&chords));
    assert_eq!(titles(&sections, |s| &s.title), ["MPE Input"]);

    let (_f, m) = model(routing_fake());
    let mut audio = lane(&m, 31);
    audio.input = Some(LaneInputRow::Audio {
        first: 0,
        stereo: false,
        return_of: None,
    });
    let (groups, sections) = m.inputs().input_menu(&audio);
    assert_eq!(groups, m.inputs().groups(&audio));
    assert!(sections.is_empty(), "an audio track has no MPE section");
}
