//! The looper's panel (looper plan, Task 11): what `LooperPanel::of` makes
//! of the song and the loops, then the window over it, with a recorder in
//! place of the commands. The last test draws it in all six themes.

mod mixer_support;

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyWindowHandle, HeadlessAppContext, Modifiers, MouseButton, TestAppContext, VisualTestContext,
    point, px,
};
use mixer_support::{Setup, setup};
use vizdaw_app::DocumentStore;
use vizdaw_app::looper::{
    BODY, Ink, LayerPeaks, LoopId, LoopState, LoopView, LooperCommand, LooperLive, LooperPanel,
    PEAKS, Press, RingShape,
};
use vizdaw_app::testing::{FakeSession, mixer_fake, slot_row};
use vizdaw_ffi::edit::MonitorModeRow;
use vizdaw_ffi::looper::{LooperInputRow, LooperLoopRow, LooperRow, LooperView};
use vizdaw_ffi::snapshot::PluginFormatTag;
use vizdaw_gpui::plugin_windows::{self, PluginWindowView};
use vizdaw_gpui::press_time::{KeyFacts, set_key_facts};
use vizdaw_gpui::registry::Element;

use core_model::looper::{LoopStopAt, LoopUnit};

const RATE: f64 = 48_000.;

// What is shown.

/// A new looper at 120 in 4/4 on a track that is heard.
fn row() -> LooperRow {
    let empty = LooperLoopRow {
        beats_per_bar: 4,
        ..LooperLoopRow::default()
    };
    LooperRow {
        loops: [empty.clone(), empty],
        take_turns: false,
        stop_at: LoopStopAt::Now,
        with_song: true,
        bpm: 120.,
        sample_rate: RATE,
        input: Some(LooperInputRow {
            seq: 1,
            lane: 5,
            monitoring: MonitorModeRow::Auto,
        }),
        not_hearing: false,
        own_strip: false,
        outputs: vec![],
    }
}

const NOTHING: LoopView = LoopView {
    state: LoopState::Empty,
    on: false,
    position: 0.,
    layers: 0,
    shown: 0,
    len_beats: None,
    frames: 0,
    bpm: 0.,
    offset_beats: 0.,
};

/// A loop of `beats` at 120 with `layers`, in `state`.
fn made(state: LoopState, beats: u32, layers: u16) -> LoopView {
    LoopView {
        state,
        on: true,
        layers,
        shown: layers,
        len_beats: Some(beats),
        frames: u64::from(beats) * 24_000,
        bpm: 120.,
        ..NOTHING
    }
}

/// Beats from one common start of two loops to the next, as the engine
/// counts them.
fn meet_beats(a: Option<u32>, b: Option<u32>) -> Option<u32> {
    let (a, b) = (a?, b?);
    (1..=a * b).find(|n| n % a == 0 && n % b == 0)
}

/// Both loops as the engine shows them.
fn live(one: LoopView, two: LoopView) -> LooperLive {
    LooperLive::from(LooperView {
        loops: [one, two],
        meet_beats: meet_beats(one.len_beats, two.len_beats),
        out_of_tempo: [false; 2],
        loading: [false; 2],
    })
}

fn meet(row: &LooperRow, one: LoopView, two: LoopView) -> String {
    LooperPanel::of(row, &live(one, two)).meet
}

#[test]
fn the_header_says_when_the_loops_meet() {
    use LoopState::{Playing, Recording};
    let r = row();
    assert_eq!(meet(&r, NOTHING, NOTHING), "No loops yet");
    let recording = LoopView {
        state: Recording,
        ..NOTHING
    };
    assert_eq!(meet(&r, recording, NOTHING), "No loops yet");
    let four = made(Playing, 4, 1);
    assert_eq!(meet(&r, four, NOTHING), "Ready");
    assert_eq!(meet(&r, four, made(Playing, 6, 1)), "Meet every 3 bars");
    assert_eq!(meet(&r, four, four), "Meet every 1 bar");
    let (two, five) = (made(Playing, 2, 1), made(Playing, 5, 1));
    assert_eq!(meet(&r, two, five), "Meet every 10 beats");
    // A halved loop is twice as long: the engine counts that.
    assert_eq!(meet(&r, two, made(Playing, 10, 1)), "Meet every 10 beats");
    assert_eq!(
        meet(&r, made(Playing, 8, 1), made(Playing, 6, 1)),
        "Meet every 6 bars"
    );
    let free = LoopView {
        len_beats: None,
        ..four
    };
    assert_eq!(meet(&r, four, free), "Free: not in step");
    let mut late = live(four, four);
    late.view.out_of_tempo = [true, false];
    late.view.meet_beats = None;
    assert_eq!(LooperPanel::of(&r, &late).meet, "Not in step");
    // Loops of different meters have no bar in common.
    let mut r = row();
    r.loops[1].beats_per_bar = 3;
    assert_eq!(meet(&r, four, made(Playing, 6, 1)), "Meet every 12 beats");
    assert_eq!(LooperPanel::of(&r, &live(four, four)).tempo, "120.0 BPM");
}

#[test]
fn a_card_says_its_state_and_what_a_press_does() {
    use LoopState::*;
    let r = row();
    let of = |r: &LooperRow, v| {
        let p = LooperPanel::of(r, &live(v, NOTHING));
        let c = &p.cards[0];
        (c.state, c.hint, c.ink)
    };
    let new = |state| LoopView { state, ..NOTHING };
    let played = |state| made(state, 4, 1);
    assert_eq!(of(&r, NOTHING), ("Empty", "Press to record", Ink::Dim));
    assert_eq!(
        of(&r, new(Waiting)),
        ("Waiting", "Press to cancel", Ink::Record)
    );
    assert_eq!(
        of(&r, new(Recording)),
        ("Recording", "Press to loop", Ink::Record)
    );
    assert_eq!(
        of(&r, new(Finishing)),
        ("Recording", "Finishing", Ink::Record)
    );
    assert_eq!(
        of(&r, played(Playing)),
        ("Playing", "Press to overdub", Ink::Lit)
    );
    assert_eq!(
        of(&r, played(Overdubbing)),
        ("Overdub", "Press to keep", Ink::Overdub)
    );
    assert_eq!(
        of(&r, played(Ending)),
        ("Playing", "Stops at loop end", Ink::Lit)
    );
    // Silent with the song, and on.
    assert_eq!(
        of(&r, played(Stopped)),
        ("Stopped", "Starts with song", Ink::Dim)
    );
    let off = LoopView {
        on: false,
        ..played(Stopped)
    };
    assert_eq!(of(&r, off), ("Stopped", "Press to play", Ink::Dim));
    let mut r = row();
    r.with_song = false;
    r.stop_at = LoopStopAt::Fade;
    assert_eq!(of(&r, played(Stopped)).1, "Press to play");
    assert_eq!(of(&r, played(Ending)).1, "Fading out");
}

