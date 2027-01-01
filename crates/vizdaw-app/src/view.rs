//! The View menu's main views and panes (Swift `ViewCommands`,
//! `WindowLayout`): one implementation for the menu items, the keys and
//! the control channel's `ui.*` commands; `state.get layout`; and the
//! rule for the strip the left pane follows (Swift `StripFocus`). None
//! opens a dialog.

use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use vizdaw_ffi::control::{LayoutStateRow, PaneRow, ViewPanesRow};
use vizdaw_ffi::mixer::{DestRow, StripKindRow, StripRow};
use vizdaw_ffi::snapshot::{LaneRow, PluginRefRow};
use vizdaw_ffi::tracks::TrackKindRow;

use crate::commands::{Ran, check_names, on_flag, ran};
use crate::document::DocumentModel;
use crate::editor::{
    DetailEditorKind, EditorLayout, MainView, PaneSide, PaneState, PaneView, off_list,
};
use crate::hidden_tracks::NOT_CHANGED;

/// `ui.pane` from a key or the menu: it needs its arguments.
pub const SET_PANE_NEEDS: &str = "Set Pane needs `pane` and a `view`, `shown` or `size`.";

/// The main view `id` shows, for `ui.view_arrange` and `ui.view_mix`.
/// Editors › Audio Editor (⌘5, `M/ViewCommands.swift:16-17`).
const AUDIO_EDITOR: &str = "editors.audio_editor";

fn main_of(id: &str) -> Option<MainView> {
    match id {
        "ui.view_arrange" => Some(MainView::Arrange),
        "ui.view_mix" => Some(MainView::Mix),
        _ => None,
    }
}

/// The pane `id` toggles, for `ui.toggle_left|bottom|right`.
fn side_of(id: &str) -> Option<PaneSide> {
    match id {
        "ui.toggle_left" => Some(PaneSide::Left),
        "ui.toggle_bottom" => Some(PaneSide::Bottom),
        "ui.toggle_right" => Some(PaneSide::Right),
        _ => None,
    }
}

/// A view item's check mark is the current main view; a toggle's is
/// whether the current view shows that pane.
pub fn is_on(id: &str, doc: &DocumentModel) -> bool {
    let v = &doc.layout().views;
    if let Some(main) = main_of(id) {
        return v.main == main;
    }
    if id == "ui.tempo_lane" {
        return doc.tempo_lane_shown();
    }
    side_of(id).is_some_and(|side| v.current().pane(side).shown)
}

/// Runs a view command. A view item always shows its view (nothing
/// changes when it already shows); a toggle shows (`on` true), hides
/// (false) or flips (absent) its pane. Text edits in the panes end before
/// anything changes, and only when something does.
pub(crate) fn run(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    if id == "ui.pane" {
        return run_pane(args, doc);
    }
    check_names(id, args)?;
    if id == "ui.tempo_lane" {
        let on = on_flag(id, args)?;
        let height = height_of(id, args)?;
        if height.is_some() && on == Some(false) {
            return Err(invalid(format!("{id}: {HIDDEN_HEIGHT}")));
        }
        doc.set_tempo_lane_shown(on.unwrap_or(height.is_some() || !doc.tempo_lane_shown()));
        if let Some(height) = height {
            doc.set_tempo_lane_height(height);
        }
        return Ok(ran(doc));
    }
    if id == "ui.track_height" {
        return run_track_height(args, doc);
    }
    if id == "ui.automation_lane" {
        return run_automation_lane(args, doc);
    }
    if let Some(main) = main_of(id) {
        if doc.layout().views.main != main {
            doc.end_pane_edits();
            doc.update_layout(|l| l.views.main = main);
        }
        return Ok(ran(doc));
    }
    if id == AUDIO_EDITOR {
        // ⌘5: the current main view's bottom pane on the Audio Editor
        // (`M/ViewCommands.swift:52-65`).
        choose(
            PaneSide::Bottom,
            PaneView::AudioEditor,
            None,
            Some(true),
            None,
            None,
            doc,
        )
        .map_err(|m| ControlError::new(ErrorCode::Unavailable, m))?;
        return Ok(ran(doc));
    }
    let Some(side) = side_of(id) else {
        return Err(ControlError::new(
            ErrorCode::UnknownId,
            format!("There is no command {id}."),
        ));
    };
    let on = on_flag(id, args)?;
    let now = doc.layout().views.current().pane(side).shown;
    let shown = on.unwrap_or(!now);
    if shown != now {
        doc.end_pane_edits();
        doc.update_layout(|l| l.views.current_mut().pane_mut(side).shown = shown);
    }
    Ok(ran(doc))
}

