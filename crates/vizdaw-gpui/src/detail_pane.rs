//! The bottom pane's editor (Swift `DetailArea` and `DetailPane`): the
//! open detail's title and its close button over the editor, or the empty
//! state when nothing is open. The pane host (`panes.rs`) frames it with
//! the bottom pane's picker and keeps it mounted while the pane is hidden
//! or shows another view.

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, StatefulInteractiveElement, Styled, Window,
    div, px, rgb,
};
use vizdaw_app::DocumentModel;
use vizdaw_app::editor::DetailEditorKind;

use crate::drum_grid::{self, DrumGridState, DrumGridView};
use crate::icons::{self, Face};
use crate::list_editor::{self, ListEditor, ListState};
use crate::menus;
use crate::piano_roll::{self, PianoRoll, RollState};
use crate::registry::RegistryScope;
use crate::shell::DocumentWindow;
use crate::step_editor::{self, StepEditorPane, StepEditorState};
use crate::strip_chart::{self, StripChart, StripChartState};
use crate::transport_bar::{self, colors};
use vizdaw_app::app_icon::AppIcon;

/// The pane's group in the tree, and its picker's label (Swift
/// `PaneSide.bottom.title`).
pub const PANE: &str = "Bottom Pane";
/// The close button's label (Swift's help text).
pub const CLOSE: &str = "Close Detail Editor";
/// The empty state (Swift `DetailArea`).
pub const EMPTY_TITLE: &str = "No Editor Open";
pub const EMPTY_HELP: &str = "Double-click a block, or press \u{2318}1 to \u{2318}4.";

/// The line between two parts.
pub const DIVIDER: f32 = crate::panes::DIVIDER as f32;

/// What the pane draws of the document.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DetailPaneState {
    /// The open detail's kind and title.
    pub detail: Option<(DetailEditorKind, String)>,
}

impl DetailPaneState {
    pub fn of(d: &DocumentModel) -> Self {
        let l = d.layout();
        DetailPaneState {
            detail: l.detail.as_ref().map(|x| (x.kind, d.detail_title())),
        }
    }
}

/// The editor area: the open detail, or the empty state. `list` is the
/// List editor's, when one is open, `roll` the Piano Roll's, `chart`
/// the Strip Chart's, `drum` the Drum Grid's and `steps` the Step
/// Editor's. `pane_height` is the
/// bottom pane's. `scope` is the area's own container.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render(
    state: &DetailPaneState,
    list: Option<(&ListEditor, &ListState)>,
    roll: Option<(&PianoRoll, RollState)>,
    chart: Option<(&StripChart, StripChartState)>,
    drum: Option<(&DrumGridView, DrumGridState)>,
    steps: Option<(&StepEditorPane, StepEditorState)>,
    pane_height: f64,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    match &state.detail {
        Some((kind, title)) => detail(
            *kind, title, list, roll, chart, drum, steps, scope, window, cx,
        ),
        None => empty_state(
            pane_height - crate::panes::PICKER_HEIGHT - crate::panes::DIVIDER,
            scope,
        ),
    }
}

/// The 1-point line between two parts.
pub(crate) fn divider() -> impl IntoElement {
    div().flex_none().h(px(DIVIDER)).bg(colors::border())
}

/// A line under an editor's bar: what of a pattern it does not show.
pub(crate) fn patterns_note(text: &str, scope: &mut RegistryScope) -> impl IntoElement + use<> {
    div()
        .relative()
        .flex_none()
        .px_2()
        .py_1()
        .bg(rgb(colors::bar()))
        .text_xs()
        .text_color(rgb(colors::dim()))
        .child(text.to_owned())
        .child(scope.control("text", text, true))
}

/// A hit of a pattern as an editor draws it: its fill's alpha (`None`:
/// outline only) and its outline's. A muted one does not sound, so it has
/// no body.
pub(crate) fn hit_alphas(muted: bool) -> (Option<f32>, f32) {
    use crate::arrangement::colors;
    if muted {
        (None, colors::PATTERN_MUTED_LINE_ALPHA)
    } else {
        (Some(colors::PATTERN_HIT_ALPHA), colors::PATTERN_LINE_ALPHA)
    }
}

/// The open detail (Swift `DetailPane`): its title and close button, a
/// divider, then the editor.
#[allow(clippy::too_many_arguments)]
fn detail(
    kind: DetailEditorKind,
    title: &str,
    list: Option<(&ListEditor, &ListState)>,
    roll: Option<(&PianoRoll, RollState)>,
    chart: Option<(&StripChart, StripChartState)>,
    drum: Option<(&DrumGridView, DrumGridState)>,
    steps: Option<(&StepEditorPane, StepEditorState)>,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let header = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap_2()
        .px(px(8.))
        .py(px(4.))
        .child(
            div()
                .relative()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(rgb(colors::text()))
                .child(title.to_owned())
                .child(scope.control("text", title, true)),
        )
        .child(div().flex_1())
        .child(open_in_window(kind, scope, cx))
        .child(
            transport_bar::cluster_button(
                "close-detail",
                Face::Icon(AppIcon::Close),
                CLOSE,
                Some(CLOSE),
                true,
                colors::bar(),
                scope,
            )
            .h(px(22.))
            .on_click(cx.listener(|this, _, _, cx| {
                this.with_model(cx, DocumentModel::close_detail);
            })),
        );
    let editor = editor_area(kind, list, roll, chart, drum, steps, scope, window, cx);
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(header)
        .child(divider())
        .child(editor)
        .into_any_element()
}

