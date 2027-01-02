//! The Media Pool's rows, actions and Compact's offer (slice 10j Task 1;
//! Swift `M/MediaModel.swift` and `M/CopiesOffer.swift`): what the pool
//! window and pane show, the actions on a document's items and the three
//! channel commands. Every action acts on the `DocumentModel` it is given,
//! and each refuses while a drag is open.
//!
//! The rows themselves are [`DocumentModel::media_rows`], read once per
//! media version; the views hold [`PoolRow`]s built from them.

use std::collections::BTreeSet;

use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use core_model::lane::valid_name;
use vizdaw_ffi::edit::LaneRef;
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_ffi::session::CopyRow;
use vizdaw_ffi::{DocSnapshot, MediaOriginRow, MediaRow, MediaUseRow, VizError};

use crate::alerts::AlertItem;
use crate::arrangement::bar_at;
use crate::commands::{Ran, check_names, from_viz, ran};
use crate::document::DocumentModel;
use crate::editor::GESTURE_OPEN;
use crate::hidden_tracks::left_out_text;
use crate::relink::reason_text;
use crate::song_notes::sentence;

/// The alert title of a failed rename (`M/MediaModel.swift:144`).
pub const RENAME_FAILED: &str = "Rename Failed";
/// The alert title of a failed Compact (`M/MediaModel.swift:149`).
pub const COMPACT_FAILED: &str = "Compact Failed";
/// The alert title of a failed Delete (`M/MediaModel.swift:178`).
pub const DELETE_FAILED: &str = "Delete Failed";
/// The status when no region uses an item (`M/MediaModel.swift:209`).
pub const NO_USERS: &str = "No region uses this item.";
/// `media.rename` without an item of the pool
/// (`M/ControlCommands.swift:510`).
pub const BAD_MEDIA: &str = "media.rename: `media` must name a media item (see state.get media)";
/// `media.rename` with a blank name (`M/ControlCommands.swift:513`).
pub const EMPTY_NAME: &str = "media.rename: the name is empty";
/// The status when a name holds a control or zero-width character
/// (Ruling 8; new text).
pub const BAD_NAME: &str = "A media name cannot hold control characters.";
/// The channel's words for the same refusal (Ruling 8).
const BAD_NAME_PARAM: &str = "media.rename: a media name cannot hold control characters.";

/// The status when only loops use an item: there is no region to select.
pub const LOOPER_USES: &str = "A looper uses this item.";

/// The pool's commands: the two windows and the two key-only edits.
pub const MEDIA_POOL_COMMANDS: &[&str] = &[
    "window.media_pool",
    "window.song_notes",
    "media.compact",
    "media.rename",
];

/// The status when Delete's regions changed between the question and the
/// answer (Ruling 6; new text).
pub fn users_changed(name: &str) -> String {
    format!("The regions using \u{201C}{name}\u{201D} changed; choose Delete again.")
}

// ---- The rows ----

/// One media-pool row as the window shows it (`M/MediaModel.swift:5-16`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolRow {
    pub id: u64,
    pub name: String,
    pub duration: String,
    pub channels: String,
    pub origin: String,
    pub uses: u32,
    pub used: String,
    /// Why it is offline; empty when online.
    pub offline: String,
}

/// The row the window shows for `r` (`M/MediaModel.swift:81-87`).
pub fn pool_row(r: &MediaRow) -> PoolRow {
    PoolRow {
        id: r.id,
        name: r.name.clone(),
        duration: duration(r.frames, r.sample_rate),
        channels: match r.channels {
            1 => "Mono".into(),
            2 => "Stereo".into(),
            n => format!("{n} channels"),
        },
        origin: origin_text(r.origin).into(),
        uses: r.uses,
        used: format!("{:.0} %", r.used_percent),
        offline: r.offline.map(reason_text).unwrap_or("").into(),
    }
}

/// `m:ss.t`, or `h:mm:ss.t` from an hour on; a rate of 0 counts as 1
/// (`M/MediaModel.swift:90-96`).
pub fn duration(frames: u64, rate: u32) -> String {
    let rate = u128::from(rate.max(1));
    // Tenths of a second, rounded half up, in integers.
    let tenths = (u128::from(frames) * 20 + rate) / (2 * rate);
    let (h, rest) = (tenths / 36_000, tenths % 36_000);
    let (m, t) = (rest / 600, rest % 600);
    let s = format!("{:02}.{}", t / 10, t % 10);
    if h > 0 {
        format!("{h}:{m:02}:{s}")
    } else {
        format!("{m}:{s}")
    }
}