#[test]
fn a_card_says_what_is_wrong_the_worst_first() {
    let (mut r, mut l) = (row(), live(made(LoopState::Playing, 4, 1), NOTHING));
    let notice = |r: &LooperRow, l: &LooperLive| LooperPanel::of(r, l).cards[0].notice.clone();
    assert_eq!(notice(&r, &l), None);
    l.view.out_of_tempo[0] = true;
    assert_eq!(notice(&r, &l).as_deref(), Some("Recorded at 120"));
    l.view.loops[0].bpm = 119.5;
    assert_eq!(notice(&r, &l).as_deref(), Some("Recorded at 119.5"));
    r.loops[0].full = true;
    assert_eq!(notice(&r, &l).as_deref(), Some("Full"));
    r.loops[0].missing = true;
    assert_eq!(notice(&r, &l).as_deref(), Some("Missing audio"));
    r.loops[0].file_error = Some("The disk is full.".into());
    assert_eq!(notice(&r, &l).as_deref(), Some("Not saved"));
    let p = LooperPanel::of(&r, &l);
    assert_eq!(
        p.message.as_deref(),
        Some("Loop 1 is not saved: The disk is full.")
    );
    assert_eq!(p.cards[1].notice, None);
}

#[test]
fn the_header_says_the_input_is_not_heard() {
    let mut r = row();
    let l = live(NOTHING, NOTHING);
    let of = |r: &LooperRow| {
        let p = LooperPanel::of(r, &l);
        (p.message, p.listen.is_some())
    };
    assert_eq!(of(&r), (None, false));
    r.own_strip = true;
    let own = "Put the looper on the input\u{2019}s own strip".to_owned();
    assert_eq!(of(&r), (Some(own), false));
    r.not_hearing = true;
    let deaf = Some("Not hearing the input".to_owned());
    assert_eq!(of(&r), (deaf.clone(), true));
    // Listening already: the button would change nothing.
    r.input.as_mut().unwrap().monitoring = MonitorModeRow::Input;
    assert_eq!(of(&r), (deaf, false));
}

#[test]
fn the_length_is_set_before_and_shown_after() {
    use LoopState::{Playing, Recording};
    let length = |r: &LooperRow, v: LoopView| {
        let c = LooperPanel::of(r, &live(v, NOTHING)).cards[0].clone();
        let units: Vec<bool> = c.units.items.iter().map(|u| u.enabled).collect();
        (c.length, units, c.shorter.enabled, c.longer.enabled)
    };
    let mut r = row();
    let all = vec![true; 3];
    assert_eq!(
        length(&r, NOTHING),
        ("Auto".into(), all.clone(), false, true)
    );
    r.loops[0].count = 1;
    assert_eq!(
        length(&r, NOTHING),
        ("1 bar".into(), all.clone(), true, true)
    );
    r.loops[0].unit = LoopUnit::Beats;
    r.loops[0].count = 32;
    assert_eq!(
        length(&r, NOTHING),
        ("32 beats".into(), all.clone(), true, false)
    );
    r.loops[0].unit = LoopUnit::Free;
    assert_eq!(length(&r, NOTHING), ("As played".into(), all, false, false));
    // Off once it is recorded, and while it is.
    let recording = LoopView {
        state: Recording,
        ..NOTHING
    };
    let free = vec![false, false, true];
    assert_eq!(
        length(&r, recording),
        ("As played".into(), free.clone(), false, false)
    );
    let played = LoopView {
        len_beats: None,
        frames: 100_800,
        ..made(Playing, 1, 1)
    };
    assert_eq!(length(&r, played), ("2.1 sec".into(), free, false, false));
    r.loops[0].unit = LoopUnit::Beats;
    let beats = vec![false, true, false];
    assert_eq!(
        length(&r, made(Playing, 4, 1)),
        ("4 beats".into(), beats, false, false)
    );
    r.loops[0].unit = LoopUnit::Bars;
    assert_eq!(length(&r, made(Playing, 12, 1)).0, "3 bars");
}

#[test]
fn the_buttons_follow_the_layers() {
    let of = |v: LoopView| {
        let c = LooperPanel::of(&row(), &live(v, NOTHING)).cards[0].clone();
        let on = [&c.undo, &c.redo, &c.reverse, &c.half, &c.to_track, &c.clear].map(|b| b.enabled);
        (c.layers, on, c.track_menu.len())
    };
    let playing = |layers, shown| LoopView {
        layers,
        shown,
        ..made(LoopState::Playing, 4, 1)
    };
    assert_eq!(of(NOTHING), ("0 layers".into(), [false; 6], 0));
    let recording = LoopView {
        state: LoopState::Recording,
        ..NOTHING
    };
    // A first pass can be cleared before it is a loop.
    let only_clear = [false, false, false, false, false, true];
    assert_eq!(of(recording), ("0 layers".into(), only_clear, 0));
    let one = [false, false, true, true, true, true];
    assert_eq!(of(playing(1, 1)), ("1 layer".into(), one, 0));
    let undone = [false, true, true, true, true, true];
    assert_eq!(of(playing(2, 1)), ("1 layer".into(), undone, 0));
    let middle = [true, true, true, true, true, true];
    assert_eq!(of(playing(3, 2)), ("2 layers".into(), middle, 2));
}

#[test]
fn a_loading_loop_has_its_controls_off() {
    let (mut r, mut l) = (row(), live(NOTHING, NOTHING));
    r.loops[0].shown = 2;
    r.loops[0].layers = 2;
    l.loading[0] = true;
    let p = LooperPanel::of(&r, &l);
    let c = &p.cards[0];
    assert_eq!((c.state, c.hint), ("Loading", ""));
    let mut all = vec![
        &c.press,
        &c.undo,
        &c.redo,
        &c.reverse,
        &c.half,
        &c.to_track,
        &c.clear,
        &c.shorter,
        &c.longer,
    ];
    all.extend(&c.units.items);
    assert!(all.iter().all(|b| !b.enabled), "{all:#?}");
    assert!(!c.level.enabled && c.track_menu.is_empty());
    assert!(p.cards[1].press.enabled && p.stop.enabled);
}

