//! Co-Producer's requests, previews and one-time tokens (plan 8a Task 4;
//! Rulings 3, 6 and 7). The session methods live in `session.rs`; this
//! module holds their rows, the preview builder and the pending preview.
//!
//! A preview runs on a clone of the session's `History` and never reaches
//! the host, the engine, the disk or the UI. Its token is tied to the
//! session's version, the present step's serial and the plan's canonical
//! text, and is taken at most once. Every input is hostile.

use crate::control::{ControlArg, ControlValue};
use crate::error::VizError;
use core_control::co_producer::{self as gate, MAX_PLAN, Planned};
use core_control::registry::{self, ArgValue};
use core_control::request::Command as ControlCommand;
use core_model::command::{Command, MixerCmd};
use core_model::diff;
use core_model::history::{History, RequestInfo};
use core_model::selection::ViewFilter;
use serde_json::{Map, Value};
use std::path::Path;

/// What a Co-Producer request is (Ruling 3).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CoProducerRequestRow {
    /// The name as given, trimmed.
    pub name: String,
    /// Its undo label, "Co-Producer: <Title>".
    pub label: String,
    /// A group of it is open now.
    pub group_open: bool,
    /// An earlier group of it made a step: the next is "(continued)".
    pub continued: bool,
}

impl From<RequestInfo> for CoProducerRequestRow {
    fn from(r: RequestInfo) -> Self {
        CoProducerRequestRow {
            name: r.name,
            label: r.label,
            group_open: r.group_open,
            continued: r.continued,
        }
    }
}

/// One line of a preview (Ruling 6).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ChangeItemRow {
    /// What it acts on; empty when `change` says all ([`Self::line`]).
    pub thing: String,
    /// What happens to it.
    pub change: String,
    /// It changes or removes the composer's work, so it needs their yes.
    pub composers_work: bool,
}

impl ChangeItemRow {
    /// The item as the sheet has it: `thing: change`.
    pub fn line(&self) -> String {
        if self.thing.is_empty() {
            return self.change.clone();
        }
        format!("{}: {}", self.thing, self.change)
    }
}

/// What a plan would change, and the token to apply it with (Ruling 7).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PreviewRow {
    /// 32 lowercase hex characters, taken once.
    pub token: String,
    /// Some item is the composer's work.
    pub needs_yes: bool,
    /// It unlocks a track, or changes a locked one: the composer is asked
    /// every time, and a standing approval does not answer.
    pub always_asks: bool,
    /// What changes, in order; what `always_asks` is about comes first.
    pub items: Vec<ChangeItemRow>,
}

/// One planned command of a preview or apply.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlannedRow {
    /// Registry ID.
    pub id: String,
    /// Its arguments.
    pub args: Vec<ControlArg>,
}

/// The FFI form of a planned command.
pub fn planned_row(p: Planned) -> PlannedRow {
    PlannedRow {
        id: p.id,
        args: p
            .args
            .into_iter()
            .map(|(name, v)| ControlArg {
                name,
                value: match v {
                    ArgValue::Text(value) => ControlValue::Text { value },
                    ArgValue::Flag(value) => ControlValue::Flag { value },
                    ArgValue::Int(value) => ControlValue::Int { value },
                },
            })
            .collect(),
    }
}

fn model(message: impl Into<String>) -> VizError {
    VizError::Model {
        message: message.into(),
    }
}

/// `args` of registry command `id`, validated by the registry (no unknown,
/// duplicate or missing argument, every value of its type), in registry
/// order.
pub fn validated(id: &str, args: &[ControlArg]) -> Result<Vec<(String, ArgValue)>, VizError> {
    let spec = registry::find(id).ok_or_else(|| model(registry::unknown(id).message))?;
    let mut params = Map::new();
    for a in args {
        // A null `IntOrNull` reaches the app as the registry's `none`
        // (`mixer.set_output`'s master): it is null again here.
        let nullable = spec
            .params
            .iter()
            .any(|p| p.name == a.name && matches!(p.kind, registry::ParamKind::IntOrNull { .. }));
        let v = match &a.value {
            ControlValue::Text { value } if nullable && value == registry::NULL_TEXT => Value::Null,
            ControlValue::Text { value } => Value::from(value.as_str()),
            ControlValue::Flag { value } => Value::from(*value),
            ControlValue::Int { value } => Value::from(*value),
        };
        if params.insert(a.name.clone(), v).is_some() {
            return Err(model(format!("{id}: `{}` is given twice", a.name)));
        }
    }
    registry::validate_args(spec, &params).map_err(|e| model(e.message))
}

