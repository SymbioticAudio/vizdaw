//! The mixer (Swift `MixerModel`, `MixerMath`, `StripEntry`,
//! `ControlGestureModel`): one model per document, shared by every
//! placement that shows it (the Mix view, the bottom pane, the Mixer
//! window).

mod browser;
pub mod commands;
pub mod gesture;
mod groups;
mod hidden;
pub mod layout;
mod loudness;
pub mod math;
pub mod meters;
mod midi;
mod midi_fx;
mod model;
mod palette;
pub mod selection;
mod sends;
mod slots;
mod vca;

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use vizdaw_ffi::VizError;

pub use browser::{
    ADD_PLUGIN_FAILED, BrowserTarget, INSTRUMENT_FAILED, InstrumentChoice, InstrumentFolder,
    InstrumentMaker, InstrumentMenu, InstrumentMenuItem, LOAD_EQ_FAILED, NEW_INSTRUMENT_FAILED,
};
pub use groups::{GROUP_FAILED, GroupLabels, UNGROUP_FAILED, strips_text};
pub use hidden::channels_left_out_text;
pub use loudness::{LOUDNESS_HELP, Loudness};
pub use math::{AutomationModes, MixerMath, StripEntry};
pub use meters::{MeterLevel, Meters};
pub use midi::{
    MIDI_PREVIEW_INTERVAL, MidiControl, MidiStripLabels, MidiStripMath, SET_MIDI_MIX_FAILED,
};
pub use midi_fx::{ITS_TRACK_IS_HIDDEN, NO_TRACK_THROUGH_STRIP, midi_fx_key};
pub use model::{
    MAX_HEARD_TARGETS, MIXER_UNAVAILABLE, MixerColumn, MixerModel, MixerPlacement, RELEASE_WINDOW,
    failure_title, monitor_help, next_monitor, norm_of, reset_value, send_index,
};
pub use palette::StripPalette;
pub use sends::{OutputChoice, SEND_FAILED, SendLabels};
pub use slots::{
    BYPASS_FAILED, CLEAR_EQ_FAILED, InstrumentRow, LOAD_FAILED, MOVE_PLUGIN_FAILED,
    REMOVE_PLUGIN_FAILED, SIDECHAIN_FAILED, SidechainChoice, SlotLabels, SlotMenuItem, SlotPlace,
    SlotState,
};
pub use vca::{DELETE_VCA_FAILED, NEW_VCA_FAILED, VCA_FAILED, VcaStripLabels};

use crate::alerts::AlertItem;
use crate::document::DocumentModel;
use hidden::HiddenChannels;

/// The document's mixer state (held by [`DocumentModel`]).
#[derive(Default)]
pub(crate) struct DocMixer {
    model: Option<Box<MixerModel>>,
    /// The model is lent out (`with_mixer`): none is made meanwhile.
    lent: bool,
    /// The document version a refused first read was at: not asked again
    /// until the document moves.
    failed_at: Option<u64>,
    /// The document and slots versions the hidden tracks' own read was
    /// refused at: that read is not tried again there, a mixer's is.
    quiet_failed_at: Option<(u64, u64)>,
    /// "Mixer Unavailable" was shown for a first read.
    alerted: bool,
    /// The mixer's selected strips; the core hears every change.
    pub(crate) selected: BTreeSet<u64>,
    /// Those of them that were hidden when they were selected (from a
    /// controller, or in a hidden track's editor).
    picked_hidden: BTreeSet<u64>,
    /// What each track plays, as last read.
    plays: hidden::Plays,
    /// What each placement shows first: its first audio strip and that
    /// strip's place among the audio strips.
    shown: BTreeMap<MixerPlacement, (Option<u64>, usize)>,
    /// What the core was last told (`None, 0`: no mixer).
    told: (Option<u64>, usize),
    /// A surface asked the placement that counts to scroll so this strip
    /// is first (slice s88 Task 6b); that placement takes it once.
    scroll: Option<(MixerPlacement, u64)>,
    /// Moves each time a plugin tick says the slots changed (Swift
    /// `slotsVersion`): the mixer is read again.
    pub(crate) slots_version: u64,
}

impl DocumentModel {
    /// The mixer, if it was made (see [`DocumentModel::ensure_mixer`]).
    pub fn mixer(&self) -> Option<&MixerModel> {
        self.mixer.model.as_deref()
    }

