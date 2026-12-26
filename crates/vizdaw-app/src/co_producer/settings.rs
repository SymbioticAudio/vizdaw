//! Settings › Co-Producer's switch (Swift `CoProducerSettings.swift`,
//! `SupportFolder.swift`): off unless the composer turned it on, a
//! preference of this computer. On, the app listens on
//! `<support>/co-producer.sock` (on Windows
//! `%LOCALAPPDATA%\VizDAW\control\co-producer.sock`, see
//! `core_control::co_producer_socket_path`) for `vizdaw-mcp`; off, there
//! is no socket, and `<support>/co-producer.off` tells `vizdaw-mcp` why it
//! cannot connect.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use vizdaw_ffi::VizError;
use vizdaw_ffi::session::CopiesSizeRow;

use super::clients::{ApprovalStore, ClientFacts, ClientIdentity, StandingApproval, shown};
use crate::alerts::error_message;
use crate::interchange_commands::{local_offset, merge_date};
use crate::prefs::Prefs;

/// The preference's key (Swift "VizDAW.coProducer", `:26`).
pub const KEY: &str = "coProducer";
/// The socket's file name in the support folder (`:27`).
pub const SOCKET_NAME: &str = "co-producer.sock";
/// The marker that tells `vizdaw-mcp` the switch is off
/// (`VizDAWApp.swift:71`).
pub const OFF_MARKER: &str = "co-producer.off";
/// A request with no Co-Producer call this long ends (`:29`).
pub const IDLE_MS: u64 = 300_000;
/// What Settings says with the switch on (`:30`).
pub const ON_SENTENCE: &str =
    "Co-Producer is on: your assistant can reach VizDAW through vizdaw-mcp.";
/// What Settings says with the switch off (`:31`).
pub const OFF_SENTENCE: &str = "Co-Producer is off: your assistant cannot reach VizDAW.";
/// The approvals list's title (`:165`).
pub const APPROVALS_TITLE: &str = "Apps that may change songs without asking";
/// The approvals list with nothing in it (`:166`).
pub const APPROVALS_EMPTY: &str = "None. VizDAW asks before every change.";
/// How long the approval sheet waits for the composer
/// (`CoProducerCommands.swift:649`).
pub const APPROVAL_WAIT: Duration = Duration::from_secs(600);

/// What the Co-Producer switch asks of the app: the live sink opens and
/// closes the socket and writes the off marker; tests pass a fake that
/// does neither.
pub trait CoProducerSink {
    /// Starts listening at `path`: None when listening, else the reason it
    /// could not.
    fn start(&mut self, path: &Path) -> Option<String>;
    /// Stops: queued calls are answered `shutting_down`, connections drop.
    fn stop(&mut self);
    /// Writes (`true`) or removes (`false`) `<support>/co-producer.off`.
    fn mark_off(&mut self, off: bool);
}

/// One row of "Apps that may change songs without asking".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRow {
    /// The approval's key.
    pub id: String,
    /// What the row says.
    pub text: String,
    /// What a screen reader says.
    pub accessibility: String,
}

/// The switch, the approvals list and the copies line.
pub struct CoProducerSettings {
    sink: Box<dyn CoProducerSink>,
    support_dir: PathBuf,
    on: bool,
    problem: Option<String>,
    copies: CopiesSizeRow,
    /// Who is asking: the live facts in the app.
    pub facts: Box<dyn ClientFacts>,
    /// Standing approvals: the platform's store in the app; memory in
    /// tests and with `VIZDAW_TEST_HOOKS=1`.
    pub approvals: Box<dyn ApprovalStore>,
    /// The launch environment (`VIZDAW_TEST_HOOKS`,
    /// `VIZDAW_APPROVAL_WAIT_MS`).
    pub env: HashMap<String, String>,
    /// Identities worked out this listening session, by connection and
    /// label. Connection numbers restart with the server, so this is
    /// emptied whenever the switch turns on or off.
    pub(crate) identities: HashMap<String, ClientIdentity>,
    approval_rows: Vec<ApprovalRow>,
}

impl CoProducerSettings {
    /// Reads the switch and, when it is on, starts at once. Anything but
    /// a stored `true` is off.
    pub fn new(
        prefs: &mut Prefs,
        support_dir: PathBuf,
        sink: Box<dyn CoProducerSink>,
        facts: Box<dyn ClientFacts>,
        approvals: Box<dyn ApprovalStore>,
        env: HashMap<String, String>,
    ) -> Self {
        let wanted = prefs.raw(KEY) == Some(&Value::Bool(true));
        let mut s = Self {
            sink,
            support_dir,
            on: false,
            problem: None,
            copies: CopiesSizeRow { count: 0, bytes: 0 },
            facts,
            approvals,
            env,
            identities: HashMap::new(),
            approval_rows: Vec::new(),
        };
        if wanted {
            s.turn_on(prefs);
        } else {
            s.sink.mark_off(true);
        }
        s
    }

