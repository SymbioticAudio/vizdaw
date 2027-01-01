//! What a pattern plays, for the arrangement and the editors that show it
//! without editing it (step sequencer plan Task 9). A pattern owns no
//! notes: its hits are a list of their own, never among a track's events,
//! so no selection and no edit can reach them. Read once per snapshot
//! version, the first pass of a loop only. Writing a note into a pattern
//! is refused with [`PATTERN_REFUSAL`], which offers to convert it.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::sync::Arc;

use core_control::registry::ArgValue;
use vizdaw_ffi::VizError;
use vizdaw_ffi::events::{EventKindRow, EventRow};
use vizdaw_ffi::pattern::PatternHitRow;

use crate::arrangement::{MeterBars, TimeAxis};
use crate::document::DocumentModel;

/// Why a note cannot be written into a pattern.
pub const PATTERN_REFUSAL: &str =
    "This is a pattern. Change it in the Step Editor, or convert it to notes.";
/// The button beside [`PATTERN_REFUSAL`].
pub const CONVERT_TO_NOTES: &str = "Convert to Notes";
/// What Convert to Notes says when the pattern went meanwhile.
pub const PATTERN_GONE: &str = "That pattern is no longer in the song.";
/// What the List and the Strip Chart say of a track with a pattern.
pub const PATTERNS_NOT_LISTED: &str = "Patterns are not listed here. Open the Step Editor.";

/// Hits that start closer than this on screen are drawn as one, in points:
/// a dense pattern far out costs what shows, not what it plays.
const MERGE: f64 = 2.;

/// One note a pattern plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PatternHit {
    pub tick: i64,
    /// The core cuts it at the region's end, where it stops sounding.
    pub length: i64,
    pub pitch: u8,
    /// Its row's destination (`None`: the track's).
    pub dest: Option<u64>,
    pub velocity: u16,
    /// Its row or its region is muted.
    pub muted: bool,
}

/// A pattern's region and which of [`LanePatterns`]' hits are its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatternRegion {
    pub region: u64,
    /// Its window, one pass: `[start, end)`.
    pub start: i64,
    pub end: i64,
    pub name: Option<String>,
    hits: Range<usize>,
    /// The longest hit, in ticks.
    longest: i64,
    /// The lowest and highest pitch, muted rows' too.
    pitches: Option<(u8, u8)>,
    /// The region itself is muted.
    pub muted: bool,
    /// Which of its hits are muted, by a row's mute or the region's.
    pub mutes: Mutes,
    /// The notes it sounds, each with its row's destination.
    sounds: BTreeSet<(u8, Option<u64>)>,
}

/// How much of what is shown together is muted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mutes {
    #[default]
    None,
    Some,
    All,
}

impl Mutes {
    pub fn of(muted: impl IntoIterator<Item = bool>) -> Self {
        let (mut on, mut off) = (false, false);
        for m in muted {
            on |= m;
            off |= !m;
        }
        match (on, off) {
            (false, _) => Mutes::None,
            (true, true) => Mutes::Some,
            (true, false) => Mutes::All,
        }
    }

    /// The words a label puts after a name: ", muted".
    pub fn words(self) -> &'static str {
        match self {
            Mutes::None => "",
            Mutes::Some => ", partly muted",
            Mutes::All => ", muted",
        }
    }
}

/// A track's patterns in time order, and their hits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanePatterns {
    regions: Vec<PatternRegion>,
    hits: Vec<PatternHit>,
}

/// Hits of one pitch drawn as one shape: `[start, end)` in ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HitSpan {
    pub start: i64,
    pub end: i64,
    pub pitch: u8,
    pub muted: bool,
}

impl PatternRegion {
    /// The notes it sounds, each with its row's destination.
    pub fn sounds(&self) -> &BTreeSet<(u8, Option<u64>)> {
        &self.sounds
    }
}

