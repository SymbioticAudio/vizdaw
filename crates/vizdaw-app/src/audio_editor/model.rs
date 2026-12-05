//! The Audio Editor's per-document state and the `DocumentModel` methods
//! that read and change it (plan 7c Rulings 1–3, 5, 7, 9 and 10). Ports
//! `M/AudioEditorModel.swift`, `M/PaneContent.swift:58-75,110-121`
//! (`editedRegion`), `M/ZeroCrossing.swift` and
//! `M/RegionCommands.swift:94-114` (Normalize).
//!
//! Every method reads this document's own `audio` state and
//! [`DocumentModel::edited_region`]; none takes a document ID. Reads
//! write nothing, and every write compares first: `writes` counts the
//! calls that really changed something (10e Outcome 6).

use core_control::{ControlError, ErrorCode};
use vizdaw_ffi::MediaRow;
use vizdaw_ffi::control::{AudioEditorBoxRow, AudioEditorRegionRow, AudioEditorStateRow};
use vizdaw_ffi::edit::{AudioEdit, CrossfadeLengthRow, EditCommand, LaneRef};
use vizdaw_ffi::events::{EventKindRow, EventRow, FadeShapeRow};
use vizdaw_ffi::selection::SelectionRow;

use super::handles::{self, RegionHandle};
use super::{AudioBox, AudioEditorEntry, FrameAxis, Unit};
use crate::document::DocumentModel;
use crate::editor::{GESTURE_OPEN, PaneView};
use crate::mixer::StripEntry;
use crate::normalize::NORMALIZE_RUNNING;

/// What the pane says without one audio region
/// (`M/AudioEditorModel.swift:50`).
pub const EMPTY_MESSAGE: &str = "Select one audio region to edit it.";
/// The Peak box's starting level (`M/RegionCommands.swift:58`).
pub const DEFAULT_PEAK_DB: f64 = -0.3;
/// How far each side of a trim the zero-crossing snap looks
/// (`M/ZeroCrossing.swift:9`).
pub const RADIUS_SECONDS: f64 = 0.003;
/// Normalize with nothing selected (`M/RegionCommands.swift:60`).
pub const NO_SELECTION: &str = "Select audio regions first.";
/// Normalize to a level outside −96…0 (`M/RegionCommands.swift:101`).
pub const PEAK_RANGE: &str = "The peak must be a level from \u{2212}96 to 0 dB.";
/// A commit while the core answers the region's track with older rows
/// (busy): a value computed from them could land on a region that
/// changed. Swift read synchronously and had no such case (new in 10f).
pub const REGION_BUSY: &str = "The region is still being read; try again in a moment.";

/// The waveform heights Taller and Shorter step through
/// (`M/AudioEditorModel.swift:53`).
const AMPLITUDE_MIN: u32 = 1;
const AMPLITUDE_MAX: u32 = 16;

/// An empty box (U+2013).
const NONE: &str = "\u{2013}";

/// The one audio region the Audio Editor (and later the Inspector) shows
/// (`M/PaneContent.swift:110-121`): its row, its `(seq, lane)` and its
/// media row, if the pool lists one.
#[derive(Debug, Clone, PartialEq)]
pub struct EditedRegion {
    pub row: EventRow,
    pub lane: (u64, u64),
    pub media: Option<MediaRow>,
}

impl EditedRegion {
    /// The media's rate; 0 without a media row.
    pub(crate) fn rate(&self) -> u32 {
        self.media.as_ref().map_or(0, |m| m.sample_rate)
    }

    /// The media's frames; without a media row, the region's end.
    pub(crate) fn media_frames(&self) -> u64 {
        self.media.as_ref().map_or_else(
            || self.row.source_offset.wrapping_add(self.row.frames),
            |m| m.frames,
        )
    }