/// `rows` checked as the Co-Producer socket checks a plan: 1 to
/// [`MAX_PLAN`] commands, each validated by the registry (no unknown,
/// duplicate or missing argument, every value of its type) with its args
/// in registry order, then admitted by the gate (Ruling 6: previewable,
/// explicit targets, Save without a path, nothing replaced).
pub fn plan_of(rows: &[PlannedRow]) -> Result<Vec<Planned>, VizError> {
    if rows.is_empty() || rows.len() > MAX_PLAN {
        return Err(model(format!("A plan holds 1 to {MAX_PLAN} commands.")));
    }
    let mut plan = Vec::with_capacity(rows.len());
    for r in rows {
        plan.push(Planned {
            id: r.id.clone(),
            args: validated(&r.id, &r.args)?,
        });
    }
    let c = ControlCommand::CoProducerPreview { plan, window: None };
    gate::admit(&c).map_err(|e| model(e.message))?;
    match c {
        ControlCommand::CoProducerPreview { plan, .. } => Ok(plan),
        _ => Err(model("not a plan")),
    }
}

/// Ruling 7's canonical text of a validated plan.
pub fn canonical(plan: &[Planned]) -> String {
    gate::canonical(plan)
}

/// A fresh token: 32 lowercase hex characters from 16 bytes of the
/// system's secure generator (`core_fsafe::random_bytes`: `/dev/urandom`
/// on Unix). No fallback: when it cannot be read, the preview fails.
pub fn fresh_token() -> Result<String, VizError> {
    let mut b = [0u8; 16];
    core_fsafe::random_bytes(&mut b).map_err(|e| VizError::Io {
        message: format!("The preview's token could not be made ({e})."),
    })?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// The session's latest preview (Ruling 7): one at a time, taken once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingPreview {
    /// Its token.
    pub token: String,
    /// The session's version when it was made.
    pub version: u64,
    /// The present step's serial when it was made.
    pub serial: u64,
    /// The song's path when it was made (None: untitled). A Save As ends
    /// the preview; a take or a check under another path is [`USED`].
    pub path: Option<std::path::PathBuf>,
    /// The plan's canonical text.
    pub canonical: String,
    /// Some item is the composer's work (plan 8b Ruling 11: a take then
    /// needs VizDAW's own approval).
    pub needs_yes: bool,
    /// The composer is asked every time ([`PreviewRow::always_asks`]).
    pub always_asks: bool,
    /// What it lists, for `co_producer_pending`.
    pub items: Vec<ChangeItemRow>,
    /// The MIDI files it read onto tracks, with their digests (final
    /// review I2): the take's apply must read the same bytes.
    pub files: Vec<crate::translate::midi::FileDigest>,
}

impl PendingPreview {
    /// The preview's row again.
    pub fn row(&self) -> PreviewRow {
        PreviewRow {
            token: self.token.clone(),
            needs_yes: self.needs_yes,
            always_asks: self.always_asks,
            items: self.items.clone(),
        }
    }
}

/// Which of VizDAW's own approvals a take has (plan 8b Ruling 11). A take
/// whose preview needs the composer's yes needs `Sheet` or `Standing`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CoProducerApproval {
    /// None: only a take that needs no yes goes through.
    None,
    /// The composer pressed Allow on VizDAW's approval sheet.
    Sheet,
    /// The asking app has the composer's standing approval.
    Standing,
}

/// Ruling 11's refusal of a take with no approval.
pub const NEEDS_APPROVAL: &str = "VizDAW's own approval is needed for this change.";

/// Ruling 7's refusals.
pub const USED: &str = "This preview was already used or replaced.";
/// The song moved since the preview.
pub const CHANGED: &str = "The song changed since the preview; preview again.";
/// The plan differs from the previewed one.
pub const NOT_PREVIEWED: &str = "These are not the previewed commands.";

