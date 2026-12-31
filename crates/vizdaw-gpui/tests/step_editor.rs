//! The Step Editor as drawn (step sequencer plan Task 11), over the real
//! core: every control and its command, steps to scale in time, states
//! that differ in shape, the playhead, the overview, the pane and a window
//! on one pattern, a crowded pattern, the row's dialogs and the themes.
//! [`paint`] makes the pictures.

use std::sync::Arc;

use gpui::{
    Bounds, Entity, HeadlessAppContext, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    Pixels, Point, TestAppContext, VisualTestContext, WindowHandle, point, px, size,
};
use vizdaw_app::editor::{DetailEditorKind, DetailSlot, EditorTarget, PaneView};
use vizdaw_app::step_editor::{LowerLane, StepFrame, frame};
use vizdaw_app::testing::{FakeSession, beat_row, demo_fake};
use vizdaw_app::{DocId, DocSession, DocumentModel, DocumentStore};
use vizdaw_ffi::Session;
use vizdaw_ffi::co_producer_fixture::{int, text};
use vizdaw_ffi::edit::{EditCommand, SequenceEdit};
use vizdaw_ffi::events::{EventRow, SegmentShapeRow, TempoPointRow};
use vizdaw_ffi::pattern::{PatternEdit, PatternRow, StepCell, StepSizeRow, StepValueRow};
use vizdaw_ffi::tracks::TrackKindRow;
use vizdaw_gpui::registry::Element;
use vizdaw_gpui::step_editor::{DrawnCell, HEADER, ROWS, STEPS};
use vizdaw_gpui::{AppState, DocumentWindow, RunCommand, WindowKind};

const BAR: i64 = 61_440;
const PANE: DetailSlot = DetailSlot::Pane;

/// A row to make: its name, note, step size and steps, as the mockup
/// writes them: `X` 118, `x` 84, `o` 52, a digit that many repeats at 92,
/// `.` off.
type RowSpec = (String, u8, StepSizeRow, String);

fn row(name: &str, note: u8, size: StepSizeRow, steps: &str) -> RowSpec {
    (name.into(), note, size, steps.into())
}

/// The mockup's beat.
fn verse() -> Vec<RowSpec> {
    use StepSizeRow::{QuarterT, Sixteenth};
    vec![
        row("Kick", 36, Sixteenth, "X.....x.X..x...."),
        row("Snare", 38, Sixteenth, "....X..o.o..X..o"),
        row("Closed Hat", 42, Sixteenth, "x.o.x.o.x.o.x.3o"),
        row("Open Hat", 46, Sixteenth, "..............x."),
        row("Rim", 37, QuarterT, "XxxXxx"),
        row("Low Conga", 64, Sixteenth, "X..x.xo.x.x."),
    ]
}

/// 32 rows, 64 steps and fewer, of every size.
fn crowded() -> Vec<RowSpec> {
    use StepSizeRow::*;
    let sizes = [
        Sixteenth,
        ThirtySecond,
        ThirtySecondT,
        Eighth,
        SixteenthT,
        Quarter,
        EighthT,
        QuarterT,
    ];
    (0..32usize)
        .map(|i| {
            let n = if i % 3 == 0 { 64 } else { 64 - i * 2 + 1 };
            let steps = (0..n)
                .map(|k| match (k * 7 + i * 5) % 11 {
                    0 => 'X',
                    3 => 'x',
                    6 => 'o',
                    8 if k % 4 == 0 => '3',
                    _ => '.',
                })
                .collect();
            (
                format!("Percussion {}", i + 1),
                35 + i as u8,
                sizes[i % 8],
                steps,
            )
        })
        .collect()
}

fn cell(c: char) -> StepCell {
    let (velocity, repeats) = match c {
        'X' => (118, 1),
        'x' => (84, 1),
        'o' => (52, 1),
        d if d.is_ascii_digit() => (92, d as u8 - b'0'),
        _ => (0, 1),
    };
    StepCell {
        velocity: velocity << 9,
        repeats,
    }
}

/// The real core with `rows` as a pattern of `bars` bars on a track.
struct Song {
    s: Arc<Session>,
    seq: u64,
    track: u64,
    region: u64,
}