/// No device runs, so the engine knows nothing: the song's loop shows.
#[test]
fn a_loop_the_engine_has_not_taken_shows_stopped() {
    let mut r = without_engine();
    r.loops[0] = LooperLoopRow {
        beats: Some(8),
        half: true,
        layers: 3,
        shown: 2,
        ..r.loops[0].clone()
    };
    let p = LooperPanel::of(&r, &live(NOTHING, NOTHING));
    let c = &p.cards[0];
    assert_eq!((c.state, c.hint), ("Stopped", "Press to play"));
    assert_eq!((&*c.length, &*c.layers), ("4 bars", "2 layers"));
    assert!(c.redo.enabled && !c.units.items[1].enabled);
    assert_eq!(p.meet, "Ready");
}

/// No engine runs.
fn without_engine() -> LooperRow {
    LooperRow {
        sample_rate: 0.,
        ..row()
    }
}

/// A recorded loop of `beats` as the song has it.
fn recorded(beats: Option<u32>) -> LooperLoopRow {
    LooperLoopRow {
        beats_per_bar: 4,
        beats,
        layers: 1,
        shown: 1,
        ..LooperLoopRow::default()
    }
}

/// The engine works out when loops meet only once it has them both.
#[test]
fn loops_the_engine_does_not_have_yet_meet_as_the_song_says() {
    let nothing = live(NOTHING, NOTHING);
    let mut idle = without_engine();
    idle.loops = [recorded(Some(4)), recorded(Some(6))];
    assert_eq!(LooperPanel::of(&idle, &nothing).meet, "Meet every 3 bars");
    let mut r = LooperRow {
        sample_rate: RATE,
        ..idle.clone()
    };
    let mut loading = nothing.clone();
    loading.loading = [true; 2];
    assert_eq!(LooperPanel::of(&r, &loading).meet, "Meet every 3 bars");
    // One is there, the other still loads.
    loading.view.loops[0] = made(LoopState::Playing, 4, 1);
    loading.loading = [false, true];
    assert_eq!(LooperPanel::of(&r, &loading).meet, "Meet every 3 bars");
    // Half counts twice, and a free loop meets nothing.
    idle.loops[1].half = true;
    idle.loops[1].beats = Some(5);
    assert_eq!(LooperPanel::of(&idle, &nothing).meet, "Meet every 5 bars");
    r.loops[1] = recorded(None);
    loading.loading = [true; 2];
    assert_eq!(LooperPanel::of(&r, &loading).meet, "Free: not in step");
}

/// The engine clears at once, the song a moment later.
#[test]
fn a_cleared_loop_is_empty_before_the_song_knows() {
    let mut r = row();
    r.loops[0] = recorded(Some(4));
    let of = |r: &LooperRow, l: &LooperLive| {
        let p = LooperPanel::of(r, l);
        let c = &p.cards[0];
        let facts = (c.layers.clone(), c.clear.enabled, c.units.items[1].enabled);
        (c.state, c.hint, facts, p.meet)
    };
    let mut l = live(NOTHING, NOTHING);
    let empty = ("0 layers".to_owned(), false, true);
    assert_eq!(
        of(&r, &l),
        ("Empty", "Press to record", empty, "No loops yet".into())
    );
    // Not cleared: its files are gone, or it is still being made ready.
    r.loops[0].missing = true;
    assert_eq!(of(&r, &l).0, "Stopped");
    r.loops[0].missing = false;
    l.loading[0] = true;
    assert_eq!(of(&r, &l).0, "Loading");
}

/// The lines of `p`'s first card in `ink`, `width` wide.
fn lines(p: &LooperPanel, want: Ink, wide: f32) -> Vec<(usize, f32)> {
    let ring = p.cards[0].ring.iter();
    ring.filter_map(|s| match s {
        RingShape::Lines {
            lines,
            ink,
            width,
            alpha,
            ..
        } if (*ink, *width) == (want, wide) => Some((lines.len(), *alpha)),
        _ => None,
    })
    .collect()
}

/// The hand's angle, clockwise from the top in degrees.
fn hand(p: &LooperPanel) -> Option<f32> {
    p.cards[0].ring.iter().find_map(|s| match s {
        RingShape::Lines {
            lines, round: true, ..
        } => {
            let (x, y) = (lines[0][1].0 - 110., lines[0][1].1 - 110.);
            Some(x.atan2(-y).to_degrees().rem_euclid(360.).round())
        }
        _ => None,
    })
}

/// However many layers there are, the innermost ring keeps clear of the
/// words inside: their lower corners are 63 points from the middle.
#[test]
fn the_layers_leave_room_for_the_words() {
    for n in 1..=12 {
        let mut l = live(made(LoopState::Playing, 4, n), NOTHING);
        let loud: LayerPeaks = Arc::new([1.; PEAKS]);
        l.peaks[0] = vec![loud; n.into()];
        let p = LooperPanel::of(&row(), &l);
        let own = Ink::Loop(LoopId::One);
        assert_eq!(lines(&p, own, 2.2).len(), usize::from(n.min(4)));
        let ring = p.cards[0].ring.iter();
        let ends = ring.filter_map(|s| match s {
            RingShape::Lines { lines, ink, .. } if *ink == own => Some(lines),
            _ => None,
        });
        let near = ends
            .flatten()
            .map(|[from, _]| (from.0 - 110.).hypot(from.1 - 110.));
        let near = near.fold(f32::MAX, f32::min);
        assert!(near > 65., "{n} layers: {near}");
    }
}

