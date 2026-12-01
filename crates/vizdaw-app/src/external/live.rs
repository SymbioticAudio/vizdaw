//! The live opener (slice 10g Task 4, Ruling 6; Swift
//! `S/ExternalEditing.swift` `WorkspaceOpener`): opens an edit copy in the
//! chosen editor without a shell. On macOS `open -a <app> <copy>`; on
//! Linux the chosen executable runs with the copy as its only argument.
//! A launch that exits non-zero is reported later, through
//! [`ExternalOpener::late_failures`], on the document that launched it
//! only: each document has its own opener.

use std::cell::RefCell;
use std::path::Path;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use vizdaw_ffi::VizError;

use super::ExternalTools;
use super::opener::{ExternalOpener, StubOpener};
use super::watcher::{DiskProbe, SystemClock};
use crate::editing_prefs::editor_display_name;
use crate::region_commands::NO_EDITOR;

/// The macOS form: `/usr/bin/open -a <app> <file>`, each one argument.
pub fn open_command(app: &Path, file: &Path) -> Command {
    let mut c = Command::new("/usr/bin/open");
    c.arg("-a").arg(app).arg(file);
    c
}

/// The Linux form: `app` runs with `file` as its only argument.
pub fn direct_command(app: &Path, file: &Path) -> Command {
    let mut c = Command::new(app);
    c.arg(file);
    c
}

/// The platform's command for opening `file` with `app` (Ruling 6).
pub fn command(app: &Path, file: &Path) -> Command {
    if cfg!(target_os = "macos") {
        open_command(app, file)
    } else {
        direct_command(app, file)
    }
}

/// One document's opener: launches with no shell, stdin, stdout and
/// stderr null; a thread waits for each launch and sends a non-zero exit
/// as "<app> could not open <file>.".
pub struct LiveOpener {
    tx: Sender<String>,
    rx: Receiver<String>,
    waiters: RefCell<Vec<JoinHandle<()>>>,
}

impl Default for LiveOpener {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveOpener {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        LiveOpener {
            tx,
            rx,
            waiters: RefCell::new(vec![]),
        }
    }

    /// Spawns `cmd` (the command for opening `file` with `app`) and waits
    /// for it on a thread. A launch the system refuses at once is the
    /// error.
    pub fn launch(&self, mut cmd: Command, app: &Path, file: &Path) -> Result<(), VizError> {
        let failed = format!(
            "{} could not open {}.",
            editor_display_name(app),
            file.file_name().map_or_else(
                || file.display().to_string(),
                |n| n.to_string_lossy().into()
            )
        );
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| VizError::Io {
                message: format!("{} ({e})", failed.trim_end_matches('.')),
            })?;
        let tx = self.tx.clone();
        let waiter = std::thread::spawn(move || {
            let ok = child.wait().is_ok_and(|s| s.success());
            if !ok {
                // The document may be gone: nobody listens any more.
                let _ = tx.send(failed);
            }
        });
        let mut waiters = self.waiters.borrow_mut();
        waiters.retain(|w| !w.is_finished());
        waiters.push(waiter);
        Ok(())
    }

    /// Waits until every launch so far has exited (tests).
    pub fn wait(&self) {
        let waiters = std::mem::take(&mut *self.waiters.borrow_mut());
        for w in waiters {
            let _ = w.join();
        }
    }
}

impl ExternalOpener for LiveOpener {
    fn open(&self, file: &Path, app: Option<&Path>) -> Result<(), VizError> {
        let Some(app) = app else {
            return Err(VizError::Model {
                message: NO_EDITOR.into(),
            });
        };
        self.launch(command(app, file), app, file)
    }

    fn late_failures(&self) -> Vec<String> {
        self.rx.try_iter().collect()
    }
}

/// The tools a document of the running app gets: its own opener (the
/// stub with `VIZDAW_EXTERNAL_EDITOR=stub`), the disk's stamps and the
/// system's clock.
pub fn live_tools(stub: bool) -> ExternalTools {
    let opener: Rc<dyn ExternalOpener> = if stub {
        Rc::new(StubOpener::default())
    } else {
        Rc::new(LiveOpener::new())
    };
    ExternalTools {
        opener,
        probe: Rc::new(DiskProbe),
        clock: Rc::new(SystemClock),
    }
}
