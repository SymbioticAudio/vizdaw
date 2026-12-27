//! The channel strip's measurements and the strips' shared rows (Swift
//! `StripLayout`, `StripRowKind`, `StripGrid`). SwiftUI measures the rows
//! above the fader; here each row has an explicit height (Decision M8),
//! and the strips share their rows: each row is as tall as the tallest
//! strip's, and a strip without it keeps the space empty, so every fader,
//! level box and button row lines up.

use std::collections::BTreeMap;

use vizdaw_ffi::mixer::{StripKindRow, StripRow};

/// How the strip's height divides: the fader's throw, and whether the
/// strip scrolls because even the shortest throw does not fit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StripSplit {
    pub throw: f64,
    pub scrolls: bool,
}

/// The channel strip's measurements (points).
pub struct StripLayout;

impl StripLayout {
    pub const WIDTH: f64 = 120.;
    pub const MIN_THROW: f64 = 160.;
    pub const MAX_THROW: f64 = 480.;
    /// The fader cap's drawn height: the fader draws `throw + FADER_CAP`
    /// tall.
    pub const FADER_CAP: f64 = 42.;
    /// How far the meter beside the fader reaches past the cap's travel
    /// at each end.
    pub const METER_OVERHANG: f64 = 2.;
    pub const COLOUR_BAR: f64 = 4.;
    /// The level box's hit frame.
    pub const LEVEL_BOX: f64 = 24.;
    /// The M S R I row.
    pub const TOGGLE_ROW: f64 = 24.;
    /// The automation mode menu.
    pub const MODE_MENU: f64 = 24.;
    /// The VCA offset row under the level box, in every strip while the
    /// mixer has a VCA.
    pub const VCA_OFFSET: f64 = 16.;
    /// The gap between the strip's sections.
    pub const GAP: f64 = 6.;
    /// The padding above and below.
    pub const PADDING: f64 = 10.;
    /// The padding left and right.
    pub const SIDE_PADDING: f64 = 6.;
    /// Everything but the part above the fader and the throw: the cap
    /// (42), the level box (24), the M S R I row (24), the mode menu (24),
    /// four gaps (24) and the padding above and below (20).
    pub const LOWER_FIXED: f64 = 158.;

    /// The strip's whole height for an `upper` part and a throw.
    pub fn content_height(upper: f64, throw: f64) -> f64 {
        upper + throw + Self::LOWER_FIXED
    }

    /// The throw for a strip `height` tall whose part above the fader is
    /// `upper` tall: what is left, from 160 to 480; the strip scrolls
    /// when even 160 does not fit.
    pub fn split(height: f64, upper: f64) -> StripSplit {
        let room = height - upper - Self::LOWER_FIXED;
        StripSplit {
            throw: room.clamp(Self::MIN_THROW, Self::MAX_THROW),
            scrolls: height < upper + Self::LOWER_FIXED + Self::MIN_THROW,
        }
    }

    /// The width inside the side padding.
    pub fn inner() -> f64 {
        Self::WIDTH - 2. * Self::SIDE_PADDING
    }
}

/// The rows of a strip's part above the fader, top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StripRowKind {
    Header,
    Instrument,
    Input,
    Eq,
    Inserts,
    MidiFx,
    Sends,
    Output,
    Pan,
}

impl StripRowKind {
    pub const ALL: [StripRowKind; 9] = [
        StripRowKind::Header,
        StripRowKind::Instrument,
        StripRowKind::Input,
        StripRowKind::Eq,
        StripRowKind::Inserts,
        StripRowKind::MidiFx,
        StripRowKind::Sends,
        StripRowKind::Output,
        StripRowKind::Pan,
    ];
}

/// Each row's height (Decision M8). The inserts and sends grow with
/// their count; every strip takes the tallest strip's row, so the faders
/// line up.
pub struct RowHeights;

impl RowHeights {
    /// The colour bar (4), the name (16), the kind (14), two 2-point gaps.
    pub const HEADER: f64 = 38.;
    /// A grouped strip's group tag under its kind (a 24-point menu face).
    pub const GROUP_TAG: f64 = 24.;
    /// One slot row (the instrument's, an insert's).
    pub const SLOT: f64 = 20.;
    /// The EQ slot: its "EQ \u{FF0B}" face, or the loaded EQ beside its
    /// 24-point bypass button.
    pub const EQ: f64 = 24.;
    /// The gap between a section's parts (`spacing.xxs`).
    pub const PART_GAP: f64 = 2.;
    /// The inserts' "+" and the sends' menu.
    pub const ADD: f64 = 24.;
    /// A send's name line.
    pub const SEND_NAME: f64 = 14.;
    /// A send's knob row (the small knob's 28-point hit).
    pub const SEND_KNOB: f64 = 28.;
    /// One send: its name line, a gap and its knob row.
    pub const SEND: f64 = Self::SEND_NAME + Self::PART_GAP + Self::SEND_KNOB;
    /// The audio path's input and monitor row.
    pub const INPUT: f64 = 24.;
    /// A section's small heading ("INSERTS", "SENDS").
    pub const HEADING: f64 = 14.;
    /// The inserts with no slot: the heading, a 2-point gap and the
    /// 24-point "+".
    pub const INSERTS: f64 = Self::HEADING + 2. + 24.;
    /// The sends with none: the heading, a 2-point gap and the 24-point
    /// menu.
    pub const SENDS: f64 = Self::HEADING + 2. + 24.;
    /// The most slots a MIDI FX chain holds.
    pub const MIDI_FX_MAX: usize = 8;
    /// The output menu.
    pub const OUTPUT: f64 = 24.;
    /// The medium pan knob's hit size.
    pub const PAN: f64 = 38.;

