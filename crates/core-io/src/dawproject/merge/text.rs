//! The merge's report text (plan 6e Task 5, Ruling 15): every line a
//! merge adds to its report, the preview's summary and the refusal when
//! the exported sequence is gone. The core owns every sentence; the app
//! never builds one.

use super::decide::MergePreview;
use crate::report::ItemKind;

// ---------------------------------------------------------------- Conflicts

/// Conflicts: a track's notes or regions changed on both sides; theirs
/// became an alternate take. Detail [`conflict_take`], and why when the
/// track plays with a pattern ([`track_plays`]).
pub const CONFLICT_TAKE: &str =
    "Tracks changed here and in the other DAW (the other DAW's version is an alternate take)";
/// Conflicts: a track only theirs changed, which the merge does not edit
/// (it plays its own loop or length, with play quantize or with a
/// pattern); theirs became an alternate take. Detail as [`CONFLICT_TAKE`]'s.
pub const THEIRS_TAKE: &str =
    "Tracks the other DAW changed (the other DAW's version is an alternate take)";
/// Conflicts: a setting changed on both sides; ours was kept. Detail
/// [`conflict_setting`].
pub const CONFLICT_SETTING: &str =
    "Settings changed here and in the other DAW (kept as they are here)";
/// Conflicts: tracks theirs deleted that hold what the file cannot carry
/// (Ruling 7). Detail: the track, or [`patterns_stay`].
pub const KEPT_EMPTY: &str =
    "Tracks the other DAW deleted that hold what the file cannot carry (kept, emptied)";
/// Conflicts: parts theirs deleted that ours changed. Detail: the part.
pub const DELETED_THERE: &str = "Parts the other DAW deleted that were changed here (kept)";
/// Conflicts: parts ours deleted that theirs changed. Detail: the part.
pub const DELETED_HERE: &str = "Parts deleted here that the other DAW changed (left deleted)";
/// Conflicts: parts added here and in the other DAW under one name, that
/// differ (Task 5 fix round 1). Detail: the part.
pub const ADDED_BOTH: &str =
    "Parts added here and in the other DAW under the same name (kept as they are here)";

/// Conflicts: changes the other DAW made that the merge does not apply
/// (Task 6 fix rounds 1 and 2): an automation curve on a track that plays
/// its own loop, its own length, with play quantize or with a pattern (the
/// reason in the detail's part: "Track 'X': level automation (the track
/// plays its own loop)"), an instrument swap, a plug-in state dropped, a curve on a
/// new track for a parameter its target track already automates in the
/// file (detail [`doubled_curve`], as it is), a curve whose strip, send
/// or plug-in this project does not hold (the reason in the detail's
/// part, [`missing_target`]), a send's or plug-in's curve in a file
/// matched without VizDAW's tags ([`CURVES_UNMATCHED`], as it is), a change
/// to a locked track ([`track_locked`]). Notes and regions on a track that
/// plays its own loop or a pattern go under [`CONFLICT_TAKE`] instead, or
/// under [`THEIRS_TAKE`] when only theirs changed the track. Detail
/// [`conflict_setting`].
pub const NOT_APPLIED: &str =
    "Changes the other DAW made that VizDAW does not apply (kept as they are here)";
/// Conflicts: looped MIDI regions to write out ([`LOOPS_WRITTEN`]) with too
/// many repeats for it. Detail: [`region_at`].
pub const LOOPS_KEPT: &str =
    "Looped regions with too many repeats to write out as notes (their loop stays as it is here)";

// ---------------------------------------------------------------- Changed

/// Changed: shared-sequence uses edited differently (Ruling 8). Detail:
/// the sequence, "Sequence '<name>'".
pub const PRIVATE_COPIES: &str =
    "Uses of a shared sequence edited differently became private copies";
