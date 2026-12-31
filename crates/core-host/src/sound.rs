//! Sounds: everything a plug-in's settings hold, read from a running
//! plug-in and loaded into one with a way back (own presets design, "When
//! something is wrong"). A load the plug-in or the song refuses leaves both,
//! and the Undo history, as they were. Main thread only, as the host.

use crate::error::HostError;
use crate::host::{
    Comeback, GroupBase, Held, Live, OWN_CHANGE_LABEL, PluginHost, Slot, State, Swap, adopt_blob,
    automated_with, current_values, forget_own_change, held_sound, holds, keep_for,
    keep_refused_state, kept_refused, note_own_values, overlay_of, push, push_loaded, queued,
    settings_step, store_capture, swap_state,
};
use core_model::document::Document;
use core_model::history::History;
use core_model::ids::PluginInstanceId;
use core_model::mixer::ParamId;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

/// All of a plug-in's settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    /// Its state, as [`crate::PluginInstance::save_state`] gives it.
    pub state: Arc<[u8]>,
    /// Values over that state: the resting values of automated parameters,
    /// and values the state does not hold yet.
    pub params: BTreeMap<ParamId, f64>,
}

/// Why a sound was not read or not loaded.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SoundError {
    /// The slot is missing, loading or a placeholder.
    #[error("the plug-in is not running")]
    NotRunning,
    /// An edit is open: a drag, or a knob held in the plug-in's window. Or
    /// Co-Producer acts while a change of the plug-in's own waits for its
    /// step.
    #[error("an edit is still open")]
    Busy,
    /// The plug-in cannot give its settings: nothing was loaded.
    #[error("the plug-in cannot give its settings: {0}")]
    NoSettings(String),
    /// The plug-in refused the sound; the old sound is back.
    #[error("the plug-in refused the settings: {0}")]
    Refused(String),
    /// Refused, and the old sound came back in a fresh instance: the slot
    /// loads at the next [`PluginHost::sync`].
    #[error("the plug-in refused the settings and was restarted: {0}")]
    Restarted(String),
    /// The song refused the step; the old sound is back.
    #[error("the song refused the settings: {0}")]
    Document(String),
}

impl PluginHost {
    /// Reads slot `id`'s sound; the song is unchanged. A parameter that is
    /// automated in `doc`, or in `riding`, is in it at its resting value,
    /// not where its lane has it now (as [`PluginHost::capture_with`]
    /// keeps it).
    pub fn read_sound(
        &mut self,
        doc: &Document,
        id: PluginInstanceId,
        riding: &BTreeSet<ParamId>,
    ) -> Result<Sound, SoundError> {
        let automated = automated_with(doc, id, riding);
        let live = self.live_mut(id).ok_or(SoundError::NotRunning)?;
        let params = keep_for(live, overlay_of(doc, id).as_ref(), &automated);
        let held = held_sound(live).map_err(SoundError::NoSettings)?;
        Ok(Sound {
            state: held.bytes,
            params,
        })
    }

    /// Reads slot `id`'s sound and stores it in the song without a step, as
    /// a save of the song does (the overlay is [`Sound::params`]). `Busy`
    /// in an open edit, and while a control of the plug-in is held or set
    /// to a value that is no step yet: Undo of that step has to lead away
    /// from this sound.
    pub fn store_sound(
        &mut self,
        history: &mut History,
        id: PluginInstanceId,
        riding: &BTreeSet<ParamId>,
    ) -> Result<Sound, SoundError> {
        let automated = automated_with(history.doc(), id, riding);
        let live = self.live_mut(id).ok_or(SoundError::NotRunning)?;
        let unsettled = live.pending.keys().any(|p| !automated.contains(p));
        if history.in_transaction() || !live.open.is_empty() || unsettled {
            return Err(SoundError::Busy);
        }
        let sound = self.read_sound(history.doc(), id, riding)?;
        if let Some(Slot {
            want,
            state: State::Live(live),
        }) = self.slots.get_mut(&id)
        {
            store_capture(live, want, history, id, &sound.state, sound.params.clone())
                .map_err(|e| SoundError::Document(e.to_string()))?;
        }
        Ok(sound)
    }

    /// Whether slot `id` plays something else than the song's settings for
    /// it, which it refused: its defaults, or what it had before an undo.
    pub fn refuses_the_song(&mut self, history: &History, id: PluginInstanceId) -> bool {
        self.live_mut(id)
            .is_some_and(|l| kept_refused(l, history, id).is_some())
    }