/// "Open in Window" (`S/DetailPane.swift:38-41`): tears the pane's editor
/// off into a window of its own, then closes the pane's detail
/// (`:74-77`). Its help is the command's key.
fn open_in_window(
    kind: DetailEditorKind,
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> impl IntoElement {
    let id = crate::editor_windows::window_command(kind);
    let key = crate::app_state::try_global(cx)
        .and_then(|app| menus::key_text(id, app.read(cx).keys.keymap(), cfg!(target_os = "macos")));
    crate::arrangement::bar_icon_toggle(
        "open-in-window",
        AppIcon::OpenWindow,
        crate::editor_windows::OPEN_IN_WINDOW,
        crate::arrangement::TOOL_SEGMENT,
        false,
        None,
        Some(&open_in_window_help(key.as_deref())),
        scope,
    )
    .on_click(cx.listener(move |this, _, window, cx| {
        this.run_command(&menus::RunCommand::new(id), window, cx);
        this.with_model(cx, DocumentModel::close_detail);
    }))
}

/// What Open in Window says under the pointer: its name, then the
/// command's `key` when it has one.
pub fn open_in_window_help(key: Option<&str>) -> String {
    match key {
        Some(key) => format!("{} ({key})", crate::editor_windows::OPEN_IN_WINDOW),
        None => crate::editor_windows::OPEN_IN_WINDOW.to_owned(),
    }
}

/// The editor of `kind` (`S/DetailPane.swift:46-55`), in the pane or in
/// an editor window: `list` is the List editor's, when one is open, `roll`
/// the Piano Roll's, `chart` the Strip Chart's, `drum` the Drum Grid's and
/// `steps` the Step Editor's, each on the slot shown.
#[allow(clippy::too_many_arguments)]
pub(crate) fn editor_area(
    kind: DetailEditorKind,
    list: Option<(&ListEditor, &ListState)>,
    roll: Option<(&PianoRoll, RollState)>,
    chart: Option<(&StripChart, StripChartState)>,
    drum: Option<(&DrumGridView, DrumGridState)>,
    steps: Option<(&StepEditorPane, StepEditorState)>,
    scope: &mut RegistryScope,
    window: &Window,
    cx: &mut Context<DocumentWindow>,
) -> AnyElement {
    let editor = match (kind, list, roll, chart, drum, steps) {
        (DetailEditorKind::PianoRoll, _, Some((roll, state)), _, _, _) => div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(piano_roll::render(
                roll,
                state,
                &mut scope.container(),
                window,
                cx,
            )),
        (DetailEditorKind::List, Some((editor, state)), _, _, _, _) => div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(list_editor::render(
                editor,
                state,
                &mut scope.container(),
                window,
                cx,
            )),
        (DetailEditorKind::StripChart, _, _, Some((chart, state)), _, _) => div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(strip_chart::render(
                chart,
                state,
                &mut scope.container(),
                window,
                cx,
            )),
        (DetailEditorKind::DrumGrid, _, _, _, Some((view, state)), _) => div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(drum_grid::render(
                view,
                state,
                &mut scope.container(),
                window,
                cx,
            )),
        (DetailEditorKind::StepEditor, _, _, _, _, Some((view, state))) => div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(step_editor::render(
                view,
                state,
                &mut scope.container(),
                window,
                cx,
            )),
        // Its state comes with the next draw.
        _ => div().flex_1().min_h_0(),
    };
    editor.into_any_element()
}

/// The least height (points) at which the empty state keeps its icon: the
/// icon, the title, the help and their gaps.
const ICON_FITS: f64 = 96.;

/// Nothing open (Swift's `ContentUnavailableView`) in an area `height`
/// high; the icon is left out of one too low for it, as the text is
/// worth more.
fn empty_state(height: f64, scope: &mut RegistryScope) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .gap_1()
        .when(height >= ICON_FITS, |d| {
            d.child(icons::placeholder(scope, AppIcon::Split, colors::dim()))
        })
        .child(
            div()
                .relative()
                .text_color(rgb(colors::text()))
                .child(EMPTY_TITLE)
                .child(scope.control("text", EMPTY_TITLE, true)),
        )
        .child(
            div()
                .relative()
                .text_xs()
                .text_color(rgb(colors::dim()))
                .child(EMPTY_HELP)
                .child(scope.control("text", EMPTY_HELP, true)),
        )
        .into_any_element()
}
