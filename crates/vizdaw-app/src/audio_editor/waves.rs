//! The Audio Editor's waveform and envelope reads, off the UI thread
//! (plan 7c Ruling 2, slice 10f Task 4).
//!
//! Swift read `overview(media, from, to, columns)` and
//! `region_envelope(event, from, to, columns)` on the main thread in
//! `draw` (`E/AudioEditorCanvas.swift:388-399`). Here render only reads
//! what is held ([`crate::DocumentModel::audio_wave`]); a want that needs
//! rows queues one [`AudioWaveRequest`], which the store runs on the
//! background executor, one at a time per document
//! ([`crate::DocumentStore::want_audio_wave`]); the newest want replaces
//! one still waiting. Its [`AudioWaveReply`] lands with
//! [`crate::DocumentModel::land_audio_wave`], as `region_waves.rs` does:
//! - a reply older than the rows held, from before a media change, or for
//!   a want other than the newest (an old span, region or shape) is
//!   dropped;
//! - only `Ready` or `Coarse` overview rows are held
//!   (`E/AudioEditorCanvas.swift:394-397`);
//! - `Pending` or `Coarse` rows, and a failed read, are asked again once
//!   after the next `overviews_changed`, never before;
//! - a media change drops what is held;
//! - a new snapshot, a new region shape or a new span asks again, keeping
//!   the old rows drawn meanwhile (for the same region and media only).

use std::sync::Arc;

use vizdaw_ffi::events::{EventRow, FadeRow};
use vizdaw_ffi::{OverviewRows, OverviewStateRow, VizError};

use super::geometry::{self, FrameSpan};
use super::model::EditedRegion;
use crate::session::DocSession;

/// What of a region its envelope depends on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegionShape {
    pub source_offset: u64,
    pub frames: u64,
    pub gain_db: f32,
    pub fade_in: FadeRow,
    pub fade_out: FadeRow,
    pub crossfade: bool,
}

impl RegionShape {
    pub fn of(r: &EventRow) -> Self {
        RegionShape {
            source_offset: r.source_offset,
            frames: r.frames,
            gain_db: r.gain_db,
            fade_in: r.fade_in,
            fade_out: r.fade_out,
            crossfade: r.crossfade,
        }
    }
}

/// What the editor shows: the region, its media (`None`: offline or not
/// in the pool, so no overview is asked), the in-file span and the
/// region's shape.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioWant {
    pub event: u64,
    pub media: Option<u64>,
    pub span: FrameSpan,
    pub shape: RegionShape,
}

impl AudioWant {
    /// The want of region `r` over `span` (Swift's `offline`:
    /// `r.media == nil || r.media?.offline != nil`).
    pub fn of(r: &EditedRegion, span: FrameSpan) -> Self {
        AudioWant {
            event: r.row.id,
            media: r
                .media
                .as_ref()
                .filter(|m| m.offline.is_none())
                .map(|m| m.id),
            span,
            shape: RegionShape::of(&r.row),
        }
    }

    /// Whether rows held for `self` may be drawn for `other` meanwhile:
    /// the same region and media.
    fn same_audio(&self, other: &AudioWant) -> bool {
        self.event == other.event && self.media == other.media
    }
}

/// What render draws: the rows held for this region and media (perhaps
/// for an older span or shape) and whether a read is needed. `needs` is
/// false while the rows held match the want or a read for it waits or
/// runs.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioWaveLook {
    pub overview: Option<Arc<OverviewRows>>,
    pub envelope: Option<Arc<Vec<f32>>>,
    pub needs: bool,
}

impl AudioWaveLook {
    fn nothing() -> Self {
        AudioWaveLook {
            overview: None,
            envelope: None,
            needs: true,
        }
    }
}

/// One read to run off the UI thread ([`AudioWaveRequest::run`]).
pub struct AudioWaveRequest {
    pub generation: u64,
    pub want: AudioWant,
    session: Arc<dyn DocSession>,
}

impl std::fmt::Debug for AudioWaveRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioWaveRequest")
            .field("generation", &self.generation)
            .field("want", &self.want)
            .finish()
    }
}