/// Changed: looped uses whose passes the other DAW edited differently
/// (Ruling 8). Detail: "Track '<track>': use of '<sequence>'".
pub const LOOPS_UNROLLED: &str = "Looped uses edited on some passes became notes";
/// Changed: other uses whose edit their sequence cannot play the same (a
/// nested use's, an inner track with its own loop, length or play
/// quantize, an automation curve's, any use with a format-1 snapshot,
/// Ruling 3), replaced by what they play (Task 6b fix round 1). Detail:
/// "Track '<track>': use of '<sequence>'".
pub const USES_AS_NOTES: &str = "Uses of a sequence turned into the notes they play";
/// Changed: looped MIDI regions that could not go on looping: theirs
/// changed only some of their repeats, or the merge moved the end of a loop
/// until the next region. Detail: [`region_at`].
pub const LOOPS_WRITTEN: &str =
    "Looped regions whose repeats no longer play alike (the loop was written out as notes)";
/// Changed: loops until the next region that play more repeats than before,
/// on tracks whose notes theirs did not change. Detail: [`region_at`].
pub const LOOPS_LONGER: &str =
    "Looped regions that now repeat more often than before (they play on to the end of the song)";
/// Changed: loops until the next region on locked tracks that play fewer
/// repeats than before: a locked track takes no written-out notes. Detail:
/// [`region_at`].
pub const LOOPS_SHORTER: &str = "Looped regions on locked tracks that now repeat less often than before (they stop at the end of the song)";
/// Changed: patterns that looped until the next region and would stop
/// earlier. They have no notes to write out: they repeat as often as they
/// did. Detail: [`region_at`].
pub const PATTERNS_COUNTED: &str =
    "Looped patterns that no longer follow the end of the song (they repeat as often as before)";
/// Changed: the automation of sends ours kept to a bus the other DAW
/// removed, removed with those sends (Task 7 case B re-review, N2).
/// Detail: "Strip '<strip>': send to '<bus>'".
pub const SEND_CURVES_GONE: &str =
    "Automation of sends to buses the other DAW removed (removed with the sends)";
/// Changed: the strips of buses and tracks the other DAW deleted that held
/// VizDAW's built-in effects, which the file does not hold, removed with
/// their strips. Detail: "Strip '<strip>'", with " (track '<track>')" when
/// its track has another name.
pub const BUILTINS_GONE: &str =
    "Strips the other DAW deleted that held built-in effects (removed with them)";
/// Changed: ours' loops with an output of their own to a bus the other DAW
/// removed, or routed back to their looper's channel. They play through that
/// channel again. Detail: "Strip '<strip>': Loop <1 or 2> to '<bus>'".
pub const LOOPS_BACK: &str =
    "Loops whose bus the other DAW removed or routed into their channel (back on their channel)";

// ---------------------------------------------------------------- Left out

/// Left out: devices theirs replaced with plug-ins VizDAW cannot host
/// (Ruling 10). Detail: the plug-in's name.
pub const VST_KEPT: &str =
    "Plug-ins the other DAW replaced with ones VizDAW cannot host (kept as they are here)";

// ---------------------------------------------------------------- Notes

/// Note: replaces `import::FROM_VIZDAW` in a merge. `<yyyy-mm-dd>` is the
/// export's date in UTC ([`merged`]).
pub const MERGED: &str =
    "This file was merged into the project it came from (the export of <yyyy-mm-dd>)";
/// Note: the file lost VizDAW's track tags ([`Matches::heuristic`]).
///
/// [`Matches::heuristic`]: super::matching::Matches::heuristic
pub const BY_NAME: &str =
    "The file lost VizDAW's track tags; tracks were matched by name and order";
/// Note: the user chose the snapshot.
pub const SNAPSHOT_CHOSEN: &str =
    "The file lost its export ID; it was compared with the export you chose";
/// Note: a format-1 snapshot (Ruling 3); every such merge is matched by
/// name and order.
pub const OLD_EXPORT: &str =
    "This export was made before merging existed; tracks were matched by name and order";
/// Note: shared-sequence edits play outside the merged sequence too
/// (Ruling 8). Detail: the sequence, "Sequence '<name>'".
pub const SHARED_ELSEWHERE: &str =
    "Edits to shared sequences also play where they are used outside the merged sequence";
/// Note: a conflict take holds only the conflicting part of a split track
/// (Ruling 6). Detail: the track.
pub const TAKE_PARTS: &str = "An alternate take holds only the other DAW's changed part of a track";

// ---------------------------------------------------------------- summaries

