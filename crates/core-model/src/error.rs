//! The single error type of the crate.

use crate::ids::{AnyId, SeqId, StripId};

/// Every failure the model can report.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ModelError {
    /// A reference would make a sequence reach itself. `path` starts and ends
    /// with the same sequence.
    #[error("reference cycle through sequences {path:?}")]
    Cycle {
        /// The cycle, first element repeated at the end.
        path: Vec<SeqId>,
    },
    /// An output, send, sidechain or loop would make the routing graph cyclic.
    /// `path` starts and ends with the same strip.
    #[error("The routing cannot go in a circle: {way}.")]
    RoutingCycle {
        /// The cycle, first element repeated at the end.
        path: Vec<StripId>,
        /// The same by the strips' names, with a loop where only it leads on:
        /// "Audio 1 (Loop 2) → Drums → Audio 1".
        way: String,
    },
    /// An output, send or loop targets a strip it may not target.
    #[error("{strip} cannot route to {target}: {reason}")]
    InvalidRoutingTarget {
        /// The routed strip.
        strip: StripId,
        /// The refused target.
        target: StripId,
        /// Why.
        reason: String,
    },
    /// An ID that does not exist in the document.
    #[error("unknown id {0}")]
    UnknownId(AnyId),
    /// The item is still used by the listed items.
    #[error("still in use by {users:?}")]
    InUse {
        /// The users (events, lanes or drum rows) that block the change.
        users: Vec<AnyId>,
    },
    /// A value outside its allowed range.
    #[error("{field} out of range: {value}")]
    OutOfRange {
        /// The field name.
        field: &'static str,
        /// The offending value, formatted.
        value: String,
    },
    /// A meter change that does not fall on a barline.
    #[error("meter change at tick {tick} is not on a barline")]
    NotOnBarline {
        /// The tick of the offending meter change.
        tick: i64,
    },
    /// The project file was written by a newer VizDAW.
    #[error("project format version {found} is newer than this build supports")]
    NewerFormat {
        /// The version found in the file.
        found: u64,
    },
    /// The project file failed validation; every problem is listed.
    #[error("corrupt project: {problems:?}")]
    Corrupt {
        /// Human-readable problem descriptions.
        problems: Vec<String>,
    },
    /// A structurally invalid request that is not an ID or range problem
    /// (for example committing with no open transaction).
    #[error("invalid: {reason}")]
    Invalid {
        /// Why the request was refused.
        reason: String,
    },
    /// A looper plays the media item.
    #[error("A looper uses this item. Clear its loop first.")]
    UsedByLooper,
    /// The song's loops belong to its last sequence.
    #[error("A song with loops keeps at least one sequence.")]
    LoopsNeedSequence,
    /// The change reaches a locked track.
    #[error("{name} is locked. Nothing was changed.")]
    TrackLocked {
        /// The track's name.
        name: String,
    },
    /// A refusal in the words the user reads.
    #[error("{0}")]
    Refused(String),
    /// A filesystem error, formatted.
    #[error("i/o error: {0}")]
    Io(String),
}

impl From<std::io::Error> for ModelError {
    fn from(e: std::io::Error) -> Self {
        ModelError::Io(e.to_string())
    }
}

impl ModelError {
    /// Shorthand for [`ModelError::Invalid`].
    pub fn invalid(reason: impl Into<String>) -> Self {
        ModelError::Invalid {
            reason: reason.into(),
        }
    }

    /// Shorthand for [`ModelError::OutOfRange`].
    pub fn range(field: &'static str, value: impl std::fmt::Display) -> Self {
        ModelError::OutOfRange {
            field,
            value: value.to_string(),
        }
    }
}

/// Crate-wide result alias.
pub type Result<T> = std::result::Result<T, ModelError>;
