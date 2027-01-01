//! The control socket (spec §4.2, §8): a Unix domain socket (an AF_UNIX
//! socket on Windows, see [`crate::transport`]) in a private directory,
//! one thread accepting and one thread per connection. A
//! connection reads a line, validates it, answers `commands.list` and
//! `ping` itself and queues anything else as a [`Call`] for the app,
//! which takes calls with [`Server::next_call`] on its main thread and
//! answers with [`Server::reply`]. A call the app does not answer in time
//! is answered `timeout`; the app's late answer is dropped.
//!
//! A server has a [`Role`]. The developer channel (the default) answers
//! every command but the `co_producer.*` ones, which it refuses with
//! `not_allowed`. A Co-Producer server (plan 8a) runs every validated call
//! through [`crate::co_producer::admit_from_socket`] before it is queued,
//! so a refused call never reaches the app; it answers `commands.list` with
//! the Co-Producer's filtered list, and allows one `ui.screenshot` a second.
//!
//! Nothing here panics on input: every line becomes a reply.

use crate::co_producer;
use crate::error::{ControlError, ErrorCode};
use crate::protocol::{MAX_LINE, RequestId, read_request, reply_line};
use crate::registry;
use crate::request::{Command, validate};
use crate::transport::{Listener, RawPeer, Stream};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The longest socket path macOS accepts (`sun_path` is 104 bytes with
/// its terminating NUL).
pub const MAX_SOCKET_PATH: usize = 103;

/// How long `stop` waits for the connections to write their last
/// replies and close.
const STOP_GRACE: Duration = Duration::from_millis(500);

/// Who a server answers (plan 8a Ruling 11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Role {
    /// The developer control channel: every command but `co_producer.*`.
    #[default]
    Developer,
    /// The Co-Producer socket: only what [`co_producer::admit_from_socket`] allows.
    CoProducer,
}

/// Reads a connected peer's audit token (plan 8b Ruling 11):
/// `platform_macos::peer::audit_token` on macOS, a fake in tests. None on
/// Windows for now.
pub type PeerHook = fn(RawPeer) -> Option<[u32; 8]>;

/// The shortest time between two Co-Producer screenshots.
pub const SCREENSHOT_INTERVAL: Duration = Duration::from_secs(1);

/// Limits and timeouts.
#[derive(Debug, Clone)]
pub struct Config {
    /// Connections served at once; more get one `unavailable` line.
    pub max_connections: usize,
    /// How long a call may wait for the app.
    pub app_timeout: Duration,
    /// Added to a wait's own timeout before the server gives up on it.
    pub wait_grace: Duration,
    /// A connection idle this long (mid-line or between lines) is closed.
    pub idle_timeout: Duration,
    /// A reply the client does not read within this is dropped with
    /// the connection.
    pub write_timeout: Duration,
    /// Which socket this is.
    pub role: Role,
    /// Called once per connection at accept, while its stream is open:
    /// the peer's audit token for every call of it. None reads nothing.
    pub peer: Option<PeerHook>,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            max_connections: 4,
            app_timeout: Duration::from_secs(60),
            wait_grace: Duration::from_secs(15),
            idle_timeout: Duration::from_secs(300),
            write_timeout: Duration::from_secs(30),
            role: Role::Developer,
            peer: None,
        }
    }
}

/// A request for the app.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    /// Answer with this.
    pub token: u64,
    /// What to do.
    pub command: Command,
    /// The connection it came on: numbered from 1 per server, never
    /// reused (plan 8b Ruling 11).
    pub conn: u64,
    /// The peer's audit token, read at accept by [`Config::peer`].
    pub audit_token: Option<[u32; 8]>,
}

/// Who a connection's calls come from.
#[derive(Debug, Clone, Copy)]
struct Peer {
    conn: u64,
    audit_token: Option<[u32; 8]>,
}

type Outcome = Result<Value, ControlError>;

struct Shared {
    config: Config,
    path: PathBuf,
    dir: PathBuf,
    queue: Mutex<VecDeque<Call>>,
    waiting: Mutex<HashMap<u64, Sender<Outcome>>>,
    /// Calls the app gave more time (a job): token to the new deadline.
    extended: Mutex<HashMap<u64, Instant>>,
    streams: Mutex<HashMap<u64, Stream>>,
    next_token: AtomicU64,
    next_conn: AtomicU64,
    shots: AtomicU64,
    /// When the Co-Producer last took a screenshot.
    last_shot: Mutex<Option<Instant>>,
    connections: AtomicUsize,
    stopping: AtomicBool,
    /// The front song's loopers, as the app told them last.
    loopers: Mutex<Vec<Value>>,
    /// Whether the front song has a pattern, likewise.
    has_pattern: AtomicBool,
    /// Tests: how long a connection waits before writing a reply once
    /// stopping (a slow thread at quit).
    #[cfg(test)]
    stop_reply_delay_ms: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Why the server did not start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartError(pub String);

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "control channel: {}", self.0)
    }
}