/// Whether `pending` (already taken out of the session) lets `token` and
/// `plan` through now, at `version` and `serial`.
pub fn check_take(
    pending: Option<PendingPreview>,
    token: &str,
    plan: &[PlannedRow],
    now: Now<'_>,
) -> Result<(), VizError> {
    check_pending(pending.as_ref(), token, plan, now)
}

/// The session as a take finds it: its version, the present step's
/// serial and the song's path.
#[derive(Debug, Clone, Copy)]
pub struct Now<'a> {
    /// The session's version.
    pub version: u64,
    /// The present step's serial.
    pub serial: u64,
    /// The song's path (None: untitled).
    pub path: Option<&'a Path>,
}

/// [`check_take`]'s checks on a preview still in the session (plan 8b
/// Ruling 11): nothing is taken. A preview made under another path (the
/// song was saved as another since) is [`USED`] (release gate Task 5).
pub fn check_pending(
    pending: Option<&PendingPreview>,
    token: &str,
    plan: &[PlannedRow],
    now: Now<'_>,
) -> Result<(), VizError> {
    // Said whatever was previewed.
    gate::check_bounce(plan.iter().map(|p| p.id.as_str())).map_err(model)?;
    let Some(p) = pending.filter(|p| p.token == token && p.path.as_deref() == now.path) else {
        return Err(model(USED));
    };
    let (version, serial) = (now.version, now.serial);
    if p.version != version || p.serial != serial {
        return Err(model(CHANGED));
    }
    match plan_of(plan) {
        Ok(plan) if canonical(&plan) == p.canonical => Ok(()),
        _ => Err(model(NOT_PREVIEWED)),
    }
}

const CO_PRODUCER: &str = "Co-Producer: ";

/// The running plug-ins' parameter names and values, as `describe_with`
/// reads them.
fn param_lookup(
    host: &dyn crate::mixer_chores::PluginLookup,
) -> impl Fn(core_model::ids::PluginInstanceId, core_model::mixer::ParamId) -> Option<(String, f64)> + '_
{
    move |slot, param| {
        host.params(slot)?
            .into_iter()
            .find(|r| r.id == param.0)
            .map(|r| (r.name, r.value))
    }
}

/// Runs one previewed command on the clone, refused as its apply would
/// be: a region goes only on a track of its kind (slice s88 Task 14a).
fn run(
    h: &mut History,
    cmd: &core_model::command::Command,
    filter: &ViewFilter,
) -> Result<core_model::command::Report, VizError> {
    crate::tracks::check_placement(h.doc(), cmd)?;
    Ok(h.execute(cmd, filter)?)
}

/// What the run of `id` warns of, as lines under its title: each once, and
/// none asks (what it changes does).
fn warning_rows(id: &str, warnings: Vec<String>) -> Vec<ChangeItemRow> {
    let title = registry::find(id).map_or(id, |c| c.title);
    let mut out: Vec<ChangeItemRow> = Vec::new();
    for change in warnings {
        if out.iter().all(|r| r.change != change) {
            out.push(ChangeItemRow {
                thing: title.to_owned(),
                change,
                composers_work: false,
            });
        }
    }
    out
}

/// What `plan` would change (Ruling 6), worked out in order on a clone of
/// `history` with Co-Producer acting, as the apply will run it. `package`
/// is the song's file, if saved; `host` resolves plug-ins and reads the
/// running ones' parameters (plan 8d), changing nothing. Nothing outside
/// the clone changes.
pub fn preview_items(
    history: &History,
    package: Option<&Path>,
    plan: &[Planned],
    host: &dyn crate::mixer_chores::PluginLookup,
) -> Result<Vec<ChangeItemRow>, VizError> {
    preview_items_shown(history, package, None, plan, host).map(|p| p.items)
}