    /// Makes the mixer when first asked. A busy core is asked again next
    /// time, quietly; another refusal is the alert "Mixer Unavailable"
    /// once, and is asked again once the document moves. True when the
    /// mixer exists.
    pub fn ensure_mixer(&mut self) -> bool {
        if self.mixer.model.is_some() {
            return true;
        }
        if self.mixer.lent {
            return false;
        }
        let version = self.snapshot().version;
        if self.mixer.failed_at == Some(version) {
            return false;
        }
        match MixerModel::new(self) {
            Ok(m) => {
                self.mixer.model = Some(Box::new(m));
                self.mixer.failed_at = None;
                true
            }
            Err(VizError::Busy { .. }) => false,
            Err(e) => {
                self.mixer.failed_at = Some(version);
                if !self.mixer.alerted {
                    self.mixer.alerted = true;
                    self.alert = Some(AlertItem::from_error(&e, MIXER_UNAVAILABLE));
                }
                false
            }
        }
    }

    /// Runs `f` with the mixer (made first if need be) and this document.
    /// `None` when there is no mixer.
    pub fn with_mixer<R>(
        &mut self,
        f: impl FnOnce(&mut MixerModel, &mut DocumentModel) -> R,
    ) -> Option<R> {
        if !self.ensure_mixer() {
            return None;
        }
        let mut m = self.mixer.model.take()?;
        self.mixer.lent = true;
        let r = f(&mut m, self);
        self.mixer.lent = false;
        self.mixer.model = Some(m);
        Some(r)
    }

    /// Undo and Redo wait: a drag holds an open edit, or an external
    /// strip is being dragged. That one is not in the song yet, and an
    /// Undo would leave its synth on a value the song never had.
    pub fn steps_wait(&self) -> bool {
        self.gesture_open() || self.mixer().is_some_and(MixerModel::any_midi_dragging)
    }

    /// The mixer could not be read at this document version (a refusal
    /// other than Busy): it is not asked again until the document moves.
    pub fn mixer_refused(&self) -> bool {
        self.mixer.model.is_none() && self.mixer.failed_at == Some(self.snapshot().version)
    }

    /// Reads the mixer (made if need be) for something that is not a mixer
    /// in view. A refusal says nothing and is no try of the mixer's own;
    /// [`Self::quiet_read_refused`] tells of it.
    pub(crate) fn read_mixer_quietly(&mut self) {
        if self.mixer.lent {
            return;
        }
        let read = match self.mixer.model.take() {
            Some(mut m) => {
                self.mixer.lent = true;
                let read = m.read_again(self);
                self.mixer.lent = false;
                self.mixer.model = Some(m);
                read
            }
            None => MixerModel::new(self).map(|m| {
                self.mixer.model = Some(Box::new(m));
                self.mixer.failed_at = None;
            }),
        };
        if let Err(e) = read
            && !matches!(e, VizError::Busy { .. })
        {
            self.mixer.quiet_failed_at = Some(self.mixer_versions());
        }
    }

    /// [`Self::read_mixer_quietly`] was refused at these versions (not
    /// Busy).
    pub(crate) fn quiet_read_refused(&self) -> bool {
        self.mixer.quiet_failed_at == Some(self.mixer_versions())
    }

    fn mixer_versions(&self) -> (u64, u64) {
        (self.snapshot().version, self.slots_version())
    }

    /// Moves each time a plugin tick says the slots changed (loaded,
    /// failed, restarted).
    pub fn slots_version(&self) -> u64 {
        self.mixer.slots_version
    }

    /// The mixer's selected strips.
    pub fn selected_strips(&self) -> &BTreeSet<u64> {
        &self.mixer.selected
    }

    /// Sets the mixer's selected strips; a change reaches the core (the
    /// surfaces show it).
    pub fn set_selected_strips(&mut self, strips: BTreeSet<u64>) {
        self.mixer.picked_hidden = match self.hidden_channels() {
            Some(h) => strips.intersection(&h.strips).copied().collect(),
            None => BTreeSet::new(),
        };
        self.hold_strips(strips);
    }