impl LanePatterns {
    /// The patterns among a track's `events`, with `hits` as the core
    /// gives them (region by region, each in time order).
    pub fn new(events: &[EventRow], hits: &[PatternHitRow]) -> Self {
        let mut out = LanePatterns::default();
        let runs: HashMap<u64, &[PatternHitRow]> = hits
            .chunk_by(|a, b| a.region == b.region)
            .filter_map(|run| Some((run.first()?.region, run)))
            .collect();
        for e in events {
            let (EventKindRow::MidiRegion, Some(p)) = (e.kind, &e.pattern) else {
                continue;
            };
            let from = out.hits.len();
            let end = e.tick.saturating_add(e.duration.max(0));
            let run = runs.get(&e.id).copied().unwrap_or_default();
            out.hits.extend(run.iter().map(|h| PatternHit {
                tick: h.tick,
                length: h.length,
                pitch: h.pitch,
                dest: p.rows.iter().find(|r| r.id == h.row).and_then(|r| r.dest),
                velocity: h.velocity,
                muted: h.muted || e.mute,
            }));
            let own = &out.hits[from..];
            out.regions.push(PatternRegion {
                region: e.id,
                start: e.tick,
                end,
                name: e.region_name.clone(),
                longest: own.iter().map(|h| h.length).max().unwrap_or(0),
                pitches: own.iter().map(|h| h.pitch).fold(None, |a, p| {
                    a.map_or(Some((p, p)), |(lo, hi): (u8, u8)| {
                        Some((lo.min(p), hi.max(p)))
                    })
                }),
                muted: e.mute,
                mutes: Mutes::of(own.iter().map(|h| h.muted)),
                sounds: own
                    .iter()
                    .filter(|h| !h.muted)
                    .map(|h| (h.pitch, h.dest))
                    .collect(),
                hits: from..out.hits.len(),
            });
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.regions.is_empty()
    }

    pub fn regions(&self) -> &[PatternRegion] {
        &self.regions
    }

    /// The pattern of region `id`.
    pub fn region(&self, id: u64) -> Option<&PatternRegion> {
        self.regions.iter().find(|r| r.region == id)
    }

    /// `r`'s hits, in time order.
    pub fn hits(&self, r: &PatternRegion) -> &[PatternHit] {
        self.hits.get(r.hits.clone()).unwrap_or_default()
    }

    /// The lowest and highest pitch `r` plays.
    pub fn pitches(&self, r: &PatternRegion) -> Option<(u8, u8)> {
        r.pitches
    }

    /// Every pattern's hits.
    pub fn all_hits(&self) -> &[PatternHit] {
        &self.hits
    }

    /// `r`'s hits that sound in `[from, to)`, and at most a few before it.
    pub fn hits_in(&self, r: &PatternRegion, from: i64, to: i64) -> &[PatternHit] {
        let hits = self.hits(r);
        let a = hits.partition_point(|h| h.tick < from.saturating_sub(r.longest));
        let b = hits.partition_point(|h| h.tick < to);
        hits.get(a..b).unwrap_or_default()
    }

    /// `r`'s hits of those `keep` takes that show in `[from, to)`, as few
    /// shapes: [`hit_spans`] of them and their neighbours just outside, so
    /// a shape is the same however far the view is scrolled.
    pub fn spans_in(
        &self,
        r: &PatternRegion,
        (from, to): (i64, i64),
        axis: &TimeAxis,
        keep: impl Fn(&PatternHit) -> bool,
    ) -> Vec<HitSpan> {
        self.spans_by(r, (from, to), axis, MERGE, |pitch| pitch, keep)
    }

    /// [`spans_in`](Self::spans_in) where hits of one `line` (of their
    /// pitch) that start less than `near` points apart are one shape, at
    /// the pitch of one of them.
    pub(crate) fn spans_by(
        &self,
        r: &PatternRegion,
        (from, to): (i64, i64),
        axis: &TimeAxis,
        near: f64,
        line: impl Fn(u8) -> u8,
        keep: impl Fn(&PatternHit) -> bool,
    ) -> Vec<HitSpan> {
        let near = (near.max(MERGE) * axis.ticks_per_point()) as i64;
        let hits = self.hits_in(r, from.saturating_sub(near), to.saturating_add(near));
        let mut spans = join(hits.iter().filter(|h| keep(h)), near, line);
        spans.retain(|s| s.start < to);
        spans
    }

    /// The pattern whose window holds `tick`; of several the one starting
    /// latest, as a drawn note picks its region.
    pub fn at(&self, tick: i64) -> Option<&PatternRegion> {
        self.regions
            .iter()
            .filter(|r| r.start <= tick && tick < r.end)
            .max_by_key(|r| r.start)
    }
}

/// `hits` (in time order) as few shapes: those of one pitch that start
/// less than two points of `axis` after the last are one span.
pub fn hit_spans<'a>(
    hits: impl IntoIterator<Item = &'a PatternHit>,
    axis: &TimeAxis,
) -> Vec<HitSpan> {
    join(hits, (MERGE * axis.ticks_per_point()) as i64, |pitch| pitch)
}