#[test]
fn the_ring_has_beats_layers_and_a_hand() {
    let peaks: LayerPeaks = Arc::new([0.5; PEAKS]);
    let mut view = made(LoopState::Playing, 6, 5);
    view.position = 0.25;
    let mut l = live(view, NOTHING);
    l.peaks[0] = vec![peaks; 5];
    let mut r = row();
    let p = LooperPanel::of(&r, &l);
    let own = Ink::Loop(LoopId::One);
    assert_eq!(lines(&p, own, 2.2), vec![(PEAKS, 1.); 4], "at most four");
    assert_eq!(p.cards[0].layers, "5 layers");
    assert_eq!(lines(&p, Ink::Back, 3.), vec![(6, 1.)], "a mark a beat");
    assert_eq!(hand(&p), Some(90.));
    r.loops[0].reverse = true;
    assert_eq!(hand(&LooperPanel::of(&r, &l)), Some(270.), "backward");
    // Stopped layers are faint, and undone ones gone.
    l.view.loops[0].state = LoopState::Stopped;
    l.view.loops[0].shown = 2;
    let stopped = LooperPanel::of(&r, &l);
    assert_eq!(lines(&stopped, own, 2.2), vec![(PEAKS, 0.45); 2]);
    // Empty: a dashed rim, no hand, and the set beats.
    r.loops[0].count = 2;
    let empty = LooperPanel::of(&r, &live(NOTHING, NOTHING));
    assert_eq!(hand(&empty), None);
    assert_eq!(lines(&empty, Ink::Back, 3.), vec![(8, 1.)]);
    let dashed = |s: &RingShape| matches!(s, RingShape::Rim { dashed: true, .. });
    assert!(empty.cards[0].ring.iter().any(dashed));
    // Recording to an unknown end, the hand goes round every 8 seconds.
    r = row();
    let recording = LoopView {
        state: LoopState::Recording,
        frames: 96_000,
        ..NOTHING
    };
    assert_eq!(
        hand(&LooperPanel::of(&r, &live(recording, NOTHING))),
        Some(90.)
    );
}

#[test]
fn a_change_of_state_is_put_in_words() {
    let of = |one, two| LooperPanel::of(&row(), &live(one, two));
    let (playing, over) = (
        made(LoopState::Playing, 4, 1),
        made(LoopState::Overdubbing, 4, 1),
    );
    let before = of(playing, NOTHING);
    let moved = LoopView {
        position: 0.5,
        ..playing
    };
    assert_eq!(of(moved, NOTHING).news_since(&before), None);
    let after = of(over, NOTHING);
    assert_eq!(after.news_since(&before).as_deref(), Some("Loop 1 overdub"));
    let both = of(made(LoopState::Ending, 4, 1), over);
    assert_eq!(
        both.news_since(&before).as_deref(),
        Some("Loop 1 stops at loop end. Loop 2 overdub")
    );
    let mut full = row();
    full.loops[0].full = true;
    let full = LooperPanel::of(&full, &live(playing, NOTHING));
    assert_eq!(full.news_since(&before).as_deref(), Some("Loop 1: Full"));
    // What the panel says of the looper, when it is new.
    let mut deaf = row();
    deaf.not_hearing = true;
    let deaf = LooperPanel::of(&deaf, &live(over, NOTHING));
    assert_eq!(
        deaf.news_since(&before).as_deref(),
        Some("Loop 1 overdub. Not hearing the input")
    );
    assert_eq!(deaf.news_since(&deaf), None);
    assert_eq!(after.news_since(&deaf), None, "it hears again");
}

// The window.

/// Insert 10 is a looper that does `live`.
fn fake(row: LooperRow, live: LooperLive) -> FakeSession {
    let f = mixer_fake();
    let mut slot = slot_row(10, "Looper");
    slot.plugin.format = PluginFormatTag::Builtin;
    slot.plugin.id = "looper".into();
    f.edit_mixer(|m| m.strips[0].inserts = vec![slot]);
    f.set_looper(10, row, live);
    f
}

struct Win {
    s: Setup,
    handle: AnyWindowHandle,
    cx: VisualTestContext,
}

fn open(cx: &mut TestAppContext, row: LooperRow, live: LooperLive) -> Win {
    let mut s = setup(cx, fake(row, live));
    let doc = s.doc();
    let handle =
        s.cx.update(|_, cx| plugin_windows::show_plugin_window(doc, 10, cx).expect("a window"));
    s.cx.run_until_parked();
    let cx = VisualTestContext::from_window(handle, &s.cx.cx);
    // The test platform leaves a window at the size it was opened with.
    let (w, h) = vizdaw_app::looper::CONTENT;
    cx.simulate_resize(gpui::size(px(w as f32), px(h as f32)));
    let mut w = Win { s, handle, cx };
    w.sent();
    w
}

impl Win {
    fn elements(&mut self) -> Vec<Element> {
        let h = self.handle.downcast::<PluginWindowView>().unwrap();
        self.cx.run_until_parked();
        h.read_with(&self.cx, |v, _| v.registry().borrow().elements().to_vec())
            .unwrap()
    }

    fn element(&mut self, role: &str, label: &str) -> Element {
        let all = self.elements();
        let found = all.iter().find(|e| e.role == role && e.label == label);
        found
            .unwrap_or_else(|| panic!("no {role} {label:?} in {all:#?}"))
            .clone()
    }

    fn click(&mut self, role: &str, label: &str) {
        let at = self.element(role, label).bounds.center();
        self.cx.simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }

    /// As the app's timer runs it: outside every window.
    fn tick(&mut self) {
        self.cx.cx.update(plugin_windows::tick);
        self.cx.run_until_parked();
    }

    fn set(&mut self, row: LooperRow, live: LooperLive) {
        self.s.fake.set_looper(10, row, live);
        self.tick();
    }

    /// What the core was asked since the last look: "id name=value …" for
    /// a looper command, and the calls of an edit.
    fn sent(&mut self) -> Vec<String> {
        let calls = self.s.fake.calls();
        self.s.fake.clear_calls();
        let ours = ["looper.", "begin_edit", "end_edit"];
        let ours = |c: &String| ours.iter().any(|start| c.starts_with(start));
        calls.into_iter().filter(ours).collect()
    }

    /// The words of the alert that shows, which is then closed.
    fn alert(&mut self) -> Option<String> {
        self.cx.run_until_parked();
        let (_, words) = self.cx.pending_prompt()?;
        self.cx.simulate_prompt_answer("OK");
        self.cx.run_until_parked();
        Some(words)
    }

    /// A click on the control sends just `want`.
    fn sends(&mut self, role: &str, label: &str, want: &str) {
        self.click(role, label);
        assert_eq!(self.sent(), vec![want.to_owned()], "{role} {label}");
    }
}

/// Loop 1 has two layers and one undone; loop 2 is empty.
fn busy() -> (LooperRow, LooperLive) {
    let one = LoopView {
        layers: 3,
        shown: 2,
        ..made(LoopState::Playing, 4, 1)
    };
    (row(), live(one, NOTHING))
}

