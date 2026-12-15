//! The Co-Producer mark on track headers and mixer strips (spec §8 A and
//! D): an accent edge and a "Co-Producer" label on a track or strip
//! Co-Producer added, gone once the user makes it theirs.

mod mixer_support;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use gpui::{
    Bounds, Entity, Hsla, Modifiers, Pixels, TestAppContext, VisualTestContext, WindowHandle, px,
    rgb, size,
};
use vizdaw_app::app_icon::AppIcon;
use vizdaw_app::mixer::layout::StripLayout;
use vizdaw_app::testing::{FakeSession, groups_fake, mixer_fake, takes_fake, vca_row};
use vizdaw_app::{DocumentModel, DocumentStore};
use vizdaw_gpui::co_producer_badge::{
    COMPACT_WIDTH, EDGE_LABEL, EDGE_WIDTH, EXPLANATION, LABEL, spoken,
};
use vizdaw_gpui::registry::{DrawnIcon, Element};
use vizdaw_gpui::{AppState, DocumentWindow, strip_palette};

struct Win {
    fake: Arc<FakeSession>,
    app: Entity<AppState>,
    window: WindowHandle<DocumentWindow>,
    cx: VisualTestContext,
    /// How many times the model has read the session again.
    reads: u64,
}

fn setup(cx: &mut TestAppContext, fake: FakeSession) -> Win {
    let fake = Arc::new(fake);
    let queue = Mutex::new(VecDeque::from([fake.clone()]));
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || {
            let f = queue.lock().unwrap().pop_front().expect("a fake left");
            Ok(f as Arc<dyn vizdaw_app::session::DocSession>)
        }),
        Box::new(|_| Ok(Arc::new(takes_fake()))),
    );
    let app = cx.update(|cx| vizdaw_gpui::install(store, cx));
    let window = cx.update(|cx| vizdaw_gpui::new_demo(cx).expect("a demo window"));
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    fake.clear_calls();
    Win {
        fake,
        app,
        window,
        cx: vcx,
        reads: 0,
    }
}

