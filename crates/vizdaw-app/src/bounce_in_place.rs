//! Bounce in Place: the Track menu's, the track header's and the region
//! menu's, on the selection or on what is named. The check says whether it
//! can run and what to ask first; then a job makes the files, and its end is
//! told in the status line.

use core_control::co_producer::{MAX_IDS, Planned};
use core_control::registry::{self, ArgValue};
use core_control::{ControlError, ErrorCode};
use vizdaw_ffi::blocks::{BlockKind, BlockRow};
use vizdaw_ffi::edit::LaneRef;
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_ffi::{InPlaceReportRow, InPlaceRequestRow, JobKindRow, JobRow, JobStateRow};

use crate::commands::{Ran, check_names, failed, from_viz, number, ran, unavailable, wait_refusal};
use crate::document::DocumentModel;
use crate::hidden_tracks::left_out_text;
use crate::jobs::job_text;
use crate::normalize::NORMALIZE_RUNNING;

pub const TRACK: &str = "track.bounce_in_place";
pub const REGION: &str = "region.bounce_in_place";
/// Both commands' title, and the dialog their question is asked in.
pub const TITLE: &str = "Bounce in Place";
/// The parameter that says yes to the question.
const YES: &str = "without_missing";

const NO_SEQUENCE: &str = "Select a sequence first.";
const NO_TRACK: &str = "Select a track in the arrangement first.";
const NO_REGION: &str = "Select a region first.";

/// Whether `id` is one of the two commands.
pub fn is_command(id: &str) -> bool {
    matches!(id, TRACK | REGION)
}

/// What a document keeps of its bounces.
#[derive(Debug, Default)]
pub(crate) struct InPlace {
    /// What waits for a yes, and the question.
    question: Option<(InPlaceRequestRow, String)>,
    /// The bounce that was started last.
    last: Option<Started>,
}

#[derive(Debug)]
struct Started {
    job: u64,
    seq: u64,
    /// "Bouncing Pad in place…".
    text: String,
    /// What the check remarked, and what was left out.
    notes: Vec<String>,
    /// What was selected, and in which sequence shown. None for a bounce of
    /// Co-Producer's, which leaves the user's selection alone.
    selected: Option<(Option<u64>, SelectionRow)>,
}

/// Whether there is something chosen for `id`.
pub fn enabled(id: &str, d: &DocumentModel) -> bool {
    !d.gesture_open() && selected(id, d).is_ok()
}

/// What `id` does without parameters.
fn selected(id: &str, d: &DocumentModel) -> Result<InPlaceRequestRow, ControlError> {
    let seq = d.selected_seq().ok_or_else(|| unavailable(NO_SEQUENCE))?;
    let (mut lanes, mut regions) = (vec![], vec![]);
    if id == TRACK {
        lanes = selected_tracks(d);
    } else {
        regions = selected_regions(d);
    }
    if lanes.is_empty() && regions.is_empty() {
        return Err(unavailable(&match left_out(d, id == TRACK) {
            0 if id == TRACK => NO_TRACK.to_owned(),
            0 => NO_REGION.to_owned(),
            n => left_out_text(n),
        }));
    }
    Ok(InPlaceRequestRow {
        seq,
        lanes,
        regions,
    })
}

/// The selected tracks that are there, from the top, without hidden ones out
/// of sight.
fn selected_tracks(d: &DocumentModel) -> Vec<u64> {
    let Some(seq) = d.selected_seq() else {
        return vec![];
    };
    let chosen = d.acted_selection();
    let all = d.lanes().iter().map(|l| l.id);
    all.filter(|&lane| chosen.lanes.contains(&LaneRef { seq, lane }))
        .collect()
}