/// Where an item came from (`M/MediaModel.swift:98-105`).
pub fn origin_text(o: MediaOriginRow) -> &'static str {
    match o {
        MediaOriginRow::Imported => "Imported",
        MediaOriginRow::Recorded => "Recorded",
        MediaOriginRow::Bounced => "Bounced",
        MediaOriginRow::ExternalEdit => "External Edit",
        MediaOriginRow::Looped => "Looped",
    }
}

/// The items no region uses (`M/MediaModel.swift:221`).
pub fn unused(rows: &[PoolRow]) -> BTreeSet<u64> {
    rows.iter().filter(|r| r.uses == 0).map(|r| r.id).collect()
}

// ---- The actions ----

/// A pool edit (one undo step): refused while a drag is open; a failure is
/// the document's alert `title`. Whether it applied
/// (`M/MediaModel.swift:122-137`).
fn act(
    doc: &mut DocumentModel,
    title: &str,
    body: impl FnOnce(&DocumentModel) -> Result<DocSnapshot, VizError>,
) -> bool {
    if doc.gesture_open() {
        doc.set_status(Some(GESTURE_OPEN.into()));
        return false;
    }
    match body(doc) {
        Ok(snapshot) => {
            doc.apply(snapshot);
            doc.refresh_selection();
            doc.media_version += 1;
            true
        }
        Err(e) => {
            doc.alert = Some(AlertItem::from_error(&e, title));
            false
        }
    }
}

/// Renames item `media` (trimmed; a blank or unchanged name does nothing;
/// a name that holds a control or zero-width character is refused with
/// the status [`BAD_NAME`], Ruling 8) (`M/MediaModel.swift:141-145`).
pub fn rename(doc: &mut DocumentModel, media: u64, name: &str) -> bool {
    let name = name.trim();
    if name.is_empty() {
        return false;
    }
    let same = doc
        .media_rows()
        .iter()
        .find(|r| r.id == media)
        .is_some_and(|r| r.name == name);
    if same {
        return false;
    }
    let Some(name) = valid_name(name) else {
        doc.set_status(Some(BAD_NAME.into()));
        return false;
    };
    let name = name.to_owned();
    act(doc, RENAME_FAILED, |d| {
        d.session().rename_media(media, name)
    })
}

/// Compact: every unused item goes (one undo step).
pub fn compact(doc: &mut DocumentModel) -> bool {
    act(doc, COMPACT_FAILED, |d| d.session().compact_media())
}

/// What the Media Pool's Compact button leaves to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompactOutcome {
    /// Compact failed (the alert, or the drag's status).
    Failed,
    /// Compact is done; nothing more to show.
    Done,
    /// Compact is done, and the song keeps old Co-Producer copies.
    Offer(CopiesOffer),
    /// Compact is done, but the copies could not be listed.
    Report(Vec<String>),
}

/// The Media Pool's Compact buttons: [`compact`], then the offer to remove
/// old Co-Producer copies when the song has any (plan 8b Ruling 8). Never
/// under the control channel, whose calls open no sheet
/// (`M/MediaModel.swift:155-165`).
pub fn compact_from_menu(doc: &mut DocumentModel, channel_on: bool) -> CompactOutcome {
    if !compact(doc) {
        return CompactOutcome::Failed;
    }
    if channel_on {
        return CompactOutcome::Done;
    }
    match doc.session().co_producer_copies() {
        Ok(copies) => CopiesOffer::new(&copies).map_or(CompactOutcome::Done, CompactOutcome::Offer),
        Err(e) => CompactOutcome::Report(vec![format!(
            "Old Co-Producer copies could not be listed: {}.",
            sentence(&e)
        )]),
    }
}

/// Deletes item `media` and its regions (ask with [`delete_question`]
/// first). The caller drops the id from its own selection (Ruling 4)
/// (`M/MediaModel.swift:177-181`).
pub fn remove(doc: &mut DocumentModel, media: u64) -> bool {
    act(doc, DELETE_FAILED, |d| d.session().remove_media(media))
}