/// `hits` (in time order) with those of one `line` that start less than
/// `near` ticks apart as one span; muted and sounding ones stay apart.
fn join<'a>(
    hits: impl IntoIterator<Item = &'a PatternHit>,
    near: i64,
    line: impl Fn(u8) -> u8,
) -> Vec<HitSpan> {
    let mut out: Vec<HitSpan> = vec![];
    // Each line's open span and its last hit's start; muted ones apart.
    let mut open: [Option<(usize, i64)>; 256] = [None; 256];
    for h in hits {
        let end = h.tick.saturating_add(h.length.max(0));
        let Some(slot) =
            open.get_mut(usize::from(line(h.pitch) & 127) + 128 * usize::from(h.muted))
        else {
            continue;
        };
        if let Some((i, last)) = slot
            && h.tick.saturating_sub(*last) < near
            && let Some(s) = out.get_mut(*i)
        {
            s.end = s.end.max(end);
            *last = h.tick;
            continue;
        }
        *slot = Some((out.len(), h.tick));
        out.push(HitSpan {
            start: h.tick,
            end,
            pitch: h.pitch,
            muted: h.muted,
        });
    }
    out
}

/// What an editor that cannot change pattern `p` calls it: "Pattern Beat
/// on Drums, partly muted, bars 1 to 2, changed in the Step Editor" (`track`
/// only where several show).
pub fn pattern_label(p: &PatternRegion, track: Option<&str>, bars: &MeterBars) -> String {
    let first = bars.bar_at(p.start).number;
    let last = bars.bar_at((p.end - 1).max(p.start)).number;
    let name = match p.name.as_deref().map(str::trim) {
        Some(n) if !n.is_empty() => format!(" {n}"),
        _ => String::new(),
    };
    let track = track.map(|t| format!(" on {t}")).unwrap_or_default();
    let bars = if first == last {
        format!("bar {first}")
    } else {
        format!("bars {first} to {last}")
    };
    let muted = p.mutes.words();
    format!("Pattern{name}{track}{muted}, {bars}, changed in the Step Editor")
}

/// A track's patterns and ordinary regions, held through a drag: what the
/// drag has drawn so far must not change where it may draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatternGround {
    patterns: Arc<LanePatterns>,
    /// The ordinary MIDI regions' windows.
    taken: Vec<(i64, i64)>,
}

impl PatternGround {
    /// The pattern a new note at `tick` would land in: none where an
    /// ordinary region lies too, which takes the note.
    pub fn refusing(&self, tick: i64) -> Option<u64> {
        let region = self.patterns.at(tick)?.region;
        let taken = self.taken.iter().any(|&(a, b)| a <= tick && tick < b);
        (!taken).then_some(region)
    }
}

/// A refused note's pattern, while the status it was made with shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PatternOffer {
    seq: u64,
    lane: u64,
    region: u64,
    /// The status it goes with ([`DocumentModel::status_sets`]): the
    /// refusal, or why converting did not work yet. The same words said
    /// again by something else are not it.
    said: u64,
}

/// The patterns read at a snapshot version.
pub(crate) type PatternsRead = (u64, Arc<LanePatterns>);

impl DocumentModel {
    /// Track `lane` of `seq`'s patterns and what they play, read once per
    /// snapshot version; none when the core refuses (a busy core: the
    /// last ones, asked again next time).
    pub fn lane_patterns(&self, seq: u64, lane: u64) -> Arc<LanePatterns> {
        self.lane_patterns_read(seq, lane).0
    }

    /// Track `lane` of the shown sequence's patterns.
    pub fn shown_lane_patterns(&self, lane: u64) -> Arc<LanePatterns> {
        self.selected_seq()
            .map_or_else(Arc::default, |seq| self.lane_patterns(seq, lane))
    }

    /// [`lane_patterns`](Self::lane_patterns) with whether it is this
    /// version's.
    pub(crate) fn lane_patterns_read(&self, seq: u64, lane: u64) -> (Arc<LanePatterns>, bool) {
        let version = self.snapshot().version;
        let old = self.patterns_held(seq, lane);
        if let Some((v, p)) = &old
            && *v == version
        {
            return (p.clone(), true);
        }
        let events = self.lane_events_read(seq, lane);
        // A track without a pattern costs no call.
        let hits = if events.rows.iter().any(|e| e.pattern.is_some()) {
            match self.session().pattern_hits(seq, lane) {
                Ok(hits) => hits,
                Err(VizError::Busy { .. }) => {
                    return (old.map(|(_, p)| p).unwrap_or_default(), false);
                }
                Err(_) => vec![],
            }
        } else {
            vec![]
        };
        let read = Arc::new(LanePatterns::new(&events.rows, &hits));
        if events.fresh {
            self.hold_patterns(seq, lane, (version, read.clone()));
        }
        (read, events.fresh)
    }

