//! Co-Producer's live side (Swift `S/VizDAWApp.swift:63-130,466-490`):
//! the support folder, the switch's sink (the socket's folder and the off
//! marker `vizdaw-mcp` reads), the platform's client facts and approval
//! store, time counting's recorder, and the stand-in folders.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Global};
use vizdaw_app::co_producer::metrics::open_live;
use vizdaw_app::co_producer::settings::{CoProducerSink, OFF_MARKER};
use vizdaw_app::co_producer::{
    ApprovalStore, ClientFacts, CoProducer, CoProducerMetrics, CoProducerSettings,
    MemoryApprovalStore, StandInFolders, make_private, support_path,
};
use vizdaw_app::session::DocSession;
use vizdaw_ffi::VizError;

use crate::app_state::AppState;
use crate::control::co_producer::{Listener, listener};

/// Builds the app's Co-Producer over the preferences already opened: the
/// switch starts listening at once when it was left on.
pub fn install(cx: &mut App) {
    let env: HashMap<String, String> = std::env::vars().collect();
    // The very folder `vizdaw-mcp` derives, else the app's own.
    let dir = support_path(&env).unwrap_or_else(vizdaw_ffi::recovery::support_dir);
    let sessions = OpenSessions::default();
    cx.set_global(OpenSessionsGlobal(sessions.clone()));
    // The server the switch starts and stops (`control::co_producer`).
    let server = listener(cx);
    let state = AppState::global(cx);
    state.update(cx, |s, _| {
        let settings = CoProducerSettings::new(
            &mut s.prefs,
            dir.clone(),
            Box::new(LiveSink::with_listener(dir.clone(), server)),
            client_facts(),
            approval_store(&env),
            env.clone(),
        );
        let metrics = CoProducerMetrics::new(
            &mut s.prefs,
            dir.clone(),
            env.clone(),
            Box::new(make_private),
            Box::new(open_live),
        );
        // The core keeps the stand-ins in its own folder (plan Ruling 3).
        let stand_ins = StandInFolders::new(
            vizdaw_ffi::recovery::support_dir(),
            Box::new(move || sessions.project_ids()),
        );
        s.co_producer = Some(CoProducer::new(
            settings,
            metrics,
            stand_ins,
            Box::new(now_ms),
        ));
    });
    // Time counting follows its switch from here on.
    super::probe::follow(cx);
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The switch's live side (`S/VizDAWApp.swift:63-95`).
pub struct LiveSink {
    support_dir: PathBuf,
    /// The Co-Producer server it starts and stops; None: it has none to
    /// start, and says so.
    listener: Option<Listener>,
}

/// Why a sink with no server cannot start.
pub const NO_SERVER: &str = "the Co-Producer server is not set up";

impl LiveSink {
    /// The sink of the Co-Producer folder `support_dir` with no server:
    /// it marks the switch off and on, and its start fails with
    /// [`NO_SERVER`].
    pub fn new(support_dir: PathBuf) -> Self {
        Self {
            support_dir,
            listener: None,
        }
    }

    /// The sink of `support_dir` that starts and stops `listener`'s
    /// server (the app's).
    pub fn with_listener(support_dir: PathBuf, listener: Listener) -> Self {
        Self {
            support_dir,
            listener: Some(listener),
        }
    }
}

impl CoProducerSink for LiveSink {
    /// The socket's folder must be this user's; it becomes 0700, so it
    /// passes the server's own checks (control spec §8).
    fn start(&mut self, path: &Path) -> Option<String> {
        let dir = path.parent().unwrap_or(Path::new("/"));
        if let Some(why) = make_private(dir) {
            return Some(why);
        }
        match &self.listener {
            Some(l) => l.start(path),
            None => Some(NO_SERVER.to_owned()),
        }
    }

    /// Stops the Co-Producer server: its calls are answered
    /// `shutting_down` and its socket goes.
    fn stop(&mut self) {
        if let Some(l) = &self.listener {
            l.stop();
        }
    }

    /// Writes the empty marker only where nothing is: a link there is never
    /// followed or replaced. Off removes whatever is there (a link itself,
    /// never its target).
    fn mark_off(&mut self, off: bool) {
        let marker = self.support_dir.join(OFF_MARKER);
        let there = std::fs::symlink_metadata(&marker);
        if off {
            if there.is_ok() {
                return;
            }
            let _ = std::fs::create_dir_all(&self.support_dir);
            // `create_new` fails on anything that appeared meanwhile, a
            // dangling link included, so nothing is followed.
            let _ = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&marker);
        } else if let Ok(meta) = there {
            let _ = if meta.is_dir() {
                std::fs::remove_dir_all(&marker)
            } else {
                std::fs::remove_file(&marker)
            };
        }
    }
}