/// The regions using `media`; an unreadable list is empty
/// (`M/MediaModel.swift:183-186`).
pub fn users(doc: &DocumentModel, media: u64) -> Vec<MediaUseRow> {
    doc.session().media_users(media).unwrap_or_default()
}

/// What Delete asks first, and the regions it listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteQuestion {
    pub media: u64,
    /// The item's name when it was asked (for the status of a changed
    /// answer).
    pub name: String,
    pub text: String,
    /// The events listed, which the answer checks again (Ruling 6).
    pub users: Vec<u64>,
}

/// What Delete asks first; `None` when no region uses the item
/// (`M/MediaModel.swift:190-201`). Lists at most 8 places.
pub fn delete_question(doc: &DocumentModel, media: u64) -> Option<DeleteQuestion> {
    let used = users(doc, media);
    let name = doc
        .media_rows()
        .iter()
        .find(|r| r.id == media)?
        .name
        .clone();
    if used.is_empty() {
        return None;
    }
    Some(question(doc, media, name, &used))
}

/// The question for `used`, which is not empty (`M/MediaModel.swift:193-200`).
fn question(doc: &DocumentModel, media: u64, name: String, used: &[MediaUseRow]) -> DeleteQuestion {
    let places: Vec<String> = used
        .iter()
        .take(8)
        .map(|u| {
            let meter = doc.sequence_info(u.seq).map(|i| i.meter.as_slice());
            let bar = bar_at(u.tick, meter.unwrap_or(&[])).number;
            format!("{} \u{203A} {}, bar {bar}", u.sequence, u.lane_name)
        })
        .collect();
    let more = if used.len() > 8 {
        format!("\n\u{2026} and {} more", used.len() - 8)
    } else {
        String::new()
    };
    let n = used.len();
    let text = format!(
        "\u{201C}{name}\u{201D} is used by {n} region{}:\n{}{more}\nDelete the item and these regions?",
        if n == 1 { "" } else { "s" },
        places.join("\n"),
    );
    DeleteQuestion {
        media,
        name,
        text,
        users: used.iter().map(|u| u.event).collect(),
    }
}

/// The status when Delete cannot read the regions using an item. Swift
/// read an unreadable list as empty and removed the item without asking
/// (`M/MediaModel.swift:183-186`, `S/MediaPoolWindow.swift:196-201`); we
/// refuse instead (the 10j final review, fix 1). New text, shaped as
/// `song_notes::not_opened` (`M/SongNotes.swift:18`).
pub fn users_unread(name: &str, e: &VizError) -> String {
    format!(
        "The regions using \u{201C}{name}\u{201D} could not be read: {}.",
        sentence(e)
    )
}

/// What Delete does for an item (`S/MediaPoolWindow.swift:196-201`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeletePlan {
    /// Regions use the item: ask first.
    Ask(DeleteQuestion),
    /// No region uses it: remove it at once.
    Now,
    /// An unknown item, or users that could not be read (the status says
    /// why): nothing.
    Nothing,
}

/// Delete's plan from the item's users read now, never the rows' Uses:
/// those are read once per media version, which a region edit does not
/// move (the 10j final review, fix 1). An item is removed without asking
/// only when its row is there and the read found no region.
pub fn delete_plan(doc: &mut DocumentModel, media: u64) -> DeletePlan {
    let Some(name) = doc
        .media_rows()
        .iter()
        .find(|r| r.id == media)
        .map(|r| r.name.clone())
    else {
        return DeletePlan::Nothing;
    };
    match doc.session().media_users(media) {
        Err(e) => {
            doc.set_status(Some(users_unread(&name, &e)));
            DeletePlan::Nothing
        }
        Ok(used) if used.is_empty() => DeletePlan::Now,
        Ok(used) => DeletePlan::Ask(question(doc, media, name, &used)),
    }
}

/// Delete's answer: the users are read again, and the item goes only when
/// they are the regions the question listed. Otherwise nothing is removed
/// and the status says so (Ruling 6).
pub fn delete_answered(doc: &mut DocumentModel, q: &DeleteQuestion) -> bool {
    if doc.gesture_open() {
        doc.set_status(Some(GESTURE_OPEN.into()));
        return false;
    }
    let now: BTreeSet<u64> = users(doc, q.media).iter().map(|u| u.event).collect();
    let listed: BTreeSet<u64> = q.users.iter().copied().collect();
    if now != listed {
        doc.set_status(Some(users_changed(&q.name)));
        return false;
    }
    remove(doc, q.media)
}