fn invalid(message: impl Into<String>) -> ControlError {
    ControlError::new(ErrorCode::InvalidParams, message)
}

fn text<'a>(args: &'a [(String, ArgValue)], name: &str) -> Option<&'a ArgValue> {
    args.iter().find(|(n, _)| n == name).map(|(_, v)| v)
}

/// Why a call that hides a lane may not size it.
const HIDDEN_HEIGHT: &str = "a hidden lane has no height; leave out `height` or `on`";

/// The `height` argument of command `id`, in points.
fn height_of(id: &str, args: &[(String, ArgValue)]) -> Result<Option<f32>, ControlError> {
    match text(args, "height") {
        None => Ok(None),
        Some(ArgValue::Int(h)) => Ok(Some(*h as f32)),
        Some(_) => Err(invalid(format!("{id}: `height` is a whole number"))),
    }
}

/// `ui.track_height`: how tall the row of `track` is, in the sequence the
/// arrange view shows.
fn run_track_height(
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    let id = "ui.track_height";
    let track = match text(args, "track") {
        Some(ArgValue::Int(i)) if *i >= 0 => *i as u64,
        _ => return Err(invalid(format!("{id}: give `track`, a whole number"))),
    };
    let height = height_of(id, args)?.ok_or_else(|| invalid(format!("{id}: give `height`")))?;
    let unavailable = |m: String| ControlError::new(ErrorCode::Unavailable, m);
    let seq = doc
        .selected_seq()
        .ok_or_else(|| unavailable("There is no sequence shown.".into()))?;
    if !doc.lane_rows(seq).iter().any(|l| l.id == track) {
        return Err(unavailable(format!(
            "Track {track} is not in sequence {seq}."
        )));
    }
    doc.set_track_row_height(seq, track, height);
    Ok(ran(doc))
}

/// `ui.automation_lane`: shows, hides or (no `on`) flips the lane of
/// `track` that shows `target`, in the sequence the arrange view shows.
/// With `height` the lane shows, that tall.
fn run_automation_lane(
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    let id = "ui.automation_lane";
    let track = match text(args, "track") {
        Some(ArgValue::Int(i)) if *i >= 0 => *i as u64,
        _ => return Err(invalid("ui.automation_lane: give `track`, a whole number")),
    };
    let target = match text(args, "target") {
        Some(ArgValue::Text(t)) => vizdaw_ffi::automation::parse_automation_target(t.clone()),
        _ => None,
    }
    .ok_or_else(|| invalid("ui.automation_lane: `target` is not a target"))?;
    let on = on_flag(id, args)?;
    let height = height_of(id, args)?;
    if height.is_some() && on == Some(false) {
        return Err(invalid(format!("{id}: {HIDDEN_HEIGHT}")));
    }
    let Some(seq) = doc.selected_seq() else {
        return Err(ControlError::new(
            ErrorCode::Unavailable,
            "There is no sequence shown.",
        ));
    };
    let shown = doc.arrange_lane_shows(seq, track, target);
    if on.unwrap_or(height.is_some() || !shown) {
        doc.show_arrange_lane(seq, track, target)
            .map_err(|m| ControlError::new(ErrorCode::Unavailable, m))?;
        if let Some(height) = height
            && let Some(slot) = doc
                .arrange_lanes(seq, track)
                .iter()
                .position(|t| *t == target)
        {
            doc.set_arrange_lane_height(seq, track, slot, height);
        }
    } else {
        doc.hide_arrange_lane(seq, track, target);
    }
    Ok(ran(doc))
}

