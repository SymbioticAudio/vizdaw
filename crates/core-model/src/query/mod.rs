//! Read-only queries over a [`crate::document::Document`].

pub mod bounced;
pub mod flatten;
pub mod length;
pub mod routing;
pub mod usage;

pub use flatten::{PathStep, ResolvedEvent, flatten};
pub use length::{MAX_GHOSTS, event_end, loop_ghosts, reference_span, seq_length};
pub use routing::{Routing, resolve, resolve_event};
pub use usage::{
    drum_view, event_has_pattern, lane_has_pattern, media_in_use, unresolved_events,
    unused_sequences, use_count, use_counts, users_of,
};