/// Selects the regions using `media` in the first sequence that has one,
/// and shows that sequence (`M/MediaModel.swift:205-219`). Those on hidden
/// tracks are left out, and the status line says so.
pub fn select_users(doc: &mut DocumentModel, media: u64) {
    let used = users(doc, media);
    let Some(first) = used.first() else {
        let rows = doc.media_rows();
        let looped = rows.iter().any(|r| r.id == media && r.uses > 0);
        let why = if looped { LOOPER_USES } else { NO_USERS };
        doc.set_status(Some(why.into()));
        return;
    };
    let seq = first.seq;
    doc.select(Some(seq));
    let hidden: BTreeSet<u64> = doc.hidden_lanes().map(|l| l.id).collect();
    let (away, mine): (Vec<&MediaUseRow>, Vec<_>) = used
        .iter()
        .filter(|u| u.seq == seq)
        .partition(|u| hidden.contains(&u.lane));
    let away: BTreeSet<u64> = away.iter().map(|u| u.lane).collect();
    let mut lanes: Vec<LaneRef> = Vec::new();
    for u in &mine {
        let l = LaneRef { seq, lane: u.lane };
        if !lanes.contains(&l) {
            lanes.push(l);
        }
    }
    doc.set_selection(SelectionRow {
        time_range: None,
        lanes,
        events: mine.iter().map(|u| u.event).collect(),
    });
    if !away.is_empty() {
        doc.set_status(Some(left_out_text(away.len())));
    }
}

/// The pool's Import…: into the pool only, no regions
/// (`M/MediaModel.swift:234`).
pub fn import_into_pool(doc: &mut DocumentModel, paths: Vec<String>) {
    doc.import_audio_at(paths, None);
}

/// The item's file (Reveal in Finder) (`M/MediaModel.swift:237`).
pub fn file(doc: &DocumentModel, media: u64) -> Option<String> {
    doc.session().media_file(media).ok()
}

// ---- Compact's offer ----

/// One copy in Compact's offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyChoice {
    /// The copy's folder name, which removal takes.
    pub name: String,
    /// About what removing it frees ("about 12.4 MB").
    pub size: String,
    pub chosen: bool,
}

/// Compact's offer to remove old Co-Producer copies (plan 8b Ruling 8; Swift
/// `M/CopiesOffer.swift`): one row per copy, oldest first, none chosen.
/// Only a click on Remove Selected removes anything, and only what was
/// chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopiesOffer {
    pub rows: Vec<CopyChoice>,
}

impl CopiesOffer {
    /// `None` when there are no copies; none is chosen.
    pub fn new(copies: &[CopyRow]) -> Option<CopiesOffer> {
        if copies.is_empty() {
            return None;
        }
        Some(CopiesOffer {
            rows: copies
                .iter()
                .map(|c| CopyChoice {
                    name: c.name.clone(),
                    size: Self::size(c.bytes),
                    chosen: false,
                })
                .collect(),
        })
    }

    /// Ticks or unticks the row `name`; an unknown name changes nothing.
    pub fn toggle(&mut self, name: &str) {
        if let Some(r) = self.rows.iter_mut().find(|r| r.name == name) {
            r.chosen = !r.chosen;
        }
    }

    /// Whether a row is chosen (Remove Selected is enabled).
    pub fn can_remove(&self) -> bool {
        self.rows.iter().any(|r| r.chosen)
    }

    /// Ruling 8's text.
    pub fn message(&self) -> String {
        let n = self.rows.len();
        format!(
            "Compact Media is done. This song also keeps {n} {} Co-Producer saved before its \
             requests. Choose any you no longer need: they go to the Trash, and the files only \
             they use go when you next save.",
            if n == 1 { "copy" } else { "copies" }
        )
    }