/// `ui.pane`: every argument is checked before anything changes; the
/// answer's status names what was set (not the status line).
fn run_pane(args: &[(String, ArgValue)], doc: &mut DocumentModel) -> Result<Ran, ControlError> {
    if args.is_empty() {
        return Err(ControlError::new(ErrorCode::Unavailable, SET_PANE_NEEDS));
    }
    check_names("ui.pane", args)?;
    let side = match text(args, "pane") {
        Some(ArgValue::Text(t)) => PaneSide::parse(t),
        _ => None,
    }
    .ok_or_else(|| invalid("ui.pane: `pane` is left, bottom or right"))?;
    let main = match text(args, "main") {
        None => doc.layout().views.main,
        Some(ArgValue::Text(t)) => {
            MainView::parse(t).ok_or_else(|| invalid("ui.pane: `main` is arrange or mix"))?
        }
        Some(_) => return Err(invalid("ui.pane: `main` is arrange or mix")),
    };
    let sent = match text(args, "view") {
        None => None,
        Some(ArgValue::Text(t)) => Some(t.as_str()),
        Some(_) => return Err(invalid("ui.pane: `view` is the name of a pane's view")),
    };
    let shown = match text(args, "shown") {
        None => None,
        Some(ArgValue::Flag(f)) => Some(*f),
        Some(_) => return Err(invalid("ui.pane: `shown` is true or false")),
    };
    let size = match text(args, "size") {
        None => None,
        Some(ArgValue::Int(i)) => Some(*i as f64),
        Some(_) => return Err(invalid("ui.pane: `size` is a whole number of points")),
    };
    if sent.is_none() && shown.is_none() && size.is_none() {
        return Err(invalid("ui.pane: give `view`, `shown` or `size`"));
    }
    let mut kind = None;
    let mut view = None;
    if let Some(sent) = sent {
        let in_song = doc.has_pattern();
        kind = DetailEditorKind::ALL
            .into_iter()
            .find(|k| k.name() == sent && k.is_available(in_song));
        view = if kind.is_some() {
            Some(PaneView::Editor)
        } else {
            PaneView::parse(sent)
        };
        if !view.is_some_and(|v| side.views(main).contains(&v)) {
            return Err(invalid(off_list(sent, side, main)));
        }
    }
    let view = view.unwrap_or(doc.layout().views.setup(main).pane(side).view);
    // Checked above: `choose` refuses nothing here.
    let _ = choose(side, view, kind, shown, size, Some(main), doc);
    let l = doc.layout();
    let p = l.views.setup(main).pane(side);
    let status = format!(
        "{} {} {} {}",
        side.name(),
        view_name(p, l),
        p.size as i64,
        if p.shown { "shown" } else { "hidden" }
    );
    Ok(Ran {
        status: Some(status),
        ..ran(doc)
    })
}

/// The one path that changes a pane once its arguments are checked
/// (`ui.pane` and the pane's picker): text edits end, the pane is set,
/// then an editor kind opens the detail (or is remembered with no
/// target), and a given `shown` wins over the detail's showing the
/// bottom pane. A view off the pane's list, or an editor the app does not
/// offer, is refused before anything changes: the refusal is returned.
pub fn choose(
    side: PaneSide,
    view: PaneView,
    kind: Option<DetailEditorKind>,
    shown: Option<bool>,
    size: Option<f64>,
    main: Option<MainView>,
    doc: &mut DocumentModel,
) -> Result<(), String> {
    let setup = main.unwrap_or(doc.layout().views.main);
    if !side.views(setup).contains(&view) {
        return Err(off_list(view.name(), side, setup));
    }
    if let Some(kind) = kind.filter(|k| !k.is_available(doc.has_pattern())) {
        return Err(off_list(kind.name(), side, setup));
    }
    doc.end_pane_edits();
    let mut set = Ok(());
    doc.update_layout(|l| set = l.views.set_pane(side, Some(view), shown, size, setup));
    set?;
    let Some(kind) = kind else {
        return Ok(());
    };
    let target = doc.layout().detail.as_ref().map(|d| d.target);
    let target = match kind {
        DetailEditorKind::StepEditor => doc.step_editor_target(target),
        _ => target.or_else(|| doc.detail_target()),
    };
    match target {
        Some(t) => doc.open_detail_in(t, Some(kind), setup),
        None if kind.is_remembered() => doc.update_layout(|l| l.last_kind = kind),
        None => {}
    }
    if let Some(on) = shown {
        doc.update_layout(|l| l.views.setup_mut(setup).bottom.shown = on);
    }
    Ok(())
}