    /// Listening.
    pub fn on(&self) -> bool {
        self.on
    }

    /// "Co-Producer could not start: <why>", after a failed start.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// The support folder the socket and the off marker live in.
    pub fn support_dir(&self) -> &Path {
        &self.support_dir
    }

    /// The socket's path (`core_control::co_producer_socket_path`):
    /// `<support>/co-producer.sock`, on Windows a private folder under
    /// `%LOCALAPPDATA%`, which this makes if missing.
    pub fn socket_path(&self) -> std::io::Result<PathBuf> {
        core_control::co_producer_socket_path(&self.support_dir)
    }

    /// The sentence for the switch as it is.
    pub fn status(&self) -> &'static str {
        if self.on { ON_SENTENCE } else { OFF_SENTENCE }
    }

    /// The switch: kept, then started or stopped. True when it turned off
    /// (the caller then ends every request and sheet).
    pub fn set_on(&mut self, want: bool, prefs: &mut Prefs) -> bool {
        if want {
            if !self.on {
                self.turn_on(prefs);
            }
            return false;
        }
        self.problem = None;
        if !self.on {
            let _ = prefs.set_raw(KEY, Value::Bool(false));
            return false;
        }
        self.sink.stop();
        self.on = false;
        self.identities.clear();
        self.sink.mark_off(true);
        let _ = prefs.set_raw(KEY, Value::Bool(false));
        true
    }

    /// The app quits: the server stops and requests end; the off marker is
    /// left as it is. True when it was on.
    pub fn quit(&mut self) -> bool {
        if !self.on {
            return false;
        }
        self.sink.stop();
        self.on = false;
        self.identities.clear();
        true
    }

    fn turn_on(&mut self, prefs: &mut Prefs) {
        self.identities.clear();
        self.sink.mark_off(false);
        let started = match self.socket_path() {
            Ok(path) => self.sink.start(&path),
            Err(e) => Some(e.to_string()),
        };
        if let Some(why) = started {
            self.problem = Some(format!("Co-Producer could not start: {why}"));
            self.on = false;
            self.sink.mark_off(true);
            let _ = prefs.set_raw(KEY, Value::Bool(false));
            return;
        }
        self.problem = None;
        self.on = true;
        let _ = prefs.set_raw(KEY, Value::Bool(true));
    }

    /// Counts the saved copies of the open saved projects: one size per
    /// project; a project whose size cannot be read is skipped.
    pub fn read_copies(
        &mut self,
        sizes: impl IntoIterator<Item = Result<CopiesSizeRow, VizError>>,
    ) {
        let mut copies = CopiesSizeRow { count: 0, bytes: 0 };
        for c in sizes.into_iter().flatten() {
            copies.count += c.count;
            copies.bytes += c.bytes;
        }
        self.copies = copies;
    }

    /// "Saved copies in open projects: N (X MB)".
    pub fn copies_line(&self) -> String {
        let mb = self.copies.bytes as f64 / 1_000_000.0;
        format!(
            "Saved copies in open projects: {} ({mb:.1} MB)",
            self.copies.count
        )
    }

    /// `settings.co_producer_answer` and the shortened wait work only with
    /// `VIZDAW_TEST_HOOKS=1` at launch.
    pub fn test_hooks(&self) -> bool {
        self.env.get("VIZDAW_TEST_HOOKS").map(String::as_str) == Some("1")
    }

    /// How long the sheet waits for the composer: 10 minutes, or with test
    /// hooks `VIZDAW_APPROVAL_WAIT_MS`, at least a second and never longer.
    pub fn approval_wait(&self) -> Duration {
        if !self.test_hooks() {
            return APPROVAL_WAIT;
        }
        let ms = self
            .env
            .get("VIZDAW_APPROVAL_WAIT_MS")
            .and_then(|v| v.parse::<i64>().ok());
        match ms {
            Some(ms) if ms <= APPROVAL_WAIT.as_millis() as i64 => {
                Duration::from_millis(ms.max(1000) as u64)
            }
            _ => APPROVAL_WAIT,
        }
    }

    /// Reads the standing approvals for the list.
    pub fn read_approvals(&mut self) {
        self.approval_rows = self
            .approvals
            .load()
            .iter()
            .map(|a| {
                let secs = a.granted as i64;
                let day = merge_date(secs, local_offset(secs));
                let since = format!("since {day}");
                if a.verified {
                    let text = format!(
                        "{} — team {} · {} · {since}",
                        shown(&a.name),
                        shown(a.team.as_deref().unwrap_or("?")),
                        shown(a.identifier.as_deref().unwrap_or("?")),
                    );
                    return ApprovalRow {
                        id: a.key.clone(),
                        accessibility: text.clone(),
                        text,
                    };
                }
                let path = shown(a.path.as_deref().unwrap_or("?"));
                let name = a.label.as_deref().map_or_else(|| path.clone(), shown);
                ApprovalRow {
                    id: a.key.clone(),
                    text: format!("{name} — unverified · {path} · {since}"),
                    accessibility: format!("{name}, unverified, {path}, {since}"),
                }
            })
            .collect();
    }

    /// The list as `read_approvals` found it.
    pub fn approval_rows(&self) -> &[ApprovalRow] {
        &self.approval_rows
    }

    /// Revoke: the approval stops at once; the next request asks again.
    pub fn revoke(&mut self, key: &str) {
        let kept: Vec<_> = self
            .approvals
            .load()
            .into_iter()
            .filter(|a| a.key != key)
            .collect();
        let _ = self.approvals.save(&kept);
        self.read_approvals();
    }

    /// Revoke All.
    pub fn revoke_all(&mut self) {
        let _ = self.approvals.save(&[]);
        self.read_approvals();
    }

    /// Keeps a new standing approval, replacing one with the same key.
    pub fn grant(&mut self, a: StandingApproval) {
        let mut all: Vec<_> = self
            .approvals
            .load()
            .into_iter()
            .filter(|x| x.key != a.key)
            .collect();
        all.push(a);
        let _ = self.approvals.save(&all);
    }
}