    /// The header: a grouped strip's has the group tag, 2 points under
    /// the kind.
    pub fn header(grouped: bool) -> f64 {
        if grouped {
            Self::HEADER + Self::PART_GAP + Self::GROUP_TAG
        } else {
            Self::HEADER
        }
    }

    /// The inserts with `n` slots: the heading, the slots and the "+",
    /// two points apart.
    pub fn inserts(n: usize) -> f64 {
        Self::HEADING + n as f64 * Self::SLOT + (n + 1) as f64 * Self::PART_GAP + Self::ADD
    }

    /// The MIDI FX section with `n` slots: the heading, then the slots
    /// and the "+" (while `n < 8`), each after a 2-point gap. With none it
    /// is [`RowHeights::INSERTS`].
    pub fn midi_fx(n: usize) -> f64 {
        let n = n.min(Self::MIDI_FX_MAX);
        let add = if n < Self::MIDI_FX_MAX {
            Self::PART_GAP + Self::ADD
        } else {
            0.
        };
        Self::HEADING + n as f64 * (Self::PART_GAP + Self::SLOT) + add
    }

    /// The sends with `n` sends: the heading, the sends and the menu, two
    /// points apart.
    pub fn sends(n: usize) -> f64 {
        Self::HEADING + n as f64 * Self::SEND + (n + 1) as f64 * Self::PART_GAP + Self::ADD
    }
}

/// A band's shade (Swift `StripBandShade`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BandShade {
    Dark,
    Light,
}

/// The band behind row `k` in a banded theme: EQ, inserts, MIDI FX and
/// pan dark, sends light, the rest none (Swift `StripCells`,
/// `MidiStripCells`).
pub fn band_of(k: StripRowKind) -> Option<BandShade> {
    match k {
        StripRowKind::Eq | StripRowKind::Inserts | StripRowKind::MidiFx | StripRowKind::Pan => {
            Some(BandShade::Dark)
        }
        StripRowKind::Sends => Some(BandShade::Light),
        StripRowKind::Header
        | StripRowKind::Instrument
        | StripRowKind::Input
        | StripRowKind::Output => None,
    }
}

/// A band's padding above and below its row's content (`spacing.xs`;
/// Swift `StripBand`).
pub const BAND_PADDING: f64 = 4.;

/// `rows` in a banded theme: each banded row is [`BAND_PADDING`] taller
/// above and below.
pub fn banded(rows: BTreeMap<StripRowKind, f64>) -> BTreeMap<StripRowKind, f64> {
    rows.into_iter()
        .map(|(k, h)| match band_of(k) {
            Some(_) => (k, h + 2. * BAND_PADDING),
            None => (k, h),
        })
        .collect()
}

/// One strip's rows and heights. `input`: the strip has an input track.
/// `midi_fx`: the strip has the MIDI FX section, with this many slots.
pub fn rows_of(s: &StripRow, input: bool, midi_fx: Option<usize>) -> BTreeMap<StripRowKind, f64> {
    let mut rows = BTreeMap::from([
        (StripRowKind::Header, RowHeights::header(s.group.is_some())),
        (StripRowKind::Eq, RowHeights::EQ),
        (StripRowKind::Inserts, RowHeights::inserts(s.inserts.len())),
    ]);
    if s.instrument.is_some() || s.kind == StripKindRow::BuiltinSynth {
        rows.insert(StripRowKind::Instrument, RowHeights::SLOT);
    }
    if let Some(n) = midi_fx {
        rows.insert(StripRowKind::MidiFx, RowHeights::midi_fx(n));
    }
    if input {
        rows.insert(StripRowKind::Input, RowHeights::INPUT);
    }
    if s.kind != StripKindRow::Master {
        rows.insert(StripRowKind::Sends, RowHeights::sends(s.sends.len()));
    }
    // Master has neither; its loudness takes the room of both.
    rows.insert(StripRowKind::Output, RowHeights::OUTPUT);
    rows.insert(StripRowKind::Pan, RowHeights::PAN);
    rows
}

/// A VCA column's rows (Swift `VcaStripCells`): only the header (its
/// colour bar, name and members line); the rest stay empty.
pub fn vca_rows() -> BTreeMap<StripRowKind, f64> {
    BTreeMap::from([(StripRowKind::Header, RowHeights::HEADER)])
}