#[gpui::test]
fn every_control_runs_its_command(cx: &mut TestAppContext) {
    let (mut r, l) = busy();
    r.not_hearing = true;
    r.loops[1].count = 3;
    let mut w = open(cx, r, l);
    let row = |w: &mut Win, label: &str, want: &str| w.sends("button", label, want);
    row(&mut w, "Loop 1", "looper.loop_1 slot=10");
    row(&mut w, "Loop 2", "looper.loop_2 slot=10");
    row(&mut w, "Stop", "looper.stop slot=10");
    row(
        &mut w,
        "Undo Layer of Loop 1",
        "looper.undo_layer slot=10 loop=1",
    );
    row(
        &mut w,
        "Redo Layer of Loop 1",
        "looper.redo_layer slot=10 loop=1",
    );
    row(&mut w, "Clear Loop 1", "looper.clear slot=10 loop=1");
    w.sends(
        "checkbox",
        "Reverse Loop 1",
        "looper.reverse slot=10 loop=1",
    );
    w.sends(
        "checkbox",
        "Half Speed of Loop 1",
        "looper.half slot=10 loop=1",
    );
    row(
        &mut w,
        "Shorten Loop 2",
        "looper.set_length slot=10 loop=2 unit=bars count=2",
    );
    row(
        &mut w,
        "Lengthen Loop 2",
        "looper.set_length slot=10 loop=2 unit=bars count=4",
    );
    w.sends(
        "radio",
        "Loop 2 Beats",
        "looper.set_length slot=10 loop=2 unit=beats count=0",
    );
    let options = [
        ("Take Turns", "option=take_turns value=on"),
        ("Loop End", "option=stop_at value=loop_end"),
        ("Fade", "option=stop_at value=fade"),
        ("Off", "option=with_song value=off"),
    ];
    for (label, want) in options {
        w.sends("radio", label, &format!("looper.set_option slot=10 {want}"));
    }
    w.click("button", "Listen");
    assert_eq!(w.alert(), None);
    let heard = "run_translated(lane.set_monitor)".to_owned();
    let calls = w.s.fake.calls();
    assert!(calls.contains(&heard), "{calls:?}");
    w.s.fake.clear_calls();
    // The chosen one of a choice and what is off send nothing.
    for (role, label) in [
        ("radio", "Together"),
        ("radio", "Now"),
        ("radio", "On"),
        ("radio", "Loop 1 Bars"),
        ("radio", "Loop 1 Free"),
        ("button", "Lengthen Loop 1"),
        ("button", "Clear Loop 2"),
        ("checkbox", "Reverse Loop 2"),
    ] {
        w.click(role, label);
        assert_eq!(w.sent(), Vec::<String>::new(), "{label}");
    }
}

#[gpui::test]
fn to_track_asks_how_when_there_are_layers(cx: &mut TestAppContext) {
    let (r, mut l) = busy();
    l.view.loops[1] = made(LoopState::Playing, 6, 1);
    let mut w = open(cx, r, l);
    let sent = |loop_: u8, split: bool| {
        vec![format!(
            "looper.to_track slot=10 loop={loop_} split={split}"
        )]
    };
    w.click("button", "To Track: Loop 2");
    assert_eq!(w.sent(), sent(2, false));
    for (choice, split) in [("Mixed", false), ("One Track per Layer", true)] {
        w.click("button", "To Track: Loop 1");
        assert_eq!(w.sent(), Vec::<String>::new(), "it asks first");
        w.click("menuitem", choice);
        assert_eq!(w.sent(), sent(1, split), "{choice}");
    }
    assert_eq!(w.alert(), None);
}

#[gpui::test]
fn a_loop_is_pressed_when_the_button_goes_down(cx: &mut TestAppContext) {
    let (r, l) = busy();
    let mut w = open(cx, r, l);
    let at = w.element("button", "Loop 2").bounds.center();
    w.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    assert_eq!(w.sent(), vec!["looper.loop_2 slot=10"]);
    w.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    assert_eq!(w.sent(), Vec::<String>::new());
}

/// The app was busy before it saw the click: a ring and Stop count from the
/// click, Clear All from the end of the hold.
#[gpui::test]
fn a_click_counts_from_when_it_was_made(cx: &mut TestAppContext) {
    let (r, l) = busy();
    let mut w = open(cx, r, l);
    let age = 200_000_000;
    w.cx.update(|_, cx| {
        let facts = KeyFacts {
            age: Duration::from_nanos(age),
            repeat: None,
        };
        set_key_facts(move || facts, cx);
    });
    let left = MouseButton::Left;
    for (label, press) in [("Loop 1", Press::Loop(LoopId::One)), ("Stop", Press::Stop)] {
        let at = w.element("button", label).bounds.center();
        let before = vizdaw_ffi::clock::now_ns();
        w.cx.simulate_mouse_down(at, left, Modifiers::none());
        let after = vizdaw_ffi::clock::now_ns();
        let (slot, got, time) = *w.s.fake.looper_presses().last().unwrap();
        assert_eq!((slot, got), (10, press));
        // The two clocks are read a moment apart.
        let near = before - age - 1_000_000..=after - age + 1_000_000;
        assert!(near.contains(&time), "{label}: {time} is not in {near:?}");
        if press == Press::Stop {
            let before = vizdaw_ffi::clock::now_ns();
            w.wait(2_000);
            let (_, got, time) = *w.s.fake.looper_presses().last().unwrap();
            assert_eq!(got, Press::ClearAll);
            assert!(time + 1_000_000 >= before, "the hold ended now");
        }
        w.cx.simulate_mouse_up(at, left, Modifiers::none());
    }
}

const STOP: &str = "looper.stop slot=10";
const CLEAR_ALL: &str = "looper.clear_all slot=10";

impl Win {
    /// Presses Stop, which sends at once; where it is.
    fn press_stop(&mut self) -> gpui::Point<gpui::Pixels> {
        let at = self.element("button", "Stop").bounds.center();
        let (left, none) = (MouseButton::Left, Modifiers::none());
        self.cx.simulate_mouse_down(at, left, none);
        assert_eq!(self.sent(), vec![STOP], "sent at the press");
        at
    }

    fn wait(&mut self, ms: u64) {
        self.cx.executor().advance_clock(Duration::from_millis(ms));
        self.cx.run_until_parked();
    }

    fn release(&mut self, at: gpui::Point<gpui::Pixels>) {
        let (left, none) = (MouseButton::Left, Modifiers::none());
        self.cx.simulate_mouse_up(at, left, none);
    }