/// A pane's view as the channel names it: the bottom pane's editor is its
/// kind (`piano_roll` …).
pub fn view_name(p: &PaneState, l: &EditorLayout) -> &'static str {
    if p.view != PaneView::Editor {
        return p.view.name();
    }
    l.detail.as_ref().map_or(l.last_kind, |d| d.kind).name()
}

/// `state.get layout`: both main views' panes, the strip the left-strip
/// rule picks, and what the current view's left pane shows (`strip`,
/// `midi`, `inspector`, `nothing`, `hidden` or its view's name).
pub fn layout_row(doc: &DocumentModel, strips: &[StripRow], dests: &[DestRow]) -> LayoutStateRow {
    let l = doc.layout();
    let in_song = doc.has_pattern();
    let views = MainView::ALL
        .into_iter()
        .map(|main| ViewPanesRow {
            main: main.name().into(),
            panes: PaneSide::ALL
                .into_iter()
                .map(|side| {
                    let p = l.views.setup(main).pane(side);
                    PaneRow {
                        pane: side.name().into(),
                        shown: p.shown,
                        view: view_name(p, l).into(),
                        size: p.size,
                        views: side
                            .views(main)
                            .iter()
                            .flat_map(|v| match v {
                                PaneView::Editor => DetailEditorKind::ALL
                                    .iter()
                                    .filter(|k| k.is_available(in_song))
                                    .map(|k| k.name().to_owned())
                                    .collect::<Vec<_>>(),
                                v => vec![v.name().to_owned()],
                            })
                            .collect(),
                    }
                })
                .collect(),
        })
        .collect();
    let rule = doc.left_strip(strips, dests);
    let left = l.views.current().left;
    let left_shows = if !left.shown {
        "hidden"
    } else if left.view == PaneView::Strip {
        match rule {
            StripFocus::Strip(_) => "strip",
            StripFocus::Midi { .. } => "midi",
            StripFocus::Inspector => "inspector",
            StripFocus::Nothing => "nothing",
        }
    } else {
        left.view.name()
    };
    LayoutStateRow {
        main: l.views.main.name().into(),
        views,
        left_strip: match rule {
            StripFocus::Strip(id) => Some(id),
            _ => None,
        },
        left_shows: left_shows.into(),
    }
}

/// What the left pane's strip view shows (Swift `StripFocus.Result`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StripFocus {
    Strip(u64),
    /// A MIDI track's strip: `dest` is its external destination (`None`
    /// when it has none), `lane` the focused track.
    Midi {
        dest: Option<u64>,
        lane: u64,
    },
    Inspector,
    Nothing,
}

impl StripFocus {
    /// The strip `lane` plays through: its audio path's, its plug-in
    /// instrument's, or the built-in synth's; `None` for an external
    /// destination or none.
    pub fn strip_of(lane: &LaneRow, dests: &[DestRow], strips: &[StripRow]) -> Option<u64> {
        let find = |kind: StripKindRow| strips.iter().find(|s| s.kind == kind).map(|s| s.id);
        if let Some(path) = lane.audio_out {
            return find(StripKindRow::AudioPath { path });
        }
        StripFocus::strip_of_dest(lane.midi_dest?, dests, strips)
    }