    /// The region plus its margins at `width`.
    fn fit(&self, width: f32) -> FrameAxis {
        FrameAxis::fit(
            self.row.source_offset,
            self.row.frames,
            width,
            self.media_frames(),
        )
    }
}

/// One document's Audio Editor (`M/AudioEditorModel.swift:47-66`): the
/// zoom (in memory only), the waveform height, the region last fitted,
/// the wave rect's last width and the Normalize target.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AudioEditorModel {
    axis: FrameAxis,
    amplitude: u32,
    shown_region: Option<u64>,
    width: f32,
    peak_db: f64,
    /// The gesture the editor's drag opened, by serial, and the region it
    /// edits: [`DocumentModel::audio_editor_pruned`] ends it when the
    /// region or the pane goes. Not counted in `writes` (user actions
    /// only set it).
    pub(super) drag: Option<super::press::DragRecord>,
    /// How many calls changed something.
    writes: u64,
}

impl Default for AudioEditorModel {
    fn default() -> Self {
        AudioEditorModel {
            axis: FrameAxis::default(),
            amplitude: AMPLITUDE_MIN,
            shown_region: None,
            width: 0.,
            peak_db: DEFAULT_PEAK_DB,
            drag: None,
            writes: 0,
        }
    }
}

impl AudioEditorModel {
    fn set_axis(&mut self, a: FrameAxis) -> bool {
        let changed = a != self.axis;
        if changed {
            self.axis = a;
        }
        changed
    }

    fn set_amplitude(&mut self, a: u32) -> bool {
        let changed = a != self.amplitude;
        if changed {
            self.amplitude = a;
        }
        changed
    }

    fn set_shown(&mut self, s: Option<u64>) -> bool {
        let changed = s != self.shown_region;
        if changed {
            self.shown_region = s;
        }
        changed
    }

    fn set_width(&mut self, w: f32) -> bool {
        let changed = w != self.width;
        if changed {
            self.width = w;
        }
        changed
    }

    fn set_peak(&mut self, p: f64) -> bool {
        let changed = p != self.peak_db;
        if changed {
            self.peak_db = p;
        }
        changed
    }

    fn wrote(&mut self, changed: bool) {
        if changed {
            self.writes += 1;
        }
    }
}

/// A width as stored: a non-finite one is 0 (nothing fitted), so it
/// never compares unequal to itself and writes every frame.
fn stored_width(width: f32) -> f32 {
    if width.is_finite() { width } else { 0. }
}

fn clamped_i64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn audio(edit: AudioEdit) -> EditCommand {
    EditCommand::Audio { edit }
}

impl DocumentModel {
    // The edited region.

    /// The single selected event of the shown sequence when it is an
    /// audio region, the followed track looked in first, then the others
    /// in order; `None` for none, several, a note or a reference
    /// (`M/PaneContent.swift:62-75`).
    pub fn edited_region(&self) -> Option<EditedRegion> {
        self.edited_region_read().0
    }

    /// [`DocumentModel::edited_region`], and whether every track read it
    /// took is this version's (false: a busy core's older rows).
    fn edited_region_read(&self) -> (Option<EditedRegion>, bool) {
        let events = &self.selection().events;
        let (Some(seq), [id]) = (self.selected_seq(), events.as_slice()) else {
            return (None, true);
        };
        let first = self.focus_lanes().first().map(|l| l.id);
        let order: Vec<u64> = first
            .into_iter()
            .chain(
                self.lanes()
                    .iter()
                    .map(|l| l.id)
                    .filter(|l| Some(*l) != first),
            )
            .collect();
        let mut fresh = true;
        for lane in order {
            let read = self.lane_events_read(seq, lane);
            fresh &= read.fresh;
            if let Some(e) = read.rows.iter().find(|e| e.id == *id) {
                if e.kind != EventKindRow::AudioRegion {
                    return (None, fresh);
                }
                let media = e
                    .media
                    .and_then(|m| self.media_rows().into_iter().find(|r| r.id == m));
                return (
                    Some(EditedRegion {
                        row: e.clone(),
                        lane: (seq, lane),
                        media,
                    }),
                    fresh,
                );
            }
        }
        (None, fresh)
    }