/// [`preview_items`] with `shown`, the sequence the window's transport
/// counts in (gap slice Task 17: the layout branches say positions in its
/// meter; `None` is the song's lowest-id sequence).
pub fn preview_items_shown(
    history: &History,
    package: Option<&Path>,
    shown: Option<u64>,
    plan: &[Planned],
    host: &dyn crate::mixer_chores::PluginLookup,
) -> Result<Previewed, VizError> {
    preview_document_shown(history, package, shown, plan, host).map(|(p, _)| p)
}

/// What a plan would change ([`preview_items_shown`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Previewed {
    /// Its lines, those about locked tracks first, so that no list that is
    /// cut leaves them out.
    pub items: Vec<ChangeItemRow>,
    /// [`PreviewRow::always_asks`].
    pub always_asks: bool,
}

/// [`preview_items`], with the clone's document after the plan: what the
/// apply must leave (gap slice spec §10, "preview equals apply").
pub fn preview_document(
    history: &History,
    package: Option<&Path>,
    plan: &[Planned],
    host: &dyn crate::mixer_chores::PluginLookup,
) -> Result<(Vec<ChangeItemRow>, core_model::document::Document), VizError> {
    let (p, doc) = preview_document_shown(history, package, None, plan, host)?;
    Ok((p.items, doc))
}

/// The slot whose state `cmds` set: a load of a preset of the user's.
fn own_preset_slot(cmds: &[Command]) -> Option<core_model::ids::PluginInstanceId> {
    match cmds.first() {
        Some(Command::Mixer(MixerCmd::SetPluginState { slot, .. })) => Some(*slot),
        _ => None,
    }
}

fn arg_text<'a>(args: &'a [(String, ArgValue)], name: &str) -> Option<&'a str> {
    args.iter().find_map(|(n, v)| match v {
        ArgValue::Text(t) if n == name => Some(t.as_str()),
        _ => None,
    })
}