/// The summary when the merge has nothing to do.
pub const NOTHING: &str = "Nothing to merge: the file matches the project.";

/// The refusal when the project no longer has the exported sequence.
pub const SEQUENCE_GONE: &str =
    "The sequence this file was exported from is no longer in the project.";

/// Every report line above with the group it goes in, for the app's
/// grouping and the tests.
pub const LINES: [(&str, ItemKind); 26] = [
    (CONFLICT_TAKE, ItemKind::Conflict),
    (THEIRS_TAKE, ItemKind::Conflict),
    (CONFLICT_SETTING, ItemKind::Conflict),
    (KEPT_EMPTY, ItemKind::Conflict),
    (DELETED_THERE, ItemKind::Conflict),
    (DELETED_HERE, ItemKind::Conflict),
    (ADDED_BOTH, ItemKind::Conflict),
    (NOT_APPLIED, ItemKind::Conflict),
    (LOOPS_KEPT, ItemKind::Conflict),
    (PRIVATE_COPIES, ItemKind::Changed),
    (LOOPS_UNROLLED, ItemKind::Changed),
    (USES_AS_NOTES, ItemKind::Changed),
    (LOOPS_WRITTEN, ItemKind::Changed),
    (LOOPS_LONGER, ItemKind::Changed),
    (LOOPS_SHORTER, ItemKind::Changed),
    (PATTERNS_COUNTED, ItemKind::Changed),
    (SEND_CURVES_GONE, ItemKind::Changed),
    (BUILTINS_GONE, ItemKind::Changed),
    (LOOPS_BACK, ItemKind::Changed),
    (VST_KEPT, ItemKind::LeftOut),
    (MERGED, ItemKind::Note),
    (BY_NAME, ItemKind::Note),
    (SNAPSHOT_CHOSEN, ItemKind::Note),
    (OLD_EXPORT, ItemKind::Note),
    (SHARED_ELSEWHERE, ItemKind::Note),
    (TAKE_PARTS, ItemKind::Note),
];

/// "Merged: <a> applied, <k> kept, <n> added, <r> removed, <c> in
/// conflict", or [`NOTHING`] when every count is 0.
pub fn summary(p: &MergePreview) -> String {
    if p.applied == 0 && p.kept == 0 && p.added == 0 && p.removed == 0 && p.conflicts == 0 {
        return NOTHING.to_owned();
    }
    format!(
        "Merged: {} applied, {} kept, {} added, {} removed, {} in conflict",
        p.applied, p.kept, p.added, p.removed, p.conflicts
    )
}

/// [`MERGED`] with the date of `exported_at` (seconds since 1970, UTC).
pub fn merged(exported_at: u64) -> String {
    MERGED.replace("<yyyy-mm-dd>", &utc_date(exported_at))
}

/// Why theirs' edits of a track are not applied to it: it plays a pattern,
/// whose hits are not notes the project holds.
pub const WITH_PATTERN: &str = "with a pattern";

/// `what` and why the merge leaves the track alone: "<what> (the track
/// plays <why>)".
pub fn track_plays(what: &str, why: &str) -> String {
    format!("{what} (the track plays {why})")
}

/// `what` of a take conflict that ours did not change ([`THEIRS_TAKE`]).
pub fn there_only(what: &str) -> String {
    format!("{what}, changed only in the other DAW")
}

/// [`KEPT_EMPTY`]'s detail for a track part that plays patterns, which stay.
pub fn patterns_stay(what: &str) -> String {
    format!("{what} (its patterns stay)")
}

/// [`CONFLICT_TAKE`]'s and [`THEIRS_TAKE`]'s detail: "<track>: take “<take>”".
pub fn conflict_take(track: &str, take: &str) -> String {
    format!("{track}: take \u{201c}{take}\u{201d}")
}

/// [`CONFLICT_SETTING`]'s detail: "<what>: here <ours>, there <theirs>".
pub fn conflict_setting(what: &str, ours: &str, theirs: &str) -> String {
    format!("{what}: here {ours}, there {theirs}")
}