    /// Select All in the Audio Editor: its region (the only event it
    /// shows). Whether it has one.
    pub fn audio_select_all(&mut self) -> bool {
        let Some(r) = self.edited_region() else {
            return false;
        };
        let (seq, lane) = r.lane;
        self.set_selection(SelectionRow {
            time_range: None,
            lanes: vec![LaneRef { seq, lane }],
            events: vec![r.row.id],
        });
        true
    }

    // Reads.

    pub fn audio_axis(&self) -> FrameAxis {
        self.audio.axis
    }

    pub fn audio_amplitude(&self) -> u32 {
        self.audio.amplitude
    }

    /// The region last fitted (`None`: none yet, or none to show).
    pub fn audio_shown_region(&self) -> Option<u64> {
        self.audio.shown_region
    }

    /// The wave rect's width as the last sync gave it.
    pub fn audio_width(&self) -> f32 {
        self.audio.width
    }

    /// The Normalize target.
    pub fn audio_peak_db(&self) -> f64 {
        self.audio.peak_db
    }

    /// How many calls changed the editor's state (the no-churn checks).
    pub fn audio_editor_writes(&self) -> u64 {
        self.audio.writes
    }

    /// The shown region's room before tick 0, in media frames: 0 at the
    /// sequence start, when the time cannot be read or without a media
    /// row (`M/AudioEditorModel.swift:74-81`). It asks the session, so it
    /// is for user actions, never for a frame.
    pub fn audio_start_room(&self) -> u64 {
        self.edited_region().map_or(0, |r| self.start_room(&r))
    }

    fn start_room(&self, r: &EditedRegion) -> u64 {
        let rate = r.rate();
        if rate == 0 {
            return 0;
        }
        let Ok(seconds) = self.session.seconds_at(r.lane.0, vec![r.row.tick]) else {
            return 0;
        };
        let Some(&s) = seconds.first() else { return 0 };
        if !(s.is_finite() && s > 0.) {
            return 0;
        }
        let f = (s * f64::from(rate)).floor();
        if f >= u64::MAX as f64 {
            u64::MAX
        } else {
            f as u64
        }
    }

    /// What box `b` shows now (`M/AudioEditorModel.swift:182-197`): "–"
    /// for every box with no region, and for a time box without a rate. A
    /// crossfaded region's fade in shows in the Crossfade box, and its
    /// Fade In box shows "–"; without a crossfade the Crossfade box does.
    pub fn audio_box_text(&self, b: AudioBox) -> String {
        self.box_text(self.edited_region().as_ref(), b)
    }

    fn box_text(&self, r: Option<&EditedRegion>, b: AudioBox) -> String {
        let Some(r) = r else { return NONE.into() };
        let row = &r.row;
        match b {
            AudioBox::Peak => return AudioEditorEntry::peak_text(self.audio.peak_db),
            AudioBox::Gain => return AudioEditorEntry::gain_text(f64::from(row.gain_db)),
            _ => {}
        }
        let rate = r.rate();
        if rate == 0 {
            return NONE.into();
        }
        let seconds = |frames: u64| crate::transport::format_time(frames as f64 / f64::from(rate));
        match b {
            AudioBox::FadeIn | AudioBox::Crossfade => {
                if row.crossfade != (b == AudioBox::Crossfade) {
                    return NONE.into();
                }
                AudioEditorEntry::fade_text(row.fade_in.length, rate)
            }
            AudioBox::FadeOut => AudioEditorEntry::fade_text(row.fade_out.length, rate),
            AudioBox::Start => seconds(row.source_offset),
            AudioBox::Length => seconds(row.frames),
            AudioBox::Gain | AudioBox::Peak => NONE.into(),
        }
    }

