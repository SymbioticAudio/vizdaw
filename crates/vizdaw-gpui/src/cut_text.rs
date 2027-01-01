//! One line of text that is cut with an ellipsis where it does not fit,
//! and the help tip that then shows it in full.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    Context, Div, IntoElement, ParentElement, Pixels, Render, SharedString, Stateful,
    StatefulInteractiveElement, Styled, TextStyle, Window, canvas, div,
};

use crate::sheet_host::help_tip;

/// The room a line has, and how it is written: both known once it is drawn.
#[derive(Clone, Default)]
pub(crate) struct CutText(Rc<RefCell<Option<(Pixels, Pixels, TextStyle)>>>);

impl CutText {
    /// `text` on one line, as wide as it may be.
    pub(crate) fn text(&self, text: &str) -> Div {
        let drawn = self.0.clone();
        div()
            .relative()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(text.to_owned())
            .child(
                canvas(
                    move |bounds, window, _| {
                        let style = window.text_style();
                        let size = style.font_size.to_pixels(window.rem_size());
                        *drawn.borrow_mut() = Some((bounds.size.width, size, style));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }

    /// `d`, which holds the line, with all of `text` as its tooltip while
    /// the line is cut.
    pub(crate) fn with_help(&self, d: Stateful<Div>, text: &str) -> Stateful<Div> {
        let (drawn, text) = (self.0.clone(), SharedString::from(text.to_owned()));
        d.tooltip(move |window, cx| {
            let cut = drawn.borrow().as_ref().is_some_and(|(room, size, style)| {
                let run = style.to_run(text.len());
                let system = window.text_system();
                let line = system.shape_line(text.clone(), *size, &[run], None);
                line.width() > *room + gpui::px(0.5)
            });
            let tip = Tip(cut.then(|| text.clone()));
            gpui::AppContext::new(cx, |_| tip).into()
        })
    }
}

/// The whole text, or nothing at all.
struct Tip(Option<SharedString>);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().children(self.0.clone().map(help_tip))
    }
}
