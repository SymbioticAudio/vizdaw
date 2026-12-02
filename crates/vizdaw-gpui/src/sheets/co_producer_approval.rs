//! "Allow Co-Producer to Change Your Song?" (slice 10l Task 8; Swift
//! `S/CoProducerApprovalSheet.swift`, plan 8b Ruling 11, spec §6.8):
//! VizDAW's own approval of a change your assistant wants to make, the one
//! sheet a Co-Producer call may open. The sheet is 520 wide. At the first
//! step it shows the message, the item lines (a list 60 to 260 high,
//! labelled "The changes: ..."), the Always allow box with its line (or
//! the line that VizDAW cannot name the caller), "Don't Allow" (Return and
//! Esc) and "Allow". At the second, for an unverified caller whose Always
//! allow was ticked, the warning, "Cancel" (Return and Esc) and "Always
//! Allow Anyway". A refused press shows its line under both.
//!
//! The state is the document's [`ApprovalSheetModel`]; the sheet holds
//! only the document and the token of the apply it asks about. Every
//! answer carries that token ([`respond_to`]), so a press on a sheet whose
//! wait was replaced answers nothing. An allowed wait runs after the
//! window's update, as the menus run (the stretch updates windows), and
//! its call hears the stretch's own answer.
//!
//! The sheet is put up by [`present`] when the document's model has an
//! approval and taken down when it goes or is replaced; under the
//! developer channel nothing shows (a sheet already up stays, and the
//! channel's clicks on it are refused).

use std::cell::RefCell;