    /// `state.get audio_editor` (Ruling 10, `M/AudioEditorModel.swift:153-172`).
    /// Read-only (Ruling 7): a region not yet shown, with a last width
    /// above 0, reports the fit the next sync would give, without writing
    /// it.
    pub fn audio_editor_state(&self) -> AudioEditorStateRow {
        let bottom = &self.layout().views.current().bottom;
        let shown = bottom.shown && bottom.view == PaneView::AudioEditor;
        let r = self.edited_region();
        let a = &self.audio;
        let axis = match &r {
            Some(r) if Some(r.row.id) != a.shown_region && a.width > 0. => r.fit(a.width),
            _ => a.axis,
        };
        let boxes = match &r {
            Some(_) => AudioBox::ALL
                .iter()
                .map(|&b| AudioEditorBoxRow {
                    name: b.name().into(),
                    text: self.box_text(r.as_ref(), b),
                })
                .collect(),
            None => vec![],
        };
        let region = r.as_ref().map(|r| AudioEditorRegionRow {
            event: r.row.id,
            media: r.row.media.unwrap_or(0),
            name: r.media.as_ref().map(|m| m.name.clone()).unwrap_or_default(),
            gain_db: r.row.gain_db,
            fade_in: r.row.fade_in,
            fade_out: r.row.fade_out,
            source_offset: r.row.source_offset,
            length: r.row.frames,
            media_frames: r.media.as_ref().map_or(0, |m| m.frames),
            sample_rate: r.rate(),
            offline: r.media.as_ref().is_none_or(|m| m.offline.is_some()),
            crossfade: r.row.crossfade,
            crossfade_with: if r.row.crossfade {
                r.row.overlap_with
            } else {
                None
            },
        });
        AudioEditorStateRow {
            shown,
            message: region.is_none().then(|| EMPTY_MESSAGE.into()),
            region,
            frames_per_point: axis.frames_per_point,
            origin_frame: axis.origin_frame,
            amplitude: a.amplitude,
            boxes,
        }
    }

    // Writes.

    /// `width` is the wave rect's width (`M/AudioEditorModel.swift:87-100`).
    /// A newly shown region is fitted; the same region keeps its zoom and
    /// scroll. While the width is 0 or less nothing is fitted or recorded
    /// as shown, so the first real width fits.
    pub fn audio_editor_sync(&mut self, width: f32) {
        let width = stored_width(width);
        let mut changed = self.audio.set_width(width);
        let region = self.edited_region();
        let id = region.as_ref().map(|r| r.row.id);
        if id != self.audio.shown_region && width > 0. {
            if let Some(r) = &region {
                changed |= self.audio.set_axis(r.fit(width));
            }
            changed |= self.audio.set_shown(id);
        }
        self.audio.wrote(changed);
    }

    pub fn audio_zoom_in(&mut self) {
        let x = self.audio.width / 2.;
        self.audio_zoom(2., x);
    }

    pub fn audio_zoom_out(&mut self) {
        let x = self.audio.width / 2.;
        self.audio_zoom(0.5, x);
    }

    /// Fit Region; at a width of 0 or less nothing is fitted or recorded
    /// (`M/AudioEditorModel.swift:114-120`).
    pub fn audio_fit(&mut self) {
        let width = self.audio.width;
        if width <= 0. {
            return;
        }
        let Some(r) = self.edited_region() else {
            return;
        };
        let changed = self.audio.set_axis(r.fit(width)) | self.audio.set_shown(Some(r.row.id));
        self.audio.wrote(changed);
    }

    /// `factor` above 1 zooms in, keeping the frame under `around_x`.
    pub fn audio_zoom(&mut self, factor: f64, around_x: f32) {
        let Some(r) = self.edited_region() else {
            return;
        };
        let a = &self.audio;
        let axis = a.axis.zoomed(factor, around_x, a.width, r.media_frames());
        let changed = self.audio.set_axis(axis);
        self.audio.wrote(changed);
    }