impl Win {
    fn elements(&mut self) -> Vec<Element> {
        self.window
            .read_with(&self.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
    }

    fn labels(&mut self) -> Vec<Element> {
        self.elements()
            .into_iter()
            .filter(|e| e.role == "image" && e.label == spoken())
            .collect()
    }

    /// The edges of headers and strips; the arrangement's own (Task 22)
    /// are not counted.
    fn edges(&mut self) -> Vec<Element> {
        let all = self.elements();
        let canvas = all
            .iter()
            .find(|e| e.role == "group" && e.label == "Arrangement")
            .map(|e| e.path.clone());
        all.into_iter()
            .filter(|e| e.role == "image" && e.label == EDGE_LABEL)
            .filter(|e| canvas.as_ref().is_none_or(|c| !e.path.starts_with(c)))
            .collect()
    }

    /// The model reads the session's tracks again.
    fn relanes(&mut self) {
        let mut n = self.fake.snap();
        self.reads += 1;
        n.version += self.reads;
        let doc = self.window.read_with(&self.cx, |v, _| v.doc()).unwrap();
        self.app.update(&mut self.cx, |a, cx| {
            a.store
                .with_document(doc, |d: &mut DocumentModel, _| d.apply(n));
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    /// The header row of the track whose name starts `name`.
    fn row(&mut self, name: &str) -> Element {
        self.elements()
            .into_iter()
            .find(|e| {
                e.role == "button"
                    && e.label
                        .split(", ")
                        .nth(1)
                        .is_some_and(|n| n.starts_with(name))
            })
            .unwrap_or_else(|| panic!("no header row {name}"))
    }
}

fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    inner.origin.x >= outer.origin.x
        && inner.origin.y >= outer.origin.y
        && inner.right() <= outer.right()
        && inner.bottom() <= outer.bottom()
}

const TOOLTIP: &str = "Made by Co-Producer\nCo-Producer can edit this track without asking; it asks before deleting anything. Choose Make Mine to take it over.";

/// The left of the leftmost control under `row`, apart from `row` and its
/// edge, from the row's own left.
fn content_left(w: &mut Win, row: &Element) -> f32 {
    let left = w
        .elements()
        .into_iter()
        .filter(|e| e.path.starts_with(&row.path) && e.path != row.path && e.label != EDGE_LABEL)
        .map(|e| f32::from(e.bounds.left()))
        .fold(f32::MAX, f32::min);
    left - f32::from(row.bounds.left())
}

/// Spec §8 A and D: the header carries the edge down its left and a compact
/// label in the name's box.
#[gpui::test]
fn a_co_producer_track_shows_the_edge_and_the_label(cx: &mut TestAppContext) {
    let mut w = setup(cx, takes_fake());
    assert!(w.edges().is_empty() && w.labels().is_empty());
    w.fake.set_co_producer(3, 30, true);
    w.relanes();
    let groove = w.row("Groove");
    let chords = w.row("Chords");
    let edges = w.edges();
    assert_eq!(edges.len(), 1, "{edges:#?}");
    let edge = &edges[0];
    assert!(
        edge.path.starts_with(&groove.path),
        "{edge:?} in {groove:?}"
    );
    assert!(!edge.path.starts_with(&chords.path));
    assert_eq!(f32::from(edge.bounds.size.width), EDGE_WIDTH);
    assert_eq!(edge.bounds.left(), groove.bounds.left());
    assert_eq!(edge.bounds.size.height, groove.bounds.size.height);
    let labels = w.labels();
    assert_eq!(labels.len(), 1, "{labels:#?}");
    let label = &labels[0];
    assert!(label.path.starts_with(&groove.path));
    assert_eq!(f32::from(label.bounds.size.width), COMPACT_WIDTH);
    assert_eq!(f32::from(label.bounds.size.height), 14.);
    // It lies in the name's box (x 28 to 89, shifted past the edge), and
    // the name keeps most of that box.
    let shift = EDGE_WIDTH;
    let name_left = groove.bounds.left() + px(28. + shift);
    let name_right = name_left + px(61.);
    assert!(label.bounds.left() >= name_left, "{label:?}");
    assert!(label.bounds.right() <= name_right, "{label:?}");
    let name_room = f32::from(label.bounds.left() - name_left);
    assert!(name_room >= 30., "the name keeps {name_room} pt");
    assert_eq!(label.value.as_deref(), Some(TOOLTIP));
    assert_eq!(
        label.value.as_deref(),
        Some(format!("{LABEL}\n{EXPLANATION}").as_str())
    );
    // The row's content starts right of the edge; another row's does not.
    let (g, c) = (content_left(&mut w, &groove), content_left(&mut w, &chords));
    assert_eq!(g - c, EDGE_WIDTH, "content {g} against {c}");
    assert!(g >= EDGE_WIDTH);
}

/// The strip has the edge and the label, and its own colour bar stays.
#[gpui::test]
fn a_co_producer_strip_has_the_edge_and_label_and_keeps_its_colour(cx: &mut TestAppContext) {
    let f = mixer_fake();
    f.set_strip_co_producer(2, true);
    f.edit_mixer(|m| {
        m.strips.iter_mut().find(|s| s.id == 2).unwrap().colour =
            Some(vizdaw_ffi::mixer::SwatchRow::Red);
    });
    let mut s = mixer_support::setup(cx, f);
    let edge = s.element("image", EDGE_LABEL);
    assert_eq!(f32::from(edge.bounds.size.width), EDGE_WIDTH);
    assert_eq!(s.all("image", EDGE_LABEL).len(), 1);
    let label = s.element("image", &spoken());
    assert_eq!(label.value.as_deref(), Some(TOOLTIP));
    // The label is the full pill, on the kind line under the name, which
    // keeps the strip's whole inner width.
    let name = s.element("text", "Bus 1");
    assert_eq!(
        f64::from(f32::from(name.bounds.size.width)),
        StripLayout::inner()
    );
    assert!(!inside(label.bounds, name.bounds), "{label:?} {name:?}");
    assert!(
        label.bounds.top() >= name.bounds.bottom(),
        "{label:?} {name:?}"
    );
    let kind = s
        .elements()
        .into_iter()
        .find(|e| e.role == "text" && e.label != "Bus 1" && inside(label.bounds, e.bounds))
        .expect("the kind line holds the pill");
    assert_eq!(label.bounds.size.height, px(14.));
    // The full pill, with its text: wider than the icon-only one.
    assert!(
        f32::from(label.bounds.size.width) > 2. * COMPACT_WIDTH,
        "{label:?}"
    );
    assert!(inside(label.bounds, kind.bounds));
    // The edge is the column's left, down its whole height.
    let column_left = name.bounds.left() - px(StripLayout::SIDE_PADDING as f32);
    assert_eq!(edge.bounds.left(), column_left);
    assert!(edge.bounds.size.height > px(100.));
    // The colour bar keeps the strip's colour.
    let mut row = None;
    s.fake
        .edit_mixer(|m| row = m.strips.iter().find(|st| st.id == 2).cloned());
    let row = row.expect("strip 2");
    assert_eq!(
        strip_palette::Bar::of(&row),
        strip_palette::Bar::Swatch(vizdaw_ffi::mixer::SwatchRow::Red)
    );
}

/// A composer's track and strip carry no mark.
#[gpui::test]
fn a_composers_track_has_no_mark(cx: &mut TestAppContext) {
    let mut w = setup(cx, takes_fake());
    w.fake.set_co_producer(3, 30, true);
    w.relanes();
    w.fake.set_co_producer(3, 30, false);
    w.relanes();
    assert!(w.edges().is_empty(), "{:?}", w.edges());
    assert!(w.labels().is_empty());
    let mut s = mixer_support::setup(cx, mixer_fake());
    assert!(s.find("image", EDGE_LABEL).is_none());
    assert!(s.find("image", &spoken()).is_none());
}

/// README 350: Make Mine clears the flag and the mark with it.
#[gpui::test]
fn make_mine_removes_the_mark(cx: &mut TestAppContext) {
    let mut w = setup(cx, takes_fake());
    w.fake.set_co_producer(3, 30, true);
    w.relanes();
    assert_eq!(w.labels().len(), 1);
    assert_eq!(w.edges().len(), 1);
    let row = w.row("Groove");
    let at = gpui::point(
        row.bounds.origin.x + gpui::px(12.),
        row.bounds.origin.y + gpui::px(36.),
    );
    w.cx.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Right,
        position: at,
        modifiers: Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    });
    w.cx.run_until_parked();
    let item = w
        .elements()
        .into_iter()
        .find(|e| e.role == "menuitem" && e.label == "Make Mine")
        .expect("Make Mine");
    w.cx.simulate_click(item.bounds.center(), Modifiers::none());
    w.cx.run_until_parked();
    assert!(
        w.fake.calls().contains(&"make_mine_track(3,30)".to_owned()),
        "{:?}",
        w.fake.calls()
    );
    w.relanes();
    assert!(w.labels().is_empty());
    assert!(w.edges().is_empty());
}

/// Every theme draws the edge and the label, in the accent.
#[gpui::test]
fn the_mark_draws_in_every_theme(cx: &mut TestAppContext) {
    let mut w = setup(cx, takes_fake());
    w.fake.set_co_producer(3, 30, true);
    w.relanes();
    let mut accents = std::collections::BTreeSet::new();
    for id in [
        "classic-light",
        "studio-dark",
        "flat",
        "console",
        "symbiotic",
        "eg13",
    ] {
        w.app.update(&mut w.cx, |a, cx| a.set_theme(id, cx));
        w.cx.run_until_parked();
        let shown = w.app.read_with(&w.cx, |a, _| a.theme_id().to_owned());
        assert_eq!(shown, id, "the theme changed");
        accents.insert(strip_palette::tokens().accent);
        assert_eq!(w.labels().len(), 1, "{id}");
        assert_eq!(w.edges().len(), 1, "{id}");
        // The pill's icon is on the label and in the theme's on-accent.
        let label = w.labels().remove(0);
        let icons = w
            .window
            .read_with(&w.cx, |v, _| v.registry().borrow().icons().to_vec())
            .unwrap();
        let held: Vec<&DrawnIcon> = icons
            .iter()
            .filter(|i| label.bounds.contains(&i.bounds.center()))
            .collect();
        assert_eq!(held.len(), 1, "{id}: {held:?}");
        let on = strip_palette::tokens().on_accent;
        assert_eq!(held[0].color, Hsla::from(rgb(on)), "{id}");
    }
    assert!(
        accents.len() >= 2,
        "the accent follows the theme: {accents:?}"
    );
}

/// The label holds its icon inside the pill, 10 × 10, in the on-accent
/// colour, next to the pill's text.
fn holds_its_icon(icons: &[DrawnIcon], label: &Element) {
    let held: Vec<&DrawnIcon> = icons
        .iter()
        .filter(|i| label.bounds.contains(&i.bounds.center()))
        .collect();
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].icon, AppIcon::CoProducerBadge);
    assert_eq!(held[0].icon.role(), "app.co-producer");
    assert!(inside(held[0].bounds, label.bounds), "{held:?} {label:?}");
    assert_eq!(held[0].bounds.size, size(px(10.), px(10.)));
    let on = strip_palette::tokens().on_accent;
    assert_eq!(held[0].color, Hsla::from(rgb(on)));
}