use gpui::{
    AnyElement, AnyWindowHandle, App, Global, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use vizdaw_app::DocId;
use vizdaw_app::co_producer::approval::{
    ApprovalAnswer, ApprovalSheetModel, ApprovalStep, Respond, is_real_press, respond_to,
};

use crate::app_state::AppState;
use crate::co_producer::press;
use crate::control::co_producer::apply_allowed;
use crate::registry::RegistryScope;
use crate::sheet_host::{ButtonRole, Sheet, SheetButton};
use crate::sheets::audio_format::toggle;
use crate::shell::DocumentWindow;
use crate::transport_bar::colors;

/// The title, and the sheet's label.
pub const TITLE: &str = ApprovalSheetModel::TITLE;
const DONT_ALLOW: &str = "Don't Allow";
const ALLOW: &str = "Allow";
const CANCEL: &str = "Cancel";
const ALWAYS_ANYWAY: &str = "Always Allow Anyway";
/// The card's width (`:40`).
const WIDTH: f32 = 520.;
/// The list's least and greatest height (`:79`).
const LIST_MIN_HEIGHT: f32 = 60.;
const LIST_MAX_HEIGHT: f32 = 260.;

/// The approval sheet of document `doc`, asking about the apply `token`.
pub struct CoProducerApprovalSheet {
    doc: DocId,
    token: String,
}

impl CoProducerApprovalSheet {
    pub fn new(doc: DocId, token: String) -> Self {
        CoProducerApprovalSheet { doc, token }
    }

    /// The document's model, while it still asks about this sheet's apply.
    fn model(&self, cx: &App) -> Option<ApprovalSheetModel> {
        model_of(self.doc, &self.token, cx)
    }

    /// Runs `f` on the document's model while it is this sheet's.
    fn with_model<R>(
        &self,
        cx: &mut App,
        f: impl FnOnce(&mut ApprovalSheetModel) -> R,
    ) -> Option<R> {
        let (doc, token) = (self.doc, self.token.clone());
        AppState::global(cx).update(cx, |s, cx| {
            let m = s
                .store
                .document_mut(doc)?
                .co_producer_approval
                .as_mut()
                .filter(|m| m.token() == token)?;
            let r = f(m);
            cx.notify();
            Some(r)
        })
    }

    /// This press's check against the platform, logged when refused
    /// (`:48-59`).
    fn real_press(window: &Window, button: &str, cx: &App) -> bool {
        let p = press::current(window, cx);
        let real = is_real_press(&p);
        if !real {
            let kind = p.kind.map_or("none".to_owned(), |k| format!("{k:?}"));
            let key = p.key_code.map_or("-".to_owned(), |k| k.to_string());
            eprintln!(
                "refused {button} press: type {kind} key {key} in sheet window {} source pid {} own pid {} age {} s",
                p.in_sheet_window, p.source_pid, p.own_pid, p.age
            );
        }
        real
    }

    /// The composer's `answer`, for this sheet's apply only. An allowed
    /// wait runs once the window's update ends. True when the sheet has
    /// nothing left to ask.
    fn answer(&self, answer: ApprovalAnswer, cx: &mut App) -> bool {
        let (doc, token) = (self.doc, self.token.clone());
        let responded = AppState::global(cx).update(cx, |s, cx| {
            let s = &mut *s;
            let co = s.co_producer.as_mut()?;
            let r = respond_to(co, doc, &token, answer, s.store.document_mut(doc));
            cx.notify();
            Some(r)
        });
        if let Some(Respond::Apply(w)) = responded {
            // Outside the AppState update and the window's own: the
            // stretch runs the menus' commands, which update windows.
            cx.defer(move |cx| {
                let _ = apply_allowed(w, cx);
            });
        }
        self.model(cx).is_none()
    }
}

/// The document's approval model, when it asks about `token`.
fn model_of(doc: DocId, token: &str, cx: &App) -> Option<ApprovalSheetModel> {
    AppState::global(cx)
        .read(cx)
        .store
        .document(doc)?
        .co_producer_approval
        .clone()
        .filter(|m| m.token() == token)
}

fn text(scope: &mut RegistryScope, s: &str, color: u32, small: bool) -> AnyElement {
    let d = div().relative().text_color(rgb(color));
    let d = if small { d.text_xs() } else { d };
    d.child(s.to_owned())
        .child(scope.control("text", s, true))
        .into_any_element()
}

impl Sheet for CoProducerApprovalSheet {
    fn label(&self) -> String {
        TITLE.to_owned()
    }

    fn width(&self) -> f32 {
        WIDTH
    }

    fn render(&mut self, scope: &mut RegistryScope, _: &mut Window, cx: &mut App) -> AnyElement {
        let Some(m) = self.model(cx) else {
            // The model went; the presenter takes this sheet down next.
            return div().into_any_element();
        };
        let mut body = div().flex().flex_col().gap_2();
        body = body.child(
            div()
                .relative()
                .font_weight(gpui::FontWeight::BOLD)
                .child(TITLE)
                .child(scope.control("text", TITLE, true)),
        );
        match m.step() {
            ApprovalStep::Ask => {
                body = body.child(text(scope, &m.message(), colors::text(), false));
                let lines = m.lines();
                let label = format!("The changes: {}", lines.join("; "));
                let mut list_scope = scope.container();
                let clip = list_scope.clip();
                let rows: Vec<AnyElement> = lines
                    .iter()
                    .map(|l| text(&mut list_scope, l, colors::text(), false))
                    .collect();
                body = body.child(
                    div()
                        .id("co-producer-changes")
                        .relative()
                        .min_h(px(LIST_MIN_HEIGHT))
                        .max_h(px(LIST_MAX_HEIGHT))
                        .overflow_y_scroll()
                        .child(div().flex().flex_col().gap_1().children(rows))
                        .child(clip)
                        .child(list_scope.this("list", &label, true)),
                );
                if m.offers_always() {
                    let (doc, token) = (self.doc, self.token.clone());
                    body = body
                        .child(toggle(
                            ("co-producer-always", 0),
                            &m.always_label(),
                            &m.always_label(),
                            m.always,
                            true,
                            scope,
                            move |_, cx| {
                                AppState::global(cx).update(cx, |s, cx| {
                                    if let Some(m) = s
                                        .store
                                        .document_mut(doc)
                                        .and_then(|d| d.co_producer_approval.as_mut())
                                        .filter(|m| m.token() == token)
                                    {
                                        m.always = !m.always;
                                    }
                                    cx.notify();
                                });
                            },
                        ))
                        .child(text(scope, &m.always_line(), colors::dim(), true));
                } else {
                    body = body.child(text(
                        scope,
                        ApprovalSheetModel::UNKNOWN_LINE,
                        colors::dim(),
                        true,
                    ));
                }
            }
            ApprovalStep::Warning => {
                body = body.child(text(scope, m.warning(), colors::warning(), false));
            }
        }
        if let Some(refused) = m.refused_press() {
            body = body.child(text(scope, refused, colors::warning(), false));
        }
        body.into_any_element()
    }

    fn buttons(&self, cx: &App) -> Vec<SheetButton> {
        match self.model(cx).map(|m| m.step()) {
            Some(ApprovalStep::Ask) => vec![
                SheetButton::new(DONT_ALLOW, ButtonRole::DefaultCancel).with_label(DONT_ALLOW),
                SheetButton::new(ALLOW, ButtonRole::Plain).with_label(ALLOW),
            ],
            Some(ApprovalStep::Warning) => vec![
                SheetButton::new(CANCEL, ButtonRole::DefaultCancel).with_label(CANCEL),
                SheetButton::new(ALWAYS_ANYWAY, ButtonRole::Plain).with_label(ALWAYS_ANYWAY),
            ],
            // Taken down next: nothing to press.
            None => vec![],
        }
    }

    fn press(&mut self, index: usize, window: &mut Window, cx: &mut App) -> bool {
        let Some(step) = self.model(cx).map(|m| m.step()) else {
            return true;
        };
        match (step, index) {
            // Don't Allow: Return and Esc, so a key never allows.
            (ApprovalStep::Ask, 0) => self.answer(ApprovalAnswer::Deny, cx),
            (ApprovalStep::Ask, 1) => {
                let real = Self::real_press(window, ALLOW, cx);
                match self.with_model(cx, |m| m.allow(real)).flatten() {
                    Some(a) => self.answer(a, cx),
                    None => false,
                }
            }
            (ApprovalStep::Warning, 0) => {
                self.with_model(cx, |m| m.cancel_warning());
                false
            }
            (ApprovalStep::Warning, 1) => {
                let real = Self::real_press(window, ALWAYS_ANYWAY, cx);
                match self.with_model(cx, |m| m.allow_anyway(real)).flatten() {
                    Some(a) => self.answer(a, cx),
                    None => false,
                }
            }
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------
// Asking, and putting the sheet up

/// Asks for the composer's attention (`:185-189`).
pub type Attention = std::rc::Rc<dyn Fn(&mut App)>;

struct AttentionGlobal(Attention);

impl Global for AttentionGlobal {}

/// Asks for attention with `attention` instead of the platform's (tests).
pub fn set_attention(attention: Attention, cx: &mut App) {
    cx.set_global(AttentionGlobal(attention));
}

/// A sheet is being asked for (`SheetApprover.ask`, `:185-189`): VizDAW
/// asks for the composer's attention once, without coming to the front
/// (macOS: an informational Dock bounce; Linux: nothing). Under the
/// developer channel nothing shows or asks.
pub(crate) fn ask(cx: &mut App) {
    if crate::control::channel_on(cx) {
        return;
    }
    match cx.try_global::<AttentionGlobal>().map(|a| a.0.clone()) {
        Some(f) => f(cx),
        None => request_attention(),
    }
}

#[cfg(target_os = "macos")]
fn request_attention() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSRequestUserAttentionType};
    if let Some(mtm) = MainThreadMarker::new() {
        NSApplication::sharedApplication(mtm)
            .requestUserAttention(NSRequestUserAttentionType::InformationalRequest);
    }
}

#[cfg(not(target_os = "macos"))]
fn request_attention() {}

/// The token each window's approval sheet was put up for.
#[derive(Default)]
struct Shown(RefCell<Vec<(AnyWindowHandle, String)>>);

impl Global for Shown {}

fn shown_token(window: AnyWindowHandle, cx: &App) -> Option<String> {
    cx.try_global::<Shown>()?
        .0
        .borrow()
        .iter()
        .find(|(w, _)| *w == window)
        .map(|(_, t)| t.clone())
}

fn set_shown(window: AnyWindowHandle, token: String, cx: &mut App) {
    let shown = cx.default_global::<Shown>();
    let mut list = shown.0.borrow_mut();
    list.retain(|(w, _)| *w != window);
    list.push((window, token));
}

/// The token of the apply `doc`'s sheet asks about.
fn wanted(doc: DocId, cx: &App) -> Option<String> {
    AppState::global(cx)
        .read(cx)
        .store
        .document(doc)?
        .co_producer_approval
        .as_ref()
        .map(|m| m.token().to_owned())
}

/// Shows or takes down each document's approval sheet: it shows on one
/// free window of the document (the active one first; `free`: no prompt,
/// ask or sheet there) while the document's model has an approval, and
/// goes when the model's goes or asks about another apply. Under the
/// control channel nothing shows (`free` is false then). Call it outside
/// any update (the presenter's).
pub(crate) fn present(cx: &mut App, free: impl Fn(AnyWindowHandle, &mut App) -> bool) {
    let app = AppState::global(cx);
    let active = cx.active_window();
    let mut windows: Vec<(DocId, gpui::WindowHandle<DocumentWindow>)> = app
        .read(cx)
        .document_windows()
        .filter_map(|w| w.document_window().map(|h| (w.doc, h)))
        .collect();
    windows.sort_by_key(|(_, h)| Some(AnyWindowHandle::from(*h)) != active);
    let mut placed: Vec<(DocId, String)> = vec![];
    for (doc, handle) in &windows {
        let ours = handle
            .update(cx, |v, _, _| v.sheet_label().as_deref() == Some(TITLE))
            .unwrap_or(false);
        if !ours {
            continue;
        }
        let want = wanted(*doc, cx);
        let up_for = shown_token(AnyWindowHandle::from(*handle), cx);
        match (want, up_for) {
            (Some(w), Some(t)) if w == t && !placed.contains(&(*doc, w.clone())) => {
                placed.push((*doc, w));
            }
            _ => {
                handle
                    .update(cx, |v, window, cx| v.close_sheet(window, cx))
                    .ok();
            }
        }
    }
    for (doc, handle) in windows {
        let Some(token) = wanted(doc, cx) else {
            continue;
        };
        if placed.contains(&(doc, token.clone())) || !free(handle.into(), cx) {
            continue;
        }
        let shown = handle
            .update(cx, |v, window, cx| {
                let sheet = CoProducerApprovalSheet::new(doc, token.clone());
                v.show_sheet(Box::new(sheet), window, cx).is_ok()
            })
            .unwrap_or(false);
        if shown {
            set_shown(handle.into(), token.clone(), cx);
            placed.push((doc, token));
        }
    }
}