    pub fn audio_scroll(&mut self, dx: f32) {
        let Some(r) = self.edited_region() else {
            return;
        };
        let a = &self.audio;
        let axis = a.axis.scrolled(dx, a.width, r.media_frames());
        let changed = self.audio.set_axis(axis);
        self.audio.wrote(changed);
    }

    pub fn audio_taller(&mut self) {
        let a = self.audio.amplitude.saturating_mul(2).min(AMPLITUDE_MAX);
        let changed = self.audio.set_amplitude(a);
        self.audio.wrote(changed);
    }

    pub fn audio_shorter(&mut self) {
        let a = (self.audio.amplitude / 2).max(AMPLITUDE_MIN);
        let changed = self.audio.set_amplitude(a);
        self.audio.wrote(changed);
    }

    /// After the snapshot is taken in (`idle`): a shown region that is no
    /// longer the edited one keeps `shown_region` until the next sync, as
    /// Swift's does. The editor's own drag ends here, with no undo step,
    /// when its region is no longer the edited one or the pane no longer
    /// shows the editor (see [`DocumentModel::audio_prune_drag`]).
    pub(crate) fn audio_editor_pruned(&mut self) {
        self.audio_prune_drag();
    }

    /// Settings › Editing › snap trims to zero crossings, stamped by the
    /// window before each commit and press (Ruling 4).
    pub fn set_zero_crossings(&mut self, on: bool) {
        self.zero_crossings = on;
    }

    /// Media frames of `media`, snapped to a zero crossing
    /// (`M/ZeroCrossing.swift:17-24`): the frame itself when the setting
    /// is off or the media has no rate; else the session's crossing within
    /// 3 ms at the media's rate, keeping the frame on an error.
    pub fn audio_snapper(&self, media: u64) -> impl Fn(u64) -> u64 + use<> {
        let rate = if self.zero_crossings {
            self.media_rows()
                .into_iter()
                .find(|r| r.id == media)
                .map(|r| r.sample_rate)
                .filter(|&r| r > 0)
        } else {
            None
        };
        let session = self.session.clone();
        move |frame| match rate {
            None => frame,
            Some(rate) => {
                let radius = (RADIUS_SECONDS * f64::from(rate)).round() as u64;
                session.zero_crossing(media, frame, radius).unwrap_or(frame)
            }
        }
    }

    // The commits.

    /// Commits `text` to box `b`: parsed, clamped and sent as one edit to
    /// the region the editor shows (`M/AudioEditorModel.swift:206-235`).
    /// Text equal to what the box shows, or a value equal to the current
    /// one, sends nothing and answers true. A refusal sets the box's hint
    /// as the status, sends nothing and answers false.
    pub fn audio_editor_type(&mut self, b: AudioBox, text: &str) -> bool {
        let (r, fresh) = self.edited_region_read();
        let Some(r) = r else {
            self.say(EMPTY_MESSAGE.into());
            return false;
        };
        if b.is_time() && r.rate() == 0 {
            self.say(AudioEditorEntry::NO_MEDIA_HINT.into());
            return false;
        }
        // The box shows a rounded value: its own text back moves nothing.
        // Both sides are compared cleaned, as the box commits its text.
        if let Some(typed) = StripEntry::clean(text)
            && Some(typed) == StripEntry::clean(&self.box_text(Some(&r), b))
        {
            return true;
        }
        if b == AudioBox::Crossfade && !r.row.crossfade {
            self.say(AudioEditorEntry::NO_CROSSFADE_HINT.into());
            return false;
        }
        if b == AudioBox::FadeIn && r.row.crossfade {
            self.say(AudioEditorEntry::CROSSFADE_IN_HINT.into());
            return false;
        }
        match self.audio_command(b, text, &r) {
            None => {
                self.say(b.hint().into());
                false
            }
            Some(None) => true,
            Some(Some(_)) if !fresh => {
                self.say(REGION_BUSY.into());
                false
            }
            Some(Some(cmd)) => self.edit(cmd),
        }
    }

