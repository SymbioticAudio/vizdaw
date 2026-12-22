//! The built-in plug-ins' panels apart from drawing.

use std::collections::BTreeSet;

use vizdaw_app::plugin_panel::{
    self as panel, DIVISION_ROWS, Ink, PanelKind, Picture, Shape, Values,
};
use vizdaw_app::testing::{builtin_slot, slot_row};
use vizdaw_ffi::snapshot::ParamRow;

fn params(kind: PanelKind, set: &[(u64, f64)]) -> Vec<ParamRow> {
    let (_, mut p) = builtin_slot(1, kind.id());
    for (id, v) in set {
        p.iter_mut().find(|p| p.id == *id).unwrap().value = *v;
    }
    p
}

fn picture(kind: PanelKind, p: &[ParamRow]) -> Picture {
    let v = Values::new(p);
    match kind {
        PanelKind::ChannelEq => panel::eq(&v, 12., 0),
        PanelKind::Compressor => panel::compressor(&v),
        PanelKind::Limiter => panel::limiter(&v),
        PanelKind::Gate => panel::gate(&v),
        PanelKind::Reverb => panel::reverb(&v, panel::reverb_span(v.get(4))),
        PanelKind::Delay => panel::delay(&v),
        PanelKind::Modulation => panel::modulation(&v),
        PanelKind::Saturator => panel::saturator_curve(&v),
        PanelKind::Utility => panel::utility(&v),
    }
}

#[test]
fn every_built_in_has_a_panel_and_nothing_else_does() {
    let known: BTreeSet<&str> = PanelKind::ALL.iter().map(|k| k.id()).collect();
    for unit in core_dsp::registry().iter().filter(|u| u.id != "test-gain") {
        assert!(known.contains(unit.id), "{} has no panel", unit.id);
    }
    for kind in PanelKind::ALL {
        let (row, mut p) = builtin_slot(1, kind.id());
        assert_eq!(PanelKind::of(&row, &p), Some(kind));
        // One parameter short (not running yet): the list.
        p.pop();
        assert_eq!(PanelKind::of(&row, &p), None);
    }
    // Another format's plug-in with a unit's ID is not that unit.
    let mut other = slot_row(1, "Gate");
    other.plugin.id = "gate".into();
    let (_, p) = builtin_slot(1, "gate");
    assert_eq!(PanelKind::of(&other, &p), None);
}

/// At its least, default and most settings no picture has a point that is
/// not a number, and its handles stay inside it.
#[test]
fn pictures_hold_at_the_ends_of_every_range() {
    for kind in PanelKind::ALL {
        for pick in [
            |p: &ParamRow| p.min,
            |p: &ParamRow| p.default,
            |p: &ParamRow| p.max,
        ] {
            let mut p = params(kind, &[]);
            for one in &mut p {
                one.value = pick(one);
            }
            let pic = picture(kind, &p);
            for s in &pic.shapes {
                let points = match s {
                    Shape::Path { points, .. } | Shape::Area { points, .. } => points.clone(),
                    Shape::Rect { at, size, .. } => vec![*at, *size],
                    Shape::Text { at, .. } => vec![*at],
                };
                assert!(
                    points.iter().all(|p| p.0.is_finite() && p.1.is_finite()),
                    "{kind:?} {s:?}"
                );
            }
            for h in &pic.handles {
                let ((x, y), (w, tall)) = (h.at, pic.size);
                assert!(x >= 0. && x <= w && y >= 0. && y <= tall, "{kind:?} {h:?}");
            }
        }
    }
}

/// A handle's place read back is the value it stands for.
#[test]
fn a_handle_reads_back_its_parameters() {
    let p = params(
        PanelKind::ChannelEq,
        &[(11, 2500.), (12, -7.), (2, 1.), (3, 60.)],
    );
    let pic = picture(PanelKind::ChannelEq, &p);
    let mid = pic
        .handles
        .iter()
        .find(|h| h.label == "Mid handle")
        .unwrap();
    let (x, y) = (mid.x.unwrap(), mid.y.unwrap());
    assert_eq!((x.param, y.param), (11, 12));
    assert!((x.plain(mid.at.0) / 2500. - 1.).abs() < 1e-3);
    assert!((y.plain(mid.at.1) + 7.).abs() < 1e-3);
    assert_eq!(mid.value, "2.50 kHz, -7.0 dB");
    let high = pic
        .handles
        .iter()
        .find(|h| h.label == "High-Pass handle")
        .unwrap();
    assert!(high.enabled && high.y.is_none());
    let low = pic
        .handles
        .iter()
        .find(|h| h.label == "Low-Pass handle")
        .unwrap();
    assert!(!low.enabled, "off");
    for (kind, id, v) in [
        (PanelKind::Compressor, 1, -33.),
        (PanelKind::Gate, 1, -52.),
        (PanelKind::Reverb, 4, 2.5),
        (PanelKind::Utility, 2, 40.),
    ] {
        let p = params(kind, &[(id, v)]);
        let h = picture(kind, &p).handles.remove(0);
        let axis = h.x.unwrap();
        assert_eq!(axis.param, id);
        assert!(
            (axis.plain(h.at.0) - v).abs() < 0.05,
            "{kind:?}: {}",
            axis.plain(h.at.0)
        );
    }
    let h = picture(PanelKind::Limiter, &params(PanelKind::Limiter, &[(2, -6.)]))
        .handles
        .remove(0);
    assert!((h.y.unwrap().plain(h.at.1) + 6.).abs() < 0.01);
}

#[test]
fn the_division_grid_has_every_division_once() {
    let mut all: Vec<usize> = DIVISION_ROWS.iter().flat_map(|r| r.1).flatten().collect();
    all.sort_unstable();
    assert_eq!(all, (0..core_dsp::DIVISIONS.len()).collect::<Vec<_>>());
    for (title, cells) in DIVISION_ROWS {
        for (column, cell) in cells.into_iter().enumerate() {
            let Some(i) = cell else { continue };
            let text = core_dsp::DIVISIONS[i].0;
            let note = ["1/32", "1/16", "1/8", "1/4", "1/2", "1/1"][column];
            assert_eq!(text.split(' ').next(), Some(note));
            let kind = text.split(' ').nth(1).unwrap_or("straight");
            assert_eq!(kind, title.to_lowercase());
        }
    }
}

#[test]
fn the_meter_fills_by_the_reduction() {
    let filled = |db: f64| {
        let p = panel::reduction(db, -40., 250.);
        p.shapes
            .iter()
            .find_map(|s| match s {
                Shape::Rect {
                    size,
                    ink: Ink::Meter,
                    ..
                } => Some(size.1),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(filled(0.), 0.);
    assert!((filled(-20.) - 99.).abs() < 0.01);
    assert_eq!(filled(-90.), filled(-40.));
    assert_eq!(filled(f64::NAN), 0.);
}

#[test]
fn what_does_nothing_is_dimmed() {
    let used = |kind, set: &[(u64, f64)], id| {
        let p = params(kind, set);
        panel::is_used(kind, &Values::new(&p), id)
    };
    assert!(!used(PanelKind::Delay, &[(1, 1.)], 3));
    assert!(used(PanelKind::Delay, &[(1, 0.)], 3));
    assert!(!used(PanelKind::ChannelEq, &[], 3));
    assert!(used(PanelKind::Modulation, &[(1, 2.)], 9));
    assert!(!used(PanelKind::Modulation, &[(1, 0.)], 9));
}
