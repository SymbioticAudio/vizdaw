//! MPE in the track header (slice 10h Task 3; plan 5g-2 Task 8, Ruling
//! 11; Swift `M/MpeMenus.swift`): the input picker's "MPE Input" sections
//! and the destination picker's "MPE Output: <name>" sections, as data the
//! UI draws, and the choices' one undo step each. Also the channel's MPE
//! argument (`M/MpeCommands.swift:18-34`).
//!
//! A choice applies over the setting as it is when chosen, never as the
//! menu showed it ([`resolved`], `M/MpeMenus.swift:67-78`): a member count
//! chosen from a menu opened before an Undo keeps the zone and bend range
//! the track has now.

use core_control::registry::ArgValue;
use vizdaw_ffi::edit::{EditCommand, LaneEdit, LaneInputRow};
use vizdaw_ffi::mixer::DestRow;
use vizdaw_ffi::mpe::{MpeRow, MpeZoneRow};
use vizdaw_ffi::snapshot::LaneRow;

use crate::commands::track_target;
use crate::document::DocumentModel;

/// The member channels and bend range a zone is turned on with
/// (`M/MpeMenus.swift:26`).
const DEFAULT_MEMBERS: u8 = 15;
const DEFAULT_BEND_RANGE: u8 = 48;
/// The Pitch Bend Range choices (`M/MpeMenus.swift:27`).
const BEND_RANGES: [u8; 5] = [2, 12, 24, 48, 96];

/// The input picker's section title (`M/MpeMenus.swift:32`).
pub const MPE_INPUT: &str = "MPE Input";

/// What a choice changes; the rest of the setting stays as it is when the
/// choice is made (`M/MpeMenus.swift:8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MpePart {
    Zone,
    Members,
    BendRange,
}

/// One entry of an MPE section; `mpe` `None` is Off
/// (`M/MpeMenus.swift:5-13`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MpeChoice {
    pub title: String,
    pub mpe: Option<MpeRow>,
    pub checked: bool,
    pub part: MpePart,
}

/// A titled section of the MPE menus (`M/MpeMenus.swift:16-19`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MpeSection {
    pub title: String,
    pub choices: Vec<MpeChoice>,
}

/// "MPE Input": Off, Lower Zone, Upper Zone; with MPE on, "Member
/// Channels" 1–15 and "Pitch Bend Range" 2, 12, 24, 48, 96. Empty unless
/// the track's input is MIDI (`M/MpeMenus.swift:30-33`).
pub fn mpe_input_sections(lane: &LaneRow) -> Vec<MpeSection> {
    match lane.input {
        Some(LaneInputRow::Midi { .. }) => sections(MPE_INPUT.into(), lane.mpe),
        _ => vec![],
    }
}

/// The same for destination `d`, titled "MPE Output: <name>"
/// (`M/MpeMenus.swift:36-38`).
pub fn mpe_output_sections(d: &DestRow) -> Vec<MpeSection> {
    sections(format!("MPE Output: {}", d.name), d.mpe)
}

/// `M/MpeMenus.swift:40-63`.
fn sections(title: String, current: Option<MpeRow>) -> Vec<MpeSection> {
    let members = current.map_or(DEFAULT_MEMBERS, |c| c.members);
    let bend_range = current.map_or(DEFAULT_BEND_RANGE, |c| c.bend_range);
    let choice = |title: String, mpe: Option<MpeRow>, checked: bool, part: MpePart| MpeChoice {
        title,
        mpe,
        checked,
        part,
    };
    let zone = |zone: MpeZoneRow, name: &str| {
        choice(
            name.into(),
            Some(MpeRow {
                zone,
                members,
                bend_range,
            }),
            current.is_some_and(|c| c.zone == zone),
            MpePart::Zone,
        )
    };
    let mut out = vec![MpeSection {
        title,
        choices: vec![
            choice("Off".into(), None, current.is_none(), MpePart::Zone),
            zone(MpeZoneRow::Lower, "Lower Zone"),
            zone(MpeZoneRow::Upper, "Upper Zone"),
        ],
    }];
    if let Some(c) = current {
        out.push(MpeSection {
            title: "Member Channels".into(),
            choices: (1..=15u8)
                .map(|n| {
                    choice(
                        n.to_string(),
                        Some(MpeRow { members: n, ..c }),
                        c.members == n,
                        MpePart::Members,
                    )
                })
                .collect(),
        });
        out.push(MpeSection {
            title: "Pitch Bend Range".into(),
            choices: BEND_RANGES
                .iter()
                .map(|&r| {
                    choice(
                        r.to_string(),
                        Some(MpeRow { bend_range: r, ..c }),
                        c.bend_range == r,
                        MpePart::BendRange,
                    )
                })
                .collect(),
        });
    }
    out
}

