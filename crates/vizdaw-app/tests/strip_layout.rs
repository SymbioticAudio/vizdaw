//! The strip's measurements and the shared rows: Swift `StripLayoutTests`,
//! `StripHeightTests` and `StripGridTests`, with the explicit row heights
//! of Decision M8.

mod support;

use std::collections::BTreeMap;

use support::strip_row;
use vizdaw_app::mixer::layout::{
    BAND_PADDING, BandShade, RowHeights, StripGrid, StripLayout, StripRowKind as K, StripSplit,
    band_of, banded, midi_rows, rows_of, vca_rows,
};
use vizdaw_ffi::mixer::StripKindRow;

#[test]
fn the_fader_gets_a_long_throw_when_there_is_room() {
    let s = StripLayout::split(900., 300.);
    assert_eq!(s.throw, 480f64.min(900. - 300. - StripLayout::LOWER_FIXED));
    assert!(!s.scrolls);
}

#[test]
fn a_short_pane_scrolls_the_strip_and_keeps_the_minimum_throw() {
    let scrolls = StripSplit {
        throw: 160.,
        scrolls: true,
    };
    assert_eq!(StripLayout::split(260., 300.), scrolls);
    assert_eq!(StripLayout::split(120., 0.), scrolls);
    let edge = StripLayout::split(300. + StripLayout::LOWER_FIXED + 160., 300.);
    assert_eq!(
        edge,
        StripSplit {
            throw: 160.,
            scrolls: false
        }
    );
}

#[test]
fn at_every_pane_height_the_strip_fits_or_scrolls() {
    for upper in (0..=640).step_by(37) {
        for height in (0..=1400).step_by(7) {
            let (u, h) = (f64::from(upper), f64::from(height));
            let s = StripLayout::split(h, u);
            assert!(
                s.scrolls || StripLayout::content_height(u, s.throw) <= h,
                "height {h}, upper {u}"
            );
        }
    }
    let lower = StripLayout::LEVEL_BOX
        + StripLayout::TOGGLE_ROW
        + StripLayout::MODE_MENU
        + StripLayout::FADER_CAP
        + 4. * StripLayout::GAP
        + 2. * StripLayout::PADDING;
    assert_eq!(StripLayout::LOWER_FIXED, lower);
}

#[test]
fn strips_share_their_rows_and_master_keeps_none_of_its_missing_ones() {
    let synth = strip_row(1, "Synth", StripKindRow::BuiltinSynth);
    let audio = strip_row(5, "Audio 1", StripKindRow::AudioPath { path: 1 });
    let master = strip_row(0, "Master", StripKindRow::Master);
    let m = rows_of(&master, false, None);
    assert!(!m.contains_key(&K::Sends));
    // Its loudness goes where the others have an output and a pan.
    assert_eq!(
        m[&K::Output] + m[&K::Pan],
        RowHeights::OUTPUT + RowHeights::PAN
    );
    assert_eq!(
        rows_of(&synth, false, None)[&K::Instrument],
        RowHeights::SLOT
    );
    assert!(!rows_of(&audio, false, None).contains_key(&K::Input));
    assert_eq!(rows_of(&audio, true, None)[&K::Input], RowHeights::INPUT);
    assert!(!rows_of(&synth, false, None).contains_key(&K::MidiFx));
    assert_eq!(
        rows_of(&synth, false, Some(0))[&K::MidiFx],
        RowHeights::INSERTS
    );
    let all = [
        rows_of(&synth, false, None),
        rows_of(&audio, true, None),
        rows_of(&master, false, None),
    ];
    let g = StripGrid::new(&all, 700.);
    // Every row of any strip, in order, one gap apart.
    let order: Vec<K> = g.rows.keys().copied().collect();
    assert_eq!(
        order,
        [
            K::Header,
            K::Instrument,
            K::Input,
            K::Eq,
            K::Inserts,
            K::Sends,
            K::Output,
            K::Pan
        ]
    );
    assert_eq!(g.tops[&K::Header], StripLayout::PADDING);
    assert_eq!(
        g.tops[&K::Instrument],
        StripLayout::PADDING + RowHeights::HEADER + StripGrid::ROW_GAP
    );
    let up = StripGrid::upper(&g.rows);
    assert_eq!(g.fader_top, StripLayout::PADDING + up + StripLayout::GAP);
    // One strip's own rows alone would put its fader higher.
    let alone = StripGrid::new([&rows_of(&master, false, None)], 700.);
    assert!(alone.fader_top < g.fader_top);
    assert_eq!(g.total, StripLayout::content_height(up, g.throw));
    assert_eq!(
        g.mode_top + StripLayout::MODE_MENU + StripLayout::PADDING,
        g.total
    );
    assert_eq!(StripGrid::upper(&BTreeMap::new()), 0.);
}

