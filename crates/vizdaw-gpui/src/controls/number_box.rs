//! A typed-value box (Swift `NumberBox`, `NumberBoxModel`; ported from
//! symbiotic-design 0.2.3, MIT): the level or pan as text, lit as the
//! theme's readouts are, also while it is typed in; a click (or Return or
//! Space when it has the keyboard) edits it in a [`TextInput`] with all the
//! text selected. Return commits through the strict grammar (`StripEntry`):
//! refused text sends nothing, the status line shows the hint and the box's
//! edge turns the error colour until the next edit. Escape, or the field losing the keyboard,
//! cancels and shows the value in use again. After Return or Escape the
//! box takes the keyboard back; after losing it, it does not. While it
//! edits, the bare transport keys wait.

use std::time::Instant;

use gpui::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, Focusable, Hsla, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, ParentElement, Render, Styled, Subscription, Window,
    div, px,
};

use super::MixerRef;
use crate::appearance::current;
use crate::arrangement::colors;
use crate::legend::Typed;
use crate::registry::RegistryScope;
use crate::text_input::{TextInput, TextInputEvent};
use vizdaw_app::DocumentModel;
use vizdaw_app::audio_editor::{AudioBox, REGION_BUSY};
use vizdaw_app::mixer::{MidiStripLabels, MidiStripMath, MixerModel, StripEntry, VcaStripLabels};

/// The box's drawn size (Swift `ControlMetrics.numberBox`).
pub const SIZE: (f64, f64) = (56., 22.);
/// Its hit height (the 24-point minimum).
pub const HIT_HEIGHT: f64 = 24.;

/// The box's edge in the current theme, its colour and width: the
/// readout's, the error colour after a refusal, else the focus ring.
pub fn edge(refused: bool, focused: bool) -> (Hsla, f32) {
    let t = current();
    if refused {
        (colors::paint(t.state.error), 1.)
    } else if focused {
        (colors::paint(t.surface.focus_ring), 2.)
    } else {
        (colors::paint(t.readout.text).opacity(0.35), 1.)
    }
}

/// What a box types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    Level {
        strip: u64,
    },
    Pan {
        strip: u64,
    },
    /// Send `index` (0-based).
    Send {
        strip: u64,
        index: usize,
    },
    /// A VCA's level.
    Vca {
        vca: u64,
    },
    /// An external MIDI destination's volume (0 to 127).
    MidiVolume {
        dest: u64,
    },
    /// An external MIDI destination's pan ("L 24", "C", "R 10", 0 to 127).
    MidiPan {
        dest: u64,
    },
    /// One of the Audio Editor's boxes, on the region it shows (slice
    /// 10f).
    Audio {
        which: AudioBox,
    },
}

/// What a box shows and where its text goes.
#[derive(Clone)]
pub struct NumberBinding {
    pub mixer: MixerRef,
    pub entry: Entry,
    /// "Level of Synth", "Pan of Synth", "Send 1 of Synth".
    pub label: String,
    /// The value in use: "−4.2 dB", "L 24".
    pub value: String,
    pub enabled: bool,
}

impl NumberBinding {
    pub fn level(mixer: &MixerRef, m: &MixerModel, strip: u64) -> Option<Self> {
        let s = m.strip(strip)?;
        Some(NumberBinding {
            mixer: mixer.clone(),
            entry: Entry::Level { strip },
            label: format!("Level of {}", s.name),
            value: StripEntry::level_text(m.gain_db(s)),
            enabled: true,
        })
    }

    pub fn pan(mixer: &MixerRef, m: &MixerModel, strip: u64) -> Option<Self> {
        let s = m.strip(strip)?;
        Some(NumberBinding {
            mixer: mixer.clone(),
            entry: Entry::Pan { strip },
            label: format!("Pan of {}", s.name),
            value: StripEntry::pan_text(m.pan(s)),
            enabled: true,
        })
    }

    /// Send `index` (0-based): "Send <index + 1> of <name>".
    pub fn send(mixer: &MixerRef, m: &MixerModel, strip: u64, index: usize) -> Option<Self> {
        let s = m.strip(strip)?;
        if index >= s.sends.len() {
            return None;
        }
        Some(NumberBinding {
            mixer: mixer.clone(),
            entry: Entry::Send { strip, index },
            label: format!("Send {} of {}", index + 1, s.name),
            value: StripEntry::level_text(m.send_level_db(s, index)),
            enabled: true,
        })
    }
}

impl NumberBinding {
    /// VCA `vca`'s level: "Level of VCA <name>".
    pub fn vca(mixer: &MixerRef, m: &MixerModel, vca: u64) -> Option<Self> {
        let v = m.vca(vca)?;
        Some(NumberBinding {
            mixer: mixer.clone(),
            entry: Entry::Vca { vca },
            label: VcaStripLabels::level(&v.name),
            value: StripEntry::level_text(m.vca_gain_db(v)),
            enabled: true,
        })
    }