/// How many hidden tracks out of sight the selection leaves out: selected
/// ones, or with `tracks` off those with selected regions.
fn left_out(d: &DocumentModel, tracks: bool) -> usize {
    let (all, acted) = (d.selection(), d.acted_selection());
    let hidden = d.lanes().iter().filter(|l| l.hidden);
    let left = hidden.filter(|l| {
        if tracks {
            let here = |r: &LaneRef| r.lane == l.id && Some(r.seq) == d.selected_seq();
            return all.lanes.iter().any(here) && !acted.lanes.iter().any(here);
        }
        let blocks = d.blocks(l.id);
        let mut ids = blocks.iter().filter_map(block_id);
        ids.any(|r| all.events.contains(&r) && !acted.events.contains(&r))
    });
    left.count()
}

/// What is told of them when `r` is what the selection gives.
fn left_out_note(d: &DocumentModel, r: &InPlaceRequestRow) -> Option<String> {
    let tracks = r.regions.is_empty();
    let whole = if tracks {
        r.lanes == selected_tracks(d)
    } else {
        r.lanes.is_empty() && r.regions == selected_regions(d)
    };
    let n = left_out(d, tracks);
    (whole && Some(r.seq) == d.selected_seq() && n > 0).then(|| format!("{}.", left_out_text(n)))
}

/// The region or reference that `b` shows.
pub fn block_id(b: &BlockRow) -> Option<u64> {
    match b.kind {
        BlockKind::MidiRegion | BlockKind::AudioRegion => b.region,
        BlockKind::Reference => b.events.first().copied(),
        _ => None,
    }
}

/// The selected regions and references, on any tracks but hidden ones out of
/// sight.
fn selected_regions(d: &DocumentModel) -> Vec<u64> {
    let chosen = d.acted_selection();
    let mut out = Vec::new();
    for l in d.lanes() {
        let ids = d.blocks(l.id);
        let ids = ids.iter().filter_map(block_id);
        out.extend(ids.filter(|r| chosen.events.contains(r)));
    }
    out
}

/// What the header's item of track `lane` bounces: all selected tracks if it
/// is one of them, else that track.
pub fn from_track(d: &DocumentModel, lane: u64) -> Option<InPlaceRequestRow> {
    let all = selected_tracks(d);
    Some(InPlaceRequestRow {
        seq: d.selected_seq()?,
        lanes: if all.contains(&lane) { all } else { vec![lane] },
        regions: vec![],
    })
}

/// What the region menu's item of `region` bounces, by the same rule.
pub fn from_region(d: &DocumentModel, region: u64) -> Option<InPlaceRequestRow> {
    let all = selected_regions(d);
    Some(InPlaceRequestRow {
        seq: d.selected_seq()?,
        lanes: vec![],
        regions: if all.contains(&region) {
            all
        } else {
            vec![region]
        },
    })
}

/// The IDs that text argument `name` lists.
fn ids(
    id: &str,
    args: &[(String, ArgValue)],
    name: &str,
) -> Result<Option<Vec<u64>>, ControlError> {
    match args.iter().find(|(n, _)| n == name) {
        None => Ok(None),
        Some((_, ArgValue::Text(t))) => registry::id_text_list(t, MAX_IDS)
            .map(Some)
            .map_err(|m| ControlError::params(id, format!("`{name}`: {m}"))),
        Some(_) => Err(ControlError::params(id, format!("`{name}` is text"))),
    }
}

/// What `args` name, or what is selected.
fn asked(
    id: &str,
    args: &[(String, ArgValue)],
    d: &DocumentModel,
) -> Result<InPlaceRequestRow, ControlError> {
    let seq = number(id, args, "seq")?;
    let lane = number(id, args, "lane")?;
    let lanes = ids(id, args, "lanes")?;
    let regions = ids(id, args, "events")?;
    if lane.is_some() && lanes.is_some() {
        return Err(ControlError::params(id, "give `lane` or `lanes`, not both"));
    }
    let lanes = lane.map(|l| vec![l]).or(lanes);
    if lanes.is_none() && regions.is_none() {
        if seq.is_some_and(|s| Some(s) != d.selected_seq()) {
            // Nothing is selected in a sequence that is not shown.
            return Err(unavailable(if id == TRACK { NO_TRACK } else { NO_REGION }));
        }
        return selected(id, d);
    }
    let seq = seq.or(d.selected_seq());
    Ok(InPlaceRequestRow {
        seq: seq.ok_or_else(|| unavailable(NO_SEQUENCE))?,
        lanes: lanes.unwrap_or_default(),
        regions: regions.unwrap_or_default(),
    })
}