impl std::error::Error for StartError {}

/// The listening control channel. Dropping it stops it.
pub struct Server {
    shared: Arc<Shared>,
    acceptor: Option<JoinHandle<()>>,
}

/// Checks (or makes) the socket's private directory and clears a stale
/// socket; returns the directory and its identity.
fn prepare(path: &Path) -> Result<(PathBuf, DirIdentity), StartError> {
    let fail = |m: String| Err(StartError(m));
    if !path.is_absolute() {
        return fail(format!("{} is not an absolute path", path.display()));
    }
    let len = path.as_os_str().len();
    if len > MAX_SOCKET_PATH {
        return fail(format!(
            "{} is {len} bytes long; a socket path may have at most {MAX_SOCKET_PATH}",
            path.display()
        ));
    }
    let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) else {
        return fail(format!("{} has no directory", path.display()));
    };
    let identity = private_dir(dir)?;
    // Only a stale socket is removed; anything else at the path is left
    // alone and refused.
    match fs::symlink_metadata(path) {
        Ok(m) if is_socket(path, &m).map_err(StartError)? => {
            if Stream::connect(path).is_ok() {
                return fail(format!("another VizDAW is listening on {}", path.display()));
            }
            fs::remove_file(path).map_err(|e| {
                StartError(format!("cannot remove the stale {}: {e}", path.display()))
            })?;
        }
        Ok(_) => return fail(format!("{} exists and is not a socket", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return fail(format!("cannot read {}: {e}", path.display())),
    }
    Ok((dir.to_path_buf(), identity))
}

/// Checks (or makes, 0700) the socket's directory; returns its identity.
#[cfg(unix)]
fn private_dir(dir: &Path) -> Result<DirIdentity, StartError> {
    let fail = |m: String| Err(StartError(m));
    match fs::symlink_metadata(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
                .map_err(|e| StartError(format!("cannot create {}: {e}", dir.display())))?;
        }
        Err(e) => return fail(format!("cannot read {}: {e}", dir.display())),
        Ok(m) if m.file_type().is_symlink() || !m.is_dir() => {
            return fail(format!("{} is not a directory", dir.display()));
        }
        Ok(_) => {}
    }
    // Never follow a link: the directory itself is checked, and its
    // identity is kept to re-check it once the socket exists.
    let meta = fs::symlink_metadata(dir)
        .map_err(|e| StartError(format!("cannot read {}: {e}", dir.display())))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return fail(format!("{} is not a directory", dir.display()));
    }
    let mode = meta.permissions().mode();
    if mode & 0o077 != 0 {
        return fail(format!(
            "{} is open to other users (mode {:o}); the socket needs a private directory (chmod 700)",
            dir.display(),
            mode & 0o777
        ));
    }
    Ok(DirIdentity {
        dev: meta.dev(),
        ino: meta.ino(),
    })
}

/// Checks (or makes) the socket's directory on Windows; returns its
/// identity. A new directory is made by `core_fsafe::create_private_dir`
/// (a protected access list for this user only, the user as owner; its
/// parents are made normally); new or not, it must then pass
/// `core_fsafe::verify_private_dir`. The socket file bound in it inherits
/// that access list, which is what keeps other users from connecting.
#[cfg(windows)]
fn private_dir(dir: &Path) -> Result<DirIdentity, StartError> {
    let fail = |m: String| Err(StartError(m));
    match fs::symlink_metadata(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            core_fsafe::create_private_dir(dir)
                .map_err(|e| StartError(format!("cannot create {}: {e}", dir.display())))?;
        }
        Err(e) => return fail(format!("cannot read {}: {e}", dir.display())),
        Ok(m) if m.file_type().is_symlink() || !m.is_dir() => {
            return fail(format!("{} is not a directory", dir.display()));
        }
        Ok(_) => {}
    }
    match core_fsafe::verify_private_dir(dir) {
        Ok(()) => {}
        Err(e @ core_fsafe::PrivateError::TooOpen) => {
            return fail(format!(
                "{} {e}; the socket needs a private directory",
                dir.display()
            ));
        }
        Err(e) => return fail(format!("{} {e}", dir.display())),
    }
    dir_identity(dir).map_err(|e| StartError(format!("cannot read {}: {e}", dir.display())))
}

