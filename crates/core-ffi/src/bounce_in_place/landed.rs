//! A finished Bounce in Place in the song: the command that adds its tracks,
//! and what the user is told.

use super::{InPlacePlan, Made, Silent, listed, nothing_to_play, track_name};
use core_model::command::bounce::{BounceCmd, BouncedTrack};
use core_model::command::{NewMedia, Report};
use core_model::document::Document;
use core_model::ids::{AnyId, LaneId};
use std::collections::BTreeSet;

/// The command that puts `files` in the song. Each file is its region: it
/// begins and ends where the region does.
pub(crate) fn command(plan: &InPlacePlan, files: &[Made]) -> BounceCmd {
    let track = |f: &Made| {
        let i = &f.file;
        Some(BouncedTrack {
            part: plan.parts.get(f.part)?.clone(),
            from: f.from,
            media: NewMedia {
                path: i.path.clone(),
                sample_rate: i.sample_rate,
                channels: i.channels,
                length_frames: i.length_frames,
                content_hash: i.content_hash.clone(),
                name: i.name.clone(),
            },
            tick: f.tick,
            source_offset: 0,
            length: i.length_frames,
        })
    };
    BounceCmd::InPlace {
        seq: plan.seq,
        tracks: files.iter().filter_map(track).collect(),
    }
}

/// The parts of `plan` that no file was made from.
fn silent(doc: &Document, plan: &InPlacePlan, files: &[Made]) -> Vec<Silent> {
    let sounded: BTreeSet<usize> = files.iter().map(|f| f.part).collect();
    let parts = plan.parts.iter().zip(&plan.regions).enumerate();
    parts
        .filter(|(i, _)| !sounded.contains(i))
        .map(|(_, (p, regions))| Silent {
            track: track_name(doc, plan.seq, p.lane),
            regions: *regions,
        })
        .collect()
}

/// Why nothing was added when nothing sounded.
pub(crate) fn made_no_sound(doc: &Document, plan: &InPlacePlan) -> String {
    let (what, _) = nothing_to_play(&silent(doc, plan, &[]));
    format!("{what} made no sound, so nothing was added.")
}

/// A bounce that has landed.
pub(crate) struct Landed<'a> {
    pub plan: &'a InPlacePlan,
    /// One for each new track, in order.
    pub files: &'a [Made],
    /// The song before it, and after.
    pub before: &'a Document,
    pub after: &'a Document,
    /// What the command answered.
    pub report: &'a Report,
}

impl Landed<'_> {
    /// The new tracks, in order.
    pub fn lanes(&self) -> Vec<LaneId> {
        let created = self.report.created.iter();
        let lanes = created.filter_map(|c| match c {
            AnyId::Lane(l) => Some(*l),
            _ => None,
        });
        lanes.collect()
    }

    /// The new media items.
    pub fn media(&self) -> Vec<u64> {
        let created = self.report.created.iter();
        let media = created.filter_map(|c| match c {
            AnyId::Media(m) => Some(m.0),
            _ => None,
        });
        media.collect()
    }

    /// What to tell the user, in order.
    pub fn sentences(&self) -> Vec<String> {
        let seq = self.plan.seq;
        let lanes = self.lanes();
        let mut bounced = Vec::new();
        let mut sources = Vec::new();
        let mut regions = 0;
        let mut muted = Vec::new();
        let parts = self.plan.parts.iter().zip(&self.plan.regions);
        for (i, (part, count)) in parts.enumerate() {
            let new = self.files.iter().zip(&lanes).filter(|(f, _)| f.part == i);
            let new: Vec<String> = new
                .map(|(_, l)| format!("“{}”", track_name(self.after, seq, *l)))
                .collect();
            if new.is_empty() {
                continue;
            }
            let source = track_name(self.after, seq, part.lane);
            let what = match count {
                None => source.clone(),
                Some(1) => format!("1 region of {source}"),
                Some(n) => format!("{n} regions of {source}"),
            };
            regions += count.unwrap_or(0);
            bounced.push(format!("Bounced {what} to {}.", listed(&new)));
            if self.before.lane(seq, part.lane).is_ok_and(|l| l.mute) {
                let are = if new.len() == 1 { "is" } else { "are" };
                muted.push(format!(
                    "{source} was muted already, so {} {are} muted too.",
                    listed(&new)
                ));
            }
            sources.push(source);
        }
        let back = match (regions, sources.as_slice()) {
            (0, [one]) => format!("{one} is muted. Undo brings it back."),
            (0, all) => format!("{} are muted. Undo brings them back.", listed(all)),
            (1, _) => "It is muted. Undo brings it back.".into(),
            _ => "They are muted. Undo brings them back.".into(),
        };
        let mut out = vec![format!("{} {back}", bounced.join(" "))];
        let silent = silent(self.after, self.plan, self.files);
        if !silent.is_empty() {
            let (what, has) = nothing_to_play(&silent);
            let it = if has == "has" { "it" } else { "them" };
            out.push(format!(
                "{what} made no sound, so nothing was added for {it}."
            ));
        }
        out.extend(muted);
        out.extend(self.report.warnings.iter().cloned());
        if self.files.iter().any(|f| f.tail_cut) {
            out.push("The tail was cut at the limit in Settings.".into());
        }
        out
    }
}
