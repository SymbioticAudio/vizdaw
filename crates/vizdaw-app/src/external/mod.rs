//! The external sample editor (Swift `M/ExternalEditWatcher.swift`,
//! `M/ExternalEditModel.swift`; slice 10g Task 3): each document opens
//! edit copies, watches them by polling their stamps on its tick
//! (Ruling 5), and imports a copy once it is stable.

pub mod live;
pub mod model;
pub mod opener;
pub mod watcher;

use std::rc::Rc;

use opener::{ExternalOpener, FakeOpener};
use watcher::{Clock, FakeClock, FakeProbe, FileProbe};

/// How documents open and watch edit copies (Swift `ExternalTools`,
/// `M/ExternalEditModel.swift:77-96`): the app hands each document the
/// live ones ([`live::live_tools`]); fakes otherwise, so no test launches an
/// application or reads the disk.
#[derive(Clone)]
pub struct ExternalTools {
    pub opener: Rc<dyn ExternalOpener>,
    pub probe: Rc<dyn FileProbe>,
    pub clock: Rc<dyn Clock>,
}

impl Default for ExternalTools {
    fn default() -> Self {
        ExternalTools {
            opener: Rc::new(FakeOpener::default()),
            probe: Rc::new(FakeProbe::default()),
            clock: Rc::new(FakeClock::new()),
        }
    }
}