/// An external MIDI destination's strip's rows (Swift `MidiStripCells`):
/// the header, the MIDI FX section with `midi_fx` slots, and the pan.
pub fn midi_rows(midi_fx: usize) -> BTreeMap<StripRowKind, f64> {
    BTreeMap::from([
        (StripRowKind::Header, RowHeights::HEADER),
        (StripRowKind::MidiFx, RowHeights::midi_fx(midi_fx)),
        (StripRowKind::Pan, RowHeights::PAN),
    ])
}

/// Where the shared rows and the parts below the fader go, for strips in
/// a placement `height` tall.
#[derive(Debug, Clone, PartialEq)]
pub struct StripGrid {
    /// Each row's shared height; a row no strip has is left out.
    pub rows: BTreeMap<StripRowKind, f64>,
    /// Each row's top, down from the strip's top.
    pub tops: BTreeMap<StripRowKind, f64>,
    pub throw: f64,
    /// Every strip's height.
    pub total: f64,
    pub fader_top: f64,
    pub level_top: f64,
    /// The VCA offset row's height: [`StripLayout::VCA_OFFSET`] while the
    /// mixer has a VCA, else 0. It sits under the level box.
    pub offset: f64,
    pub offset_top: f64,
    pub buttons_top: f64,
    pub mode_top: f64,
}

impl StripGrid {
    /// The gap between two rows above the fader.
    pub const ROW_GAP: f64 = 5.;
    /// The gap between two strips.
    pub const SPACING: f64 = 6.;

    /// Each row's height: the most any strip has; a row no strip has is
    /// left out (it takes no space).
    pub fn row_heights<'a>(
        strips: impl IntoIterator<Item = &'a BTreeMap<StripRowKind, f64>>,
    ) -> BTreeMap<StripRowKind, f64> {
        let mut rows: BTreeMap<StripRowKind, f64> = BTreeMap::new();
        for s in strips {
            for (k, h) in s {
                if *h > 0. {
                    let r = rows.entry(*k).or_default();
                    *r = r.max(*h);
                }
            }
        }
        rows
    }

    /// The part above the fader: the rows and the gaps between them.
    pub fn upper(rows: &BTreeMap<StripRowKind, f64>) -> f64 {
        if rows.is_empty() {
            return 0.;
        }
        rows.values().sum::<f64>() + (rows.len() - 1) as f64 * Self::ROW_GAP
    }

    /// The grid for `strips`' rows in a placement `height` tall.
    pub fn new<'a>(
        strips: impl IntoIterator<Item = &'a BTreeMap<StripRowKind, f64>>,
        height: f64,
    ) -> StripGrid {
        Self::with_offset(strips, height, false)
    }

    /// The grid, with the VCA offset row under every level box when
    /// `offset` (the mixer has a VCA; Swift `StripGrid.place`).
    pub fn with_offset<'a>(
        strips: impl IntoIterator<Item = &'a BTreeMap<StripRowKind, f64>>,
        height: f64,
        offset: bool,
    ) -> StripGrid {
        let offset = if offset { StripLayout::VCA_OFFSET } else { 0. };
        let rows = Self::row_heights(strips);
        let mut tops = BTreeMap::new();
        let mut y = StripLayout::PADDING;
        for (k, h) in &rows {
            tops.insert(*k, y);
            y += h + Self::ROW_GAP;
        }
        let up = Self::upper(&rows);
        let throw = StripLayout::split(height, up + offset).throw;
        let total = StripLayout::content_height(up + offset, throw);
        let fader_top = StripLayout::PADDING + up + StripLayout::GAP;
        let level_top = fader_top + throw + StripLayout::FADER_CAP + StripLayout::GAP;
        let offset_top = level_top + StripLayout::LEVEL_BOX;
        let buttons_top = offset_top + offset + StripLayout::GAP;
        let mode_top = buttons_top + StripLayout::TOGGLE_ROW + StripLayout::GAP;
        StripGrid {
            rows,
            tops,
            throw,
            total,
            fader_top,
            level_top,
            offset,
            offset_top,
            buttons_top,
            mode_top,
        }
    }

    /// Column `column`'s left edge: one strip and gap per column, and the
    /// divider's own slot (a point and a gap) from `divider_before` on.
    pub fn x(column: usize, divider_before: Option<usize>) -> f64 {
        let divider =
            divider_before.map_or(0., |d| if column >= d { 1. + Self::SPACING } else { 0. });
        column as f64 * (StripLayout::WIDTH + Self::SPACING) + divider
    }

    /// The divider's left edge: the middle of the gap before
    /// `divider_before`.
    pub fn divider_x(divider_before: usize) -> f64 {
        Self::x(divider_before, Some(divider_before)) - Self::SPACING - 1.
    }

    /// The width of `columns` columns.
    pub fn width(columns: usize, divider_before: Option<usize>) -> f64 {
        if columns == 0 {
            return 0.;
        }
        Self::x(columns - 1, divider_before) + StripLayout::WIDTH
    }
}
