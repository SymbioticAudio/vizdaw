//! The arrangement bar's Blocks and Light menus (slice 10k Task 3): the
//! menu lists, a pick changing the layout, the rule re-reading the
//! blocks and Light drawing outlines only, each acting on its own
//! window's document. Driven through GPUI's test platform.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Entity, Modifiers, Pixels, Point, TestAppContext, VisualTestContext, WindowHandle, point, px,
};
use vizdaw_app::DocumentStore;
use vizdaw_app::editor::{BlockRuleSetting, LightMode};
use vizdaw_app::testing::{FakeSession, ScriptedWave, audio_fake, demo_fake};
use vizdaw_ffi::OverviewStateRow;
use vizdaw_ffi::blocks::{BlockKind, BlockRow, BlockRule};
use vizdaw_ffi::events::{EventKindRow, EventRow};
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::{AppState, DocumentWindow};

/// One bar of 4/4, in ticks.
const BAR: i64 = 61_440;
const RULER: f32 = 22.;

struct Setup {
    fake: Arc<FakeSession>,
    app: Entity<AppState>,
    window: WindowHandle<DocumentWindow>,
    cx: VisualTestContext,
}

fn setup(cx: &mut TestAppContext, fake: FakeSession) -> Setup {
    let fake = Arc::new(fake);
    let shared = fake.clone();
    let store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || Ok(shared.clone())),
        Box::new(|_| Ok(Arc::new(demo_fake()))),
    );
    let (app, window) = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        let window = vizdaw_gpui::new_demo(cx).expect("a demo window");
        (app, window)
    });
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.run_until_parked();
    Setup {
        fake,
        app,
        window,
        cx: vcx,
    }
}

/// The demo with loose notes 1 and 2 on Chords (31): the Blocks picker
/// shows only while a song has loose events (slice midi-regions Task 9).
fn with_loose() -> FakeSession {
    let f = demo_fake();
    f.set_events(
        3,
        31,
        vec![
            EventRow::blank(1, 0, EventKindRow::Note),
            EventRow::blank(2, BAR, EventKindRow::Note),
        ],
    );
    f
}

fn events_block(start: i64, end: i64, ids: &[u64]) -> BlockRow {
    BlockRow {
        start,
        end,
        kind: BlockKind::Events,
        events: ids.to_vec(),
        label: None,
        ref_seq: None,
        muted: false,
        region: None,
        loops: 1,
        name: None,
        pattern: false,
    }
}

