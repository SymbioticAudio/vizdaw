//! Normalize off the UI thread (slice 10g Task 2, Ruling 2).
//!
//! `normalize_regions` measures each region's span ("No file is read
//! under the session lock"), so it never runs on the UI thread:
//! [`crate::DocumentModel::normalize_events`] queues one
//! [`NormalizeRequest`], which the store runs through its read path
//! ([`crate::DocumentStore::start_normalize`]), as
//! `audio_editor/waves.rs` does its reads. While it runs the document
//! refuses its edits (`change`), drags (before `begin_edit`), undo, redo,
//! the channel's region arms and a second Normalize with
//! [`NORMALIZE_RUNNING`]. Its [`NormalizeReply`] lands with
//! [`crate::DocumentModel::land_normalize`], which applies the session's
//! snapshot read then (never one carried by the request), so nothing the
//! core did meanwhile is painted over.

use std::sync::Arc;

use vizdaw_ffi::VizError;

use crate::session::DocSession;

/// The status line while a Normalize runs (new; Swift had none).
pub const NORMALIZING: &str = "Normalizing\u{2026}";

/// What an edit, drag, undo, redo or second Normalize answers while a
/// Normalize runs (new; Swift had none).
pub const NORMALIZE_RUNNING: &str = "Normalize is still running; try again in a moment.";

/// One Normalize to run off the UI thread ([`NormalizeRequest::run`]).
pub struct NormalizeRequest {
    events: Vec<u64>,
    peak_db: f32,
    session: Arc<dyn DocSession>,
    generation: u64,
    /// Queued while Co-Producer acted: it lands in its request (gap slice
    /// Task 17).
    co_producer: bool,
}

impl std::fmt::Debug for NormalizeRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NormalizeRequest")
            .field("events", &self.events)
            .field("peak_db", &self.peak_db)
            .field("generation", &self.generation)
            .finish()
    }
}

impl NormalizeRequest {
    /// The regions to normalize.
    pub fn events(&self) -> &[u64] {
        &self.events
    }

    /// The level, in dBFS.
    pub fn peak_db(&self) -> f32 {
        self.peak_db
    }

    /// Measures and applies (a core call: never on the UI thread). The
    /// snapshot the core answers is dropped here: the landing reads a
    /// fresh one.
    pub fn run(self) -> NormalizeReply {
        let result = self
            .session
            .normalize_regions_joined(self.events, self.peak_db, self.co_producer)
            .map(drop);
        NormalizeReply {
            generation: self.generation,
            result,
        }
    }
}

/// A Normalize's answer, for [`crate::DocumentModel::land_normalize`].
#[derive(Debug, Clone)]
pub struct NormalizeReply {
    pub generation: u64,
    pub result: Result<(), VizError>,
}

/// One document's Normalize: the request waiting for the store, or the
/// generation running. Either holds the document's edits off.
#[derive(Debug, Default)]
pub(crate) struct NormalizeState {
    next: u64,
    /// The regions, the level, and whether Co-Producer queued it.
    waiting: Option<(Vec<u64>, f32, bool)>,
    running: Option<u64>,
}

impl NormalizeState {
    fn busy(&self) -> bool {
        self.waiting.is_some() || self.running.is_some()
    }
}

impl crate::DocumentModel {
    /// Whether a Normalize waits or runs: edits, drags, undo, redo and a
    /// second Normalize are refused with [`NORMALIZE_RUNNING`].
    pub fn normalizing(&self) -> bool {
        self.normalize.busy()
    }

    /// The refusal while a Normalize runs, in the status line (written
    /// only when it changes). True when refused.
    pub(crate) fn refuse_while_normalizing(&mut self) -> bool {
        if !self.normalizing() {
            return false;
        }
        if self.status.as_deref() != Some(NORMALIZE_RUNNING) {
            self.say(NORMALIZE_RUNNING.into());
        }
        true
    }

    /// Queues a Normalize of `events` to `peak_db` and shows
    /// [`NORMALIZING`] (the caller checked the selection, drag and level).
    pub(crate) fn queue_normalize(&mut self, events: &[u64], peak_db: f32) {
        // Co-Producer's apply queues it while it acts: the measure lands
        // after it left, in its request still (gap slice Task 17).
        let co_producer = self.session.co_producer_acting();
        self.normalize.waiting = Some((events.to_vec(), peak_db, co_producer));
        self.say(NORMALIZING.into());
    }

    /// The Normalize waiting, taken (the store runs it).
    pub fn take_normalize_read(&mut self) -> Option<NormalizeRequest> {
        let (events, peak_db, co_producer) = self.normalize.waiting.take()?;
        self.normalize.next += 1;
        let generation = self.normalize.next;
        self.normalize.running = Some(generation);
        Some(NormalizeRequest {
            events,
            peak_db,
            session: self.session.clone(),
            generation,
            co_producer,
        })
    }

    /// A Normalize landed: a reply for another generation is dropped
    /// (false). `Ok` applies the session's snapshot read now and clears
    /// [`NORMALIZING`] if it still shows; `Busy` is the core's message in
    /// the status line, with no alert; another error is reported. Either
    /// way the lock is released.
    pub fn land_normalize(&mut self, reply: NormalizeReply) -> bool {
        if self.normalize.running != Some(reply.generation) {
            return false;
        }
        self.normalize.running = None;
        match reply.result {
            Ok(()) => {
                match self.session.snapshot() {
                    Ok(snapshot) => {
                        self.apply(snapshot);
                        self.refresh_selection();
                    }
                    Err(e) => self.report(&e),
                }
                if self.status.as_deref() == Some(NORMALIZING) {
                    self.status = None;
                }
            }
            Err(VizError::Busy { message }) => self.say(message),
            Err(e) => self.report(&e),
        }
        true
    }

    /// The Normalize handed out will never land (its work panicked or was
    /// dropped): the lock is released.
    pub(crate) fn lose_normalize(&mut self) {
        if self.normalize.running.take().is_some() && self.status.as_deref() == Some(NORMALIZING) {
            self.status = None;
        }
    }
}