    fn drag_to(&mut self, at: gpui::Point<gpui::Pixels>) {
        let (left, none) = (MouseButton::Left, Modifiers::none());
        self.cx.simulate_mouse_move(at, left, none);
    }

    fn sent_nothing(&mut self, why: &str) {
        assert_eq!(self.sent(), Vec::<String>::new(), "{why}");
    }
}

#[gpui::test]
fn holding_stop_for_a_second_clears_both(cx: &mut TestAppContext) {
    let (r, l) = busy();
    let mut w = open(cx, r, l);
    let at = w.press_stop();
    w.wait(990);
    w.sent_nothing("not a second yet");
    w.wait(110);
    assert_eq!(w.sent(), vec![CLEAR_ALL]);
    w.release(at);
    w.wait(2_000);
    w.sent_nothing("letting go does nothing more");
    // Let go in time: only the stop.
    let at = w.press_stop();
    w.wait(600);
    w.release(at);
    w.wait(2_000);
    w.sent_nothing("let go in time");
}

#[gpui::test]
fn leaving_stop_ends_the_hold(cx: &mut TestAppContext) {
    let (r, l) = busy();
    let mut w = open(cx, r, l);
    let at = w.press_stop();
    w.wait(300);
    // Inside it still counts.
    w.drag_to(at + point(px(20.), px(0.)));
    w.wait(300);
    w.drag_to(at + point(px(300.), px(0.)));
    w.drag_to(at);
    w.wait(3_000);
    w.sent_nothing("coming back does not go on");
    w.release(at);
    w.sent_nothing("nor does letting go send");
    let at = w.press_stop();
    w.drag_to(at + point(px(20.), px(0.)));
    w.wait(1_100);
    assert_eq!(w.sent(), vec![CLEAR_ALL], "moving inside is a hold");
}

#[gpui::test]
fn losing_the_window_ends_the_hold(cx: &mut TestAppContext) {
    let (r, l) = busy();
    let mut w = open(cx, r, l);
    w.cx.update(|window, _| window.activate_window());
    w.cx.run_until_parked();
    w.press_stop();
    w.wait(300);
    w.cx.deactivate_window();
    w.cx.update(|window, _| window.activate_window());
    w.wait(3_000);
    w.sent_nothing("the window was away");
}

#[gpui::test]
fn losing_the_panel_ends_the_hold(cx: &mut TestAppContext) {
    let (r, l) = busy();
    let mut w = open(cx, r.clone(), l.clone());
    w.press_stop();
    w.wait(300);
    w.s.fake.forget_looper(10);
    w.tick();
    w.set(r, l);
    w.wait(3_000);
    w.sent_nothing("the panel was away");
}

/// A short click while the app stalls: its release waits, and the second
/// is over before it is seen.
#[gpui::test]
fn a_stall_during_a_click_clears_nothing(cx: &mut TestAppContext) {
    let (r, l) = busy();
    let mut w = open(cx, r, l);
    let at = w.press_stop();
    // The clock jumps, and what waits for it runs before the release.
    let clock = w.cx.dispatcher.scheduler().clock();
    clock.advance(Duration::from_secs(3));
    w.cx.run_until_parked();
    w.sent_nothing("no clear before the release is seen");
    // A second stall right after it.
    clock.advance(Duration::from_secs(3));
    w.cx.run_until_parked();
    w.sent_nothing("nor after another stall");
    w.release(at);
    w.wait(3_000);
    w.sent_nothing("it was a click");
    // Held through a stall, it clears once the app runs again.
    w.press_stop();
    clock.advance(Duration::from_secs(3));
    w.cx.run_until_parked();
    w.wait(100);
    assert_eq!(w.sent(), vec![CLEAR_ALL]);
}

#[gpui::test]
fn a_ring_is_pressed_only_inside_its_circle(cx: &mut TestAppContext) {
    let (r, l) = busy();
    let mut w = open(cx, r, l);
    let b = w.element("button", "Loop 1").bounds;
    let corner = b.origin + point(px(12.), px(12.));
    w.cx.simulate_click(corner, Modifiers::none());
    w.sent_nothing("the square's corner");
    let edge = point(b.center().x, b.top() + px(6.));
    w.cx.simulate_click(edge, Modifiers::none());
    assert_eq!(w.sent(), vec!["looper.loop_1 slot=10"]);
}

/// The header cuts a long message off; its help has it all.
#[gpui::test]
fn a_long_message_has_help(cx: &mut TestAppContext) {
    let (mut r, l) = busy();
    r.loops[0].file_error = Some("The disk is full. ".repeat(20));
    let mut w = open(cx, r.clone(), l);
    let text = LooperPanel::of(&r, &live(NOTHING, NOTHING))
        .message
        .unwrap();
    let b = w.element("text", &text).bounds;
    assert!(b.right() <= px(BODY.0 as f32), "{b:?}");
    w.cx.simulate_mouse_move(b.center(), None, Modifiers::none());
    let quads = |w: &mut Win| w.cx.update(|window, _| window.painted_quads().len());
    let before = quads(&mut w);
    w.wait(1_000);
    assert!(quads(&mut w) > before, "no help shown");
}

/// How often `n` was told to draw again.
fn counted<T: 'static>(w: &mut Win, of: &gpui::Entity<T>) -> Rc<std::cell::Cell<usize>> {
    let n = Rc::new(std::cell::Cell::new(0));
    let seen = n.clone();
    w.cx.update(|_, cx| {
        cx.observe(of, move |_, _| seen.set(seen.get() + 1))
            .detach();
    });
    n
}

#[gpui::test]
fn a_looper_that_moves_redraws_only_its_window(cx: &mut TestAppContext) {
    let (r, mut l) = busy();
    let mut w = open(cx, r.clone(), l.clone());
    let app = w.s.app.clone();
    let all = counted(&mut w, &app);
    l.view.loops[0].state = LoopState::Overdubbing;
    w.set(r, l);
    let value = w.element("button", "Loop 1").value.unwrap();
    assert!(value.starts_with("Overdub"), "{value}");
    assert_eq!(all.get(), 0, "the whole app was told");
}

