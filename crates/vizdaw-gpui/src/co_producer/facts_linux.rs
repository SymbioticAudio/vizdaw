//! The facts `ClientIdentity::decide` reads about real processes on Linux
//! (plan Ruling 8): `/proc/<pid>/exe`, `stat`, `cmdline` and `environ`.
//!
//! Accepted Linux gap (owner, 27.1.0): every Linux caller is unverified.
//! Linux has no code signature to check, so these facts are never valid
//! and carry no team or cdhash: `decide` gives `Unverified`, keyed by the
//! host's path and label (both of which any program can copy), or
//! `Unknown`, and Always allow always shows the warning first.

use std::path::PathBuf;

use vizdaw_app::co_producer::{ClientFacts, CodeFacts, unsigned_facts};

/// The platform's facts on Linux.
#[derive(Debug, Default, Clone, Copy)]
pub struct LinuxClientFacts;

impl ClientFacts for LinuxClientFacts {
    /// The process at the token's word 5 (`peer_linux::peer_token`).
    fn peer(&self, audit_token: &[u32]) -> Option<CodeFacts> {
        if audit_token.len() != 8 {
            return None;
        }
        read(audit_token[5] as i32)
    }

    fn process(&self, pid: i32) -> Option<CodeFacts> {
        read(pid)
    }

    /// No signature, so no hash: `decide` never treats a peer as VizDAW's
    /// own `vizdaw-mcp`.
    fn bundled_mcp_hash(&self) -> Option<Vec<u8>> {
        None
    }

    fn bundle_name(&self, _app: &std::path::Path) -> Option<String> {
        None
    }
}

/// Process `pid` from `/proc`; None when its `stat` cannot be read.
fn read(pid: i32) -> Option<CodeFacts> {
    if pid <= 0 {
        return None;
    }
    let dir = PathBuf::from(format!("/proc/{pid}"));
    let stat = std::fs::read_to_string(dir.join("stat")).ok()?;
    let path = std::fs::read_link(dir.join("exe"))
        .ok()
        .map(|p| p.to_string_lossy().into_owned());
    let cmdline = std::fs::read(dir.join("cmdline")).unwrap_or_default();
    let environ = std::fs::read(dir.join("environ")).unwrap_or_default();
    unsigned_facts(pid, path, &stat, &cmdline, &environ)
}