/// Runs command `id` with `args`. Its job goes on; what is missing is a
/// dialog, [`TITLE`], unless `without_missing` answers it.
pub fn run(
    id: &str,
    args: &[(String, ArgValue)],
    d: &mut DocumentModel,
) -> Result<Ran, ControlError> {
    check_names(id, args)?;
    let yes = match args.iter().find(|(n, _)| n == YES) {
        None => false,
        Some((_, ArgValue::Flag(yes))) => *yes,
        Some(_) => {
            return Err(ControlError::params(
                id,
                format!("`{YES}` is true or false"),
            ));
        }
    };
    let r = asked(id, args, d)?;
    // What is named is all that was asked for.
    let named = args.iter().any(|(n, _)| n != YES && n != "seq");
    let note = (!named).then(|| left_out_note(d, &r)).flatten();
    start_with(d, r, yes, note)
}

/// A Normalize that waits or runs has not changed its regions yet: a bounce
/// would hear the old gain, and add nothing once the new one is there.
fn normalize_refusal(d: &DocumentModel) -> Option<ControlError> {
    d.normalizing()
        .then(|| ControlError::new(ErrorCode::Busy, NORMALIZE_RUNNING))
}

/// Why Co-Producer's `plan` cannot be previewed now, for what only the app
/// knows.
pub fn preview_refusal(d: &DocumentModel, plan: &[Planned]) -> Option<ControlError> {
    let bounces = plan.iter().any(|p| is_command(&p.id));
    bounces.then(|| normalize_refusal(d)).flatten()
}

/// Bounces what `r` names, for a menu or the dialog. A question without a
/// `yes` starts nothing, and is kept for
/// [`DocumentModel::take_bounce_question`].
pub fn start(d: &mut DocumentModel, r: InPlaceRequestRow, yes: bool) -> Result<Ran, ControlError> {
    let note = left_out_note(d, &r);
    start_with(d, r, yes, note)
}

/// [`start`], with `note` told beside what the check remarks.
fn start_with(
    d: &mut DocumentModel,
    r: InPlaceRequestRow,
    yes: bool,
    note: Option<String>,
) -> Result<Ran, ControlError> {
    d.in_place.question = None;
    if let Some(e) = wait_refusal(d).or_else(|| normalize_refusal(d)) {
        return Err(e);
    }
    let check = d.session().bounce_in_place_check(r.clone());
    let check = check.map_err(|e| from_viz(&e))?;
    if let Some(why) = check.refusal {
        return Err(failed(why));
    }
    if let Some(question) = check.question.filter(|_| !yes) {
        let mut e = ControlError::dialog(TITLE, &[YES]);
        e.message = format!("{question} {}", e.message);
        d.in_place.question = Some((r, question));
        return Err(e);
    }
    let started = Started {
        job: 0,
        seq: r.seq,
        text: running_text(d, &r),
        notes: check.notes.into_iter().chain(note).collect(),
        selected: (!d.session().co_producer_acting())
            .then(|| (d.selected_seq(), d.selection().clone())),
    };
    let job = d.session().bounce_in_place(r, yes);
    let job = job.map_err(|e| from_viz(&e))?;
    d.set_status((!started.notes.is_empty()).then(|| started.notes.join(" ")));
    d.in_place.last = Some(Started { job, ..started });
    d.list_job(job, JobKindRow::BounceInPlace);
    d.poll_jobs();
    Ok(Ran {
        job: Some(job),
        ..ran(d)
    })
}

