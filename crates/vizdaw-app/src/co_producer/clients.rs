//! Who is asking (Swift `CoProducerClients.swift`; spec §6.8): an app
//! VizDAW can name by its code signature, an unverified host, or nobody it
//! can name; and the standing approvals, which never cross kinds.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use vizdaw_ffi::control::PeerRow;

/// What VizDAW reads about one process: its code signature and its process
/// facts. The app reads them through the platform's [`ClientFacts`]; tests
/// make them up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeFacts {
    /// The process id.
    pub pid: i32,
    /// Its parent's id.
    pub parent: i32,
    /// When the process started: read twice, it tells a reused pid apart.
    pub started: u64,
    /// The code signature checked out.
    pub valid: bool,
    /// The signing team ID; None for unsigned, ad-hoc and platform code.
    pub team: Option<String>,
    /// The signing identifier.
    pub identifier: Option<String>,
    /// The code directory hash.
    pub cdhash: Option<Vec<u8>>,
    /// Signed with the hardened runtime.
    pub hardened: bool,
    /// Holds the `get-task-allow` entitlement (a debugger may attach).
    pub get_task_allow: bool,
    /// The executable's path.
    pub path: Option<String>,
    /// The `.app` whose main executable this is.
    pub app_bundle: Option<PathBuf>,
    /// Its arguments and environment; empty when they cannot be read.
    pub launch: Vec<String>,
}

/// Where [`ClientIdentity::decide`] gets its facts: the platform's reader
/// in the app, `FakeClientFacts` in tests.
pub trait ClientFacts: Send + Sync {
    /// The process an audit token names, found by the token itself (so a
    /// reused pid is never mistaken for it); None when it is gone.
    fn peer(&self, audit_token: &[u32]) -> Option<CodeFacts>;
    /// Process `pid`; None when it cannot be read.
    fn process(&self, pid: i32) -> Option<CodeFacts>;
    /// The cdhash of the `vizdaw-mcp` inside VizDAW's own bundle.
    fn bundled_mcp_hash(&self) -> Option<Vec<u8>>;
    /// The display name, else the name, of `app`.
    fn bundle_name(&self, app: &Path) -> Option<String>;
}

/// Facts that name nobody: every caller is unknown.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoClientFacts;

impl ClientFacts for NoClientFacts {
    fn peer(&self, _audit_token: &[u32]) -> Option<CodeFacts> {
        None
    }
    fn process(&self, _pid: i32) -> Option<CodeFacts> {
        None
    }
    fn bundled_mcp_hash(&self) -> Option<Vec<u8>> {
        None
    }
    fn bundle_name(&self, _app: &Path) -> Option<String> {
        None
    }
}

/// The most processes between `vizdaw-mcp` and `launchd`.
pub const MAX_CHAIN: usize = 32;

/// Who asks for a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientIdentity {
    /// An app VizDAW identified by its code signature, through its own
    /// `vizdaw-mcp`. `key` is "<team>:<identifier>".
    Known {
        key: String,
        team: String,
        identifier: String,
        name: String,
    },
    /// Any other host whose path VizDAW can read. `key` is
    /// "<path>\n<label>"; both halves can be copied by any program.
    Unverified {
        key: String,
        path: String,
        label: Option<String>,
    },
    /// No peer token, or no readable path: no key, so no Always allow.
    Unknown,
}

impl ClientIdentity {
    /// The store key: "signed:<team>:<identifier>",
    /// "unverified:<path>\n<label>", or None.
    pub fn key(&self) -> Option<String> {
        match self {
            Self::Known { key, .. } => Some(format!("signed:{key}")),
            Self::Unverified { key, .. } => Some(format!("unverified:{key}")),
            Self::Unknown => None,
        }
    }