#[gpui::test]
fn a_peak_that_is_no_number_does_not_redraw_for_ever(cx: &mut TestAppContext) {
    let (r, mut l) = busy();
    let mut peaks = [0.5; PEAKS];
    peaks[3] = f32::NAN;
    l.peaks[0] = vec![Arc::new(peaks)];
    let mut w = open(cx, r.clone(), l.clone());
    let h = w.handle.downcast::<PluginWindowView>().unwrap();
    let view = h.entity(&w.cx).unwrap();
    // As new as each tick reads them.
    l.peaks[0] = vec![Arc::new(peaks)];
    w.set(r, l);
    w.cx.run_until_parked();
    let n = counted(&mut w, &view);
    let app = w.s.app.clone();
    let all = counted(&mut w, &app);
    for _ in 0..3 {
        w.tick();
    }
    assert_eq!((n.get(), all.get()), (0, 0));
}

#[gpui::test]
fn the_levels_track_has_the_themes_corners(cx: &mut TestAppContext) {
    let (r, l) = busy();
    let mut w = open(cx, r, l);
    for (theme, round) in [("flat", false), ("studio-dark", true)] {
        let app = w.s.app.clone();
        app.update(&mut w.cx, |a, cx| a.set_theme(theme, cx));
        let b = w.element("slider", "Loop 1 Level").bounds;
        let radii: Vec<f32> = w.cx.update(|window, _| {
            let scale = window.scale_factor();
            let quads = window.painted_quads();
            let tracks = quads.iter().filter(|q| {
                let (y, h) = (q.bounds.origin.y.as_f32(), q.bounds.size.height.as_f32());
                let x = q.bounds.origin.x.as_f32();
                h == 4. * scale
                    && x >= b.left().as_f32() * scale
                    && x < b.right().as_f32() * scale
                    && y > f32::from(b.top()) * scale
                    && y < f32::from(b.bottom()) * scale
            });
            tracks.map(|q| q.corner_radii.top_left.as_f32()).collect()
        });
        // A rounded shape is painted in pieces, its middle a square one.
        assert!(!radii.is_empty());
        assert_eq!(radii.iter().any(|r| *r > 0.), round, "{theme}: {radii:?}");
    }
}