    /// `None` when refused; `Some(None)` when the value is the current one
    /// (`M/AudioEditorModel.swift:238-293`).
    fn audio_command(
        &mut self,
        b: AudioBox,
        text: &str,
        r: &EditedRegion,
    ) -> Option<Option<EditCommand>> {
        let row = &r.row;
        let rate = r.rate();
        let frames = clamped_i64(row.frames);
        let offset = clamped_i64(row.source_offset);
        match b {
            AudioBox::Gain => {
                let g = AudioEditorEntry::gain(text)? as f32;
                Some((g != row.gain_db).then(|| {
                    audio(AudioEdit::SetGain {
                        event: row.id,
                        gain_db: g,
                    })
                }))
            }
            AudioBox::Peak => {
                let db = AudioEditorEntry::peak(text)?;
                let changed = self.audio.set_peak(db);
                self.audio.wrote(changed);
                Some(None)
            }
            AudioBox::FadeIn | AudioBox::FadeOut => {
                let typed = AudioEditorEntry::fade_frames(text, rate)?;
                let other = if b == AudioBox::FadeIn {
                    row.fade_out.length
                } else {
                    row.fade_in.length
                };
                let room = (frames - other.max(0)).max(0);
                let length = typed.min(room);
                let (mut fade_in, mut fade_out) = (row.fade_in, row.fade_out);
                if b == AudioBox::FadeIn {
                    fade_in.length = length;
                } else {
                    fade_out.length = length;
                }
                Some(
                    (fade_in != row.fade_in || fade_out != row.fade_out).then(|| {
                        audio(AudioEdit::SetFades {
                            event: row.id,
                            fade_in,
                            fade_out,
                        })
                    }),
                )
            }
            AudioBox::Crossfade => {
                // At least one frame, at most the room the overlap and the
                // fade out leave.
                let typed = AudioEditorEntry::fade_frames(text, rate)?;
                let length = typed.max(1).min(handles::crossfade_room(row).max(1));
                Some((length != row.fade_in.length).then(|| {
                    audio(AudioEdit::Crossfade {
                        event: row.id,
                        length: CrossfadeLengthRow::Frames {
                            frames: length as u64,
                        },
                        shape: row.fade_in.shape,
                    })
                }))
            }
            AudioBox::Start => {
                let s = AudioEditorEntry::duration(text, Unit::S)?;
                let room = clamped_i64(self.start_room(r));
                let low = offset.saturating_sub(room).max(0);
                let high = low.max(offset.saturating_add(frames) - 1);
                let mut start = AudioEditorEntry::frames(s, rate).max(low).min(high);
                // A moved start snaps to a zero crossing, held to the same
                // bounds.
                if start != offset {
                    start = self.snapped(start, row).max(low).min(high);
                }
                let front = start - offset;
                Some((front != 0).then(|| {
                    audio(AudioEdit::Trim {
                        event: row.id,
                        front_frames: front,
                        back_frames: 0,
                    })
                }))
            }
            AudioBox::Length => {
                let s = AudioEditorEntry::duration(text, Unit::S)?;
                let media = clamped_i64(r.media.as_ref().map_or(0, |m| m.frames));
                let high = (media - offset).max(1);
                let mut length = AudioEditorEntry::frames(s, rate).max(1).min(high);
                // A moved end snaps to a zero crossing, held to the same
                // bounds.
                if length != frames {
                    let end = self.snapped(offset.saturating_add(length), row);
                    length = (end - offset).max(1).min(high);
                }
                let back = frames - length;
                Some((back != 0).then(|| {
                    audio(AudioEdit::Trim {
                        event: row.id,
                        front_frames: 0,
                        back_frames: back,
                    })
                }))
            }
        }
    }