    /// "known", "unverified" or "unknown".
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Known { .. } => "known",
            Self::Unverified { .. } => "unverified",
            Self::Unknown => "unknown",
        }
    }

    /// The host's path, when unverified.
    pub fn path(&self) -> Option<&str> {
        match self {
            Self::Unverified { path, .. } => Some(path),
            _ => None,
        }
    }

    /// The identity of the peer that sent `label`:
    /// - known only when the peer is VizDAW's own `vizdaw-mcp` (its cdhash
    ///   the bundled one's) and its parent chain up to `launchd` is valid
    ///   code of one team, every process hardened, without
    ///   `get-task-allow` and launched without injection or debugging,
    ///   topped by an `.app`'s main executable whose parent is pid 1, and
    ///   no pid was reused while it was read. The label never counts.
    /// - else unverified, keyed by the host's path and the label: the
    ///   `vizdaw-mcp`'s parent, or for any other peer the peer itself.
    /// - else unknown.
    pub fn decide(
        peer: Option<&PeerRow>,
        label: Option<&str>,
        facts: &dyn ClientFacts,
    ) -> ClientIdentity {
        let Some(peer) = peer else {
            return Self::Unknown;
        };
        if peer.audit_token.len() != 8 {
            return Self::Unknown;
        }
        let Some(me) = facts.peer(&peer.audit_token) else {
            return Self::Unknown;
        };
        let ours = me.valid && me.cdhash.is_some() && me.cdhash == facts.bundled_mcp_hash();
        if ours && let Some(k) = known(&me, &peer.audit_token, facts) {
            return k;
        }
        let host = if ours {
            facts.process(me.parent)
        } else {
            Some(me)
        };
        let Some(path) = host.and_then(|h| h.path).filter(|p| !p.is_empty()) else {
            return Self::Unknown;
        };
        Self::Unverified {
            key: format!("{path}\n{}", label.unwrap_or("")),
            path,
            label: label.map(str::to_owned),
        }
    }
}

/// The known identity of `mcp`'s host chain, or None.
fn known(mcp: &CodeFacts, token: &[u32], facts: &dyn ClientFacts) -> Option<ClientIdentity> {
    let mut chain: Vec<CodeFacts> = Vec::new();
    let mut pid = mcp.parent;
    while pid != 1 {
        if pid <= 1 || chain.len() >= MAX_CHAIN {
            return None;
        }
        let f = facts.process(pid)?;
        if f.pid != pid {
            return None;
        }
        pid = f.parent;
        chain.push(f);
    }
    let top = chain.last()?;
    let app = top.app_bundle.as_ref()?;
    let identifier = top.identifier.clone().filter(|i| !i.is_empty())?;
    let team = top.team.clone().filter(|t| !t.is_empty())?;
    for f in &chain {
        if !(f.valid
            && f.team.as_deref() == Some(team.as_str())
            && f.hardened
            && !f.get_task_allow
            && clean_launch(&f.launch))
        {
            return None;
        }
    }
    // Pid reuse: every process is read again and must be the same one.
    for f in &chain {
        let again = facts.process(f.pid)?;
        if again.started != f.started || again.parent != f.parent {
            return None;
        }
    }
    let again = facts.peer(token)?;
    if again.started != mcp.started || again.parent != mcp.parent {
        return None;
    }
    let name = facts.bundle_name(app).unwrap_or_else(|| {
        app.file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    Some(ClientIdentity::Known {
        key: format!("{team}:{identifier}"),
        team,
        identifier,
        name,
    })
}

/// Launched as itself: its launch list was read and holds no library
/// injection, Node or Electron override, or debugger port.
pub fn clean_launch(launch: &[String]) -> bool {
    const REFUSED: [&str; 5] = [
        "DYLD_",
        "ELECTRON_RUN_AS_NODE",
        "NODE_OPTIONS",
        "--inspect",
        "--remote-debugging",
    ];
    !launch.is_empty()
        && !launch
            .iter()
            .any(|e| REFUSED.iter().any(|r| e.starts_with(r)))
}

/// One app the composer always allows. The fields are in key order, so the
/// store's JSON has sorted keys.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StandingApproval {
    /// When it was granted, in seconds since 1970.
    pub granted: f64,
    /// The signing identifier of a known app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identifier: Option<String>,
    /// [`ClientIdentity::key`]: "signed:..." or "unverified:...".
    pub key: String,
    /// The label an unverified host gave.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The app's name, or an unverified host's label or path.
    pub name: String,
    /// An unverified host's path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The signing team of a known app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// True for a known app, false for an unverified host.
    pub verified: bool,
}

impl StandingApproval {
    /// The store's JSON; anything unreadable is no approvals, so VizDAW
    /// asks.
    pub fn decode_all(bytes: &[u8]) -> Vec<StandingApproval> {
        serde_json::from_slice(bytes).unwrap_or_default()
    }

    /// The store's JSON, keys sorted.
    pub fn encode_all(all: &[StandingApproval]) -> Result<Vec<u8>, String> {
        serde_json::to_vec(all).map_err(|e| e.to_string())
    }
}

/// The approval for `identity`, if any: a known identity matches only
/// verified approvals and an unverified one only unverified approvals, by
/// exact key.
pub fn standing_approval_for<'a>(
    identity: &ClientIdentity,
    all: &'a [StandingApproval],
) -> Option<&'a StandingApproval> {
    let key = identity.key()?;
    match identity {
        ClientIdentity::Known { .. } => all
            .iter()
            .find(|a| a.verified && a.key.starts_with("signed:") && a.key == key),
        ClientIdentity::Unverified { .. } => all
            .iter()
            .find(|a| !a.verified && a.key.starts_with("unverified:") && a.key == key),
        ClientIdentity::Unknown => None,
    }
}