    /// Loads `sound` as one undo step `label`. False: it changed nothing,
    /// and there is no step.
    ///
    /// The old sound is read first; without it nothing is loaded. After the
    /// plug-in took the new one, the old one goes into the song without a
    /// step, so Undo returns to it (settings of the song the plug-in had
    /// refused stay there instead), or as the plug-in's own step when it is
    /// a change of its own still waiting. The next `sync` loads nothing.
    /// On any error the song and the Undo history are as they were, but for
    /// [`SoundError::Restarted`], which stores the old sound in the song
    /// (no step) for the fresh instance.
    ///
    /// The caller first runs the timer step ([`PluginHost::service`]) and
    /// commits the gestures it reports, so a finished knob move is a step
    /// before this one and not after it; and it adopts the own changes
    /// reported and held ([`PluginHost::adopt_own_change`]) while
    /// Co-Producer is not acting, as before an undo. The host no longer
    /// knows of a reported change: it would go into the old sound without a
    /// step. One it knows of is [`SoundError::Busy`] while Co-Producer
    /// acts, as the user's step would become part of Co-Producer's.
    pub fn load_sound(
        &mut self,
        history: &mut History,
        id: PluginInstanceId,
        sound: &Sound,
        riding: &BTreeSet<ParamId>,
        label: &str,
    ) -> Result<bool, SoundError> {
        let automated = automated_with(history.doc(), id, riding);
        let Some(Slot {
            want,
            state: State::Live(live),
        }) = self.slots.get_mut(&id)
        else {
            return Err(SoundError::NotRunning);
        };
        if history.in_transaction() || !live.open.is_empty() {
            return Err(SoundError::Busy);
        }
        // A change of its own still waiting: read as `service` would.
        let noticed = std::mem::take(&mut live.own_pending);
        if (noticed || live.own_at.is_some())
            && note_own_values(id, live, &want.params, &automated)
            && noticed
        {
            live.keep_refused = false;
            live.own_at = Some(Instant::now());
        }
        let own = live.own_at.is_some();
        if own && history.acting() {
            return Err(SoundError::Busy);
        }
        let resting = keep_for(live, overlay_of(history.doc(), id).as_ref(), &automated);
        let held = held_sound(live).map_err(SoundError::NoSettings)?;
        let old = Sound {
            state: held.bytes.clone(),
            params: resting,
        };
        let kept = kept_refused(live, history, id);
        let given = settable(live, &sound.params);
        if kept.is_none() && old.state == sound.state && old.params == given {
            return Ok(false);
        }
        crate::plugin_trace!(
            "host",
            "slot={} write cause=sound bytes={} params={}",
            id.0,
            sound.state.len(),
            given.len()
        );
        let group = GroupBase::of(live, history, id, &old.params);
        match swap_state(live, &sound.state, &held) {
            Swap::Loaded => {}
            Swap::Kept(why) => return Err(SoundError::Refused(why)),
            Swap::Lost(why) => {
                self.restart_with_old(history, id, &old, held, group);
                return Err(SoundError::Restarted(why));
            }
        }
        // It plays the new sound: the song next, and only then what the
        // host believes and sends.
        let loaded = current_values(live.inst.as_mut());
        let mut params = given.clone();
        for (p, v) in settable(live, &loaded) {
            if automated.contains(&p) {
                params.entry(p).or_insert(v);
            }
        }
        let before = history.clone();
        let pending = live.pending.clone();
        // Its own change is the user's: refused settings of the song give
        // way to it, as in `adopt_own_change`.
        let recorded = match kept {
            _ if own => settings_step(history, id, &old.state, &old.params, OWN_CHANGE_LABEL)
                .map(drop)
                .map_err(|e| HostError::StateRejected(e.to_string())),
            Some(blob) => keep_refused_state(live, want, history, id, blob, &automated).map(drop),
            None => history
                .capture_state_keeping(id, &old.state, &old.params)
                .map(|_| {
                    // Undo of an open recording leads past this step too.
                    if let Some(g) = &group {
                        g.store(history, id);
                    }
                })
                .map_err(|e| HostError::StateRejected(e.to_string())),
        }
        .and_then(|()| {
            settings_step(history, id, &sound.state, &params, label)
                .map_err(|e| HostError::StateRejected(e.to_string()))
        });
        let stored = history.doc().plugin_slot(id).and_then(|s| s.state);
        let (changed, blob) = match (recorded, stored) {
            (Ok(changed), Some(blob)) => (changed, blob),
            (r, _) => {
                let why = r.err().map_or_else(|| "nothing stored".into(), reason);
                *history = before;
                live.pending = pending;
                if held.put_back(live) {
                    return Err(SoundError::Document(why));
                }
                self.restart_with_old(history, id, &old, held, group);
                return Err(SoundError::Restarted(why));
            }
        };
        let coming = queued(live);
        live.sent.clear();
        live.base = loaded;
        adopt_blob(live, want, history, blob, params.clone());
        forget_own_change(id, live);
        for (p, v) in &params {
            // Not one it holds already (an unchanged value turns the
            // bundled Multi-Q's pass filters flat).
            let has = live.base.get(p).is_some_and(|h| holds(*h, *v));
            if (!has || coming.contains(p)) && !push(live, *p, *v) {
                // The next `sync` sends it.
                live.sent.remove(p);
            }
        }
        push_loaded(live, &coming, &params);
        Ok(changed)
    }

    /// The plug-in took neither the new sound nor its old one, `old`: a
    /// fresh instance gets the old one, from the song, or from the host
    /// when the song holds settings the plug-in refused (they stay) or
    /// will not store it.
    fn restart_with_old(
        &mut self,
        history: &mut History,
        id: PluginInstanceId,
        old: &Sound,
        held: Held,
        group: Option<GroupBase>,
    ) {
        let kept = self
            .live_mut(id)
            .is_some_and(|l| kept_refused(l, history, id).is_some());
        if !kept {
            let stored = history.capture_state_keeping(id, &old.state, &old.params);
            if let (Ok(_), Some(g)) = (stored, group) {
                g.store(history, id);
            }
        }
        let song = history.doc().plugin_slot(id).and_then(|s| s.state);
        self.take_down(id, Comeback { song, held });
    }
}

/// The values of `params` the plug-in lists and takes.
fn settable(live: &Live, params: &BTreeMap<ParamId, f64>) -> BTreeMap<ParamId, f64> {
    let info = live.inst.info();
    params
        .iter()
        .filter(|(p, v)| v.is_finite() && info.param(**p).is_some_and(|i| !i.read_only))
        .map(|(p, v)| (*p, *v))
        .collect()
}

/// `e` in the plug-in's (or the song's) own words.
pub(crate) fn reason(e: HostError) -> String {
    match e {
        HostError::StateRejected(why) => why,
        e => e.to_string(),
    }
}