    /// Removes the chosen copies; the problem lines (copies skipped or
    /// kept). Nothing is asked of the session when none is chosen
    /// (`M/CopiesOffer.swift:46-54`).
    pub fn remove(&self, doc: &DocumentModel) -> Vec<String> {
        let names: Vec<String> = self
            .rows
            .iter()
            .filter(|r| r.chosen)
            .map(|r| r.name.clone())
            .collect();
        if names.is_empty() {
            return Vec::new();
        }
        match doc.session().remove_co_producer_copies(names) {
            Ok(done) => done.problems,
            Err(e) => vec![format!("Old copies not removed: {}.", sentence(&e))],
        }
    }

    /// "about 12.4 MB": decimal units; under a megabyte in whole
    /// kilobytes, rounded up (`M/CopiesOffer.swift:58-63`).
    pub fn size(bytes: u64) -> String {
        let b = bytes as f64;
        if b >= 1e9 {
            format!("about {:.1} GB", b / 1e9)
        } else if b >= 1e6 {
            format!("about {:.1} MB", b / 1e6)
        } else {
            format!("about {} KB", ((b / 1000.0).ceil() as u64).max(1))
        }
    }
}

// ---- The control channel ----

fn unknown(id: &str) -> ControlError {
    ControlError::new(ErrorCode::Unavailable, format!("There is no command {id}."))
}

/// A menu entry (`Window › Media Pool` and `Window › Song Notes`); Compact
/// and Rename are key-only.
pub fn perform_from_menu(id: &str, doc: &mut DocumentModel) -> Result<Ran, ControlError> {
    match id {
        "window.media_pool" => Ok(Ran {
            open_media_pool: true,
            ..ran(doc)
        }),
        crate::song_notes::COMMAND => crate::song_notes::from_menu(doc),
        _ => Err(unknown(id)),
    }
}

/// The channel's entry (`M/ControlCommands.swift:492-493,504-516`). Every
/// refusal is made before any call.
pub fn run(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    match id {
        "window.media_pool" => {
            check_names(id, args)?;
            Ok(Ran {
                open_media_pool: true,
                ..ran(doc)
            })
        }
        crate::song_notes::COMMAND => crate::song_notes::run(args, doc),
        "media.compact" => {
            check_names(id, args)?;
            refuse_drag(doc)?;
            let snapshot = doc.session().compact_media().map_err(|e| from_viz(&e))?;
            applied(doc, snapshot)
        }
        "media.rename" => run_rename(id, args, doc),
        _ => Err(unknown(id)),
    }
}

/// `unavailable` [`GESTURE_OPEN`] while a drag is open.
fn refuse_drag(doc: &DocumentModel) -> Result<(), ControlError> {
    if doc.gesture_open() {
        return Err(ControlError::new(ErrorCode::Unavailable, GESTURE_OPEN));
    }
    Ok(())
}

/// A channel edit's snapshot, applied; the answer.
fn applied(doc: &mut DocumentModel, snapshot: DocSnapshot) -> Result<Ran, ControlError> {
    doc.apply(snapshot);
    doc.refresh_selection();
    doc.media_version += 1;
    Ok(ran(doc))
}

fn run_rename(
    id: &str,
    args: &[(String, ArgValue)],
    doc: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    check_names(id, args)?;
    let Some((_, name)) = args.iter().find(|(n, _)| n == "name") else {
        return Err(ControlError::dialog("Rename Media", &["name"]));
    };
    let ArgValue::Text(name) = name else {
        return Err(ControlError::params(id, "`name` is text"));
    };
    let bad_media = || ControlError::new(ErrorCode::InvalidParams, BAD_MEDIA);
    let media = args
        .iter()
        .find(|(n, _)| n == "media")
        .and_then(|(_, v)| match v {
            ArgValue::Int(i) => u64::try_from(*i).ok(),
            _ => None,
        })
        .ok_or_else(bad_media)?;
    let row_name = doc
        .media_rows()
        .iter()
        .find(|r| r.id == media)
        .map(|r| r.name.clone())
        .ok_or_else(bad_media)?;
    if name.trim().is_empty() {
        return Err(ControlError::new(ErrorCode::InvalidParams, EMPTY_NAME));
    }
    let Some(name) = valid_name(name) else {
        return Err(ControlError::new(ErrorCode::InvalidParams, BAD_NAME_PARAM));
    };
    refuse_drag(doc)?;
    if name == row_name {
        return Ok(ran(doc));
    }
    // The model edit is the translator table's, as Co-Producer's preview
    // builds it (gap slice Task 15).
    crate::translated_commands::explicit(id, args, doc)
}