/// The setting `c` asks for on top of `current` (as it is now, not as the
/// menu was built): `None` when there is nothing to change
/// (`M/MpeMenus.swift:67-78`).
fn resolved(c: &MpeChoice, current: Option<MpeRow>) -> Option<Option<MpeRow>> {
    let next = match (c.part, c.mpe, current) {
        (_, None, _) => None,
        (MpePart::Zone, Some(new), Some(cur)) => Some(MpeRow {
            zone: new.zone,
            ..cur
        }),
        (MpePart::Zone, Some(new), None) => Some(new),
        (MpePart::Members, Some(new), Some(cur)) => Some(MpeRow {
            members: new.members,
            ..cur
        }),
        (MpePart::BendRange, Some(new), Some(cur)) => Some(MpeRow {
            bend_range: new.bend_range,
            ..cur
        }),
        (MpePart::Members | MpePart::BendRange, Some(_), None) => return None,
    };
    (next != current).then_some(next)
}

/// Sets track `lane`'s MPE input from the input picker, as one undo step
/// "Set Track MPE", over the track's setting read now
/// (`M/MpeMenus.swift:82-85`). Whether an edit applied: a choice that
/// changes nothing sends nothing.
pub fn choose_mpe_input(doc: &mut DocumentModel, seq: u64, lane: u64, c: &MpeChoice) -> bool {
    let Ok((_, row)) = track_target(doc, Some(seq), Some(lane)) else {
        return false;
    };
    let Some(mpe) = resolved(c, row.mpe) else {
        return false;
    };
    doc.edit(EditCommand::Lane {
        edit: LaneEdit::SetMpe { seq, lane, mpe },
    })
}

/// Sets destination `dest`'s MPE output from the destination picker, as
/// one undo step "Set Destination MPE", over its setting read now
/// (`M/MpeMenus.swift:89-94`). Whether it applied.
pub fn choose_mpe_output(doc: &mut DocumentModel, dest: u64, c: &MpeChoice) -> bool {
    let read = doc.session().destinations();
    let row = match read {
        Ok(rows) => rows.into_iter().find(|d| d.id == dest),
        Err(e) => {
            doc.report(&e);
            return false;
        }
    };
    let Some(mpe) = row.and_then(|d| resolved(c, d.mpe)) else {
        return false;
    };
    doc.change(|s| s.set_destination_mpe(dest, mpe))
}

/// The setting the channel's `args` ask for: `Some(None)` for off, `None`
/// when refused (`zone` missing or unknown, `members` or `bend_range` out
/// of range, of the wrong type, or given with off)
/// (`M/MpeCommands.swift:18-34`).
pub(crate) fn mpe_from_args(args: &[(String, ArgValue)]) -> Option<Option<MpeRow>> {
    let arg = |name: &str| args.iter().find(|(n, _)| n == name).map(|(_, v)| v);
    let int = |name: &str| -> Option<Option<i64>> {
        match arg(name) {
            None => Some(None),
            Some(ArgValue::Int(v)) => Some(Some(*v)),
            Some(_) => None,
        }
    };
    let members = int("members")?;
    let bend_range = int("bend_range")?;
    let Some(ArgValue::Text(zone)) = arg("zone") else {
        return None;
    };
    let zone = match zone.as_str() {
        "off" => return (members.is_none() && bend_range.is_none()).then_some(None),
        "lower" => MpeZoneRow::Lower,
        "upper" => MpeZoneRow::Upper,
        _ => return None,
    };
    let in_range = |v: Option<i64>, max: i64, default: u8| match v {
        None => Some(default),
        Some(v) if (1..=max).contains(&v) => u8::try_from(v).ok(),
        Some(_) => None,
    };
    Some(Some(MpeRow {
        zone,
        members: in_range(members, 15, DEFAULT_MEMBERS)?,
        bend_range: in_range(bend_range, 96, DEFAULT_BEND_RANGE)?,
    }))
}