impl AudioWaveRequest {
    /// Reads (core calls: never on the UI thread). Both reads use the
    /// span's frames and columns (`T/AudioEditorViewTests.swift:49-54`);
    /// offline or unknown media asks only the envelope.
    pub fn run(self) -> AudioWaveReply {
        let s = self.want.span;
        let overview = self
            .want
            .media
            .map(|m| self.session.overview(m, s.from, s.to, s.columns));
        let envelope = self
            .session
            .region_envelope(self.want.event, s.from, s.to, s.columns);
        AudioWaveReply {
            generation: self.generation,
            want: self.want,
            overview,
            envelope,
        }
    }
}

/// A read's answer, for [`crate::DocumentModel::land_audio_wave`].
/// `overview` is `None` when it was not asked (offline).
#[derive(Debug, Clone)]
pub struct AudioWaveReply {
    pub generation: u64,
    pub want: AudioWant,
    pub overview: Option<Result<OverviewRows, VizError>>,
    pub envelope: Result<Vec<f32>, VizError>,
}

#[derive(Debug, Clone)]
struct Held {
    generation: u64,
    want: AudioWant,
    overview: Option<Arc<OverviewRows>>,
    envelope: Option<Arc<Vec<f32>>>,
    /// Nothing to ask again after news: the overview `Ready` (or not
    /// asked) and the envelope read.
    settled: bool,
}

/// One document's Audio Editor rows and reads.
pub struct AudioWaves {
    session: Arc<dyn DocSession>,
    /// The document's media version the rows are for.
    pub(crate) media_version: u64,
    /// The next request's generation.
    next: u64,
    /// No reply asked before this generation is taken (a media change).
    born: u64,
    /// Rows asked before this generation are asked again (a snapshot).
    stale_before: u64,
    /// Unsettled rows asked before this generation are asked again
    /// (overview news).
    news_before: u64,
    /// The newest want: a reply for any other is dropped.
    newest: Option<AudioWant>,
    /// The read waiting for the store (the newest want replaces it).
    waiting: Option<AudioWant>,
    /// The newest read handed to the store and not landed.
    asked: Option<(u64, AudioWant)>,
    /// The newest read lost (its work panicked or was dropped), with its
    /// generation: unsettled, as a failed read is, so it is asked again
    /// only after news or a snapshot.
    lost: Option<(u64, AudioWant)>,
    held: Option<Held>,
}

impl AudioWaves {
    pub fn new(session: Arc<dyn DocSession>) -> Self {
        AudioWaves {
            session,
            media_version: 0,
            next: 1,
            born: 0,
            stale_before: 0,
            news_before: 0,
            newest: None,
            waiting: None,
            asked: None,
            lost: None,
            held: None,
        }
    }

    /// The media rows changed: what is held goes, and a read in flight
    /// lands nothing.
    pub fn media_changed(&mut self) {
        self.held = None;
        self.asked = None;
        self.lost = None;
        self.born = self.next;
    }

    /// `IdleUpdate.overviews_changed`: unsettled rows are asked again,
    /// once.
    pub fn overviews_changed(&mut self) {
        self.news_before = self.next;
    }

    /// A new snapshot: asked again; the rows stay drawn until the new ones
    /// land.
    pub fn document_changed(&mut self) {
        self.stale_before = self.next;
    }

    /// Whether nothing needs asking for `want`: it waits, runs or was lost
    /// (asked since the last snapshot and news) or is held (since the
    /// last snapshot, and settled or asked since the last news).
    fn quiet(&self, want: &AudioWant) -> bool {
        if self.waiting.as_ref() == Some(want) {
            return true;
        }
        if let Some((g, w)) = &self.asked
            && w == want
            && *g >= self.stale_before
            && *g >= self.news_before
        {
            return true;
        }
        if let Some((g, w)) = &self.lost
            && w == want
            && *g >= self.stale_before
            && *g >= self.news_before
        {
            return true;
        }
        self.held.as_ref().is_some_and(|h| {
            h.want == *want
                && h.generation >= self.stale_before
                && (h.settled || h.generation >= self.news_before)
        })
    }

    /// What render draws for `want` (reads only).
    pub fn look(&self, want: &AudioWant) -> AudioWaveLook {
        let (overview, envelope) = match &self.held {
            Some(h) if h.want.same_audio(want) => (h.overview.clone(), h.envelope.clone()),
            _ => (None, None),
        };
        AudioWaveLook {
            overview,
            envelope,
            needs: !self.quiet(want),
        }
    }

