//! `core-control`: the agent control channel (design spec
//! `docs/superpowers/specs/2026-10-18-control-channel-design.md`).
//! JSON-lines requests and replies, their limits and errors, element IDs
//! and key strokes (this task); command validation, the menu-command
//! registry and wait conditions (Task 3); the Unix-socket server and
//! client (Task 4); key bindings over the registry (plan 4f); the
//! Co-Producer socket's gate, command classes and never-replace path
//! check (plan 8a, [`co_producer`]); starter project specs (plan 8e,
//! [`starter`]). The socket is a Unix domain socket on Unix and an
//! AF_UNIX socket on Windows ([`transport`]); its private folder is
//! checked with `core-fsafe` on Windows.
//! Platform-neutral code: the app executes what needs its windows.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic
    )
)]

pub mod bindings;
pub mod client;
pub mod co_producer;
pub mod element;
pub mod error;
pub mod keys;
pub mod looper;
pub mod manual;
pub mod params;
pub mod pattern;
pub mod protocol;
pub mod registry;
pub mod request;
pub mod server;
pub mod starter;
pub mod track_flags;
pub mod transport;
pub mod wait;

pub use error::{ControlError, ErrorCode};
pub use protocol::{RawRequest, RequestId};
pub use request::{Command, validate};
#[cfg(windows)]
pub use server::co_producer_socket_path_in;
pub use server::{Call, Config, Role, Server, StartError, co_producer_socket_path};