    /// The strip destination `d` is heard through; `None` for an external
    /// one.
    pub(crate) fn strip_of_dest(d: u64, dests: &[DestRow], strips: &[StripRow]) -> Option<u64> {
        let dest = dests.iter().find(|x| x.id == d)?;
        let kind = if dest.plugin.is_some() {
            StripKindRow::Instrument { dest: d }
        } else if dest.external {
            return None;
        } else {
            StripKindRow::BuiltinSynth
        };
        strips.iter().find(|s| s.kind == kind).map(|s| s.id)
    }

    /// Whether an extra output of the instrument whose main strip is
    /// `main` is soloed.
    pub(crate) fn extra_output_solos(main: &StripRow, strips: &[StripRow]) -> bool {
        let StripKindRow::Instrument { dest } = main.kind else {
            return false;
        };
        strips.iter().any(|s| {
            s.solo && matches!(s.kind, StripKindRow::InstrumentOutput { dest: d, .. } if d == dest)
        })
    }

    /// The first of the focused lanes decides.
    pub fn of(focus: &[&LaneRow], dests: &[DestRow], strips: &[StripRow]) -> StripFocus {
        let Some(first) = focus.first() else {
            return StripFocus::Nothing;
        };
        if let Some(id) = StripFocus::strip_of(first, dests, strips) {
            return StripFocus::Strip(id);
        }
        if first.kind != TrackKindRow::Midi {
            return StripFocus::Inspector;
        }
        let Some(d) = first.midi_dest else {
            return StripFocus::Midi {
                dest: None,
                lane: first.id,
            };
        };
        if dests.iter().find(|x| x.id == d).is_some_and(|x| x.external) {
            StripFocus::Midi {
                dest: Some(d),
                lane: first.id,
            }
        } else {
            StripFocus::Inspector
        }
    }
}

impl DocumentModel {
    /// The selected tracks of the shown sequence, else its armed tracks:
    /// the first is the one the side panes follow.
    pub fn focus_lanes(&self) -> Vec<&LaneRow> {
        let seq = self.selected_seq();
        let selected: Vec<&LaneRow> = self
            .selection()
            .lanes
            .iter()
            .filter(|r| Some(r.seq) == seq)
            .filter_map(|r| self.lanes().iter().find(|l| l.id == r.lane))
            .collect();
        if selected.is_empty() {
            self.lanes().iter().filter(|l| l.arm).collect()
        } else {
            selected
        }
    }

    /// What the left pane's strip view shows now.
    pub fn left_strip(&self, strips: &[StripRow], dests: &[DestRow]) -> StripFocus {
        StripFocus::of(&self.focus_lanes(), dests, strips)
    }

    /// Ends the text edits of what the panes and the centre show, before
    /// they change: the mixer's strip rename is committed (when the mixer
    /// was made). The window's own fields (a track header's rename) are
    /// the UI's to end.
    pub fn end_pane_edits(&mut self) {
        if self.mixer().and_then(|m| m.renaming()).is_some() {
            self.with_mixer(|m, d| m.commit_rename(d));
        }
    }
}

/// The right pane's pick with no strip to put it on
/// (`M/PaneContent.swift:233`).
pub const PANE_NO_STRIP: &str = "Select a track or one mixer strip first.";
/// The right pane's pick when the mixer cannot be read
/// (`S/PaneViews.swift:250`).
pub const PANE_NO_MIXER: &str = "The mixer of this document could not be read.";