#[test]
fn the_divider_sits_in_the_middle_of_the_gap_before_master() {
    let bus_right = StripGrid::x(2, Some(3)) + StripLayout::WIDTH;
    let master_left = StripGrid::x(3, Some(3));
    let mid = StripGrid::divider_x(3) + 0.5;
    assert!((mid - (bus_right + master_left) / 2.).abs() < 0.01);
    assert_eq!(
        StripGrid::width(4, Some(3)),
        master_left + StripLayout::WIDTH
    );
    assert_eq!(StripGrid::width(0, None), 0.);
}

#[test]
fn each_row_is_as_tall_as_the_tallest_strips() {
    let synth = BTreeMap::from([(K::Header, 40.), (K::Inserts, 36.), (K::Sends, 80.)]);
    let audio = BTreeMap::from([(K::Header, 40.), (K::Input, 22.), (K::Inserts, 58.)]);
    let master = BTreeMap::from([(K::Header, 44.), (K::Inserts, 36.), (K::Pan, 0.)]);
    let rows = StripGrid::row_heights([&synth, &audio, &master]);
    assert_eq!(
        rows,
        BTreeMap::from([
            (K::Header, 44.),
            (K::Input, 22.),
            (K::Inserts, 58.),
            (K::Sends, 80.)
        ]),
        "no strip has a pan row of height: it takes no space"
    );
    assert_eq!(
        StripGrid::upper(&rows),
        44. + 22. + 58. + 80. + 3. * StripGrid::ROW_GAP
    );
}

#[test]
fn inserts_and_sends_grow_with_their_count() {
    let mut audio = strip_row(5, "Audio 1", StripKindRow::AudioPath { path: 1 });
    let plain = rows_of(&audio, false, None);
    assert_eq!(plain[&K::Inserts], RowHeights::INSERTS);
    assert_eq!(plain[&K::Sends], RowHeights::SENDS);
    assert_eq!(plain[&K::Eq], 24.0, "the EQ face's 24-point hit");
    audio.inserts = vec![
        vizdaw_app::testing::slot_row(51, "Comp"),
        vizdaw_app::testing::slot_row(52, "Verb"),
    ];
    audio.sends = vec![
        vizdaw_ffi::mixer::SendRow {
            target: 2,
            level_db: 0.0,
            pre_fader: false,
            enabled: true,
        };
        3
    ];
    let rows = rows_of(&audio, false, None);
    // The heading (14), two slots (20) and the "+" (24), 2 apart.
    assert_eq!(rows[&K::Inserts], 14.0 + 2.0 * 20.0 + 24.0 + 3.0 * 2.0);
    // The heading, three sends (name 14, gap 2, knob 28) and the menu.
    assert_eq!(rows[&K::Sends], 14.0 + 3.0 * 44.0 + 24.0 + 4.0 * 2.0);
    // Every strip takes the tallest strip's rows: the faders line up.
    let synth = strip_row(1, "Synth", StripKindRow::BuiltinSynth);
    let g = StripGrid::new([&rows, &rows_of(&synth, false, None)], 700.);
    assert_eq!(g.rows[&K::Inserts], rows[&K::Inserts]);
    assert_eq!(g.rows[&K::Sends], rows[&K::Sends]);
}