    /// External MIDI destination `dest`'s volume: "Volume of <name>".
    pub fn midi_volume(mixer: &MixerRef, m: &MixerModel, dest: u64) -> Option<Self> {
        let d = m.destinations().iter().find(|d| d.id == dest)?;
        Some(NumberBinding {
            mixer: mixer.clone(),
            entry: Entry::MidiVolume { dest },
            label: MidiStripLabels::volume_box(&d.name),
            value: MidiStripMath::volume_label(m.midi_mix(dest)?.volume),
            enabled: true,
        })
    }

    /// External MIDI destination `dest`'s pan: "Pan of <name>".
    pub fn midi_pan(mixer: &MixerRef, m: &MixerModel, dest: u64) -> Option<Self> {
        let d = m.destinations().iter().find(|d| d.id == dest)?;
        Some(NumberBinding {
            mixer: mixer.clone(),
            entry: Entry::MidiPan { dest },
            label: MidiStripLabels::pan_box(&d.name),
            value: MidiStripMath::pan_label(m.midi_mix(dest)?.pan),
            enabled: true,
        })
    }
}

impl NumberBinding {
    /// The Audio Editor's box `which` on `d` (`mixer` names the window's
    /// document): labelled `which.label()`, showing what the box shows
    /// now (`S/AudioEditorPane.swift:64-71`).
    pub fn audio(mixer: &MixerRef, d: &DocumentModel, which: AudioBox) -> Self {
        NumberBinding {
            mixer: mixer.clone(),
            entry: Entry::Audio { which },
            label: which.label().to_owned(),
            value: d.audio_box_text(which),
            enabled: true,
        }
    }
}

/// How an edit ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Submit,
    Escape,
    FocusLost,
}

/// One box's editing state, kept by the view that lays it out (one per
/// box, made once and kept).
pub struct NumberBox {
    input: Entity<TextInput>,
    /// The box's own keyboard focus (Return or Space edits).
    focus: FocusHandle,
    binding: Option<NumberBinding>,
    editing: bool,
    refused: bool,
    /// Its name as a text-editing owner of the document.
    owner: String,
    _subscriptions: Vec<Subscription>,
}