impl Setup {
    fn elements(&mut self) -> Vec<Element> {
        self.window
            .read_with(&self.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
    }

    fn find(&mut self, role: &str, label: &str) -> Option<Element> {
        self.elements()
            .into_iter()
            .find(|e| e.role == role && e.label == label)
    }

    fn element(&mut self, role: &str, label: &str) -> Element {
        let all = self.elements();
        self.find(role, label)
            .unwrap_or_else(|| panic!("no {role} {label:?} in {all:#?}"))
    }

    fn value(&mut self, role: &str, label: &str) -> Option<String> {
        self.element(role, label).value
    }

    fn click(&mut self, role: &str, label: &str) {
        let at = self.element(role, label).bounds.center();
        self.cx.simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn items(&mut self) -> Vec<(String, bool)> {
        self.elements()
            .into_iter()
            .filter(|e| e.role == "menuitem")
            .map(|e| (e.label, e.selected))
            .collect()
    }

    fn at(&mut self, x: f32, y: f32) -> Point<Pixels> {
        let c = self.element("group", "Arrangement").bounds.origin;
        point(c.x + px(x), c.y + px(y))
    }

    fn doc(&self) -> vizdaw_app::DocId {
        self.window.read_with(&self.cx, |v, _| v.doc()).unwrap()
    }

    fn model<R>(&mut self, f: impl FnOnce(&vizdaw_app::DocumentModel) -> R) -> R {
        let doc = self.doc();
        self.app
            .read_with(&self.cx, |a, _| f(a.store.document(doc).unwrap()))
    }

    fn drew_light(&mut self) -> bool {
        self.window
            .read_with(&self.cx, |v, _| v.arrangement().drew_light())
            .unwrap()
    }

    fn redraw(&mut self, n: usize) {
        for _ in 0..n {
            self.window
                .update(&mut self.cx, |_, _, cx| cx.notify())
                .unwrap();
            self.cx.run_until_parked();
        }
    }

    fn drawn_waves(&mut self) -> usize {
        self.window
            .read_with(&self.cx, |v, _| v.arrangement().keep_drawn_waves())
            .unwrap();
        self.redraw(1);
        self.window
            .read_with(&self.cx, |v, _| v.arrangement().drawn_waves().len())
            .unwrap()
    }

    fn block_labels(&mut self) -> Vec<String> {
        let group = self.element("group", "Arrangement");
        self.elements()
            .into_iter()
            .filter(|e| e.path.len() == group.path.len() + 1 && e.path.starts_with(&group.path))
            .map(|e| e.label)
            .collect()
    }
}

#[gpui::test]
fn the_blocks_menu_lists_swifts_rules(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_loose());
    assert_eq!(
        s.value("menu", "Blocks").as_deref(),
        Some("Silence of 4 Beats")
    );
    assert!(s.find("menuitem", "1 Bar").is_none(), "closed");
    s.click("menu", "Blocks");
    let titles: Vec<String> = BlockRuleSetting::CHOICES
        .iter()
        .map(|c| c.title())
        .collect();
    let items = s.items();
    assert_eq!(
        items.iter().map(|(t, _)| t.clone()).collect::<Vec<_>>(),
        titles
    );
    assert_eq!(
        items
            .iter()
            .filter(|(_, on)| *on)
            .map(|(t, _)| t.as_str())
            .collect::<Vec<_>>(),
        ["Silence of 4 Beats"]
    );
    s.click("menuitem", "1 Bar");
    assert_eq!(
        s.model(|d| d.layout().block_rule),
        BlockRuleSetting::FixedBars { bars: 1 }
    );
    assert!(s.items().is_empty(), "a pick closes the menu");
    assert_eq!(s.value("menu", "Blocks").as_deref(), Some("1 Bar"));
    assert_eq!(
        s.fake.block_rules().last(),
        Some(&BlockRule::FixedBars { bars: 1 })
    );
    // A click elsewhere closes an open menu (Light's backdrop takes it).
    s.click("menu", "Light");
    assert_eq!(s.items().len(), 3);
    s.click("menu", "Blocks");
    assert!(s.items().is_empty());
    s.click("menu", "Blocks");
    assert_eq!(s.items().len(), 8);
}

#[gpui::test]
fn a_rule_change_redraws_and_selects_the_new_blocks(cx: &mut TestAppContext) {
    let f = with_loose();
    f.set_blocks(3, 31, vec![events_block(0, 2 * BAR, &[1, 2])]);
    let mut s = setup(cx, f);
    assert_eq!(
        s.block_labels()
            .iter()
            .filter(|l| l.contains("Chords"))
            .count(),
        1
    );
    s.fake.set_blocks(
        3,
        31,
        vec![events_block(0, BAR, &[1]), events_block(BAR, 2 * BAR, &[2])],
    );
    s.click("menu", "Blocks");
    s.click("menuitem", "1 Bar");
    let chords: Vec<String> = s
        .block_labels()
        .into_iter()
        .filter(|l| l.contains("Chords"))
        .collect();
    assert_eq!(
        chords,
        [
            "Block on Chords, bar 1, 1 event",
            "Block on Chords, bar 2, 1 event"
        ]
    );
    let at = s.at(50., RULER + 48. + 24.);
    s.cx.simulate_click(at, Modifiers::none());
    s.cx.run_until_parked();
    assert_eq!(s.model(|d| d.selection().events.clone()), vec![1]);
}

fn with_waves() -> FakeSession {
    let f = audio_fake();
    f.set_blocks(3, 30, vec![events_block(0, 2 * BAR, &[71, 72, 73])]);
    for id in [71, 72, 73] {
        f.set_region_waveform(
            id,
            ScriptedWave {
                state: OverviewStateRow::Ready,
                channels: 1,
                min: -0.5,
                max: 0.5,
            },
        );
    }
    f
}

#[gpui::test]
fn the_light_menu_sets_the_drawing(cx: &mut TestAppContext) {
    let mut s = setup(cx, with_waves());
    assert_eq!(s.value("menu", "Light").as_deref(), Some("Automatic"));
    s.click("menu", "Light");
    assert_eq!(
        s.items(),
        [
            ("Automatic".to_string(), true),
            ("On".to_string(), false),
            ("Off".to_string(), false)
        ]
    );
    s.click("menuitem", "Off");
    assert_eq!(s.model(|d| d.layout().light_mode), LightMode::Off);
    // The waveforms are read after the first frame, held by the next.
    s.fake.set_idle_overviews_changed();
    s.cx.executor().advance_clock(Duration::from_millis(300));
    s.cx.run_until_parked();
    s.redraw(2);
    assert!(!s.drew_light());
    assert!(s.drawn_waves() > 0, "the regions' waves draw");
    let blocks = s.block_labels();
    s.click("menu", "Light");
    s.click("menuitem", "On");
    assert_eq!(s.value("menu", "Light").as_deref(), Some("On"));
    s.redraw(2);
    assert!(s.drew_light());
    assert_eq!(s.drawn_waves(), 0, "light draws no waveforms");
    assert_eq!(s.block_labels(), blocks, "the tree still lists them");
    s.click("menu", "Light");
    s.click("menuitem", "Off");
    s.redraw(2);
    assert!(!s.drew_light());
}

#[gpui::test]
fn light_counts_the_visible_blocks(cx: &mut TestAppContext) {
    let f = demo_fake();
    // One bar long each, every half bar: the widest zoom (a bar a point)
    // fits them all in the 1 018 point canvas.
    let many: Vec<BlockRow> = (0..1_501)
        .map(|i| events_block(i * BAR / 2, i * BAR / 2 + BAR, &[i as u64 + 1]))
        .collect();
    f.set_blocks(3, 31, many);
    let mut s = setup(cx, f);
    assert!(!s.drew_light(), "only a few show");
    s.window
        .update(&mut s.cx, |v, _, cx| v.zoom_by(1_000., cx))
        .unwrap();
    s.cx.run_until_parked();
    s.redraw(2);
    assert!(s.drew_light(), "1 501 blocks show");
    // The demo's few blocks never do.
    let mut s = setup(cx, demo_fake());
    s.window
        .update(&mut s.cx, |v, _, cx| v.zoom_by(1_000., cx))
        .unwrap();
    s.cx.run_until_parked();
    s.redraw(2);
    assert!(!s.drew_light());
}

#[gpui::test]
fn the_bar_menus_act_on_their_own_window(cx: &mut TestAppContext) {
    let mut a = setup(cx, with_loose());
    let other = cx
        .update(vizdaw_gpui::new_document)
        .expect("a second window");
    cx.run_until_parked();
    let b_doc = other.read_with(cx, |v, _| v.doc()).unwrap();
    let key = cx.update(|cx| {
        AppState::global(cx)
            .read(cx)
            .store
            .key_window()
            .map(|k| k.0)
    });
    assert_eq!(key, Some(b_doc), "B is the key window");
    a.click("menu", "Blocks");
    a.click("menuitem", "8 Bars");
    a.click("menu", "Light");
    a.click("menuitem", "On");
    assert_eq!(
        a.model(|d| d.layout().block_rule),
        BlockRuleSetting::FixedBars { bars: 8 }
    );
    assert_eq!(a.model(|d| d.layout().light_mode), LightMode::On);
    let (rule, mode) = a.app.read_with(&a.cx, |s, _| {
        let l = s.store.document(b_doc).unwrap().layout();
        (l.block_rule, l.light_mode)
    });
    assert_eq!(rule, BlockRuleSetting::default());
    assert_eq!(mode, LightMode::Auto);
}