/// Whether `path`, whose `m` was read without following a link, is a
/// socket.
#[cfg(unix)]
fn is_socket(_path: &Path, m: &fs::Metadata) -> Result<bool, String> {
    Ok(m.file_type().is_socket())
}

/// Whether `path` (not followed) is an AF_UNIX socket file: a reparse
/// point tagged `IO_REPARSE_TAG_AF_UNIX` (`core_fsafe::is_af_unix_socket`).
/// A regular file or any other reparse point is not.
#[cfg(windows)]
fn is_socket(path: &Path, _m: &fs::Metadata) -> Result<bool, String> {
    core_fsafe::is_af_unix_socket(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

/// The Co-Producer socket's file name.
pub const CO_PRODUCER_SOCKET: &str = "co-producer.sock";

/// Where the Co-Producer socket is, for the app and for `vizdaw-mcp`
/// alike.
///
/// - **Unix:** `support_dir/co-producer.sock`, as always.
/// - **Windows:** `%LOCALAPPDATA%\VizDAW\control\co-producer.sock`,
///   whatever `support_dir` is: the support folder may roam or be
///   redirected to a network share, where an AF_UNIX socket can fail.
///   `%LOCALAPPDATA%\VizDAW` is made normally if missing, `control` with
///   `core_fsafe::create_private_dir`, and `control` must then pass
///   `core_fsafe::verify_private_dir`.
pub fn co_producer_socket_path(support_dir: &Path) -> io::Result<PathBuf> {
    #[cfg(unix)]
    {
        Ok(support_dir.join(CO_PRODUCER_SOCKET))
    }
    #[cfg(windows)]
    {
        let _ = support_dir;
        co_producer_socket_path_in(&core_fsafe::local_app_data()?)
    }
}

/// [`co_producer_socket_path`] under the local application-data folder
/// `local_app_data` (Windows): `local_app_data\VizDAW\control\co-producer.sock`,
/// its folders made and checked the same way. Tests that run a socket of
/// their own give their temporary folder, as a child given
/// `VIZDAW_LOCAL_APP_DATA` would find it.
#[cfg(windows)]
pub fn co_producer_socket_path_in(local_app_data: &Path) -> io::Result<PathBuf> {
    let base = local_app_data.join("VizDAW");
    fs::create_dir_all(&base)?;
    let dir = base.join("control");
    core_fsafe::create_private_dir(&dir)?;
    core_fsafe::verify_private_dir(&dir).map_err(|e| {
        let kind = match &e {
            core_fsafe::PrivateError::Io(e) => e.kind(),
            _ => io::ErrorKind::PermissionDenied,
        };
        io::Error::new(kind, format!("{} {e}", dir.display()))
    })?;
    Ok(dir.join(CO_PRODUCER_SOCKET))
}

/// Which directory `prepare` checked (device and inode).
#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DirIdentity {
    dev: u64,
    ino: u64,
}

/// Which directory `prepare` checked (`core_fsafe::file_id`: volume and
/// file id).
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DirIdentity(core_fsafe::FileId);

/// Opens `path` itself, never what a reparse point there names, for its
/// attributes only: a folder or a socket file.
#[cfg(windows)]
fn open_itself(path: &Path) -> io::Result<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    };
    fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

/// The identity of the directory `dir`, opened without following a link.
#[cfg(windows)]
fn dir_identity(dir: &Path) -> io::Result<DirIdentity> {
    core_fsafe::file_id(&open_itself(dir)?).map(DirIdentity)
}

