//! Notes played on MIDI sources, handed to the focused document while its
//! step entry listens (Swift `NoteInputHub`, Plan 4c Ruling 11 and plan
//! 4f). The app's timer polls it. Input starts when a document starts
//! listening (stale notes are discarded and the sources scanned again) and
//! stops when the last one stops, or closes; nothing is read while nobody
//! listens. The start opens ports, so it runs off the UI thread: the poll
//! asks for it ([`Polled::Start`]) and [`NoteInputHub::started`] takes its
//! answer. A failed start is tried again only after the retry delay.
//!
//! This is a second listener of the MIDI sources: playing and recording
//! keep their own, unchanged.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use vizdaw_ffi::VizError;

use crate::document::DocumentModel;
use crate::session::CoreCalls;
use crate::store::DocId;

/// What the document says when input could not start (Swift's words).
pub const START_FAILED: &str = "MIDI input couldn't start.";
/// What the document says when input started with no source to hear.
pub const NO_SOURCES: &str = "No MIDI input is connected.";
/// How long a failed start waits before it is tried again (Swift's).
pub const RETRY_DELAY: Duration = Duration::from_secs(5);

/// Where the input is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Input {
    Stopped,
    /// The start runs off the UI thread; its answer has not landed.
    Starting,
    Started,
}

/// What one poll needs from the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Polled {
    Nothing,
    /// Notes went to a document: its windows redraw.
    Entered,
    /// Run [`CoreCalls::note_input_start`] off the UI thread and hand its
    /// answer to [`NoteInputHub::started`].
    Start,
}

/// Played-note input for every open document (one per app).
#[derive(Debug)]
pub struct NoteInputHub {
    retry_delay: Duration,
    input: Input,
    retry_at: Option<Instant>,
    reported: bool,
    /// The document the last notes were for: when notes go elsewhere, it
    /// lets go of the keys it holds, as their key-ups go elsewhere too.
    target: Option<DocId>,
}

impl Default for NoteInputHub {
    fn default() -> Self {
        NoteInputHub::new()
    }
}

/// The documents that listen, by id (so "the first" is stable).
fn listening(docs: &HashMap<DocId, DocumentModel>) -> Vec<DocId> {
    let mut ids: Vec<DocId> = docs
        .iter()
        .filter(|(_, d)| d.listens_for_notes())
        .map(|(id, _)| *id)
        .collect();
    ids.sort();
    ids
}

impl NoteInputHub {
    pub fn new() -> Self {
        NoteInputHub::with_retry_delay(RETRY_DELAY)
    }

    pub fn with_retry_delay(retry_delay: Duration) -> Self {
        NoteInputHub {
            retry_delay,
            input: Input::Stopped,
            retry_at: None,
            reported: false,
            target: None,
        }
    }

    /// Input is running.
    pub fn is_listening(&self) -> bool {
        self.input == Input::Started
    }

    /// Input is running or starting, or a document listens: the timer
    /// polls at its fast rate.
    pub fn is_wanted(&self, docs: &HashMap<DocId, DocumentModel>) -> bool {
        self.input != Input::Stopped || docs.values().any(DocumentModel::listens_for_notes)
    }

    /// One tick. Played notes go only to `focused` (the front document),
    /// and only if it listens; any listening document keeps the input
    /// running. `focused` has no default, so no caller can leave it out by
    /// accident.
    pub fn poll(
        &mut self,
        core: &dyn CoreCalls,
        docs: &mut HashMap<DocId, DocumentModel>,
        focused: Option<DocId>,
        now: Instant,
    ) -> Polled {
        if listening(docs).is_empty() {
            self.release(core);
            return Polled::Nothing;
        }
        match self.input {
            Input::Starting => return Polled::Nothing,
            Input::Stopped => {
                if self.retry_at.is_some_and(|at| now < at) {
                    return Polled::Nothing;
                }
                self.input = Input::Starting;
                return Polled::Start;
            }
            Input::Started => {}
        }
        let notes = match core.note_input_take() {
            Ok(n) if !n.is_empty() => n,
            _ => return Polled::Nothing,
        };
        let to = focused.filter(|f| docs.get(f).is_some_and(DocumentModel::listens_for_notes));
        if to != self.target {
            if let Some(d) = self.target.and_then(|t| docs.get_mut(&t)) {
                d.let_go_of_step_notes();
            }
            self.target = to;
        }
        match to.and_then(|t| docs.get_mut(&t)) {
            Some(d) => {
                d.receive_step_notes(&notes);
                Polled::Entered
            }
            None => Polled::Nothing,
        }
    }

    /// The start's answer, landed on the UI thread. Notes played while
    /// nobody listened are discarded; with no source, or a refusal, the
    /// focused document (else the first that listens) says so, once until
    /// nobody listens. A start nobody wants any more is stopped. True when
    /// a document has something new to show.
    pub fn started(
        &mut self,
        answer: Result<u32, VizError>,
        core: &dyn CoreCalls,
        docs: &mut HashMap<DocId, DocumentModel>,
        focused: Option<DocId>,
        now: Instant,
    ) -> bool {
        if self.input != Input::Starting {
            return false;
        }
        let listening = listening(docs);
        let say = focused
            .filter(|f| docs.contains_key(f))
            .or_else(|| listening.first().copied());
        let line = match answer {
            Ok(_) if listening.is_empty() => {
                self.input = Input::Started;
                self.release(core);
                return false;
            }
            Ok(sources) => {
                self.input = Input::Started;
                self.retry_at = None;
                self.reported = false;
                let _ = core.note_input_take();
                (sources == 0).then_some(NO_SOURCES)
            }
            Err(_) => {
                self.input = Input::Stopped;
                self.retry_at = Some(now + self.retry_delay);
                if self.reported || listening.is_empty() {
                    return false;
                }
                self.reported = true;
                Some(START_FAILED)
            }
        };
        match (line, say.and_then(|id| docs.get_mut(&id))) {
            (Some(line), Some(d)) => {
                d.set_status(Some(line.to_owned()));
                true
            }
            _ => false,
        }
    }

    /// The start's answer will never land (its work was lost): tried again
    /// after the retry delay, silently.
    pub fn start_lost(&mut self, now: Instant) {
        if self.input == Input::Starting {
            self.input = Input::Stopped;
            self.retry_at = Some(now + self.retry_delay);
        }
    }

    /// Stops the input when no document listens any more (one closed;
    /// quit closes them all).
    pub fn release_unheard(&mut self, core: &dyn CoreCalls, docs: &HashMap<DocId, DocumentModel>) {
        if listening(docs).is_empty() {
            self.release(core);
        }
    }

    /// Nobody listens: input stops (a start still out is stopped as it
    /// lands) and the next start is at once, and said again if it fails.
    fn release(&mut self, core: &dyn CoreCalls) {
        self.retry_at = None;
        self.reported = false;
        self.target = None;
        if self.input == Input::Started {
            self.input = Input::Stopped;
            let _ = core.note_input_stop();
        }
    }
}