/// "Bouncing Pad in place…", by the tracks that `r` names or that its regions
/// are on.
fn running_text(d: &DocumentModel, r: &InPlaceRequestRow) -> String {
    let shown = Some(r.seq) == d.selected_seq();
    let rows = if shown {
        d.lanes().to_vec()
    } else {
        d.session().lanes(r.seq).unwrap_or_default()
    };
    let has = |lane: u64| {
        if shown {
            let blocks = d.blocks(lane);
            return blocks
                .iter()
                .filter_map(block_id)
                .any(|b| r.regions.contains(&b));
        }
        let events = d.session().lane_events(r.seq, lane);
        events.is_ok_and(|l| l.events.iter().any(|e| r.regions.contains(&e.id)))
    };
    let named = rows.iter().filter(|l| {
        if r.regions.is_empty() {
            r.lanes.contains(&l.id)
        } else {
            has(l.id)
        }
    });
    let names: Vec<&str> = named.map(|l| l.name.as_str()).collect();
    match names.as_slice() {
        [one] if !one.trim().is_empty() => format!("Bouncing {one} in place…"),
        [] | [_] => job_text(JobKindRow::BounceInPlace).into(),
        all => format!("Bouncing {} tracks in place…", all.len()),
    }
}

/// What Co-Producer is told after it ran command `id`: the work goes on.
pub fn asked_text(id: &str) -> Option<&'static str> {
    is_command(id).then_some("started; the new tracks come when their files are made")
}

impl DocumentModel {
    /// The question that the last [`start`] answered with, once: what to
    /// bounce after a yes, and its words.
    pub fn take_bounce_question(&mut self) -> Option<(InPlaceRequestRow, String)> {
        self.in_place.question.take()
    }

    /// Job `j`'s text while it runs: what it waits for if it says so.
    pub fn running_job_text(&self, j: &JobRow) -> String {
        if let Some(message) = j
            .message
            .as_ref()
            .filter(|_| j.state == JobStateRow::Running)
        {
            return message.clone();
        }
        let last = self.in_place.last.as_ref().filter(|s| s.job == j.id);
        last.map_or_else(|| job_text(j.kind).into(), |s| s.text.clone())
    }

    /// What is told when bounce `job` has landed.
    pub(crate) fn bounce_landed(&self, job: u64, made: InPlaceReportRow) -> String {
        let last = self.in_place.last.as_ref().filter(|s| s.job == job);
        let mut told = made.sentences;
        for note in last.iter().flat_map(|s| &s.notes) {
            // The bounce may say the same of what it made.
            if !told.contains(note) {
                told.push(note.clone());
            }
        }
        told.join(" ")
    }

    /// The tracks that bounce `job` made, to be selected once the document is
    /// read again: none when the user has chosen something else since.
    pub(crate) fn bounce_selects(&self, job: u64) -> Vec<u64> {
        let last = self.in_place.last.as_ref();
        let Some(s) = last.filter(|s| s.job == job && !self.gesture_open()) else {
            return vec![];
        };
        let Some((shown, chosen)) = &s.selected else {
            return vec![];
        };
        if *shown != self.selected_seq() || *shown != Some(s.seq) || chosen != self.selection() {
            return vec![];
        }
        let made = self.session().bounce_in_place_report(job);
        made.map(|m| m.new_lanes).unwrap_or_default()
    }

    /// Selects `lanes`, tracks of the shown sequence.
    pub(crate) fn select_bounced(&mut self, lanes: &[u64]) {
        let Some(seq) = self.selected_seq() else {
            return;
        };
        let there = self.lanes().iter().map(|l| l.id);
        let new: Vec<_> = there
            .filter(|l| lanes.contains(l))
            .map(|lane| LaneRef { seq, lane })
            .collect();
        if !new.is_empty() {
            self.set_selection(SelectionRow {
                time_range: self.selection().time_range,
                lanes: new,
                events: vec![],
            });
        }
    }
}
