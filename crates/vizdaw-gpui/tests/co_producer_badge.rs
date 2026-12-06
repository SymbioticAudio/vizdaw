//! The Co-Producer badge on track headers and mixer strips (slice 10l
//! Task 10; README 348 and 350): an icon after the name of a track or
//! strip Co-Producer added, gone once the user makes it theirs.

mod mixer_support;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use gpui::{
    Bounds, Entity, Hsla, Modifiers, Pixels, TestAppContext, VisualTestContext, WindowHandle, px,
    rgb, size,
};
use vizdaw_app::app_icon::AppIcon;
use vizdaw_app::testing::{FakeSession, mixer_fake, takes_fake};
use vizdaw_app::{DocumentModel, DocumentStore};
use vizdaw_gpui::co_producer_badge::{LABEL, SIDE};
use vizdaw_gpui::registry::{DrawnIcon, Element};
use vizdaw_gpui::{AppState, DocumentWindow, strip_palette};

struct Win {
    fake: Arc<FakeSession>,
    app: Entity<AppState>,
    window: WindowHandle<DocumentWindow>,
    cx: VisualTestContext,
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
    }
}

impl Win {
    fn elements(&mut self) -> Vec<Element> {
        self.window
            .read_with(&self.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
    }

    fn badges(&mut self) -> Vec<Element> {
        self.elements()
            .into_iter()
            .filter(|e| e.role == "image" && e.label == LABEL)
            .collect()
    }

    /// The model reads the session's tracks again.
    fn relanes(&mut self) {
        let mut n = self.fake.snap();
        n.version += 1;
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

/// README 348: the header marks Co-Producer's track and no other.
#[gpui::test]
fn a_co_producer_track_shows_the_badge(cx: &mut TestAppContext) {
    let mut w = setup(cx, takes_fake());
    assert!(w.badges().is_empty());
    w.fake.set_co_producer(3, 30, true);
    w.relanes();
    let groove = w.row("Groove");
    let chords = w.row("Chords");
    let badges = w.badges();
    assert_eq!(badges.len(), 1, "{badges:#?}");
    let b = &badges[0];
    assert!(b.path.starts_with(&groove.path), "{b:?} in {groove:?}");
    assert!(inside(b.bounds, groove.bounds), "{b:?} in {groove:?}");
    assert!(!b.path.starts_with(&chords.path));
    assert_eq!(f32::from(b.bounds.size.width), SIDE);
    assert_eq!(f32::from(b.bounds.size.height), SIDE);
}

/// README 348: the strip's name row marks Co-Producer's strip only.
#[gpui::test]
fn a_co_producer_strip_shows_the_badge(cx: &mut TestAppContext) {
    let f = mixer_fake();
    f.set_strip_co_producer(2, true);
    let mut s = mixer_support::setup(cx, f);
    let badges: Vec<Element> = s
        .elements()
        .into_iter()
        .filter(|e| e.role == "image" && e.label == LABEL)
        .collect();
    assert_eq!(badges.len(), 1, "{badges:#?}");
    let name = s.element("text", "Bus 1");
    assert!(inside(badges[0].bounds, name.bounds), "{badges:?} {name:?}");
}

/// README 350: Make Mine clears the mark and the badge with it.
#[gpui::test]
fn make_mine_takes_the_badge_away(cx: &mut TestAppContext) {
    let mut w = setup(cx, takes_fake());
    w.fake.set_co_producer(3, 30, true);
    w.relanes();
    assert_eq!(w.badges().len(), 1);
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
    assert!(w.badges().is_empty());
}

/// Every theme draws it, in its accent, without a panic.
#[gpui::test]
fn the_badge_draws_in_every_theme(cx: &mut TestAppContext) {
    let mut w = setup(cx, takes_fake());
    w.fake.set_co_producer(3, 30, true);
    w.relanes();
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
        assert_eq!(w.badges().len(), 1, "{id}");
    }
}

/// `badge` holds its icon and nothing else: 12 × 12, in the accent.
fn holds_its_icon(icons: &[DrawnIcon], badge: &Element) {
    let held: Vec<&DrawnIcon> = icons
        .iter()
        .filter(|i| badge.bounds.contains(&i.bounds.center()))
        .collect();
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].icon, AppIcon::CoProducerBadge);
    assert_eq!(held[0].icon.role(), "app.co-producer");
    assert_eq!(held[0].bounds, badge.bounds);
    assert_eq!(held[0].bounds.size, size(px(12.), px(12.)));
    let accent = strip_palette::tokens().accent;
    assert_eq!(held[0].color, Hsla::from(rgb(accent)));
}

#[gpui::test]
fn the_badge_draws_the_icon(cx: &mut TestAppContext) {
    // On a track's header.
    let mut w = setup(cx, takes_fake());
    w.fake.set_co_producer(3, 30, true);
    w.relanes();
    let icons = w
        .window
        .read_with(&w.cx, |v, _| v.registry().borrow().icons().to_vec())
        .unwrap();
    holds_its_icon(&icons, &w.badges()[0]);
    // On a mixer strip.
    let f = mixer_fake();
    f.set_strip_co_producer(2, true);
    let mut s = mixer_support::setup(cx, f);
    let badge = s.element("image", LABEL);
    let icons = s
        .window
        .read_with(&s.cx, |v, _| v.registry().borrow().icons().to_vec())
        .unwrap();
    holds_its_icon(&icons, &badge);
}