/// The looped regions' lines' detail: "Track 'Drums': region
/// 'Beat' at bar 3", or "Track 'Drums': region at bar 3" without a name.
pub fn region_at(track: &str, name: Option<&str>, bar: i32) -> String {
    match name {
        Some(n) => format!("Track '{track}': region '{n}' at bar {bar}"),
        None => format!("Track '{track}': region at bar {bar}"),
    }
}

/// [`NOT_APPLIED`]'s detail for a curve on a track the other DAW added
/// that drives a parameter its target track already automates in the
/// file (Task 7 fix round 5): "Track 'Ctl': its level curve for track
/// 'Bass', which already has one in the file".
pub fn doubled_curve(added: &str, param: &str, target: &str) -> String {
    format!(
        "Track '{added}': its {param} curve for track '{target}', which already has one in the file"
    )
}

/// The reason in a [`NOT_APPLIED`] curve's detail when the file was
/// matched without VizDAW's tags (Task 7 case B rulings): "Track 'Bass':
/// send level automation (the file has no VizDAW tags, so automation on
/// sends and plug-ins is not matched)".
pub const CURVES_UNMATCHED: &str =
    "the file has no VizDAW tags, so automation on sends and plug-ins is not matched";

/// The reason in a [`NOT_APPLIED`] curve's `what` when ours has nothing
/// for it to drive (Task 7 fix round 6): "Track 'Bass': send level
/// automation (its send to 'Bus' is not in this project)".
pub fn missing_target(part: &str) -> String {
    format!("its {part} is not in this project")
}

/// The reason in a [`NOT_APPLIED`] change's `what` when ours' track is
/// locked: "Track 'Bass': notes (Bass is locked)".
pub fn track_locked(name: &str) -> String {
    format!("{name} is locked")
}

/// Why a merge is refused: the other DAW's edit goes into sequence `name`,
/// where it would change a locked track.
pub fn sequence_locked(name: &str) -> String {
    format!(
        "The other DAW changed \u{201c}{name}\u{201d}, which has a locked track. \
         Unlock it and merge again."
    )
}

/// `secs` since 1970 as a UTC date, `yyyy-mm-dd` (days to the civil
/// calendar, proleptic Gregorian).
pub fn utc_date(secs: u64) -> String {
    let days = i64::try_from(secs / 86_400).unwrap_or(i64::MAX / 2);
    let z = days.saturating_add(719_468);
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe
        .saturating_add(era.saturating_mul(400))
        .saturating_add(i64::from(m <= 2));
    format!("{y:04}-{m:02}-{d:02}")
}

// ---------------------------------------------------------------- values

/// A level as the app shows it: "−6.0 dB", "+3.0 dB", "0.0 dB", "−∞ dB"
/// (at or below the −144 dB floor, or not a number).
pub fn level(db: f64) -> String {
    let floor = core_model::mixer::GAIN_FLOOR_DB;
    if db.is_nan() || db <= floor {
        return "\u{2212}\u{221e} dB".to_owned();
    }
    let v = (db * 10.0).round() / 10.0;
    if v <= floor {
        return "\u{2212}\u{221e} dB".to_owned();
    }
    if v == 0.0 {
        return "0.0 dB".to_owned();
    }
    let sign = if v < 0.0 { "\u{2212}" } else { "+" };
    format!("{sign}{:.1} dB", v.abs())
}

/// A pan as the app shows it: "L 24", "C", "R 10".
pub fn pan(p: f64) -> String {
    let p = if p.is_nan() { 0.0 } else { p };
    let n = (p.abs().min(1.0) * 100.0).round();
    if n == 0.0 {
        "C".to_owned()
    } else if p < 0.0 {
        format!("L {n}")
    } else {
        format!("R {n}")
    }
}

/// "on" or "off".
pub fn on_off(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

/// A tempo in milli-BPM: "120 BPM", "120.5 BPM".
pub fn bpm(milli: u32) -> String {
    let whole = milli / 1_000;
    let frac = milli % 1_000;
    if frac == 0 {
        format!("{whole} BPM")
    } else {
        let f = format!("{frac:03}");
        format!("{whole}.{} BPM", f.trim_end_matches('0'))
    }
}

/// A curve: "1 point", "12 points".
pub fn points(n: usize) -> String {
    if n == 1 {
        "1 point".to_owned()
    } else {
        format!("{n} points")
    }
}