#[gpui::test]
fn a_level_drags_resets_and_steps(cx: &mut TestAppContext) {
    let (r, l) = busy();
    let mut w = open(cx, r, l);
    let level = w.element("slider", "Loop 1 Level");
    assert_eq!(level.value.as_deref(), Some("0.0 dB"));
    let b = level.bounds;
    let left = point(b.left() + px(1.), b.center().y);
    let right = point(b.right() - px(1.), b.center().y);
    w.cx.simulate_mouse_down(left, MouseButton::Left, Modifiers::none());
    w.cx.simulate_mouse_move(right, MouseButton::Left, Modifiers::none());
    // The song has not followed yet; the slider has.
    let shown = w.element("slider", "Loop 1 Level").value;
    assert_eq!(shown.as_deref(), Some("+12.0 dB"));
    w.cx.simulate_mouse_up(right, MouseButton::Left, Modifiers::none());
    let level = "looper.set_level slot=10 loop=1 db=";
    let sent = w.sent();
    let top = format!("{level}12.0");
    let first = ["begin_edit(Change Looper)", &format!("{level}-144.0")];
    assert_eq!(sent[..2], first);
    assert_eq!(sent[2..], [&top, &top, "end_edit"], "one step");
    // It has the keyboard now: 0.01 of its way up from 0 dB.
    w.cx.simulate_keystrokes("right");
    assert_eq!(w.sent(), vec![format!("{level}0.7")]);
    w.cx.simulate_event(gpui::MouseDownEvent {
        button: MouseButton::Left,
        position: left,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    assert_eq!(w.sent(), vec![format!("{level}0.0")]);
}

#[gpui::test]
fn every_control_has_a_name_and_a_state(cx: &mut TestAppContext) {
    let (mut r, l) = busy();
    r.loops[0].reverse = true;
    let mut w = open(cx, r, l);
    let ring = w.element("button", "Loop 1");
    assert_eq!(
        ring.value.as_deref(),
        Some("Playing, Press to overdub, 1 bar, 2 layers")
    );
    assert!(w.element("checkbox", "Reverse Loop 1").selected);
    assert!(!w.element("checkbox", "Half Speed of Loop 1").selected);
    assert!(w.element("radio", "Together").selected);
    assert!(w.element("radio", "Loop 1 Bars").selected);
    assert!(!w.element("button", "Undo Layer of Loop 2").enabled);
    let text = |w: &mut Win, name: &str| w.element("text", name).value.unwrap();
    assert_eq!(text(&mut w, "Loops Meet"), "Ready");
    assert_eq!(text(&mut w, "Loop 1 Length"), "1 bar");
    assert_eq!(text(&mut w, "Loop 1 Layers"), "2 layers");
    // No two controls that act share a name, and none is without one.
    let mut names: Vec<String> = vec![];
    for e in w.elements() {
        if ["button", "checkbox", "radio", "slider"].contains(&&*e.role) {
            assert!(!e.label.is_empty() && !names.contains(&e.label), "{e:#?}");
            names.push(e.label);
        }
    }
}

#[gpui::test]
fn a_new_state_is_announced(cx: &mut TestAppContext) {
    let (r, mut l) = busy();
    let mut w = open(cx, r.clone(), l.clone());
    let said = |w: &mut Win| {
        let all = w.elements();
        all.into_iter().find(|e| e.role == "status").unwrap().label
    };
    assert_eq!(said(&mut w), "");
    l.view.loops[0].state = LoopState::Overdubbing;
    w.set(r.clone(), l.clone());
    assert_eq!(said(&mut w), "Loop 1 overdub");
    // Only the hand moves: nothing new is said.
    l.view.loops[0].position = 0.5;
    w.set(r, l);
    assert_eq!(said(&mut w), "Loop 1 overdub");
}

/// Everything is inside the window in each theme, also with the longest
/// texts, and a theme picked while it is open restyles it.
#[gpui::test]
fn the_panel_fits_in_every_theme(cx: &mut TestAppContext) {
    let (mut r, mut l) = busy();
    r.not_hearing = true;
    l.view.out_of_tempo[0] = true;
    l.view.loops[1] = made(LoopState::Ending, 6, 128);
    let mut w = open(cx, r, l);
    for theme in vizdaw_app::theme::themes() {
        let app = w.s.app.clone();
        app.update(&mut w.cx, |a, cx| a.set_theme(&theme.id, cx));
        for e in w.elements() {
            let (from, to) = (e.bounds.origin, e.bounds.bottom_right());
            assert!(
                from.x >= px(0.) && to.x <= px(BODY.0 as f32) && to.y <= px(BODY.1 as f32 + 37.),
                "{}: {e:#?}",
                theme.id
            );
        }
        let background = w.cx.update(|window, _| {
            let want = gpui::Background::from(gpui::rgb(theme.readout.background.rgb));
            window.painted_quads().iter().any(|q| q.background == want)
        });
        assert!(background, "{} draws no display", theme.id);
    }
}

/// A refused command is the document's alert.
#[gpui::test]
fn a_refused_command_is_an_alert(cx: &mut TestAppContext) {
    let (r, l) = busy();
    let mut s = setup(cx, fake(r, l));
    s.model(|d| assert!(d.alert.is_none()));
    let doc = s.doc();
    let at = std::time::Instant::now();
    let c = vizdaw_app::looper::command(
        10,
        vizdaw_app::looper::Action::Listen(row().input.unwrap()),
        at,
    );
    let bad = LooperCommand { args: vec![], ..c };
    let app = s.app.clone();
    let title = app.update(&mut s.cx, |a, _| {
        a.store.with_document(doc, |d, _| {
            vizdaw_app::looper::run(&bad, d);
            d.alert.take().map(|a| a.title)
        })
    });
    let title = title.flatten();
    assert_eq!(title.as_deref(), Some("Looper Failed"));
}

// Pictures.

/// The mockup's own demo: loop 1 four beats with three layers, playing;
/// loop 2 six beats with one layer, overdubbing and pressed last.
fn demo() -> (LooperRow, LooperLive) {
    let mut r = row();
    r.loops[0].unit = LoopUnit::Beats;
    r.loops[1].unit = LoopUnit::Beats;
    let one = LoopView {
        position: 0.635,
        ..made(LoopState::Playing, 4, 3)
    };
    let two = LoopView {
        position: 0.7,
        ..made(LoopState::Overdubbing, 6, 1)
    };
    let mut l = live(one, two);
    let peaks = |k: f32| -> LayerPeaks {
        Arc::new(std::array::from_fn(|i| {
            0.25 + 0.75 * (i as f32 * (0.3 + k * 0.02) + k * 0.9).sin().abs()
        }))
    };
    l.peaks = [vec![peaks(0.1), peaks(0.5), peaks(0.9)], vec![peaks(0.3)]];
    l.armed = Some(LoopId::Two);
    (r, l)
}

/// The other things a panel can say.
fn quiet() -> (LooperRow, LooperLive) {
    let mut r = row();
    r.not_hearing = true;
    r.take_turns = true;
    r.stop_at = LoopStopAt::Fade;
    r.loops[0].count = 2;
    r.loops[1].half = true;
    let (_, mut l) = demo();
    l.view.loops = [
        NOTHING,
        LoopView {
            position: 0.3,
            ..made(LoopState::Stopped, 12, 1)
        },
    ];
    l.view.out_of_tempo[1] = true;
    l.armed = None;
    (r, l)
}

/// Loops with `n` layers, one playing and one stopped.
fn layered(n: u16) -> (LooperRow, LooperLive) {
    let (r, mut l) = demo();
    l.view.loops = [
        LoopView {
            position: 0.635,
            ..made(LoopState::Playing, 4, n)
        },
        LoopView {
            position: 0.3,
            ..made(LoopState::Stopped, 6, n)
        },
    ];
    let one = l.peaks[0].clone();
    let all: Vec<_> = one.iter().cycle().take(n.into()).cloned().collect();
    l.peaks = [all.clone(), all];
    (r, l)
}

#[test]
fn the_panel_is_painted_in_all_six_themes() {
    paint(Arc::new(gpui::NoopTextSystem::new()), |_, _| ());
}

/// Draws the panel in each theme with the typefaces of `text`, and gives
/// each picture with its name to `keep`.
pub fn paint(text: Arc<dyn gpui::PlatformTextSystem>, keep: impl Fn(&str, &image::RgbaImage)) {
    let all = [
        ("demo", demo()),
        ("quiet", quiet()),
        ("layers-4", layered(4)),
        ("layers-12", layered(12)),
    ];
    for (name, (r, l)) in all {
        let session = Arc::new(fake(r, l));
        let mut cx = HeadlessAppContext::with_platform(text.clone(), Arc::new(()), || {
            Ok(gpui_platform::current_headless_renderer().ok().flatten())
        });
        let store = DocumentStore::new(
            Box::new(|| Ok(Arc::new(FakeSession::new(vec![])))),
            Box::new(move || Ok(session.clone())),
            Box::new(|_| Ok(Arc::new(mixer_fake()))),
        );
        let (app, handle) = cx.update(|cx| {
            let app = vizdaw_gpui::install(store, cx);
            let window = vizdaw_gpui::new_demo(cx).expect("a demo window");
            let doc = window.read_with(cx, |v, _| v.doc()).unwrap();
            let handle = plugin_windows::show_plugin_window(doc, 10, cx).expect("a window");
            (app, handle)
        });
        cx.run_until_parked();
        // The test platform resizes a window without telling it.
        cx.update(|cx| handle.update(cx, |_, w, cx| w.bounds_changed(cx)))
            .unwrap();
        for theme in vizdaw_app::theme::themes() {
            let shot = cx.update(|cx| {
                app.update(cx, |a, cx| a.set_theme(&theme.id, cx));
                handle
                    .update(cx, |_, w, cx| {
                        vizdaw_gpui::legend::prepare(w);
                        w.refresh();
                        w.draw(cx).clear(cx);
                        w.render_to_image().ok()
                    })
                    .unwrap()
            });
            let Some(image) = shot else {
                // No offscreen renderer here.
                return;
            };
            keep(&format!("{name}-{}", theme.id), &image);
            let scale = image.width() as f32 / BODY.0 as f32;
            let at = |x: f32, y: f32| {
                let p = image
                    .get_pixel((x * scale) as u32, ((y + 37.) * scale) as u32)
                    .0;
                (u32::from(p[0]) << 16) | (u32::from(p[1]) << 8) | u32::from(p[2])
            };
            assert_eq!(at(4., 200.), theme.surface.window.rgb, "{}", theme.id);
            // Loop 1's rim, up and left of its middle, between two beats.
            if name == "demo" {
                let by = 110. - 101. * std::f32::consts::FRAC_1_SQRT_2;
                let (x, y) = (8. + 12. + by, 42. + 30. + 10. + by);
                assert_eq!(at(x, y), theme.readout.text.rgb, "{}", theme.id);
            }
        }
    }
}