    /// Media frame `f` (0 or more) of `row`'s media, snapped when the
    /// setting is on.
    fn snapped(&self, f: i64, row: &EventRow) -> i64 {
        let Some(media) = row.media else { return f };
        let snap = self.audio_snapper(media);
        clamped_i64(snap(f.max(0) as u64))
    }

    /// A new shape for the Fade In, Fade Out or Crossfade picker, keeping
    /// its length (`M/AudioEditorModel.swift:305-322`); other boxes, the
    /// same shape, or the Crossfade picker of a region without one, send
    /// nothing.
    pub fn audio_set_shape(&mut self, b: AudioBox, shape: FadeShapeRow) {
        let handle = match b {
            AudioBox::FadeIn => RegionHandle::FadeIn,
            AudioBox::FadeOut => RegionHandle::FadeOut,
            AudioBox::Crossfade => RegionHandle::Crossfade,
            _ => return,
        };
        let (r, fresh) = self.edited_region_read();
        let Some(r) = r else {
            self.say(EMPTY_MESSAGE.into());
            return;
        };
        if b == AudioBox::Crossfade && !r.row.crossfade {
            return;
        }
        let Some(cmd) = handles::shape_command(&r.row, handle, shape) else {
            return;
        };
        if !fresh {
            self.say(REGION_BUSY.into());
            return;
        }
        self.edit(cmd);
    }

    /// Normalizes the shown region to the Peak box's level: no panel, ever
    /// (`M/AudioEditorModel.swift:327-333`). With no region nothing is
    /// measured. A refusal is the status line's, never an alert.
    pub fn audio_normalize(&mut self) -> Result<(), String> {
        if self.edited_region().is_none() {
            self.say(EMPTY_MESSAGE.into());
            return Err(EMPTY_MESSAGE.into());
        }
        let events = self.selection().events.clone();
        let result = self.normalize_events(&events, self.audio.peak_db);
        if let Err(message) = &result {
            self.say(message.clone());
        }
        result
    }

    /// Normalize… of `events` to `peak_db` (−96…0 dBFS), one undo step
    /// (`M/RegionCommands.swift:96-114`), off the UI thread (slice 10g
    /// Ruling 2): `Ok` means it started. The request waits for
    /// [`DocumentModel::take_normalize_read`] (the store's
    /// [`crate::DocumentStore::start_normalize`]) with the status
    /// [`crate::normalize::NORMALIZING`];
    /// [`DocumentModel::land_normalize`] applies it. While
    /// one runs another is refused with [`NORMALIZE_RUNNING`].
    pub fn normalize_events(&mut self, events: &[u64], peak_db: f64) -> Result<(), String> {
        self.normalize_events_coded(events, peak_db)
            .map_err(|e| e.message)
    }

    /// [`DocumentModel::normalize_events`] with the channel's codes
    /// (`M/ControlCommands.swift:779-786`): no events or an open drag is
    /// `unavailable`, a level out of range `failed`, a Normalize still
    /// running `busy`.
    pub(crate) fn normalize_events_coded(
        &mut self,
        events: &[u64],
        peak_db: f64,
    ) -> Result<(), ControlError> {
        if events.is_empty() {
            return Err(ControlError::new(ErrorCode::Unavailable, NO_SELECTION));
        }
        if self.gesture_open() {
            return Err(ControlError::new(ErrorCode::Unavailable, GESTURE_OPEN));
        }
        if !(peak_db.is_finite() && (-96.0..=0.0).contains(&peak_db)) {
            return Err(ControlError::new(ErrorCode::Failed, PEAK_RANGE));
        }
        if self.normalizing() {
            return Err(ControlError::new(ErrorCode::Busy, NORMALIZE_RUNNING));
        }
        self.queue_normalize(events, peak_db as f32);
        Ok(())
    }
}