/// Where standing approvals are kept: the platform's store in the app,
/// memory in tests and with `VIZDAW_TEST_HOOKS=1`.
pub trait ApprovalStore: Send + Sync {
    /// Every approval; an unreadable store is empty.
    fn load(&self) -> Vec<StandingApproval>;
    /// Replaces them all.
    fn save(&self, all: &[StandingApproval]) -> Result<(), String>;
    /// Which store this is: "memory", or the platform's ("keychain" on
    /// macOS, "secret-service" on Linux).
    fn kind(&self) -> &'static str {
        "memory"
    }
}

/// Approvals in memory, as the store's JSON (so bad bytes read as none).
#[derive(Debug, Default)]
pub struct MemoryApprovalStore {
    /// The stored JSON.
    pub data: Mutex<Option<Vec<u8>>>,
}

impl MemoryApprovalStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }
}

impl ApprovalStore for MemoryApprovalStore {
    fn load(&self) -> Vec<StandingApproval> {
        self.data
            .lock()
            .ok()
            .and_then(|d| d.as_deref().map(StandingApproval::decode_all))
            .unwrap_or_default()
    }

    fn save(&self, all: &[StandingApproval]) -> Result<(), String> {
        let bytes = StandingApproval::encode_all(all)?;
        *self.data.lock().map_err(|e| e.to_string())? = Some(bytes);
        Ok(())
    }
}

/// Text a host path or a stored name becomes on screen: controls, bidi
/// controls and marks, and line and paragraph separators become a space.
pub fn shown(text: &str) -> String {
    text.chars()
        .map(|c| if unsafe_char(c) { ' ' } else { c })
        .collect()
}

fn unsafe_char(c: char) -> bool {
    matches!(
        c as u32,
        0x00..=0x1F | 0x7F..=0x9F | 0x061C | 0x200E | 0x200F | 0x202A..=0x202E | 0x2066..=0x2069
            | 0x2028 | 0x2029
    )
}

/// `KERN_PROCARGS2`'s layout: argc, the executable path, NUL padding, then
/// argc arguments and the environment, each NUL-terminated.
pub fn parse_proc_args(bytes: &[u8]) -> Vec<String> {
    if bytes.len() <= 4 {
        return Vec::new();
    }
    let argc = i32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let mut i = 4;
    while i < bytes.len() && bytes[i] != 0 {
        i += 1; // the executable path
    }
    while i < bytes.len() && bytes[i] == 0 {
        i += 1; // its padding
    }
    let mut out = Vec::new();
    let mut args: i64 = 0;
    while i < bytes.len() {
        let start = i;
        while i < bytes.len() && bytes[i] != 0 {
            i += 1;
        }
        // An empty string ends the environment.
        if i == start && args >= i64::from(argc) {
            break;
        }
        out.push(String::from_utf8_lossy(&bytes[start..i]).into_owned());
        args += 1;
        i += 1;
    }
    out
}

/// The parent (field 4) and the start time (field 22) of Linux's
/// `/proc/<pid>/stat`, read after the last ')' so a name holding spaces or
/// parentheses cannot shift them.
pub fn parse_proc_stat(text: &str) -> Option<(i32, u64)> {
    let rest = &text[text.rfind(')')? + 1..];
    let mut fields = rest.split_whitespace();
    // `rest` starts at field 3 (the state).
    let parent = fields.nth(1)?.parse().ok()?;
    let started = fields.nth(17)?.parse().ok()?;
    Some((parent, started))
}

/// A NUL-separated list (`/proc/<pid>/cmdline`, `environ`) without its
/// empty entries.
pub fn parse_nul_list(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect()
}

/// The facts of a process with no code signature to check (Linux, Ruling
/// 8): its executable's `path`, the parent and start time from its
/// `/proc/<pid>/stat` text, and its `cmdline` then `environ`. Never valid,
/// with no team, identifier or cdhash, so [`ClientIdentity::decide`] can
/// only make its caller unverified. None when `stat` cannot be read.
pub fn unsigned_facts(
    pid: i32,
    path: Option<String>,
    stat: &str,
    cmdline: &[u8],
    environ: &[u8],
) -> Option<CodeFacts> {
    let (parent, started) = parse_proc_stat(stat)?;
    let mut launch = parse_nul_list(cmdline);
    launch.extend(parse_nul_list(environ));
    Some(CodeFacts {
        pid,
        parent,
        started,
        valid: false,
        team: None,
        identifier: None,
        cdhash: None,
        hardened: false,
        get_task_allow: false,
        path,
        app_bundle: None,
        launch,
    })
}