/// The strip the right pane's Plug-ins view puts a pick on (Swift
/// `PaneContent.insertPlugin`, `M/PaneContent.swift:237-253`): in the Mix
/// view the one selected strip (not master), else the left pane's strip;
/// in the Arrange view the left pane's strip first. The refusal is the
/// status line's text: no mixer, or none as the song is now
/// ([`PANE_NO_MIXER`]; it is made or read again first if need be), no
/// strip ([`PANE_NO_STRIP`]), or the strip of a hidden track that nothing
/// shows ([`NOT_CHANGED`]).
pub fn pane_insert_target(doc: &mut DocumentModel) -> Result<u64, &'static str> {
    if !doc.ensure_mixer() {
        return Err(PANE_NO_MIXER);
    }
    // What is hidden now, also with no mixer in view. What was hidden at
    // the last read is no answer.
    if !doc.with_mixer(|m, d| m.catch_up(d)).unwrap_or(false) {
        return Err(PANE_NO_MIXER);
    }
    let m = doc.mixer().ok_or(PANE_NO_MIXER)?;
    let master = m.master().map(|s| s.id);
    let picked = m.acted_strips(doc);
    let selected = (picked.len() == 1)
        .then(|| picked.first().copied())
        .flatten()
        .filter(|id| Some(*id) != master);
    let from_lane = match doc.left_strip(&m.snapshot().strips, m.destinations()) {
        StripFocus::Strip(id) => Some(id),
        _ => None,
    };
    let strip = if doc.layout().views.main == MainView::Mix {
        selected.or(from_lane)
    } else {
        from_lane.or(selected)
    };
    match strip {
        None => Err(PANE_NO_STRIP),
        Some(id) if !m.strip_in_sight(doc, id) => Err(NOT_CHANGED),
        Some(id) => Ok(id),
    }
}

/// `plugin`, picked in the right pane's Plug-ins view, goes on the end of
/// the inserts of [`pane_insert_target`]'s strip (the core's refusal is
/// the alert "Add Plugin Failed"); with no strip the status line says
/// why. Returns the new insert's slot, whose window the view opens (a
/// deliberate change from the Swift app, which opened none); `None` for a
/// refusal or no strip.
pub fn pane_insert_plugin(doc: &mut DocumentModel, plugin: &PluginRefRow) -> Option<u64> {
    match pane_insert_target(doc) {
        Ok(strip) => doc
            .with_mixer(|m, d| m.add_insert_at_end(d, strip, plugin))
            .flatten(),
        Err(why) => {
            doc.set_status(Some(why.into()));
            None
        }
    }
}

/// The reads that change only what the window shows (gap slice Task 19,
/// M1 and M2): `selection.set` and `sequence.show`. Neither changes the
/// song or makes an undo step.
pub const SHOW_COMMANDS: &[&str] = &["selection.set", "sequence.show"];

/// `media.users`' ID (gap slice Task 19, M6).
pub const MEDIA_USERS: &str = "media.users";

/// The whole number `name`, which the registry made required.
fn need_id(id: &str, args: &[(String, ArgValue)], name: &str) -> Result<u64, ControlError> {
    crate::commands::number(id, args, name)?
        .ok_or_else(|| ControlError::params(id, format!("missing `{name}`")))
}

/// The text `name`, if given.
fn text_of<'a>(
    id: &str,
    args: &'a [(String, ArgValue)],
    name: &str,
) -> Result<Option<&'a str>, ControlError> {
    match args.iter().find(|(n, _)| n == name) {
        None => Ok(None),
        Some((_, ArgValue::Text(t))) => Ok(Some(t)),
        Some(_) => Err(ControlError::params(id, format!("`{name}` is text"))),
    }
}