impl Song {
    fn new(rows: &[RowSpec], bars: i64) -> Song {
        vizdaw_ffi::host::force_offline();
        let s = Session::new_demo().unwrap();
        let seq = s.snapshot().unwrap().sequences[0].id;
        let ids = || -> Vec<u64> { s.lanes(seq).unwrap().iter().map(|l| l.id).collect() };
        let before = ids();
        s.new_track(seq, TrackKindRow::Instrument, None).unwrap();
        let track = ids().into_iter().find(|l| !before.contains(l)).unwrap();
        s.edit(
            EditCommand::Sequence {
                edit: SequenceEdit::SetTempo {
                    seq,
                    tempo: vec![TempoPointRow {
                        tick: 0,
                        bpm: 96.,
                        shape: SegmentShapeRow::Hold,
                    }],
                },
            },
            None,
        )
        .unwrap();
        let args = vec![
            int("track", track),
            int("tick", 0),
            int("length", (bars * BAR) as u64),
            text("name", "Verse beat"),
        ];
        s.run_translated("pattern.create".into(), args).unwrap();
        let region = s.regions(seq, Some(track)).unwrap()[0].event;
        let song = Song {
            s,
            seq,
            track,
            region,
        };
        while song.read().rows.len() < rows.len() {
            let args = vec![int("region", region)];
            song.s
                .run_translated("pattern.add_row".into(), args)
                .unwrap();
        }
        for r in song.read().rows.iter().skip(rows.len()) {
            let args = vec![int("region", region), int("row", r.id)];
            song.s
                .run_translated("pattern.remove_row".into(), args)
                .unwrap();
        }
        // Two rows share no note: out of the way first, then in place.
        for (note, r) in (90u8..).zip(&song.read().rows) {
            song.pattern(PatternEdit::SetRow {
                region,
                row: r.id,
                name: None,
                note: Some(note),
                steps: None,
                size: None,
                hit_len: None,
                mute: None,
            });
        }
        for (at, (name, note, size, steps)) in song.read().rows.iter().zip(rows) {
            song.pattern(PatternEdit::SetRow {
                region,
                row: at.id,
                name: Some(name.clone()),
                note: Some(*note),
                steps: Some(steps.len() as u8),
                size: Some(*size),
                hit_len: None,
                mute: None,
            });
            song.pattern(PatternEdit::SetSteps {
                region,
                row: at.id,
                steps: (0u32..)
                    .zip(steps.chars())
                    .map(|(step, c)| StepValueRow {
                        step,
                        value: cell(c),
                    })
                    .collect(),
            });
        }
        song.pattern(PatternEdit::SetSwing { region, swing: 56 });
        song
    }

    fn pattern(&self, edit: PatternEdit) {
        self.s.edit(EditCommand::Pattern { edit }, None).unwrap();
    }

    fn read(&self) -> PatternRow {
        self.s.pattern(self.region).unwrap().unwrap()
    }

    fn json(&self) -> String {
        self.s.debug_document_json()
    }

    fn target(&self) -> EditorTarget {
        EditorTarget::Region {
            seq: self.seq,
            lane: self.track,
            region: self.region,
        }
    }

    fn store(&self) -> DocumentStore {
        store_of(self.s.clone())
    }
}

/// A store whose demo song is `song`.
fn store_of(song: Arc<dyn DocSession>) -> DocumentStore {
    DocumentStore::new(
        Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
        Box::new(move || Ok(song.clone())),
        Box::new(|_| Ok(Arc::new(demo_fake()))),
    )
}

/// `rows` in a scripted song, whose transport stands at `tick`: the real
/// one has a place in a sequence only once it has played.
fn at_tick(rows: &[RowSpec], bars: i64, tick: i64, playing: bool) -> (FakeSession, EditorTarget) {
    let song = Song::new(rows, bars);
    let fake = demo_fake();
    let mut region = beat_row(5, 0, bars);
    region.region_name = Some("Verse beat".into());
    region.pattern = Some(song.read());
    fake.set_events(3, 31, vec![region]);
    fake.set_transport(|t| {
        (t.tick, t.seq, t.playing) = (tick, Some(3), playing);
        // 96 beats a minute.
        t.ticks_per_second = 96. * BAR as f64 / 4. / 60.;
    });
    let target = EditorTarget::Region {
        seq: 3,
        lane: 31,
        region: 5,
    };
    (fake, target)
}

/// `target` open in the bottom pane, `height` high.
fn show(d: &mut DocumentModel, target: EditorTarget, height: f64) {
    d.select(Some(target.seq()));
    d.open_detail(target, None);
    d.update_layout(|l| {
        let p = l.views.current_mut();
        p.left.shown = false;
        p.right.shown = false;
        p.bottom.shown = true;
        p.bottom.view = PaneView::Editor;
        p.bottom.size = height;
    });
}

struct Setup {
    song: Song,
    app: Entity<AppState>,
    window: WindowHandle<DocumentWindow>,
    cx: VisualTestContext,
}

fn setup(cx: &mut TestAppContext, rows: &[RowSpec], bars: i64) -> Setup {
    let song = Song::new(rows, bars);
    let store = song.store();
    let (app, window) = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        (app, vizdaw_gpui::new_demo(cx).expect("a demo window"))
    });
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.simulate_resize(size(px(1100.), px(1000.)));
    vcx.run_until_parked();
    let mut s = Setup {
        song,
        app,
        window,
        cx: vcx,
    };
    let target = s.song.target();
    s.update_model(|d| show(d, target, 760.));
    assert_eq!(s.model(|d| d.detail_kind_name()), "step_editor");
    s
}

fn verse_setup(cx: &mut TestAppContext) -> Setup {
    setup(cx, &verse(), 6)
}

impl Setup {
    fn doc(&self) -> DocId {
        self.window.read_with(&self.cx, |v, _| v.doc()).unwrap()
    }

    fn model<R>(&self, f: impl FnOnce(&DocumentModel) -> R) -> R {
        let doc = self.doc();
        self.app
            .read_with(&self.cx, |a, _| f(a.store.document(doc).unwrap()))
    }