/// Where standing approvals are kept: memory until quit with
/// `VIZDAW_TEST_HOOKS=1` (`S/VizDAWApp.swift:108-109`), so the e2e never
/// reaches the platform's store; else the platform's password store
/// (`store_macos`, `store_linux`). Building a store reads nothing.
pub fn approval_store(env: &HashMap<String, String>) -> Box<dyn ApprovalStore> {
    if env.get("VIZDAW_TEST_HOOKS").map(String::as_str) == Some("1") {
        return Box::new(MemoryApprovalStore::new());
    }
    platform_store()
}

#[cfg(target_os = "macos")]
fn platform_store() -> Box<dyn ApprovalStore> {
    Box::new(super::store_macos::KeychainApprovalStore)
}

#[cfg(target_os = "linux")]
fn platform_store() -> Box<dyn ApprovalStore> {
    Box::new(super::store_linux::SecretServiceApprovalStore::new())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn platform_store() -> Box<dyn ApprovalStore> {
    Box::new(MemoryApprovalStore::new())
}

/// What VizDAW reads about the processes that ask: code signatures on
/// macOS; on Linux only the process facts, so every caller is unverified
/// (plan Ruling 8).
pub fn client_facts() -> Box<dyn ClientFacts> {
    #[cfg(target_os = "macos")]
    {
        Box::new(super::facts_macos::DarwinClientFacts)
    }
    #[cfg(target_os = "linux")]
    {
        Box::new(super::facts_linux::LinuxClientFacts)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Box::new(vizdaw_app::co_producer::NoClientFacts)
    }
}

/// `vizdaw-mcp`, next to the app's executable (in the bundle on macOS;
/// `S/CoProducerSettingsView.swift:18-21`).
pub fn server_path() -> PathBuf {
    let exe = std::env::current_exe()
        .ok()
        .or_else(|| std::env::args_os().next().map(PathBuf::from))
        .unwrap_or_default();
    exe.parent()
        .unwrap_or(Path::new(""))
        .join(format!("vizdaw-mcp{}", std::env::consts::EXE_SUFFIX))
}

/// The open songs' sessions, while [`with_stand_ins`] runs: the stand-in
/// folders read their project IDs, so an open song's folder is never
/// listed or deleted. Outside that call there are none, and reading the
/// IDs fails, so nothing is deleted on a guess.
#[derive(Clone, Default)]
struct OpenSessions(Rc<RefCell<Option<Sessions>>>);

type Sessions = Vec<Arc<dyn DocSession>>;

impl OpenSessions {
    fn project_ids(&self) -> Result<Vec<String>, VizError> {
        let held = self.0.borrow();
        let Some(sessions) = held.as_ref() else {
            return Err(VizError::Io {
                message: "the open songs could not be read".to_owned(),
            });
        };
        let mut ids = Vec::new();
        for s in sessions {
            if let Some(id) = s.project_id()? {
                ids.push(id);
            }
        }
        Ok(ids)
    }
}

struct OpenSessionsGlobal(OpenSessions);

impl Global for OpenSessionsGlobal {}

/// Gives the app the open songs' IDs the stand-in folders read, and
/// returns the reader to build a [`StandInFolders`] with (tests, which do
/// not [`install`]).
#[doc(hidden)]
pub fn open_ids_for_tests(cx: &mut App) -> Box<dyn Fn() -> Result<Vec<String>, VizError>> {
    let sessions = OpenSessions::default();
    cx.set_global(OpenSessionsGlobal(sessions.clone()));
    Box::new(move || sessions.project_ids())
}

/// Runs `f` on the stand-in folders with the open songs' sessions in
/// hand (Settings › Co-Producer's refresh and Delete); None before
/// [`install`].
pub fn with_stand_ins<R>(cx: &mut App, f: impl FnOnce(&mut StandInFolders) -> R) -> Option<R> {
    let sessions = cx.try_global::<OpenSessionsGlobal>()?.0.clone();
    let state = AppState::global(cx);
    state.update(cx, |s, _| {
        let co = s.co_producer.as_mut()?;
        *sessions.0.borrow_mut() = Some(s.store.sessions());
        let r = f(&mut co.stand_ins);
        *sessions.0.borrow_mut() = None;
        Some(r)
    })
}