/// Runs a [`SHOW_COMMANDS`] read. `sequence.show` shows sequence `seq`.
/// `selection.set` shows `seq` and selects in it the tracks `lanes`, the
/// range `start..end` and the events `events` (each optional; none
/// clears the selection). A sequence, track or event the song does not
/// have is refused naming its parameter, and nothing changes; neither
/// read changes the song or the undo history.
pub(crate) fn run_show(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    use vizdaw_ffi::edit::LaneRef;
    use vizdaw_ffi::selection::{SelectionRow, TickRange};
    check_names(id, args)?;
    let seq = need_id(id, args, "seq")?;
    if !doc.snapshot().sequences.iter().any(|q| q.id == seq) {
        return Err(ControlError::params(
            id,
            format!("`seq`: this song has no sequence {seq}"),
        ));
    }
    if id == "sequence.show" {
        doc.select(Some(seq));
        return Ok(crate::commands::ran(doc));
    }
    let rows = doc
        .session()
        .lanes(seq)
        .map_err(|e| crate::commands::from_viz(&e))?;
    let lanes = match text_of(id, args, "lanes")? {
        None => vec![],
        Some(t) => core_control::registry::id_text_list(t, core_control::co_producer::MAX_IDS)
            .map_err(|m| ControlError::params(id, format!("`lanes`: {m}")))?,
    };
    if let Some(l) = lanes.iter().find(|l| !rows.iter().any(|r| r.id == **l)) {
        return Err(ControlError::params(
            id,
            format!("`lanes`: sequence {seq} has no track {l}"),
        ));
    }
    let events = match text_of(id, args, "events")? {
        None => vec![],
        Some(t) => {
            core_control::registry::id_text_list(t, core_control::registry::SELECTION_EVENTS_MAX)
                .map_err(|m| ControlError::params(id, format!("`events`: {m}")))?
        }
    };
    if !events.is_empty() {
        let mut have = std::collections::BTreeSet::new();
        for r in &rows {
            let lane = doc
                .session()
                .lane_events(seq, r.id)
                .map_err(|e| crate::commands::from_viz(&e))?;
            have.extend(lane.events.iter().map(|e| e.id));
        }
        if let Some(e) = events.iter().find(|e| !have.contains(*e)) {
            return Err(ControlError::params(
                id,
                format!("`events`: sequence {seq} has no event {e}"),
            ));
        }
    }
    let range = match (
        crate::commands::number(id, args, "start")?,
        crate::commands::number(id, args, "end")?,
    ) {
        (None, None) => None,
        (Some(start), Some(end)) if end > start => Some(TickRange {
            start: i64::try_from(start).unwrap_or(i64::MAX),
            end: i64::try_from(end).unwrap_or(i64::MAX),
        }),
        (Some(_), Some(_)) => return Err(ControlError::params(id, "`end` must be after `start`")),
        _ => {
            return Err(ControlError::params(
                id,
                "give `start` and `end` together, or neither",
            ));
        }
    };
    // The document keeps selections as sorted sets, so ask for them sorted.
    let mut lanes = lanes;
    lanes.sort_unstable();
    lanes.dedup();
    let mut events = events;
    events.sort_unstable();
    events.dedup();
    let want = SelectionRow {
        time_range: range,
        lanes: lanes.iter().map(|&lane| LaneRef { seq, lane }).collect(),
        events,
    };
    doc.select(Some(seq));
    doc.set_selection(want.clone());
    if *doc.selection() != want {
        return Err(crate::commands::failed(format!(
            "The window could not show that selection in sequence {seq}."
        )));
    }
    Ok(crate::commands::ran(doc))
}

/// `media.users`: `{"regions": [{event, seq, lane, name}]}`, the regions
/// that use media item `media` (in any take), by sequence, track and
/// time; `name` is the track's, safe to show. A media item the song does
/// not have is refused naming `media`. Changes nothing.
pub fn media_users(
    args: &[(String, ArgValue)],
    doc: &DocumentModel,
) -> Result<serde_json::Value, ControlError> {
    let id = MEDIA_USERS;
    check_names(id, args)?;
    let media = need_id(id, args, "media")?;
    let session = doc.session();
    let pool = session.media().map_err(|e| crate::commands::from_viz(&e))?;
    if !pool.iter().any(|m| m.id == media) {
        return Err(ControlError::params(
            id,
            format!("`media`: this song has no media item {media}"),
        ));
    }
    let users = session
        .media_users(media)
        .map_err(|e| crate::commands::from_viz(&e))?;
    let regions: Vec<serde_json::Value> = users
        .iter()
        .map(|u| {
            serde_json::json!({
                "event": u.event, "seq": u.seq, "lane": u.lane,
                "name": core_model::diff::shown_name(&u.lane_name),
            })
        })
        .collect();
    Ok(serde_json::json!({ "regions": regions }))
}
