//! The spike's root view: a Bump button with a counter, a text field, menus
//! and pane-scoped shortcuts (spec §7 check 5).
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyBinding, Menu, MenuItem, SharedString, Window,
    actions, canvas, div, prelude::*, px, rgb,
};

use std::cell::RefCell;
use std::rc::Rc;

use crate::meters::MeterFeed;
use crate::mixer::{Mixer, STRIPS};
use crate::registry::Registry;
use crate::text_input::{self, TextInput};

actions!(spike, [Quit, FocusNext, Bump, About]);

/// The Bump button's count; read by the control channel (Task 4).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counter(pub u32);

pub struct SpikeWindow {
    pub counter: Counter,
    pub text: Entity<TextInput>,
    pub mixer: Entity<Mixer>,
    pane_focus: FocusHandle,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub editors: Vec<crate::plugin_window::EditorHost>,
    pub last_error: Option<String>,
    pub registry: Rc<RefCell<Registry>>,
}

impl SpikeWindow {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        SpikeWindow {
            counter: Counter::default(),
            text: cx.new(|cx| TextInput::new("Type here…", cx)),
            mixer: cx.new(|_| Mixer::new(MeterFeed::start_fake_engine(STRIPS))),
            pane_focus: cx.focus_handle(),
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            editors: Vec::new(),
            last_error: None,
            registry: Rc::default(),
        }
    }

    fn bump(&mut self, _: &Bump, _: &mut Window, cx: &mut Context<Self>) {
        self.counter.0 += 1;
        eprintln!("bump -> {}", self.counter.0);
        cx.notify();
    }

    fn open_plugin(&mut self, kind: &str, window: &mut Window, cx: &mut Context<Self>) {
        let r = crate::plugin_window::load_for_spike(kind).and_then(|inst| {
            #[cfg(target_os = "macos")]
            {
                crate::plugin_window::EditorHost::open(window, inst, kind)
                    .map(|h| self.editors.push(h))
            }
            #[cfg(target_os = "linux")]
            {
                let _ = window;
                crate::plugin_window::EditorHost::open(cx, inst, kind).map(|h| self.editors.push(h))
            }
        });
        self.last_error = r.err();
        if let Some(e) = &self.last_error {
            eprintln!("open {kind}: {e}");
        }
        cx.notify();
    }

    /// `SPIKE_CLAP` (a .clap path) wins over the bundled Multi-Q.
    fn clap_kind() -> &'static str {
        if std::env::var_os("SPIKE_CLAP").is_some() {
            "clap-path"
        } else {
            "clap"
        }
    }

    /// A control-channel click on element `id`: the element must still be
    /// drawn with the same role and label.
    pub fn press(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<serde_json::Value, core_control::ControlError> {
        let e = self.registry.borrow().resolve(id)?.clone();
        match e.label.as_str() {
            "Bump" => self.bump(&Bump, window, cx),
            "Open CLAP" => self.open_plugin(Self::clap_kind(), window, cx),
            "Open AU" => self.open_plugin("au", window, cx),
            _ => {}
        }
        let c = e.bounds.center();
        Ok(serde_json::json!({"events": 1, "x": f32::from(c.x), "y": f32::from(c.y)}))
    }

    /// Closes every editor (before the parent window goes).
    pub fn close_editors(&mut self, cx: &mut gpui::App) {
        #[cfg(target_os = "macos")]
        {
            let _ = cx;
            self.editors.clear();
        }
        #[cfg(target_os = "linux")]
        for e in self.editors.drain(..) {
            e.close(cx);
        }
    }

    fn focus_next(&mut self, _: &FocusNext, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text.focus_handle(cx);
        if text.is_focused(window) {
            window.focus(&self.pane_focus);
        } else {
            window.focus(&text);
        }
    }
}

impl Focusable for SpikeWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.pane_focus.clone()
    }
}

/// A button that records its drawn bounds in the registry.
fn button(
    id: &'static str,
    label: &'static str,
    text: SharedString,
    color: u32,
    path: [u32; 2],
    registry: &Rc<RefCell<Registry>>,
) -> gpui::Stateful<gpui::Div> {
    let reg = registry.clone();
    div()
        .id(id)
        .relative()
        .px_3()
        .py_1()
        .bg(rgb(color))
        .rounded_md()
        .cursor_pointer()
        .child(text)
        .child(
            canvas(
                move |bounds, _, _| {
                    reg.borrow_mut()
                        .record(&path, "button", label, bounds, true)
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
}

impl Render for SpikeWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.registry.borrow_mut().clear();
        let pane_focused = self.pane_focus.is_focused(window);
        let bump_text: SharedString = format!("Bump ({})", self.counter.0).into();
        let reg = &self.registry;
        div()
            .key_context("Pane")
            .track_focus(&self.pane_focus)
            .on_action(cx.listener(Self::bump))
            .on_action(cx.listener(Self::focus_next))
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .size_full()
            .bg(rgb(0x1e1e24))
            .text_color(rgb(0xe8e8e8))
            .child(div().child(if pane_focused {
                "Pane focused: ⌘B bumps"
            } else {
                "Pane not focused"
            }))
            .child(
                div().flex().child(
                    button("bump", "Bump", bump_text, 0x3a5a9a, [0, 0], reg)
                        .w(px(140.))
                        .on_click(cx.listener(|this, _, window, cx| this.bump(&Bump, window, cx))),
                ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        button(
                            "open-clap",
                            "Open CLAP",
                            "Open CLAP".into(),
                            0x3a7a5a,
                            [0, 1],
                            reg,
                        )
                        .on_click(
                            cx.listener(|this, _, w, cx| {
                                this.open_plugin(Self::clap_kind(), w, cx)
                            }),
                        ),
                    )
                    .child(
                        button(
                            "open-au",
                            "Open AU",
                            "Open AU".into(),
                            0x7a5a3a,
                            [0, 2],
                            reg,
                        )
                        .on_click(cx.listener(|this, _, w, cx| this.open_plugin("au", w, cx))),
                    )
                    .children(self.last_error.clone()),
            )
            .child(div().text_color(rgb(0x000000)).child(self.text.clone()))
            .child(div().flex_1().child(self.mixer.clone()))
    }
}

/// App-level bindings and menus.
pub fn install(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("secondary-q", Quit, None),
        KeyBinding::new("secondary-b", Bump, Some("Pane")),
        KeyBinding::new("b", Bump, Some("Pane && !TextInput")),
        KeyBinding::new("tab", FocusNext, None),
    ]);
    cx.bind_keys(text_input::bindings());
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &About, _| eprintln!("About GPUI spike"));
    cx.set_menus(vec![
        Menu {
            name: "GPUI Spike".into(),
            items: vec![
                MenuItem::action("About GPUI Spike", About),
                MenuItem::separator(),
                MenuItem::action("Quit", Quit),
            ],
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::action("Cut", text_input::Cut),
                MenuItem::action("Copy", text_input::Copy),
                MenuItem::action("Paste", text_input::Paste),
                MenuItem::action("Select All", text_input::SelectAll),
            ],
        },
        Menu {
            name: "Pane".into(),
            items: vec![MenuItem::action("Bump", Bump)],
        },
    ]);
}