    fn update_model(&mut self, f: impl FnOnce(&mut DocumentModel)) {
        let doc = self.doc();
        self.app.update(&mut self.cx, |a, cx| {
            a.store.with_document(doc, |d, _| f(d));
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn frame(&self) -> StepFrame {
        self.model(|d| frame(d, PANE)).expect("a pattern")
    }

    fn elements(&self) -> Vec<Element> {
        self.window
            .read_with(&self.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
    }

    fn find(&self, role: &str, label: &str) -> Option<Element> {
        self.elements()
            .into_iter()
            .find(|e| e.role == role && e.label == label)
    }

    fn element(&self, role: &str, label: &str) -> Element {
        self.find(role, label)
            .unwrap_or_else(|| panic!("no {role} {label:?} in {:#?}", self.elements()))
    }

    /// The elements inside the editor.
    fn inside(&self) -> Vec<Element> {
        let g = self.element("group", vizdaw_gpui::step_editor::GROUP);
        let all = self.elements().into_iter();
        all.filter(|e| e.path.len() > g.path.len() && e.path.starts_with(&g.path))
            .collect()
    }

    fn press(&mut self, at: Point<Pixels>, button: MouseButton, clicks: usize) {
        self.cx.simulate_event(MouseDownEvent {
            position: at,
            modifiers: Modifiers::none(),
            button,
            click_count: clicks,
            first_mouse: false,
        });
        self.cx.simulate_event(MouseUpEvent {
            position: at,
            modifiers: Modifiers::none(),
            button,
            click_count: clicks,
        });
        self.cx.run_until_parked();
    }

    fn click(&mut self, role: &str, label: &str) {
        let at = self.element(role, label).bounds.center();
        self.press(at, MouseButton::Left, 1);
    }

    fn drag(&mut self, path: &[Point<Pixels>]) {
        self.cx
            .simulate_mouse_down(path[0], MouseButton::Left, Modifiers::none());
        for p in &path[1..] {
            self.cx
                .simulate_mouse_move(*p, MouseButton::Left, Modifiers::none());
        }
        self.cx
            .simulate_mouse_up(*path.last().unwrap(), MouseButton::Left, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn cells(&self, row: usize) -> Vec<DrawnCell> {
        let id = self.frame().rows[row].id;
        let drawn = self
            .window
            .read_with(&self.cx, |v, _| v.step_editor().drawn())
            .unwrap();
        drawn.cells.into_iter().filter(|c| c.row == id).collect()
    }

    fn undo(&mut self) {
        self.update_model(|d| d.undo());
    }

    /// `act` is one undo step.
    fn one_step(&mut self, what: &str, act: impl FnOnce(&mut Setup)) {
        let before = self.song.json();
        act(self);
        assert_ne!(self.song.json(), before, "{what} changes the song");
        self.undo();
        assert_eq!(self.song.json(), before, "{what} is one undo step");
    }

    fn sheet(&self) -> Option<String> {
        self.window
            .read_with(&self.cx, |v, _| v.sheet_label())
            .unwrap()
    }
}

fn width(b: Bounds<Pixels>) -> f32 {
    f32::from(b.size.width)
}

#[gpui::test]
fn every_button_runs_its_command(cx: &mut TestAppContext) {
    let mut s = verse_setup(cx);
    let was = s.song.read();
    // A row's own buttons, on a row that is not the selected one.
    s.one_step("mute", |s| {
        s.click("checkbox", "Mute Snare");
        assert!(s.song.read().rows[1].mute);
        assert!(s.element("checkbox", "Mute Snare").selected);
    });
    s.one_step("more steps", |s| {
        s.click("button", "More steps in Rim");
        assert_eq!(s.song.read().rows[4].steps.len(), 7);
    });
    s.one_step("fewer steps", |s| {
        s.click("button", "Fewer steps in Low Conga");
        assert_eq!(s.song.read().rows[5].steps.len(), 11);
    });
    s.one_step("step size", |s| {
        s.click("menu", "Step size of Kick");
        s.click("menuitem", "1/8T");
        assert_eq!(s.song.read().rows[0].size, StepSizeRow::EighthT);
    });
    assert!(s.find("menuitem", "1/8T").is_none(), "the menu closed");
    // The bottom bar.
    s.one_step("less swing", |s| {
        s.click("button", "Less swing");
        assert_eq!(s.song.read().swing, 55);
    });
    s.one_step("more swing", |s| {
        s.click("button", "More swing");
        assert_eq!(s.song.read().swing, 57);
    });
    s.click("row", "Low Conga");
    let hits = s.frame().bottom.hits;
    s.click("button", "Fewer hits");
    s.click("button", "Fewer hits");
    s.click("button", "More hits");
    assert_eq!(s.frame().bottom.hits, hits - 1);
    s.one_step("spread", |s| {
        s.click("button", "Spread");
        let on = |r: &vizdaw_ffi::pattern::StepRowRow| {
            r.steps.iter().filter(|c| c.velocity > 0).count() as u32
        };
        assert_eq!(on(&s.song.read().rows[5]), hits - 1);
    });
    s.one_step("turn", |s| {
        s.click("button", "Turn");
        let now = s.song.read();
        assert_eq!(now.rows[5].steps[1], was.rows[5].steps[0]);
    });
    s.one_step("add row", |s| {
        s.click("button", "Add row");
        assert_eq!(s.song.read().rows.len(), 7);
    });
    s.click("radio", "Repeats");
    assert_eq!(s.frame().view.lower, LowerLane::Repeats);
    s.click("radio", "Repeats");
    assert_eq!(s.frame().view.lower, LowerLane::Repeats, "it is chosen");
    s.click("radio", "Velocity");
    assert_eq!(s.frame().view.lower, LowerLane::Velocity);
    s.one_step("convert", |s| {
        s.click("button", "Convert to notes");
        assert!(s.song.s.pattern(s.song.region).ok().flatten().is_none());
    });
}

/// What a row's head has no room for is in its menu.
#[gpui::test]
fn a_rows_menu_acts_on_that_row(cx: &mut TestAppContext) {
    let mut s = verse_setup(cx);
    let open = |s: &mut Setup, row: &str| {
        let at = s.element("row", row).bounds.center();
        s.press(at, MouseButton::Right, 1);
    };
    open(&mut s, "Snare");
    let titles: Vec<String> = s
        .elements()
        .into_iter()
        .filter(|e| e.role == "menuitem" && e.path.len() > 2)
        .map(|e| e.label)
        .collect();
    for title in ["Rename Row", "Change Note", "Hit Length", "Remove Row"] {
        assert!(titles.iter().any(|t| t == title), "{title} in {titles:?}");
    }
    s.one_step("remove", |s| {
        s.click("menuitem", "Remove Row");
        let names: Vec<String> = s.song.read().rows.into_iter().map(|r| r.name).collect();
        assert_eq!(
            names,
            ["Kick", "Closed Hat", "Open Hat", "Rim", "Low Conga"]
        );
    });
    open(&mut s, "Snare");
    s.one_step("move up", |s| {
        s.click("menuitem", "Move Row Up");
        assert_eq!(s.song.read().rows[0].name, "Snare");
    });
    open(&mut s, "Snare");
    s.keys("escape");
    assert!(
        s.find("menuitem", "Remove Row").is_none(),
        "Escape closes it"
    );
}

/// The title of the alert on the window, which has a sentence and goes.
fn refused(s: &mut Setup) -> String {
    let (title, sentence) = s.cx.pending_prompt().expect("an alert");
    assert!(!sentence.is_empty());
    s.cx.simulate_prompt_answer("OK");
    s.cx.run_until_parked();
    title
}

#[gpui::test]
fn the_rows_dialogs_change_the_row_they_opened_on(cx: &mut TestAppContext) {
    let mut s = verse_setup(cx);
    let run = |s: &mut Setup, id: &'static str| {
        s.cx.dispatch_action(RunCommand::new(id));
        s.cx.run_until_parked();
    };
    s.click("row", "Snare");
    let snare = s.frame().view.row;
    run(&mut s, "pattern.rename_row");
    assert_eq!(s.sheet().as_deref(), Some("Rename Row"));
    let field = s.element("textfield", "Row name");
    assert_eq!(field.value.as_deref(), Some("Snare"));
    // Co-Producer selects another row meanwhile.
    s.update_model(|d| {
        d.select_step_row(PANE, frame(d, PANE).unwrap().rows[0].id, None);
    });
    s.cx.simulate_input("Clap");
    s.keys("enter");
    let find = |s: &Setup| {
        let rows = s.song.read().rows;
        rows.into_iter().find(|r| r.id == snare).unwrap()
    };
    assert_eq!(find(&s).name, "Clap");
    assert_eq!(s.song.read().rows[0].name, "Kick");

    s.click("row", "Clap");
    run(&mut s, "pattern.change_note");
    assert_eq!(s.sheet().as_deref(), Some("Change Note"));
    s.cx.simulate_input("D#2");
    s.keys("enter");
    assert_eq!(find(&s).note, 39);
    run(&mut s, "pattern.change_note");
    s.cx.simulate_input("44");
    s.keys("enter");
    assert_eq!(find(&s).note, 44);
    run(&mut s, "pattern.change_note");
    s.cx.simulate_input("C4 E4");
    s.keys("enter");
    assert_eq!(find(&s).note, 44, "one note");
    assert_eq!(refused(&mut s), "Change Note");

    run(&mut s, "pattern.hit_length");
    assert_eq!(s.sheet().as_deref(), Some("Hit Length"));
    s.cx.simulate_input("30");
    s.keys("enter");
    assert_eq!(find(&s).hit_len, 30);
    run(&mut s, "pattern.hit_length");
    s.cx.simulate_input("0");
    s.keys("enter");
    assert_eq!(find(&s).hit_len, 30);
    assert_eq!(refused(&mut s), "Hit Length");
}

#[gpui::test]
fn every_control_has_a_name_and_a_state(cx: &mut TestAppContext) {
    let mut s = verse_setup(cx);
    s.click("checkbox", "Mute Snare");
    let all = s.inside();
    for e in &all {
        assert!(!e.label.trim().is_empty(), "{e:?}");
        assert!(e.enabled, "{e:?}");
    }
    // Two controls of one kind never share a name, but for the steps of
    // two later passes in one bar.
    for role in ["button", "checkbox", "menu", "radio", "row", "splitter"] {
        let mut names: Vec<&str> = all
            .iter()
            .filter(|e| e.role == role)
            .map(|e| e.label.as_str())
            .collect();
        names.sort_unstable();
        let count = names.len();
        names.dedup();
        assert_eq!(names.len(), count, "{role}: {names:?}");
        assert!(count > 0, "no {role}");
    }
    let value = |role: &str, label: &str| s.element(role, label).value.unwrap_or_default();
    assert_eq!(value("text", "Steps in Low Conga"), "12");
    assert_eq!(value("menu", "Step size of Rim"), "1/4T");
    assert_eq!(value("text", "Swing"), "56 %");
    assert_eq!(value("text", "Hits to spread"), "5 of 16");
    assert!(s.element("checkbox", "Mute Snare").selected);
    assert!(!s.element("checkbox", "Mute Kick").selected);
    assert!(s.element("radio", "Velocity").selected);
    assert!(!s.element("radio", "Repeats").selected);
    assert!(s.element("button", "Show bar 1").selected);
    assert!(!s.element("button", "Show bar 2").selected);
    let snare = value("row", "Snare");
    assert!(snare.contains("muted") && snare.contains("38"), "{snare}");
    // The steps.
    assert_eq!(value("gridcell", "Kick step 1, velocity 118"), "on");
    assert_eq!(value("gridcell", "Kick step 2, off"), "off");
    assert_eq!(value("gridcell", "Snare step 5, velocity 118"), "muted");
    let three = "Closed Hat step 15, velocity 92, 3 repeats";
    assert_eq!(value("gridcell", three), "on");
    let later = "Low Conga step 1, velocity 118, later pass";
    assert_eq!(value("gridcell", later), "on");
    assert_eq!(value("slider", "Velocity of Snare step 5"), "118");
    for text in ["Verse beat", "Rows meet every 3 bars", "96.0 BPM"] {
        s.element("text", text);
    }
}

#[gpui::test]
fn a_wider_step_is_drawn_wider(cx: &mut TestAppContext) {
    let s = verse_setup(cx);
    let sixteenths = s.cells(0);
    let triplets = s.cells(4);
    assert_eq!((sixteenths.len(), triplets.len()), (16, 6));
    let pitch = |c: &[DrawnCell]| f32::from(c[1].bounds.left() - c[0].bounds.left());
    let ratio = pitch(&triplets) / pitch(&sixteenths);
    assert!((ratio - 8. / 3.).abs() < 0.01, "{ratio}");
    assert!(width(triplets[0].bounds) > 2.5 * width(sixteenths[0].bounds));
    // Both rows end where the bar ends.
    let end = |c: &[DrawnCell]| f32::from(c.last().unwrap().bounds.right());
    assert!((end(&triplets) - end(&sixteenths)).abs() < 0.01);
}

#[gpui::test]
fn state_shows_without_colour(cx: &mut TestAppContext) {
    let mut s = verse_setup(cx);
    let hat = s.cells(2);
    let (on, off, three) = (&hat[0].look, &hat[1].look, &hat[14].look);
    assert_eq!((on.hits.len(), off.hits.len(), three.hits.len()), (1, 0, 3));
    assert!(on.ground && !on.dashed && !on.hollow);
    // Louder is higher.
    let height = |c: &DrawnCell| f32::from(c.look.hits[0].size.height);
    assert!(height(&hat[0]) > height(&hat[2]));
    // Repeats have space between them.
    assert!(three.hits[0].right() < three.hits[1].left());
    let conga = s.cells(5);
    assert!(!conga[11].look.dashed);
    let later = &conga[12].look;
    assert!(later.dashed && !later.ground && later.hits.len() == 1);
    assert!(conga[13].look.dashed && conga[13].look.hits.is_empty());
    // Muted: hits have no body.
    s.click("checkbox", "Mute Closed Hat");
    let muted = s.cells(2);
    assert!(muted[0].look.hollow && muted[0].look.hits.len() == 1);
    assert_ne!(muted[0].look, hat[0].look);
    // The selected step has a line round it, in every pass.
    s.click("gridcell", "Low Conga step 1, velocity 118");
    let conga = s.cells(5);
    let selected: Vec<usize> = (0..16).filter(|i| conga[*i].look.selected).collect();
    assert_eq!(selected, [0, 12]);
}

/// The window on a scripted song, its transport read once.
fn setup_scripted(cx: &mut TestAppContext, fake: FakeSession, target: EditorTarget) -> Setup {
    let store = store_of(Arc::new(fake));
    let (app, window) = cx.update(|cx| {
        let app = vizdaw_gpui::install(store, cx);
        (app, vizdaw_gpui::new_demo(cx).expect("a demo window"))
    });
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.simulate_resize(size(px(1100.), px(1000.)));
    let mut s = Setup {
        song: Song::new(&verse(), 6),
        app,
        window,
        cx: vcx,
    };
    s.update_model(|d| show(d, target, 760.));
    let doc = s.doc();
    s.app.update(&mut s.cx, |a, cx| {
        a.poll(doc);
        cx.notify();
    });
    s.cx.run_until_parked();
    s
}

fn over_the_line() -> Vec<RowSpec> {
    vec![row("Kick", 36, StepSizeRow::Quarter, "x..3")]
}

/// Two bars of `rows` from an eighth into bar 1, split off a longer
/// pattern a bar after its start.
fn split(rows: &[RowSpec]) -> EventRow {
    let mut region = beat_row(5, BAR / 8, 2);
    let mut pattern = Song::new(rows, 2).read();
    pattern.phase = BAR;
    region.pattern = Some(pattern);
    region
}

/// A step over a bar line is one hit: open at the line on both sides, and
/// its repeats divide the whole of it, each where it sounds. The pattern
/// is split, so no row has an end to drag.
#[gpui::test]
fn a_step_over_a_bar_line_goes_on(cx: &mut TestAppContext) {
    let rows = over_the_line();
    let (fake, target) = at_tick(&rows, 2, 0, false);
    fake.set_events(3, 31, vec![split(&rows)]);
    let mut s = setup_scripted(cx, fake, target);
    let drawn = |s: &Setup| {
        s.window
            .read_with(&s.cx, |v, _| v.step_editor().drawn())
            .unwrap()
    };
    let last = drawn(&s).cells.last().unwrap().clone();
    assert_eq!((last.step, last.look.open), (3, (false, true)));
    s.update_model(|d| d.show_step_bar(PANE, 1));
    let first = drawn(&s).cells[0].clone();
    assert_eq!((first.step, first.look.open), (3, (true, false)));
    // Half the step on each side: a repeat and a half. The first bar has
    // seven eighths, the second is whole, so widths are compared as parts
    // of the half step.
    assert_eq!((last.look.hits.len(), first.look.hits.len()), (2, 2));
    let parts = |c: &DrawnCell| -> Vec<f32> {
        let half = f32::from(c.bounds.size.width);
        let hits = c.look.hits.iter();
        hits.map(|b| f32::from(b.size.width) / half).collect()
    };
    let (a, b) = (parts(&last), parts(&first));
    assert!((a[0] - b[1]).abs() < 0.03, "{a:?} {b:?}");
    assert!((a[1] + b[0] - a[0]).abs() < 0.06, "{a:?} {b:?}");
    s.element("button", "More steps in Kick");
    assert!(s.find("splitter", "End of Kick").is_none());
}

#[gpui::test]
fn the_playhead_crosses_all_rows(cx: &mut TestAppContext) {
    let at = BAR / 4 + BAR / 8;
    let (fake, target) = at_tick(&verse(), 6, at, true);
    let s = &mut setup_scripted(cx, fake, target);
    let drawn = |s: &Setup| {
        s.window
            .read_with(&s.cx, |v, _| v.step_editor().drawn())
            .unwrap()
    };
    let now = drawn(s);
    let line = now.playhead.expect("a playhead");
    let steps = s.element("grid", STEPS).bounds;
    assert_eq!(line.top(), steps.top());
    assert_eq!(line.bottom(), steps.bottom(), "all six rows");
    // In the seventh sixteenth, at its start; the clock may run on for one
    // poll, a fifth of the step.
    let seventh = s.cells(0)[6].bounds;
    let past = f32::from(line.center().x - seventh.left()) / f32::from(seventh.size.width);
    assert!((-0.1..0.3).contains(&past), "{line:?} {past}");
    // Each row's step there has a ring while it sounds; one that is off
    // has none.
    let rings: Vec<(u64, u32)> = now
        .cells
        .iter()
        .filter(|c| c.look.ring)
        .map(|c| (c.row, c.step))
        .collect();
    let rows = s.frame().rows;
    let want = [(0, 6), (2, 6), (4, 2), (5, 6)].map(|(r, step): (usize, u32)| (rows[r].id, step));
    assert_eq!(rings, want);
    s.element("text", "96.0 BPM");
    // In another bar there is none.
    s.update_model(|d| d.show_step_bar(PANE, 2));
    assert_eq!(drawn(s).playhead, None);
}

#[gpui::test]
fn a_click_in_the_overview_shows_that_bar(cx: &mut TestAppContext) {
    let mut s = verse_setup(cx);
    assert_eq!(s.frame().bar.index, 0);
    let before = s.song.json();
    s.click("button", "Show bar 4");
    assert_eq!(s.frame().bar.index, 3);
    s.element("text", "4.1");
    assert!(s.element("button", "Show bar 4").selected);
    assert_eq!(s.song.json(), before, "it only looks");
    // At most one mark on a point.
    let marks = s
        .window
        .read_with(&s.cx, |v, _| v.step_editor().overview_marks())
        .unwrap();
    assert!(!marks.is_empty());
    let mut points: Vec<(i32, i32)> = marks
        .iter()
        .map(|m| {
            (
                f32::from(m.origin.x).floor() as i32,
                f32::from(m.origin.y).floor() as i32,
            )
        })
        .collect();
    points.sort_unstable();
    points.dedup();
    assert_eq!(points.len(), marks.len());
}

#[gpui::test]
fn a_drag_over_steps_paints_each_and_is_one_undo_step(cx: &mut TestAppContext) {
    let mut s = verse_setup(cx);
    let hat = s.cells(3);
    s.one_step("a stroke", |s| {
        // Two events for eight steps: the ones between count too.
        s.drag(&[hat[1].bounds.center(), hat[8].bounds.center()]);
        let on: Vec<bool> = s.song.read().rows[3]
            .steps
            .iter()
            .map(|c| c.velocity > 0)
            .collect();
        let want: Vec<bool> = (0..16).map(|i| (1..=8).contains(&i) || i == 14).collect();
        assert_eq!(on, want);
    });
    // Escape takes it back.
    let before = s.song.json();
    let from = hat[1].bounds.center();
    s.cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    s.cx.simulate_mouse_move(hat[5].bounds.center(), MouseButton::Left, Modifiers::none());
    s.keys("escape");
    s.cx.simulate_mouse_up(from, MouseButton::Left, Modifiers::none());
    s.cx.run_until_parked();
    assert_eq!(s.song.json(), before);
}

/// ⇧ turns an off step on and gives an on step one more repeat; the other
/// button does nothing to a step.
#[gpui::test]
fn a_shift_click_adds_a_repeat(cx: &mut TestAppContext) {
    let mut s = verse_setup(cx);
    let at = s.cells(3)[2].bounds.center();
    let step = |s: &Setup| {
        let cell = s.song.read().rows[3].steps[2];
        (cell.velocity > 0, cell.repeats)
    };
    for want in [(true, 1), (true, 2), (true, 3)] {
        s.one_step("a Shift-click", |s| {
            s.cx.simulate_click(at, Modifiers::shift());
            s.cx.run_until_parked();
            assert_eq!(step(s), want);
        });
        s.update_model(|d| {
            d.redo();
        });
    }
    let before = s.song.json();
    s.cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    s.cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    s.cx.run_until_parked();
    assert_eq!(s.song.json(), before);
}

#[gpui::test]
fn the_lower_lane_and_a_rows_end_drag(cx: &mut TestAppContext) {
    let mut s = verse_setup(cx);
    s.click("row", "Kick");
    let lane = s.element("group", vizdaw_gpui::step_editor::LANE).bounds;
    let kick = s.cells(0);
    let x = kick[0].bounds.center().x;
    s.one_step("a velocity", |s| {
        s.drag(&[
            point(x, lane.top() + px(40.)),
            point(x, lane.bottom() - px(6. + 32.)),
        ]);
        let v = s.song.read().rows[0].steps[0].velocity >> 9;
        assert!((62..=66).contains(&v), "{v}");
    });
    let end = s.element("splitter", "End of Kick").bounds.center();
    s.one_step("a row's end", |s| {
        s.drag(&[end, point(kick[12].bounds.left(), end.y)]);
        assert_eq!(s.song.read().rows[0].steps.len(), 12);
    });
}

#[gpui::test]
fn pane_and_window_show_the_same_change(cx: &mut TestAppContext) {
    let mut s = verse_setup(cx);
    s.cx.dispatch_action(RunCommand::new("editors.step_editor_window"));
    s.cx.run_until_parked();
    let torn = s.app.read_with(&s.cx, |a, _| {
        a.windows()
            .iter()
            .find_map(|w| match w.kind {
                WindowKind::Editor(_) => w.document_window(),
                _ => None,
            })
            .expect("a window")
    });
    let mut other = VisualTestContext::from_window(torn.into(), &s.cx);
    other.simulate_resize(size(px(1100.), px(760.)));
    other.run_until_parked();
    let named = |cx: &VisualTestContext, w: &WindowHandle<DocumentWindow>, label: &str| {
        let all = w.read_with(cx, |v, _| v.registry().borrow().elements().to_vec());
        let mut all = all.unwrap().into_iter();
        all.find(|e| e.role == "gridcell" && e.label == label)
    };
    let (off, on) = ("Kick step 2, off", "Kick step 2, velocity 100");
    // Changed in the window.
    let at = named(&other, &torn, off).expect("the step").bounds.center();
    other.simulate_click(at, Modifiers::none());
    s.cx.run_until_parked();
    assert!(named(&s.cx, &s.window, on).is_some());
    assert!(named(&other, &torn, on).is_some());
    // Undone in the pane's window.
    s.cx.dispatch_action(RunCommand::new("edit.undo"));
    s.cx.run_until_parked();
    assert!(named(&s.cx, &s.window, off).is_some());
    assert!(named(&other, &torn, off).is_some());
    // And the other way.
    s.click("gridcell", off);
    assert!(named(&other, &torn, on).is_some());
    other.dispatch_action(RunCommand::new("edit.undo"));
    other.run_until_parked();
    assert!(named(&s.cx, &s.window, off).is_some());
}

#[gpui::test]
fn thirty_two_rows_scroll_and_the_header_stays(cx: &mut TestAppContext) {
    let mut s = setup(cx, &crowded(), 4);
    assert_eq!(s.frame().rows.len(), 32);
    let (header, ruler) = (
        s.element("group", HEADER).bounds,
        s.element("text", "1.1").bounds,
    );
    let first = s.element("row", "Percussion 1").bounds;
    let rows = s.element("group", ROWS).bounds;
    s.cx.simulate_event(gpui::ScrollEvent {
        position: rows.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-300.))),
        ..Default::default()
    });
    s.cx.run_until_parked();
    let moved = s.element("row", "Percussion 1").bounds;
    assert_eq!(first.top() - moved.top(), px(300.));
    assert_eq!(s.element("group", HEADER).bounds, header);
    assert_eq!(s.element("text", "1.1").bounds, ruler);
    assert_eq!(s.element("group", ROWS).bounds, rows);
    // The heads and the steps scroll as one.
    let cells = s.cells(8);
    let head = s.element("row", "Percussion 9").bounds;
    assert!(head.contains(&point(head.center().x, cells[0].bounds.center().y)));
    // A command that selects a row out of view brings it into view.
    for _ in 0..31 {
        s.cx.dispatch_action(RunCommand::new("pattern.next_row"));
    }
    s.cx.run_until_parked();
    let last = s.element("row", "Percussion 32").bounds;
    assert!(last.top() >= rows.top() && last.bottom() <= rows.bottom());
}

/// In a small pane the rows keep their place; what has no room follows
/// them when they are scrolled.
#[gpui::test]
fn the_smallest_pane_loses_nothing(cx: &mut TestAppContext) {
    let mut s = verse_setup(cx);
    s.cx.simulate_resize(size(px(420.), px(700.)));
    s.update_model(|d| d.update_layout(|l| l.views.current_mut().bottom.size = 120.));
    s.cx.run_until_parked();
    let g = s.element("group", vizdaw_gpui::step_editor::GROUP).bounds;
    for e in s.inside() {
        assert!(
            e.bounds.left() >= g.left() && e.bounds.right() <= g.right() + px(1.),
            "{} {:?} leaves {:?}",
            e.label,
            e.bounds,
            g
        );
    }
    let rows = s.element("group", ROWS).bounds;
    assert!(rows.size.height >= px(20.), "{rows:?}");
    for (role, label) in [
        ("button", "Spread"),
        ("button", "Convert to notes"),
        ("radio", "Repeats"),
        ("button", "Show bar 2"),
    ] {
        s.element(role, label);
    }
}

#[gpui::test]
fn an_editor_without_a_pattern_offers_one(cx: &mut TestAppContext) {
    let mut s = verse_setup(cx);
    let before: Vec<u64> = s.model(|d| d.lanes().iter().map(|l| l.id).collect());
    s.cx.dispatch_action(RunCommand::new("track.new_instrument"));
    s.cx.run_until_parked();
    let lane = s
        .model(|d| d.lanes().iter().map(|l| l.id).find(|l| !before.contains(l)))
        .expect("a track");
    let seq = s.song.seq;
    s.update_model(|d| {
        d.open_detail(
            EditorTarget::Lane { seq, lane },
            Some(DetailEditorKind::StepEditor),
        )
    });
    s.element("text", "No pattern here");
    s.click("button", "Create Pattern");
    assert_eq!(s.song.s.regions(seq, Some(lane)).unwrap().len(), 1);
    assert_ne!(s.frame().view.region, s.song.region);
}

#[gpui::test]
fn a_theme_change_redraws(cx: &mut TestAppContext) {
    let mut s = verse_setup(cx);
    let corner = |s: &Setup| {
        s.window
            .read_with(&s.cx, |v, _| v.step_editor().theme_drawn())
            .unwrap()
    };
    for theme in vizdaw_app::theme::themes() {
        s.app.update(&mut s.cx, |a, cx| a.set_theme(&theme.id, cx));
        s.cx.run_until_parked();
        assert_eq!(corner(&s).as_deref(), Some(theme.id.as_str()));
        // The texts take the theme's case; the names do not.
        s.element("button", "Convert to notes");
    }
}

#[gpui::test]
fn the_pictures_paint(_: &mut TestAppContext) {
    paint(Arc::new(gpui::NoopTextSystem::new()), |_, _| ());
}

/// The region with its Snare muted.
fn with_muted(rows: &[RowSpec], bars: i64) -> EventRow {
    let mut region = beat_row(5, 0, bars);
    region.region_name = Some("Verse beat".into());
    let mut p = Song::new(rows, bars).read();
    p.rows[1].mute = true;
    region.pattern = Some(p);
    region
}

/// Draws the editor in each theme with the typefaces of `text`, and gives
/// each picture with its name to `keep`: the mockup's beat, a crowded
/// pattern and the smallest pane.
pub fn paint(text: Arc<dyn gpui::PlatformTextSystem>, keep: impl Fn(&str, &image::RgbaImage)) {
    // The window's width and height, and the pane's height.
    let scenes = [
        ("verse", verse(), 6, (1072., 990.), 720.),
        ("crowded", crowded(), 8, (1072., 990.), 720.),
        ("states", verse(), 6, (1072., 990.), 720.),
        ("cut", over_the_line(), 2, (1072., 700.), 420.),
        ("default", verse(), 6, (1072., 700.), 260.),
        ("smallest", verse(), 6, (420., 600.), 120.),
    ];
    for (name, rows, bars, (w, h), pane) in scenes {
        // In bar 1, half way through the first step of beat 3.
        let (fake, target) = at_tick(&rows, bars, BAR / 2 + BAR / 32, true);
        if name == "cut" {
            fake.set_events(3, 31, vec![split(&rows)]);
        }
        if name == "states" {
            fake.set_events(3, 31, vec![with_muted(&rows, bars)]);
        }
        let mut cx = HeadlessAppContext::with_platform(text.clone(), Arc::new(()), || {
            Ok(gpui_platform::current_headless_renderer().ok().flatten())
        });
        let store = store_of(Arc::new(fake));
        let (app, window) = cx.update(|cx| {
            let app = vizdaw_gpui::install(store, cx);
            (app, vizdaw_gpui::new_demo(cx).expect("a demo window"))
        });
        cx.run_until_parked();
        cx.update(|cx| {
            // Not through the view: a new size updates it.
            gpui::AnyWindowHandle::from(window).update(cx, |_, window, cx| {
                window.resize(size(px(w), px(h)));
                window.bounds_changed(cx);
            })
        })
        .unwrap();
        cx.update(|cx| {
            let doc = window.read_with(cx, |v, _| v.doc()).unwrap();
            app.update(cx, |a, cx| {
                a.store.with_document(doc, |d, _| {
                    show(d, target, pane);
                    let f = frame(d, PANE).unwrap();
                    let row = f.rows.get(5).unwrap_or(&f.rows[0]).id;
                    d.select_step_row(PANE, row, Some(0));
                });
                a.poll(doc);
                cx.notify();
            });
        });
        cx.run_until_parked();
        for theme in vizdaw_app::theme::themes() {
            if name != "verse" && !["eg13", "classic-light"].contains(&theme.id.as_str()) {
                continue;
            }
            let shot = cx.update(|cx| {
                app.update(cx, |a, cx| a.set_theme(&theme.id, cx));
                gpui::AnyWindowHandle::from(window)
                    .update(cx, |_, w, cx| {
                        vizdaw_gpui::legend::prepare(w);
                        // The first draw measures, the next lays out in it.
                        for _ in 0..3 {
                            w.refresh();
                            w.draw(cx).clear(cx);
                        }
                        w.render_to_image().ok()
                    })
                    .unwrap()
            });
            // No offscreen renderer here.
            let Some(image) = shot else { return };
            keep(&format!("{name}-{}", theme.id), &image);
        }
    }
}