/// Slice 6b Task 5: a grouped strip's header holds its group tag; the
/// VCA and MIDI columns take only their own rows; while the mixer has a
/// VCA, every strip has the 16-point offset row under its level box and
/// the strip still fits its height exactly (Swift `StripGrid.place`).
#[test]
fn group_tags_vca_offsets_and_columns_keep_the_strip_fitting() {
    let mut kick = strip_row(2, "Kick", StripKindRow::AudioPath { path: 1 });
    assert_eq!(rows_of(&kick, false, None)[&K::Header], RowHeights::HEADER);
    kick.group = Some(1);
    assert_eq!(
        rows_of(&kick, false, None)[&K::Header],
        RowHeights::HEADER + 2.0 + 24.0
    );
    assert_eq!(vca_rows().keys().copied().collect::<Vec<_>>(), [K::Header]);
    assert_eq!(
        midi_rows(0).keys().copied().collect::<Vec<_>>(),
        [K::Header, K::MidiFx, K::Pan]
    );
    let rows = [rows_of(&kick, false, None), vca_rows(), midi_rows(0)];
    let plain = StripGrid::new(&rows, 800.);
    assert_eq!(plain.offset, 0.0);
    assert_eq!(
        plain.buttons_top,
        plain.level_top + StripLayout::LEVEL_BOX + StripLayout::GAP
    );
    let g = StripGrid::with_offset(&rows, 800., true);
    assert_eq!(g.offset, StripLayout::VCA_OFFSET);
    assert_eq!(g.offset_top, g.level_top + StripLayout::LEVEL_BOX);
    assert_eq!(
        g.buttons_top,
        g.offset_top + StripLayout::VCA_OFFSET + StripLayout::GAP
    );
    // The throw gives the row its room: the strip is still 800 tall.
    assert_eq!(g.total, 800.0);
    assert_eq!(g.throw, plain.throw - StripLayout::VCA_OFFSET);
    assert_eq!(
        g.mode_top + StripLayout::MODE_MENU + StripLayout::PADDING,
        g.total
    );
}

/// Console's bands (Swift `StripBand`): EQ, inserts, MIDI FX and pan on
/// the dark band, sends on the light one; each banded row is 4 points
/// taller above and below.
#[test]
fn bands_make_their_rows_taller() {
    let audio = strip_row(5, "Audio 1", StripKindRow::AudioPath { path: 1 });
    let plain = rows_of(&audio, true, Some(0));
    let b = banded(plain.clone());
    assert_eq!(b.len(), plain.len());
    for k in K::ALL {
        let Some(h) = plain.get(&k) else { continue };
        let more = if band_of(k).is_some() {
            2. * BAND_PADDING
        } else {
            0.
        };
        assert_eq!(b[&k], h + more, "{k:?}");
    }
    assert_eq!(BAND_PADDING, 4.);
    for k in [K::Eq, K::Inserts, K::MidiFx, K::Pan] {
        assert_eq!(band_of(k), Some(BandShade::Dark), "{k:?}");
    }
    assert_eq!(band_of(K::Sends), Some(BandShade::Light));
    for k in [K::Header, K::Instrument, K::Input, K::Output] {
        assert_eq!(band_of(k), None, "{k:?}");
    }
    // A VCA's only row has no band; a MIDI strip's MIDI FX and pan do.
    assert_eq!(banded(vca_rows()), vca_rows());
    let midi = banded(midi_rows(2));
    assert_eq!(midi[&K::MidiFx], RowHeights::midi_fx(2) + 8.);
    assert_eq!(midi[&K::Pan], RowHeights::PAN + 8.);
}