/// The support folder as `vizdaw-mcp` finds it, so the socket and the
/// screenshots it reads are where it looks: `VIZDAW_SUPPORT_DIR` when set
/// (None unless absolute), else `$HOME/Library/Application Support/VizDAW`
/// on macOS, `%APPDATA%\VizDAW` on Windows (`core_fsafe::roaming_app_data`;
/// None, with a line on stderr, when it cannot be found) and
/// `$HOME/.local/share/vizdaw` elsewhere (None unless `HOME` is absolute).
/// On Windows only `VIZDAW_SUPPORT_DIR` comes from `env`: the default comes
/// from the process environment through `core_fsafe` (its
/// `VIZDAW_ROAMING_APP_DATA` override or the known folder), not from `env`.
pub fn support_path(env: &HashMap<String, String>) -> Option<PathBuf> {
    if let Some(d) = env.get("VIZDAW_SUPPORT_DIR") {
        return Path::new(d).is_absolute().then(|| PathBuf::from(d));
    }
    #[cfg(windows)]
    {
        // Roaming: the Co-Producer's settings and approvals follow the
        // user. Its socket is not here (the local `control` folder).
        match core_fsafe::roaming_app_data() {
            Ok(d) => Some(d.join("VizDAW")),
            Err(e) => {
                core_fsafe::app_log!("no Co-Producer support folder: {e}");
                None
            }
        }
    }
    #[cfg(not(windows))]
    {
        let home = Path::new(env.get("HOME")?);
        if !home.is_absolute() {
            return None;
        }
        Some(if cfg!(target_os = "macos") {
            home.join("Library/Application Support/VizDAW")
        } else {
            home.join(".local/share/vizdaw")
        })
    }
}

/// Makes `dir` (creating it) mode 0700 when this user owns it; else the
/// reason. On Windows a folder it makes gets a protected access list for
/// this user only ([`core_fsafe::create_private_dir`]); one that was
/// there must be this user's, and is narrowed to the same list
/// ([`core_fsafe::make_private_dir`]).
pub fn make_private(dir: &Path) -> Option<String> {
    let io = |e: std::io::Error| {
        error_message(&VizError::Io {
            message: e.to_string(),
        })
    };
    #[cfg(windows)]
    {
        if let Err(e) = core_fsafe::create_private_dir(dir) {
            return Some(io(e));
        }
        match core_fsafe::make_private_dir(dir) {
            Ok(()) => {}
            Err(core_fsafe::PrivateError::WrongOwner) => {
                return Some(format!(
                    "the folder {} belongs to another user",
                    dir.display()
                ));
            }
            Err(core_fsafe::PrivateError::Io(e)) => return Some(io(e)),
            Err(e) => return Some(io(std::io::Error::other(format!("{} {e}", dir.display())))),
        }
    }
    #[cfg(not(windows))]
    if let Err(e) = std::fs::create_dir_all(dir) {
        return Some(io(e));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let meta = match std::fs::metadata(dir) {
            Ok(m) => m,
            Err(e) => return Some(io(e)),
        };
        // SAFETY: `getuid` has no preconditions.
        if meta.uid() != unsafe { libc::getuid() } {
            return Some(format!(
                "the folder {} belongs to another user",
                dir.display()
            ));
        }
        if let Err(e) = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)) {
            return Some(io(e));
        }
    }
    None
}
