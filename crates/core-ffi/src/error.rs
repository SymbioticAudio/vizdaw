//! `VizError`, the one error type of the FFI (Swift: `throws VizError`).

use core_engine::{BackendError, EngineError};
use core_model::ModelError;

/// Every failure the app can see.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum VizError {
    /// No project package (or no `project.json` in it) at `path`.
    #[error("no VizDAW project at {path}")]
    NotFound {
        /// The path that was tried.
        path: String,
    },
    /// The model refused a command or a file.
    #[error("{message}")]
    Model {
        /// Why.
        message: String,
    },
    /// A file-system failure.
    #[error("{message}")]
    Io {
        /// Why.
        message: String,
    },
    /// The engine or an audio/MIDI backend failed.
    #[error("{message}")]
    Engine {
        /// Why.
        message: String,
    },
    /// There is no audio output device.
    #[error("{message}")]
    NoDevice {
        /// Why.
        message: String,
    },
    /// A plugin call is already running on this thread (a nested run
    /// loop re-entered the FFI); try again later.
    #[error("{message}")]
    Busy {
        /// Why.
        message: String,
    },
    /// Something that is not Multi-Q (a plain file or folder) is where
    /// "Install Multi-Q for other apps" would put it, and `replace` was not
    /// given (plan 6g Ruling 9): the app asks before replacing it.
    #[error("Something that is not Multi-Q is in the way: {path}.")]
    Exists {
        /// The path in the way.
        path: String,
    },
    /// A bug: a caught panic or an impossible state.
    #[error("internal error: {message}")]
    Internal {
        /// The panic message.
        message: String,
    },
}

/// What the user is told of a refusal that the model has for the loopers'
/// sake.
fn plain(reason: &str) -> Option<&'static str> {
    match reason {
        "a song with loops keeps at least one sequence" => {
            Some("A song with loops keeps at least one sequence.")
        }
        "used by a looper" => Some("A looper uses this item. Clear its loop first."),
        _ => None,
    }
}

impl From<ModelError> for VizError {
    fn from(e: ModelError) -> Self {
        match e {
            ModelError::Io(message) => VizError::Io { message },
            ModelError::Invalid { reason } if plain(&reason).is_some() => VizError::Model {
                message: plain(&reason).unwrap_or_default().into(),
            },
            other => VizError::Model {
                message: other.to_string(),
            },
        }
    }
}

impl From<BackendError> for VizError {
    fn from(e: BackendError) -> Self {
        match e {
            BackendError::NoDevice | BackendError::Unavailable(_) => VizError::NoDevice {
                message: e.to_string(),
            },
            other => VizError::Engine {
                message: other.to_string(),
            },
        }
    }
}

impl From<EngineError> for VizError {
    fn from(e: EngineError) -> Self {
        match e {
            EngineError::Backend(b) => b.into(),
            other => VizError::Engine {
                message: other.to_string(),
            },
        }
    }
}