#[gpui::test]
fn the_label_draws_the_icon(cx: &mut TestAppContext) {
    // On a track's header.
    let mut w = setup(cx, takes_fake());
    w.fake.set_co_producer(3, 30, true);
    w.relanes();
    let icons = w
        .window
        .read_with(&w.cx, |v, _| v.registry().borrow().icons().to_vec())
        .unwrap();
    holds_its_icon(&icons, &w.labels()[0]);
    // On a mixer strip.
    let f = mixer_fake();
    f.set_strip_co_producer(2, true);
    let mut s = mixer_support::setup(cx, f);
    let label = s.element("image", &spoken());
    let icons = s
        .window
        .read_with(&s.cx, |v, _| v.registry().borrow().icons().to_vec())
        .unwrap();
    holds_its_icon(&icons, &label);
}

/// A VCA's column carries the edge and the full pill on its kind line.
#[gpui::test]
fn a_co_producer_vca_has_the_edge_and_label(cx: &mut TestAppContext) {
    let f = groups_fake(vec![vca_row(9, "Drums", &[2, 3], -3.0)], vec![]);
    f.set_vca_co_producer(9, true);
    let mut s = mixer_support::setup(cx, f);
    let edge = s.element("image", EDGE_LABEL);
    assert_eq!(f32::from(edge.bounds.size.width), EDGE_WIDTH);
    let label = s.element("image", &spoken());
    assert_eq!(label.value.as_deref(), Some(TOOLTIP));
    let name = s.element("text", "VCA Drums");
    assert_eq!(
        f64::from(f32::from(name.bounds.size.width)),
        StripLayout::inner()
    );
    let kind = s.element("text", "VCA \u{b7} 2 members");
    assert!(inside(label.bounds, kind.bounds), "{label:?} {kind:?}");
    assert!(f32::from(label.bounds.size.width) > 2. * COMPACT_WIDTH);
    assert_eq!(
        edge.bounds.left(),
        name.bounds.left() - px(StripLayout::SIDE_PADDING as f32)
    );
    // The other strips carry none.
    assert_eq!(s.all("image", EDGE_LABEL).len(), 1);
}
