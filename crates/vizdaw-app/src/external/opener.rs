//! Opens an edit copy in the chosen application (Swift
//! `M/ExternalEditModel.swift:27-75`; plan 5f-3 Ruling 5). The live opener
//! is the app's (slice 10g Task 4); tests use [`FakeOpener`], and the e2e
//! [`StubOpener`].

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use vizdaw_ffi::VizError;

/// Opens an edit copy with an application.
pub trait ExternalOpener {
    /// Opens `file` with `app` (`None`: the stub, which needs none). A
    /// refusal found at once is the error; one the system reports later
    /// comes from [`ExternalOpener::late_failures`] (pre-flight M9).
    fn open(&self, file: &Path, app: Option<&Path>) -> Result<(), VizError>;

    /// The failures reported since the last call, oldest first (each
    /// once): the document's tick shows them.
    fn late_failures(&self) -> Vec<String>;
}

/// Records what it would open and launches nothing (tests;
/// `M/ExternalEditModel.swift:36-62`).
#[derive(Debug, Default)]
pub struct FakeOpener {
    opened: RefCell<Vec<(PathBuf, Option<PathBuf>)>>,
    /// Returned by each open (an application refused at once).
    error: RefCell<Option<VizError>>,
    /// Reported after each open (the system's open failing later).
    late_failure: RefCell<Option<String>>,
    pending: RefCell<Vec<String>>,
}

impl FakeOpener {
    /// Every copy opened, with its application, in order.
    pub fn opened(&self) -> Vec<(PathBuf, Option<PathBuf>)> {
        self.opened.borrow().clone()
    }

    /// Each open refuses with `e` (`None`: it opens).
    pub fn set_error(&self, e: Option<VizError>) {
        *self.error.borrow_mut() = e;
    }

    /// Each open fails later with `message` (`None`: it does not).
    pub fn set_late_failure(&self, message: Option<&str>) {
        *self.late_failure.borrow_mut() = message.map(String::from);
    }
}

impl ExternalOpener for FakeOpener {
    fn open(&self, file: &Path, app: Option<&Path>) -> Result<(), VizError> {
        if let Some(e) = self.error.borrow().clone() {
            return Err(e);
        }
        self.opened
            .borrow_mut()
            .push((file.to_path_buf(), app.map(Path::to_path_buf)));
        if let Some(m) = self.late_failure.borrow().clone() {
            self.pending.borrow_mut().push(m);
        }
        Ok(())
    }

    fn late_failures(&self) -> Vec<String> {
        std::mem::take(&mut *self.pending.borrow_mut())
    }
}

/// `VIZDAW_EXTERNAL_EDITOR=stub` (`M/ExternalEditModel.swift:64-75`):
/// records the copy and launches nothing; the e2e edits the file itself.
#[derive(Debug, Default)]
pub struct StubOpener {
    last: RefCell<Option<PathBuf>>,
}

impl StubOpener {
    /// The copy last opened.
    pub fn last(&self) -> Option<PathBuf> {
        self.last.borrow().clone()
    }
}

impl ExternalOpener for StubOpener {
    fn open(&self, file: &Path, _app: Option<&Path>) -> Result<(), VizError> {
        *self.last.borrow_mut() = Some(file.to_path_buf());
        Ok(())
    }

    fn late_failures(&self) -> Vec<String> {
        vec![]
    }
}