/// [`preview_document`] with the shown sequence ([`preview_items_shown`]).
pub fn preview_document_shown(
    history: &History,
    package: Option<&Path>,
    shown: Option<u64>,
    plan: &[Planned],
    host: &dyn crate::mixer_chores::PluginLookup,
) -> Result<(Previewed, core_model::document::Document), VizError> {
    use crate::co_producer_ask as ask;
    let mut h = history.clone();
    if let Some(why) = h.acting_refusal() {
        return Err(VizError::Busy {
            message: why.to_string(),
        });
    }
    h.set_acting(true)?;
    let (mut first, mut out) = (Vec::new(), Vec::new());
    // What is in no song asks every time too.
    let mut always_asks = plan
        .iter()
        .any(|p| core_control::co_producer::always_asks(&p.id));
    let mut presets = crate::session::presets::commands::Planned::default();
    let filter = ViewFilter::default();
    for p in plan {
        match p.id.as_str() {
            "edit.undo" | "edit.redo" => {
                let undo = p.id == "edit.undo";
                // An open request group closes first: its label is the one
                // the step gets.
                let label = if undo { h.undo_label() } else { h.redo_label() };
                let Some(label) = label.map(str::to_string) else {
                    return Err(model(if undo {
                        "There is nothing to undo."
                    } else {
                        "There is nothing to redo."
                    }));
                };
                let before = h.doc().clone();
                if undo {
                    h.undo()?;
                } else {
                    h.redo()?;
                }
                let items = diff::describe(&before, h.doc());
                // Ruling 7, P4: undoing Co-Producer's step only restores
                // the composer's song; redoing one needs no yes only when
                // all it does is add.
                let ours = label.starts_with(CO_PRODUCER)
                    && (undo || items.iter().all(|i| i.change == "added"));
                out.push(ChangeItemRow {
                    thing: if undo { "Undo" } else { "Redo" }.to_string(),
                    change: format!("\"{}\"", diff::shown_name(&label)),
                    composers_work: !ours,
                });
                let mut rows: Vec<ChangeItemRow> = items
                    .into_iter()
                    .map(|i| ChangeItemRow {
                        thing: i.thing,
                        change: i.change,
                        composers_work: !ours,
                    })
                    .collect();
                // What is on a locked track, and its lock, ask whoever's
                // step it is.
                let lines = ask::unlocked_or_changed(&before, h.doc());
                ask::say_lock_lines(&lines, &mut rows);
                always_asks |= !lines.is_empty();
                let (locks, rest) = ask::lock_lines_first(&lines, rows);
                first.extend(locks);
                out.extend(rest);
            }
            // Save, then spec §12 C1's commands and the layout's marks
            // (gap slice Task 17): described in words, never run.
            id if gate::OWN_BRANCHES.contains(&id) => {
                out.extend(crate::co_producer_branches::branch_items(
                    h.doc(),
                    package,
                    shown.map(core_model::ids::SeqId),
                    host,
                    &mut presets,
                    p,
                )?);
            }
            id => {
                // Every other command is the table's (gap slice spec
                // §5.2); an id it does not hold is refused.
                let Some(entry) = crate::translate::entry(id) else {
                    return Err(model(format!("Co-Producer cannot preview {id} yet.")));
                };
                if entry.arm_eq {
                    // Plan 8d Ruling 1: new strips get the EQ the apply
                    // gives them, so the clone is armed first.
                    crate::bundled::arm(&mut h);
                }
                if id == "mixer.load_preset" {
                    presets.check_load(h.doc(), &p.args)?;
                }
                let cmds = crate::translate::translate(h.doc(), id, &p.args, host)?;
                // A translator with nothing to do changes nothing (a fade
                // already of that shape).
                if cmds.is_empty() {
                    continue;
                }
                let before = h.doc().clone();
                let mut warnings = Vec::new();
                for cmd in &cmds {
                    warnings.extend(run(&mut h, cmd, &filter)?.warnings);
                }
                let left = crate::translate::pattern::left(&before, id, &p.args);
                warnings.extend(left.map(str::to_owned));
                let items = match (own_preset_slot(&cmds), arg_text(&p.args, "preset")) {
                    // Its values are in the plug-in's own bytes.
                    (Some(slot), Some(name)) if id == "mixer.load_preset" => {
                        vec![diff::preset_load_item(&before, slot, name)]
                    }
                    _ => diff::describe_with(&before, h.doc(), &param_lookup(host)),
                };
                let step = ask::Step {
                    before: &before,
                    after: h.doc(),
                    cmds: &cmds,
                };
                let rows = ask::decide(&step, items, host);
                let lines = ask::unlocked(&before, h.doc());
                always_asks |= !lines.is_empty();
                let (locks, rest) = ask::lock_lines_first(&lines, rows);
                first.extend(locks);
                out.extend(rest);
                out.extend(warning_rows(id, warnings));
            }
        }
    }
    first.extend(out);
    let previewed = Previewed {
        items: first,
        always_asks,
    };
    Ok((previewed, h.doc().clone()))
}

#[cfg(test)]
mod tests {
    use super::run;
    use core_engine::fixtures::Builder;
    use core_model::command::{Command, EventCmd};
    use core_model::event::Fade;
    use core_model::history::History;
    use core_model::selection::ViewFilter;
    use core_model::time::Tick;

    /// Slice s88 Task 14a: the preview refuses what the apply refuses, so
    /// no plan previews a MIDI region onto an audio track.
    #[test]
    fn a_preview_refuses_a_region_on_a_track_of_another_kind() {
        let mut b = Builder::new();
        let (seq, keys) = b.sequence("Song", "Keys", None).unwrap();
        let notes = b.notes(seq, keys, &[(0, 60, 0x8000, 100)]).unwrap();
        let audio = b.lane(seq, "Audio", None).unwrap();
        let media = b.media("Media/a.caf", 4_800, 1).unwrap();
        let fade = Fade::default();
        b.region(seq, audio, 0, media, 0, 4_800, 0.0, fade, fade)
            .unwrap();
        let mut h = History::new(b.finish());
        let to = |lane| {
            Command::Event(EventCmd::Move {
                events: notes.clone(),
                delta: Tick(0),
                to_lane: Some((seq, lane)),
            })
        };
        let filter = ViewFilter::default();
        match run(&mut h, &to(audio), &filter) {
            Err(crate::VizError::Model { message }) => {
                assert_eq!(message, crate::tracks::MIDI_ON_AUDIO);
            }
            other => panic!("{other:?}"),
        }
        assert!(run(&mut h, &to(keys), &filter).is_ok());
    }
}