    /// The pattern on track `lane` of `seq` whose region holds `tick` (a
    /// loop's later passes are not counted: no editor shows them).
    pub fn pattern_at(&self, seq: u64, lane: u64, tick: i64) -> Option<u64> {
        self.lane_patterns(seq, lane).at(tick).map(|r| r.region)
    }

    /// Where track `lane` of `seq` takes no new note; `None` for a track
    /// without patterns.
    pub(crate) fn pattern_ground(&self, seq: u64, lane: u64) -> Option<PatternGround> {
        let patterns = self.lane_patterns(seq, lane);
        (!patterns.is_empty()).then(|| PatternGround {
            taken: self
                .lane_events(seq, lane)
                .iter()
                .filter(|e| e.kind == EventKindRow::MidiRegion && e.pattern.is_none())
                .map(|e| (e.tick, e.tick.saturating_add(e.duration.max(0))))
                .collect(),
            patterns,
        })
    }

    /// The pattern a new note at `tick` would land in
    /// ([`PatternGround::refusing`]).
    pub(crate) fn pattern_refusing(&self, seq: u64, lane: u64, tick: i64) -> Option<u64> {
        self.pattern_ground(seq, lane)?.refusing(tick)
    }

    /// Says [`PATTERN_REFUSAL`] of pattern `region`, offering to convert
    /// it.
    pub(crate) fn refuse_in_pattern(&mut self, seq: u64, lane: u64, region: u64) {
        self.say(PATTERN_REFUSAL.to_owned());
        self.pattern_offer = Some(PatternOffer {
            seq,
            lane,
            region,
            said: self.status_sets(),
        });
    }

    /// Another sequence shows: the offer and its text go.
    pub(crate) fn drop_pattern_offer(&mut self) {
        if let Some(o) = self.pattern_offer.take()
            && self.says(o.said)
        {
            self.set_status(None);
        }
    }

    /// Status number `n` still shows.
    fn says(&self, n: u64) -> bool {
        self.status().is_some() && self.status_sets() == n
    }

    /// The pattern the status line offers to convert, while it shows the
    /// offer's own status and the region is still a pattern.
    pub fn pattern_offer(&self) -> Option<u64> {
        let o = self.pattern_offer.as_ref()?;
        (self.says(o.said) && self.lane_patterns(o.seq, o.lane).region(o.region).is_some())
            .then_some(o.region)
    }

    /// The offer's button: the pattern becomes ordinary notes, one undo
    /// step. A refusal is the status, and the offer stays with it as
    /// long as the pattern is there. Whether it did.
    pub fn convert_offered_pattern(&mut self) -> bool {
        let Some(region) = self.pattern_offer() else {
            return false;
        };
        let args = [("region".to_owned(), ArgValue::Int(region as i64))];
        match crate::commands::run("pattern.to_notes", &args, self) {
            Ok(_) => {
                self.drop_pattern_offer();
                true
            }
            Err(e) => {
                let gone = matches!(
                    self.session().pattern_read(region),
                    Err(VizError::Model { .. })
                );
                if gone {
                    self.pattern_offer = None;
                    self.say(PATTERN_GONE.to_owned());
                } else {
                    self.say(e.message);
                    let said = self.status_sets();
                    if let Some(o) = &mut self.pattern_offer {
                        o.said = said;
                    }
                }
                false
            }
        }
    }

    /// Whether one of the tracks `lanes` of `seq` has a pattern in `range`
    /// (`None`: anywhere).
    pub(crate) fn has_pattern_on(
        &self,
        seq: u64,
        lanes: impl IntoIterator<Item = u64>,
        range: Option<Range<i64>>,
    ) -> bool {
        self.has_pattern()
            && lanes.into_iter().any(|l| {
                self.lane_patterns(seq, l).regions().iter().any(|r| {
                    range
                        .as_ref()
                        .is_none_or(|w| r.start < w.end && w.start < r.end)
                })
            })
    }
}