/// The socket file at `path` just after `bind`: an AF_UNIX socket file
/// ([`is_socket`]) whose identity is returned, to be compared once the
/// directory is checked again.
#[cfg(windows)]
fn socket_identity(path: &Path) -> Result<core_fsafe::FileId, String> {
    let file = open_itself(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let m = file
        .metadata()
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if !is_socket(path, &m)? {
        return Err(format!("{} is not the socket just made", path.display()));
    }
    core_fsafe::file_id(&file).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

/// Re-checks the socket's directory once the socket is bound (spec §8):
/// without following links it must still be the directory `prepare`
/// checked, private, and owned by the socket's owner (this user). A
/// directory swapped for a link, or loosened, between the checks fails.
#[cfg(unix)]
fn verify_dir(dir: &Path, expected: DirIdentity, socket_uid: u32) -> Result<(), String> {
    let m = fs::symlink_metadata(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    if m.file_type().is_symlink() || !m.is_dir() {
        return Err(format!("{} is no longer a directory", dir.display()));
    }
    if (DirIdentity {
        dev: m.dev(),
        ino: m.ino(),
    }) != expected
    {
        return Err(format!(
            "{} was replaced while the socket was made",
            dir.display()
        ));
    }
    let mode = m.permissions().mode();
    if mode & 0o077 != 0 {
        return Err(format!(
            "{} is open to other users (mode {:o})",
            dir.display(),
            mode & 0o777
        ));
    }
    if m.uid() != socket_uid {
        return Err(format!("{} belongs to another user", dir.display()));
    }
    Ok(())
}

/// Windows' [`verify_dir`]: without following a link, the directory must
/// still be the one `prepare` checked, and `core_fsafe::verify_private_dir`
/// must accept it (protected access list for this user only, owned by
/// this user, who made the socket).
#[cfg(windows)]
fn verify_dir(dir: &Path, expected: DirIdentity) -> Result<(), String> {
    let m = fs::symlink_metadata(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    if m.file_type().is_symlink() || !m.is_dir() {
        return Err(format!("{} is no longer a directory", dir.display()));
    }
    let id = dir_identity(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    if id != expected {
        return Err(format!(
            "{} was replaced while the socket was made",
            dir.display()
        ));
    }
    core_fsafe::verify_private_dir(dir).map_err(|e| format!("{} {e}", dir.display()))
}

impl Server {
    /// Listens on `path` (spec §8): the directory is created 0700 or must
    /// already be private and owned by this user, and is checked again,
    /// without following links, once the socket is bound; a stale socket
    /// is removed; the socket is made 0600. On Windows the directory is
    /// made and checked with `core-fsafe`, and the socket inherits its
    /// access list.
    pub fn start(path: &Path, config: Config) -> Result<Server, StartError> {
        let (dir, identity) = prepare(path)?;
        let listener = Listener::bind(path)
            .map_err(|e| StartError(format!("cannot listen on {}: {e}", path.display())))?;
        let fail = |m: String| {
            let _ = fs::remove_file(path);
            Err(StartError(m))
        };
        #[cfg(unix)]
        {
            if let Err(e) = fs::set_permissions(path, fs::Permissions::from_mode(0o600)) {
                return fail(format!("cannot make {} private: {e}", path.display()));
            }
            // The socket was made by this process: its owner is this user.
            let socket_uid = match fs::symlink_metadata(path) {
                Ok(m) if m.file_type().is_socket() => m.uid(),
                Ok(_) => return fail(format!("{} is not the socket just made", path.display())),
                Err(e) => return fail(format!("cannot read {}: {e}", path.display())),
            };
            if let Err(m) = verify_dir(&dir, identity, socket_uid) {
                return fail(m);
            }
        }
        // Windows: the socket file inherits the private directory's
        // access list (only this user; Windows asks for write access to
        // the file to connect), so there is no mode to set. What is
        // checked: right after `bind` the path holds an AF_UNIX socket
        // file (its reparse tag, `core_fsafe::is_af_unix_socket`), the
        // directory is still the one
        // `prepare` checked and still private, and then the path still
        // holds that same file (`core_fsafe::file_id`). What is not: that
        // the file is the one this listener made. Windows gives no way
        // from a listening socket to its file, so this rests on the
        // directory, where only this user can make or swap a file.
        #[cfg(windows)]
        {
            let socket = match socket_identity(path) {
                Ok(id) => id,
                Err(m) => return fail(m),
            };
            if let Err(m) = verify_dir(&dir, identity) {
                return fail(m);
            }
            match socket_identity(path) {
                Ok(id) if id == socket => {}
                Ok(_) => return fail(format!("{} is not the socket just made", path.display())),
                Err(m) => return fail(m),
            }
        }
        let shared = Arc::new(Shared {
            config,
            path: path.to_path_buf(),
            dir,
            queue: Mutex::default(),
            waiting: Mutex::default(),
            extended: Mutex::default(),
            streams: Mutex::default(),
            next_token: AtomicU64::new(1),
            next_conn: AtomicU64::new(1),
            shots: AtomicU64::new(0),
            last_shot: Mutex::new(None),
            connections: AtomicUsize::new(0),
            stopping: AtomicBool::new(false),
            loopers: Mutex::default(),
            has_pattern: AtomicBool::new(false),
            #[cfg(test)]
            stop_reply_delay_ms: AtomicU64::new(0),
        });
        let s = Arc::clone(&shared);
        let acceptor = std::thread::Builder::new()
            .name("vizdaw-control".into())
            .spawn(move || accept(&s, &listener))
            .map_err(|e| StartError(format!("cannot start the control thread: {e}")))?;
        Ok(Server {
            shared,
            acceptor: Some(acceptor),
        })
    }

    /// The socket's path.
    pub fn path(&self) -> &Path {
        &self.shared.path
    }

    /// The socket's (private) directory.
    pub fn dir(&self) -> &Path {
        &self.shared.dir
    }

    /// The oldest call nobody answered yet (calls whose client gave up are
    /// skipped).
    pub fn next_call(&self) -> Option<Call> {
        let mut q = lock(&self.shared.queue);
        while let Some(c) = q.pop_front() {
            if self.is_waiting(c.token) {
                return Some(c);
            }
        }
        None
    }

    /// Answers call `token`; false when nobody waits for it any more (it
    /// timed out or its client left).
    pub fn reply(&self, token: u64, outcome: Result<Value, ControlError>) -> bool {
        let Some(tx) = lock(&self.shared.waiting).remove(&token) else {
            return false;
        };
        tx.send(outcome).is_ok()
    }

    /// Gives call `token` `by` from now to be answered instead of the app
    /// timeout (a job that runs long); false when nobody waits for it.
    pub fn extend(&self, token: u64, by: Duration) -> bool {
        if !self.is_waiting(token) {
            return false;
        }
        lock(&self.shared.extended).insert(token, Instant::now() + by);
        true
    }

    /// The front song's loopers, which the Co-Producer's command list
    /// tells of ([`co_producer::list_json_with`]).
    pub fn set_loopers(&self, loopers: Vec<Value>) {
        *lock(&self.shared.loopers) = loopers;
    }

    /// Whether the front song has a pattern: the list then shows the
    /// pattern commands.
    pub fn set_has_pattern(&self, has: bool) {
        self.shared.has_pattern.store(has, Ordering::Relaxed);
    }

    /// Whether a client still waits for call `token`.
    pub fn is_waiting(&self, token: u64) -> bool {
        lock(&self.shared.waiting).contains_key(&token)
    }

    /// A new screenshot path in the socket's directory.
    pub fn screenshot_path(&self) -> PathBuf {
        let n = self.shared.shots.fetch_add(1, Ordering::Relaxed) + 1;
        self.shared.dir.join(format!("screenshot-{n}.png"))
    }

    /// Stops: pending calls are answered `shutting_down`, connections
    /// close (waiting up to half a second for their last replies to be
    /// written), the socket file goes. Idempotent.
    pub fn stop(&mut self) {
        let s = &self.shared;
        if s.stopping.swap(true, Ordering::SeqCst) {
            return;
        }
        let waiting: Vec<_> = lock(&s.waiting).drain().collect();
        for (_, tx) in waiting {
            let _ = tx.send(Err(ControlError::new(
                ErrorCode::ShuttingDown,
                "VizDAW is quitting",
            )));
        }
        lock(&s.queue).clear();
        // The acceptor polls the flag; then end every connection's read.
        if let Some(h) = self.acceptor.take() {
            let _ = h.join();
        }
        let streams: Vec<_> = lock(&s.streams).drain().map(|(_, st)| st).collect();
        for st in &streams {
            let _ = st.shutdown(std::net::Shutdown::Read);
        }
        #[cfg(not(windows))]
        drop(streams);
        // Let the connections write their last replies (`shutting_down`,
        // `app.quit`'s answer) before the app may exit; bounded, as a
        // client that reads nothing must not hold up quitting.
        let deadline = Instant::now() + STOP_GRACE;
        while s.connections.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        // Windows: a receive shutdown neither wakes a connection's blocked
        // read nor stops it reading the next request, so a kept client
        // would be answered "quitting" until the idle timeout. Shutting
        // both ways ends the connection for the client: it reads the end.
        #[cfg(windows)]
        for st in streams {
            let _ = st.shutdown(std::net::Shutdown::Both);
        }
        let _ = fs::remove_file(&s.path);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

fn accept(s: &Arc<Shared>, listener: &Listener) {
    // Non-blocking so `stop` never depends on the socket path to wake us.
    if listener.set_nonblocking(true).is_err() {
        return;
    }
    loop {
        if s.stopping.load(Ordering::SeqCst) {
            return;
        }
        let stream = match listener.accept() {
            Ok((st, _)) => st,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
        };
        if stream.set_nonblocking(false).is_err() {
            continue;
        }
        let n = s.connections.fetch_add(1, Ordering::SeqCst);
        if n >= s.config.max_connections {
            s.connections.fetch_sub(1, Ordering::SeqCst);
            let e = ControlError::new(
                ErrorCode::Unavailable,
                format!(
                    "too many control connections (at most {})",
                    s.config.max_connections
                ),
            );
            let mut w = stream;
            let _ = w.set_write_timeout(Some(Duration::from_secs(1)));
            let _ = writeln!(w, "{}", reply_line(None, &Err(e)));
            continue;
        }
        let conn = s.next_conn.fetch_add(1, Ordering::Relaxed);
        // Once, while the stream is open: the process that connected.
        let audit_token = s
            .config
            .peer
            .and_then(|read| read(crate::transport::raw_peer(&stream)));
        let peer = Peer { conn, audit_token };
        if let Ok(c) = stream.try_clone() {
            lock(&s.streams).insert(conn, c);
        }
        let s2 = Arc::clone(s);
        let spawned = std::thread::Builder::new()
            .name("vizdaw-control-conn".into())
            .spawn(move || {
                serve(&s2, stream, peer);
                lock(&s2.streams).remove(&conn);
                s2.connections.fetch_sub(1, Ordering::SeqCst);
            });
        if spawned.is_err() {
            lock(&s.streams).remove(&conn);
            s.connections.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// A line read with a length cap.
enum Line {
    Full(Vec<u8>),
    TooLong,
    /// Bytes at the end of input with no newline after them: the client
    /// may have been cut off partway, so they are never run.
    Unterminated,
}

/// Reads up to a newline; a line over `max` bytes is consumed and
/// reported as [`Line::TooLong`], and bytes at the end of input without a
/// newline as [`Line::Unterminated`]. None at end of input.
fn read_line_capped(r: &mut impl BufRead, max: usize) -> io::Result<Option<Line>> {
    let mut buf = Vec::new();
    let mut too_long = false;
    loop {
        let (used, done, eof) = {
            let available = match r.fill_buf() {
                Ok(b) => b,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            if available.is_empty() {
                (0, true, true)
            } else {
                match available.iter().position(|&b| b == b'\n') {
                    Some(i) => {
                        if !too_long {
                            buf.extend_from_slice(available.get(..i).unwrap_or(&[]));
                        }
                        (i + 1, true, false)
                    }
                    None => {
                        if !too_long {
                            buf.extend_from_slice(available);
                        }
                        (available.len(), false, false)
                    }
                }
            }
        };
        r.consume(used);
        if buf.len() > max {
            too_long = true;
            buf = Vec::new();
        }
        if done {
            if eof && buf.is_empty() && !too_long {
                return Ok(None);
            }
            if eof {
                return Ok(Some(Line::Unterminated));
            }
            return Ok(Some(if too_long {
                Line::TooLong
            } else {
                Line::Full(buf)
            }));
        }
    }
}

fn serve(s: &Arc<Shared>, stream: Stream, peer: Peer) {
    let _ = stream.set_read_timeout(Some(s.config.idle_timeout));
    let _ = stream.set_write_timeout(Some(s.config.write_timeout));
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    // Again on the handle that reads: on Windows a clone
    // (`WSADuplicateSocket`) does not share the original's timeouts.
    #[cfg(windows)]
    let _ = read_half.set_read_timeout(Some(s.config.idle_timeout));
    let mut reader = BufReader::with_capacity(64 * 1024, read_half);
    let mut writer = stream;
    loop {
        let mut last = false;
        let (id, outcome) = match read_line_capped(&mut reader, MAX_LINE) {
            Ok(None) | Err(_) => return,
            Ok(Some(Line::Unterminated)) => {
                last = true;
                (
                    None,
                    Err(ControlError::new(
                        ErrorCode::ParseError,
                        "the request line ended without a newline, so it was not run",
                    )),
                )
            }
            Ok(Some(Line::TooLong)) => (
                None,
                Err(ControlError::new(
                    ErrorCode::ParseError,
                    format!("request line longer than {MAX_LINE} bytes"),
                )),
            ),
            Ok(Some(Line::Full(line))) => {
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                handle(s, &line, peer)
            }
        };
        #[cfg(test)]
        if s.stopping.load(Ordering::SeqCst) {
            let ms = s.stop_reply_delay_ms.load(Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(ms));
        }
        let text = reply_line(id.as_ref(), &outcome);
        if writer
            .write_all(text.as_bytes())
            .and_then(|()| writer.write_all(b"\n"))
            .and_then(|()| writer.flush())
            .is_err()
        {
            return;
        }
        if last || s.stopping.load(Ordering::SeqCst) {
            return;
        }
    }
}

fn handle(
    s: &Arc<Shared>,
    line: &[u8],
    peer: Peer,
) -> (Option<RequestId>, Result<Value, ControlError>) {
    let raw = match read_request(line) {
        Ok(r) => r,
        Err(e) => return (e.id, Err(e.error)),
    };
    let id = Some(raw.id.clone());
    if s.stopping.load(Ordering::SeqCst) {
        return (
            id,
            Err(ControlError::new(
                ErrorCode::ShuttingDown,
                "VizDAW is quitting",
            )),
        );
    }
    let command = match validate(&raw) {
        Ok(c) => c,
        Err(e) => return (id, Err(e)),
    };
    let shot = match gate(s, &raw.cmd, &command) {
        Ok(shot) => shot,
        Err(e) => return (id, Err(e)),
    };
    match command {
        Command::CommandsList => {
            let list = match s.config.role {
                Role::Developer => registry::list_json(),
                Role::CoProducer => {
                    let pattern = s.has_pattern.load(Ordering::Relaxed);
                    co_producer::list_json_with(&lock(&s.loopers), pattern)
                }
            };
            return (id, Ok(list));
        }
        Command::Ping => return (id, Ok(json!({ "pong": true }))),
        _ => {}
    }
    let timeout = match &command {
        Command::Wait { timeout_ms, .. } => {
            Duration::from_millis(*timeout_ms) + s.config.wait_grace
        }
        _ => s.config.app_timeout,
    };
    let token = s.next_token.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    lock(&s.waiting).insert(token, tx);
    if s.stopping.load(Ordering::SeqCst) {
        // `stop` drained the waiters before this one was added.
        lock(&s.waiting).remove(&token);
        return (
            id,
            Err(ControlError::new(
                ErrorCode::ShuttingDown,
                "VizDAW is quitting",
            )),
        );
    }
    lock(&s.queue).push_back(Call {
        token,
        command,
        conn: peer.conn,
        audit_token: peer.audit_token,
    });
    let mut deadline = Instant::now() + timeout;
    let outcome = loop {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(o) => break o,
            Err(_) => {
                // The app asked for more time (a job): wait on.
                let later = lock(&s.extended).remove(&token);
                if let Some(d) = later.filter(|d| *d > Instant::now()) {
                    deadline = d;
                    continue;
                }
                break Err(ControlError::new(
                    ErrorCode::Timeout,
                    format!(
                        "VizDAW did not answer within {} s (is its main thread blocked?)",
                        timeout.as_secs()
                    ),
                ));
            }
        }
    };
    lock(&s.waiting).remove(&token);
    lock(&s.extended).remove(&token);
    if let (Some(slot), Err(_)) = (shot, &outcome) {
        refund_shot(s, slot);
    }
    (id, outcome)
}

/// A screenshot that failed gives its slot back: the slot it took goes
/// back to the one before, unless a later screenshot took it since.
fn refund_shot(s: &Shared, slot: Slot) {
    let mut last = lock(&s.last_shot);
    if *last == Some(slot.taken) {
        *last = slot.before;
    }
}

/// The screenshot slot a call took: when, and the one before it.
#[derive(Debug, Clone, Copy)]
struct Slot {
    taken: Instant,
    before: Option<Instant>,
}

/// The role's rules for a validated call: the Co-Producer gate and its
/// screenshot rate, or the developer socket's refusal of `co_producer.*`.
/// A Co-Producer screenshot answers the slot it took, given back when the
/// screenshot fails.
fn gate(s: &Shared, cmd: &str, command: &Command) -> Result<Option<Slot>, ControlError> {
    match s.config.role {
        Role::Developer if command.is_co_producer() => Err(ControlError::not_allowed(format!(
            "{cmd} is answered only on the Co-Producer socket"
        ))),
        Role::Developer => Ok(None),
        Role::CoProducer => {
            co_producer::admit_from_socket(command)?;
            if matches!(command, Command::UiScreenshot { .. }) {
                let mut last = lock(&s.last_shot);
                let now = Instant::now();
                if last.is_some_and(|t| now.saturating_duration_since(t) < SCREENSHOT_INTERVAL) {
                    return Err(ControlError::new(
                        ErrorCode::Busy,
                        "one screenshot a second: try again shortly",
                    ));
                }
                let before = last.replace(now);
                return Ok(Some(Slot { taken: now, before }));
            }
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::request_line;
    use std::io::Read;

    #[cfg(unix)]
    fn private_tmp() -> tempfile::TempDir {
        let d = tempfile::Builder::new()
            .prefix("vzu")
            .tempdir_in("/tmp")
            .unwrap();
        fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700)).unwrap();
        d
    }

    /// A short folder (socket paths are limited to 103 bytes); the
    /// socket's own directory is made private inside it.
    #[cfg(windows)]
    fn private_tmp() -> tempfile::TempDir {
        let d = tempfile::Builder::new().prefix("vzu").tempdir().unwrap();
        core_fsafe::make_private_dir(d.path()).unwrap();
        d
    }

    // The Unix `verify_dir` (mode bits, uid) is tested on Unix only; the
    // Windows one has its own test below.
    #[cfg(unix)]
    fn identity(p: &Path) -> DirIdentity {
        let m = fs::symlink_metadata(p).unwrap();
        DirIdentity {
            dev: m.dev(),
            ino: m.ino(),
        }
    }

    #[cfg(unix)]
    fn my_uid(d: &Path) -> u32 {
        fs::symlink_metadata(d).unwrap().uid()
    }

    #[cfg(unix)]
    #[test]
    fn verify_dir_accepts_the_checked_private_directory() {
        let d = private_tmp();
        let dir = d.path().join("ctl");
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let uid = my_uid(d.path());
        assert_eq!(verify_dir(&dir, identity(&dir), uid), Ok(()));
    }

    #[cfg(unix)]
    #[test]
    fn verify_dir_refuses_a_directory_swapped_for_a_symlink() {
        let d = private_tmp();
        let dir = d.path().join("ctl");
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let checked = identity(&dir);
        let uid = my_uid(d.path());
        // The swap: the checked directory goes, a link to another private
        // directory of the user's takes its name.
        let other = d.path().join("other");
        fs::DirBuilder::new().mode(0o700).create(&other).unwrap();
        fs::remove_dir(&dir).unwrap();
        std::os::unix::fs::symlink(&other, &dir).unwrap();
        let e = verify_dir(&dir, checked, uid).unwrap_err();
        assert!(e.contains("no longer a directory"), "{e}");
        // Even the link's target, a private directory of this user's,
        // is not the one checked.
        let e = verify_dir(&other, checked, uid).unwrap_err();
        assert!(e.contains("replaced"), "{e}");
    }

    #[cfg(unix)]
    #[test]
    fn verify_dir_refuses_a_directory_opened_to_others() {
        let d = private_tmp();
        let dir = d.path().join("ctl");
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let checked = identity(&dir);
        let uid = my_uid(d.path());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
        let e = verify_dir(&dir, checked, uid).unwrap_err();
        assert!(e.contains("open to other users"), "{e}");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let e = verify_dir(&dir, checked, uid.wrapping_add(1)).unwrap_err();
        assert!(e.contains("another user"), "{e}");
    }

    #[cfg(windows)]
    #[test]
    fn verify_dir_refuses_another_or_an_open_directory_on_windows() {
        let d = private_tmp();
        let dir = d.path().join("ctl");
        core_fsafe::create_private_dir(&dir).unwrap();
        let checked = dir_identity(&dir).unwrap();
        assert_eq!(verify_dir(&dir, checked), Ok(()));
        let other = d.path().join("other");
        core_fsafe::create_private_dir(&other).unwrap();
        let e = verify_dir(&other, checked).unwrap_err();
        assert!(e.contains("replaced"), "{e}");
        // A folder made normally inherits the temporary folder's list.
        let open = d.path().join("open");
        fs::create_dir(&open).unwrap();
        let e = verify_dir(&open, dir_identity(&open).unwrap()).unwrap_err();
        assert!(e.contains("open to other users"), "{e}");
    }

    #[test]
    fn stop_returns_only_after_the_last_replies_are_written() {
        let d = private_tmp();
        let path = d.path().join("ctl").join("s.sock");
        let mut s = Server::start(&path, Config::default()).unwrap();
        // A connection thread that is slow to write at quit.
        s.shared.stop_reply_delay_ms.store(200, Ordering::SeqCst);
        let mut c = Stream::connect(&path).unwrap();
        let line = request_line(&RequestId::Num(1), "app.quit", &json!({}));
        c.write_all(format!("{line}\n").as_bytes()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        while s.next_call().is_none() {
            assert!(Instant::now() < deadline, "the call never arrived");
            std::thread::sleep(Duration::from_millis(1));
        }
        s.stop();
        // The app may exit right now: the reply must already be there.
        c.set_nonblocking(true).unwrap();
        let mut buf = Vec::new();
        match c.read_to_end(&mut buf) {
            Ok(_) => {}
            Err(e) => panic!("no reply when stop() returned: {e}"),
        }
        let text = String::from_utf8(buf).unwrap();
        assert!(text.contains("shutting_down"), "{text}");
    }
}