impl NumberBox {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new("", cx).compact());
        let input_focus = input.focus_handle(cx);
        let subscriptions = vec![
            cx.subscribe_in(
                &input,
                window,
                |this, _, e: &TextInputEvent, window, cx| match e {
                    TextInputEvent::Confirm => this.end(End::Submit, window, cx),
                    TextInputEvent::Cancel => this.end(End::Escape, window, cx),
                    TextInputEvent::Tab | TextInputEvent::BackTab => {}
                },
            ),
            cx.on_blur(&input_focus, window, |this, window, cx| {
                this.end(End::FocusLost, window, cx)
            }),
        ];
        // Dropped mid-edit (the strip went): the edit ends without a
        // commit, and the bare transport keys work again.
        cx.on_release(|this: &mut NumberBox, cx| {
            if !this.editing {
                return;
            }
            this.editing = false;
            if let Some(b) = &this.binding {
                let (doc, owner) = (b.mixer.doc, this.owner.clone());
                b.mixer.app.update(cx, |s, cx| {
                    s.store
                        .with_document(doc, |d, _| d.end_text_editing(&owner));
                    cx.notify();
                });
            }
        })
        .detach();
        NumberBox {
            input,
            focus: cx.focus_handle(),
            binding: None,
            editing: false,
            refused: false,
            owner: format!("mixer number box {}", cx.entity_id()),
            _subscriptions: subscriptions,
        }
    }

    /// An edit is open.
    pub fn editing(&self) -> bool {
        self.editing
    }

    /// The last commit was refused (the error edge shows).
    pub fn refused(&self) -> bool {
        self.refused
    }

    /// The text being typed.
    pub fn draft(&self, cx: &App) -> String {
        self.input.read(cx).text().to_owned()
    }

    /// Starts an edit: the value in use, all selected, with the keyboard.
    pub fn begin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.binding.clone() else {
            return;
        };
        if self.editing || !b.enabled {
            return;
        }
        self.input.update(cx, |i, cx| i.set_text(&b.value, cx));
        window.focus(&self.input.focus_handle(cx), cx);
        self.editing = true;
        self.refused = false;
        let (doc, owner) = (b.mixer.doc, self.owner.clone());
        b.mixer.app.update(cx, |s, cx| {
            s.store
                .with_document(doc, |d, _| d.begin_text_editing(&owner));
            cx.notify();
        });
        cx.notify();
    }

    /// Ends an open edit without a commit (as Escape does): the value in
    /// use shows again and the text owner is released.
    pub fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end(End::Escape, window, cx);
    }

    fn end(&mut self, how: End, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing {
            return;
        }
        let Some(b) = self.binding.clone() else {
            self.editing = false;
            return;
        };
        // The Audio Editor commits before the edit ends: a refusal because
        // the region is still being read keeps the typed text, and the
        // keyboard, so Return tries again.
        if let (End::Submit, Entry::Audio { which }) = (how, b.entry) {
            let text = self.draft(cx);
            let (accepted, busy) = Self::type_audio(&b, which, &text, cx);
            if busy {
                self.refused = true;
                cx.notify();
                return;
            }
            self.editing = false;
            self.refused = !accepted;
            let (doc, owner) = (b.mixer.doc, self.owner.clone());
            b.mixer.app.update(cx, |s, cx| {
                s.store
                    .with_document(doc, |d, _| d.end_text_editing(&owner));
                cx.notify();
            });
            window.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        self.editing = false;
        let (doc, owner) = (b.mixer.doc, self.owner.clone());
        b.mixer.app.update(cx, |s, cx| {
            s.store
                .with_document(doc, |d, _| d.end_text_editing(&owner));
            cx.notify();
        });
        if how == End::Submit {
            let text = self.draft(cx);
            let entry = b.entry;
            let accepted = b
                .mixer
                .with(cx, |m, d| {
                    let now = Instant::now();
                    match entry {
                        Entry::Level { strip } => m.type_level(d, strip, &text, now),
                        Entry::Pan { strip } => m.type_pan(d, strip, &text, now),
                        Entry::Send { strip, index } => m.type_send(d, strip, index, &text, now),
                        Entry::Vca { vca } => m.type_vca_level(d, vca, &text, now),
                        Entry::MidiVolume { dest } => m.type_midi_volume(d, dest, &text),
                        Entry::MidiPan { dest } => m.type_midi_pan(d, dest, &text),
                        // Committed above.
                        Entry::Audio { .. } => false,
                    }
                })
                .unwrap_or(false);
            self.refused = !accepted;
        }
        if how != End::FocusLost {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }
}

impl NumberBox {
    /// Box `which`'s text, committed to the region the editor shows, with
    /// Settings › Editing's zero-crossing snap (Ruling 6): whether it was
    /// taken, and whether it was refused because the region is still
    /// being read.
    fn type_audio(b: &NumberBinding, which: AudioBox, text: &str, cx: &mut App) -> (bool, bool) {
        let doc = b.mixer.doc;
        b.mixer.app.update(cx, |s, cx| {
            cx.notify();
            let zero = s.editing.zero_crossings();
            s.store
                .with_document(doc, |d, _| {
                    d.set_zero_crossings(zero);
                    let accepted = d.audio_editor_type(which, text);
                    (accepted, !accepted && d.status() == Some(REGION_BUSY))
                })
                .unwrap_or((false, false))
        })
    }
}

impl Render for NumberBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = current();
        let (w, h) = SIZE;
        let radius = px(t.radius.s);
        let shell = div()
            .w(px(w as f32))
            .h(px(h as f32))
            .flex_none()
            .rounded(radius)
            .overflow_hidden()
            .bg(colors::paint(t.readout.background));
        if self.editing {
            let lit = (t.readout.background.rgb, t.readout.text.rgb);
            self.input.update(cx, |i, _| i.set_colours(Some(lit)));
            let (colour, width) = edge(self.refused, false);
            // Over the field, which fills the box.
            let over = div()
                .absolute()
                .inset_0()
                .rounded(radius)
                .border(px(width))
                .border_color(colour);
            return shell
                .relative()
                .child(self.input.clone())
                .child(over)
                .into_any_element();
        }
        let enabled = self.binding.as_ref().is_some_and(|b| b.enabled);
        let text = self
            .binding
            .as_ref()
            .map(|b| b.value.clone())
            .unwrap_or_default();
        let (colour, width) = edge(self.refused, self.focus.is_focused(window));
        shell
            .track_focus(&self.focus)
            .flex()
            .items_center()
            .justify_center()
            .border(px(width))
            .border_color(colour)
            .text_size(px(t.type_scale.label.size))
            .digits()
            .text_color(colors::paint(t.readout.text))
            .whitespace_nowrap()
            .opacity(if enabled { 1. } else { 0.45 })
            .child(text)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.begin(window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                let k = &e.keystroke;
                let m = &k.modifiers;
                if m.control || m.alt || m.platform || m.function || m.shift {
                    return;
                }
                if matches!(k.key.as_str(), "enter" | "space") {
                    this.begin(window, cx);
                    cx.stop_propagation();
                }
            }))
            .into_any_element()
    }
}

/// Box `nb` showing `b`, its record in the tree (`textfield`, the value
/// in use, or the text being typed while it edits).
pub fn number_box(
    nb: &Entity<NumberBox>,
    b: NumberBinding,
    scope: &mut RegistryScope,
    cx: &mut App,
) -> AnyElement {
    let (editing, draft) = {
        let n = nb.read(cx);
        (n.editing, n.draft(cx))
    };
    let value = if editing { draft } else { b.value.clone() };
    let (label, enabled) = (b.label.clone(), b.enabled);
    nb.update(cx, |n, _| n.binding = Some(b));
    div()
        .relative()
        .flex_none()
        .w(px(SIZE.0 as f32))
        .h(px(HIT_HEIGHT as f32))
        .flex()
        .items_center()
        .child(nb.clone())
        .child(scope.control_with("textfield", &label, enabled, Some(&value), editing))
        .into_any_element()
}