    /// The selection loses the strips the mixer no longer has (`exists`)
    /// and those that hid since they were selected.
    fn prune_strips(&mut self, exists: impl Fn(u64) -> bool, hidden: Option<&HiddenChannels>) {
        let mut kept = self.mixer.selected.clone();
        kept.retain(|s| exists(*s));
        if let Some(hidden) = hidden {
            let picked = &mut self.mixer.picked_hidden;
            picked.retain(|s| hidden.strips.contains(s));
            kept.retain(|s| !hidden.strips.contains(s) || picked.contains(s));
        }
        self.hold_strips(kept);
    }

    fn hold_strips(&mut self, strips: BTreeSet<u64>) {
        if strips == self.mixer.selected {
            return;
        }
        let _ = self
            .session()
            .set_surface_selection(strips.iter().copied().collect());
        self.mixer.selected = strips;
    }

    /// A placement shows `first` as its first audio strip (`None`: it shows
    /// none, or went). The core hears the value that counts (the Window's,
    /// else the View's, else the Pane's) when it changes; the Strip is
    /// ignored.
    pub fn set_mixer_shown(&mut self, placement: MixerPlacement, first: Option<u64>) {
        self.set_mixer_shown_at(placement, first, 0);
    }

    /// As [`set_mixer_shown`](Self::set_mixer_shown), with `at`, the first
    /// strip's place among the audio strips: strips inserted before it
    /// move it without changing its ID, and the core hears that too.
    pub fn set_mixer_shown_at(&mut self, placement: MixerPlacement, first: Option<u64>, at: usize) {
        if placement == MixerPlacement::Strip {
            return;
        }
        self.mixer.shown.insert(placement, (first, at));
        let counts = [
            MixerPlacement::Window,
            MixerPlacement::View,
            MixerPlacement::Pane,
        ]
        .iter()
        .filter_map(|p| self.mixer.shown.get(p).copied())
        .find(|(f, _)| f.is_some())
        .unwrap_or((None, 0));
        if counts == self.mixer.told {
            return;
        }
        self.mixer.told = counts;
        let _ = self.session().set_surface_mixer(counts.0);
    }

    /// A keyboard's Bank or Track button asks the mixer that shows (the
    /// Window's, else the View's, else the Pane's) to scroll so `strip` is
    /// its first. With no mixer shown it does nothing.
    pub fn scroll_mixer_to(&mut self, strip: u64) {
        let counts = [
            MixerPlacement::Window,
            MixerPlacement::View,
            MixerPlacement::Pane,
        ]
        .into_iter()
        .find(|p| self.mixer.shown.get(p).is_some_and(|(f, _)| f.is_some()));
        if let Some(p) = counts {
            self.mixer.scroll = Some((p, strip));
        }
    }

    /// The scroll request for `placement`, once (it is the placement the
    /// request was made for).
    pub fn take_mixer_scroll(&mut self, placement: MixerPlacement) -> Option<u64> {
        match self.mixer.scroll {
            Some((p, strip)) if p == placement => {
                self.mixer.scroll = None;
                Some(strip)
            }
            _ => None,
        }
    }

    /// The selected strips the mixer still has, in ID order; the others
    /// leave the selection, as do those that hid (a strip can go while no
    /// mixer shows, an Undo of Add Bus, and no refetch prunes it then).
    pub fn selected_strips_that_exist(&mut self) -> Result<Vec<u64>, VizError> {
        let strips = self.session().mixer()?.strips;
        let ids: BTreeSet<u64> = strips.iter().map(|s| s.id).collect();
        let hidden = self.hidden_among(&strips);
        self.prune_strips(|s| ids.contains(&s), hidden.as_ref());
        Ok(self.mixer.selected.iter().copied().collect())
    }

    /// A mixer release waits on Busy.
    pub fn mixer_release_pending(&self) -> bool {
        self.mixer().is_some_and(MixerModel::release_pending)
    }

    /// One retry of the mixer's releases that met Busy (part of the
    /// document's tick).
    pub(crate) fn retry_mixer_releases(&mut self, now: Instant) {
        if self.mixer_release_pending() {
            self.with_mixer(|m, d| m.retry_releases(d, now));
        }
    }

    /// Ends every open mixer drag (the document closes).
    pub fn end_mixer_drags(&mut self, now: Instant) {
        if self.mixer().is_some() {
            self.with_mixer(|m, d| {
                m.end_open_drag(d, now);
                m.retry_releases(d, now);
            });
        }
    }
}