    /// The editor shows `want`: true when a read was queued (only when
    /// the look `needs` one).
    pub fn want(&mut self, want: AudioWant) -> bool {
        if self
            .held
            .as_ref()
            .is_some_and(|h| !h.want.same_audio(&want))
        {
            // Another region or media: never drawn for this one.
            self.held = None;
        }
        let quiet = self.quiet(&want);
        if quiet && self.waiting.as_ref() != Some(&want) {
            // An older want waiting would only be dropped on landing.
            self.waiting = None;
        }
        self.newest = Some(want.clone());
        if quiet {
            return false;
        }
        self.waiting = Some(want);
        true
    }

    /// The read waiting, handed out (the store runs it).
    pub fn take(&mut self) -> Option<AudioWaveRequest> {
        let want = self.waiting.take()?;
        let generation = self.next;
        self.next += 1;
        self.asked = Some((generation, want.clone()));
        Some(AudioWaveRequest {
            generation,
            want,
            session: self.session.clone(),
        })
    }

    /// The read handed out will never land (its work panicked or was
    /// dropped): like a failed read, it is asked again only after the
    /// next news or snapshot (a read that always panics never loops).
    pub fn lose(&mut self) {
        if let Some(a) = self.asked.take() {
            self.lost = Some(a);
        }
    }

    /// A read's answer: kept unless it is older than the rows held, from
    /// before a media change, or for a want other than the newest. True
    /// when kept (redraw).
    pub fn land(&mut self, reply: AudioWaveReply) -> bool {
        if self
            .asked
            .as_ref()
            .is_some_and(|(g, _)| *g == reply.generation)
        {
            self.asked = None;
        }
        if reply.generation < self.born
            || self
                .held
                .as_ref()
                .is_some_and(|h| h.generation >= reply.generation)
            || self.newest.as_ref() != Some(&reply.want)
        {
            return false;
        }
        let (overview, overview_settled) = match reply.overview {
            None => (None, true),
            Some(Ok(rows)) => match rows.state {
                OverviewStateRow::Ready => (Some(Arc::new(rows)), true),
                OverviewStateRow::Coarse => (Some(Arc::new(rows)), false),
                OverviewStateRow::Pending | OverviewStateRow::Offline => (None, false),
            },
            Some(Err(_)) => (None, false),
        };
        let envelope = reply.envelope.ok().map(Arc::new);
        self.held = Some(Held {
            generation: reply.generation,
            want: reply.want,
            overview,
            settled: overview_settled && envelope.is_some(),
            envelope,
        });
        true
    }
}

impl crate::DocumentModel {
    /// What the editor shows now: the edited region over the in-file span
    /// of the axis at the last synced width; `None` without a region, a
    /// sync for it, or an in-file span. Reads only.
    pub fn audio_want(&self) -> Option<AudioWant> {
        let r = self.edited_region()?;
        if self.audio_shown_region() != Some(r.row.id) {
            return None;
        }
        let span = geometry::span(&self.audio_axis(), self.audio_width(), r.media_frames())?;
        Some(AudioWant::of(&r, span))
    }

    /// What render draws for `want`: the rows held only (no read).
    pub fn audio_wave(&self, want: &AudioWant) -> AudioWaveLook {
        if self.audio_waves.media_version != self.media_version {
            // The media moved: what is held is for the old rows.
            return AudioWaveLook::nothing();
        }
        self.audio_waves.look(want)
    }

    /// The editor shows `want`: a read is queued only when the look
    /// `needs` one ([`crate::DocumentStore::want_audio_wave`] runs it off
    /// the UI thread). True when one was queued.
    pub fn want_audio_wave(&mut self, want: AudioWant) -> bool {
        self.audio_waves_follow_media();
        self.audio_waves.want(want)
    }

    /// The read waiting, taken (the store runs it).
    pub fn take_audio_wave_read(&mut self) -> Option<AudioWaveRequest> {
        self.audio_waves_follow_media();
        self.audio_waves.take()
    }

    /// A read landed; true when it was kept (redraw).
    pub fn land_audio_wave(&mut self, reply: AudioWaveReply) -> bool {
        self.audio_waves_follow_media();
        self.audio_waves.land(reply)
    }

    /// The read handed out will never land.
    pub(crate) fn lose_audio_wave_read(&mut self) {
        self.audio_waves.lose();
    }

    fn audio_waves_follow_media(&mut self) {
        if self.audio_waves.media_version != self.media_version {
            self.audio_waves.media_changed();
            self.audio_waves.media_version = self.media_version;
        }
    }
}
