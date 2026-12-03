//! The destination sheets' model (slice 10i Task 3; Swift
//! `M/SynthSheets.swift`): Track Synth, New MIDI Destination and Edit
//! Destination. The sheets hold their drafts themselves; these functions
//! open a draft, and commit it against the document. None reads the MIDI
//! ports: the GPUI reads them off the UI thread and hands them in
//! (plan 10i Ruling 5).

use std::ops::RangeInclusive;

use vizdaw_ffi::VizError;
use vizdaw_ffi::edit::{EditCommand, LaneEdit};
use vizdaw_ffi::mixer::DestRow;
use vizdaw_ffi::snapshot::LaneRow;
use vizdaw_ffi::synth::MeasureRow;

use crate::alerts::error_message;
use crate::destination_commands::{external_destinations, fits_core, measured_message, parse_ms};
use crate::document::DocumentModel;

/// `M/SynthSheets.swift:110`.
pub const TRACK_SYNTH_ON_CHANNEL: &str =
    "Track Synth opens a sheet: use lane.track_synth over the control channel.";
/// `M/SynthSheets.swift:111-112`.
pub const NEW_DESTINATION_ON_CHANNEL: &str =
    "New MIDI Destination opens a sheet: use destination.add_midi over the control channel.";
/// `M/SynthSheets.swift:114-115`.
pub const EDIT_DESTINATION_ON_CHANNEL: &str =
    "Use destination.edit_midi, destination.set_return_latency or destination.measure_return.";
/// `M/SynthSheets.swift:118`.
pub const NAME_NEEDED: &str = "A destination's name is 1 to 255 characters.";
/// `M/SynthSheets.swift:137`.
pub const NEEDS_EXTERNAL: &str =
    "Track Synth needs a track that plays an external MIDI destination.";
/// `M/SynthSheets.swift:170`.
pub const MEASURING: &str = "Measuring\u{2026}";
/// `M/SynthSheets.swift:332`.
pub const PORT_AND_CHANNEL: &str = "Choose a MIDI port and a channel from 1 to 16.";
/// `M/SynthSheets.swift:336`.
pub const LATENCY_RANGE: &str = "The return latency is 0 to 500 ms.";

/// What Track Synth says once the return is set up (`M/SynthSheets.swift:155`).
pub fn tracked_message(synth: &str) -> String {
    format!("{synth} audio records the return. Measure its latency with the synth connected.")
}

/// What New MIDI Destination says when it cannot find the new destination
/// again (`M/SynthSheets.swift:232`).
pub fn added_message(name: &str) -> String {
    format!("Added {name}; choose it in the track's destination menu.")
}

/// `ms` as the field shows it, as `%g` prints it: "12", "12.5"
/// (`M/SynthSheets.swift:298`).
pub fn ms_text(ms: f32) -> String {
    let v = f64::from(ms);
    if v == 0. || !v.is_finite() {
        return format!("{v}");
    }
    // Six significant digits; the exponent form outside 1e-4 to 1e6.
    let sci = format!("{v:.5e}");
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    if (-4..6).contains(&exp) {
        let fixed = format!("{:.*}", (5 - exp).max(0) as usize, v);
        if fixed.contains('.') {
            fixed.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            fixed
        }
    } else {
        let mant = if mant.contains('.') {
            mant.trim_end_matches('0').trim_end_matches('.')
        } else {
            mant
        };
        format!("{mant}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs())
    }
}

/// The external MIDI destination `lane` plays, among `dests` (Track Synth
/// needs one). Reads the rows given, never the session
/// (`M/SynthSheets.swift:123-127`).
pub fn synth_of(lane: &LaneRow, dests: &[DestRow]) -> Option<DestRow> {
    let d = lane.midi_dest?;
    dests.iter().find(|r| r.external && r.id == d).cloned()
}

/// What the Track Synth sheet sets up (`TrackSynthDraft`,
/// `M/SynthSheets.swift:5-29`).
#[derive(Debug, Clone, PartialEq)]
pub struct TrackSynthDraft {
    pub seq: u64,
    /// The track that plays the synth.
    pub lane: u64,
    /// The synth: the track's external MIDI destination.
    pub dest: u64,
    pub synth_name: String,
    /// The first return channel, from 1.
    pub channel: u16,
    pub stereo: bool,
    pub arm_midi: bool,
    pub mute_after: bool,
    /// The return track is set up (the sheet then offers Measure and Done).
    pub tracked: bool,
    /// The device's channel count when the sheet opened, else 256
    /// (`S/DocumentView.swift:88`).
    pub max_channel: u16,
}

/// Opens Track Synth for `lane`. Under the control channel it opens
/// nothing and says which command to use; a track that plays no external
/// MIDI destination says so. Reads the destinations once
/// (`M/SynthSheets.swift:130-144`).
pub fn begin_track_synth(
    doc: &mut DocumentModel,
    seq: u64,
    lane: &LaneRow,
    channel_on: bool,
) -> Option<TrackSynthDraft> {
    if channel_on {
        doc.set_status(Some(TRACK_SYNTH_ON_CHANNEL.into()));
        return None;
    }
    let Some(d) = synth_of(lane, &external_destinations(doc)) else {
        doc.set_status(Some(NEEDS_EXTERNAL.into()));
        return None;
    };
    let max_channel = doc
        .inputs
        .known_channels()
        .map_or(256, |n| u16::try_from(n).unwrap_or(u16::MAX));
    Some(TrackSynthDraft {
        seq,
        lane: lane.id,
        dest: d.id,
        synth_name: d.name,
        channel: 1,
        stereo: false,
        arm_midi: false,
        mute_after: false,
        tracked: false,
        max_channel,
    })
}

/// The return input's channels: 1 to the device's count, one fewer with
/// Stereo (`S/SynthSheetViews.swift:26-28`).
pub fn channel_range(d: &TrackSynthDraft) -> RangeInclusive<u16> {
    1..=d.max_channel.saturating_sub(u16::from(d.stereo)).max(1)
}

/// The channel as the stepper shows it: "In 3", "In 3+4" with Stereo
/// (`S/SynthSheetViews.swift:64-66`).
pub fn channel_text(d: &TrackSynthDraft) -> String {
    if d.stereo {
        format!("In {}+{}", d.channel, d.channel + 1)
    } else {
        format!("In {}", d.channel)
    }
}

/// Sets up the return track (one undo step "Track Synth"); the sheet stays
/// open for Measure. Nothing happens once `tracked`. `Ok` is the message
/// to show; a refusal is `Err` with the core's words, the draft unchanged
/// (`M/SynthSheets.swift:146-160`).
pub fn commit_track_synth(
    doc: &mut DocumentModel,
    d: &mut TrackSynthDraft,
) -> Result<String, String> {
    if d.tracked {
        return Ok(tracked_message(&d.synth_name));
    }
    let session = doc.session().clone();
    let first = d.channel.max(1) - 1;
    doc.apply_result(session.track_synth(d.seq, d.lane, first, d.stereo, d.arm_midi, d.mute_after))
        .map_err(|e| error_message(&e))?;
    d.tracked = true;
    Ok(tracked_message(&d.synth_name))
}

/// What New MIDI Destination adds (`MidiDestinationDraft`,
/// `M/SynthSheets.swift:32-42`).
#[derive(Debug, Clone, PartialEq)]
pub struct NewDestinationDraft {
    pub seq: u64,
    /// The track that then plays to it.
    pub lane: u64,
    pub name: String,
    pub port: String,
    /// From 1.
    pub channel: u8,
    /// The system's MIDI destinations when the sheet opened.
    pub ports: Vec<String>,
}

/// Opens New MIDI Destination for `lane` with the `ports` the GPUI read;
/// nothing under the control channel (`M/SynthSheets.swift:198-209`).
pub fn begin_new_destination(
    doc: &mut DocumentModel,
    seq: u64,
    lane: &LaneRow,
    ports: Vec<String>,
    channel_on: bool,
) -> Option<NewDestinationDraft> {
    if channel_on {
        doc.set_status(Some(NEW_DESTINATION_ON_CHANNEL.into()));
        return None;
    }
    let first = ports.first().cloned();
    Some(NewDestinationDraft {
        seq,
        lane: lane.id,
        name: first.clone().unwrap_or_else(|| "Synth".into()),
        port: first.unwrap_or_default(),
        channel: 1,
        ports,
    })
}

/// Whether Add can run: a name of 1 to 255 Unicode scalars (as the core
/// counts them) and a port, on channel 1 to 16 (`M/SynthSheets.swift:212-217`).
pub fn can_add(d: &NewDestinationDraft) -> bool {
    let name = d.name.trim();
    !name.is_empty()
        && name.chars().count() <= 255
        && !d.port.is_empty()
        && (1..=16).contains(&d.channel)
}

/// Adds the destination ("Add Destination") and points the track at it
/// ("Set Lane Destination"): two undo steps. A new destination that cannot
/// be found again is said in the status line (`M/SynthSheets.swift:220-238`).
pub fn commit_new_destination(
    doc: &mut DocumentModel,
    d: &NewDestinationDraft,
) -> Result<(), String> {
    if !can_add(d) {
        return Err(
            if d.name.trim().is_empty() || d.name.trim().chars().count() > 255 {
                NAME_NEEDED
            } else {
                PORT_AND_CHANNEL
            }
            .into(),
        );
    }
    let name = d.name.trim().to_owned();
    let session = doc.session().clone();
    let before: Option<Vec<u64>> = session
        .destinations()
        .ok()
        .map(|rows| rows.iter().map(|r| r.id).collect());
    doc.apply_result(session.add_midi_destination(name.clone(), d.port.clone(), d.channel - 1))
        .map_err(|e| error_message(&e))?;
    let added = before.and_then(|b| {
        session
            .destinations()
            .ok()?
            .into_iter()
            .rev()
            .find(|r| !b.contains(&r.id))
    });
    match added {
        Some(row) => {
            doc.edit(EditCommand::Lane {
                edit: LaneEdit::SetDest {
                    seq: d.seq,
                    lane: d.lane,
                    dest: Some(row.id),
                },
            });
        }
        None => doc.set_status(Some(added_message(&name))),
    }
    Ok(())
}

/// What the destination editor edits: an external MIDI destination's name,
/// MIDI port and channel, and its return latency typed as text
/// (`EditDestinationDraft`, `M/SynthSheets.swift:47-87`).
#[derive(Debug, Clone, PartialEq)]
pub struct EditDestinationDraft {
    pub dest: u64,
    /// The sheet's title: the name when the sheet opened.
    pub title: String,
    pub name: String,
    /// The MIDI port it plays.
    pub port: String,
    /// From 1.
    pub channel: u8,
    pub latency_text: String,
    /// The system's MIDI destinations when the sheet opened.
    pub ports: Vec<String>,
    /// The port it played when the sheet opened (kept as a choice when it
    /// is offline).
    pub current_port: String,
    /// That port's full name, when the destination was saved with the
    /// short one and it means a connected port.
    pub current_full: Option<String>,
}

impl EditDestinationDraft {
    /// The ports the picker offers: the system's (the current one as it is
    /// saved, full or short), then the current one when the system no
    /// longer lists it.
    pub fn port_choices(&self) -> Vec<String> {
        let mut v = self.ports.clone();
        if let Some(p) = v
            .iter_mut()
            .find(|p| Some(&**p) == self.current_full.as_ref())
        {
            *p = self.current_port.clone();
        }
        if !self.current_port.is_empty() && !v.contains(&self.current_port) {
            v.push(self.current_port.clone());
        }
        v
    }

    /// What the picker shows for `port`: a current port saved by its short
    /// name by its full one, an offline one marked "(offline)".
    pub fn port_title(&self, port: &str) -> String {
        if port == self.current_port
            && let Some(full) = &self.current_full
        {
            return full.clone();
        }
        if port == self.current_port && !self.ports.iter().any(|p| p == port) {
            format!("{port} (offline)")
        } else {
            port.to_owned()
        }
    }
}

/// Opens the destination editor on external destination `dest`; any other
/// destination opens nothing and sets no status. Under the control channel
/// no sheet opens (`M/SynthSheets.swift:303-317`).
pub fn begin_edit_destination(
    doc: &mut DocumentModel,
    dest: u64,
    ports: Vec<String>,
    channel_on: bool,
) -> Option<EditDestinationDraft> {
    if channel_on {
        doc.set_status(Some(EDIT_DESTINATION_ON_CHANNEL.into()));
        return None;
    }
    let row = external_destinations(doc)
        .into_iter()
        .find(|r| r.id == dest)?;
    let port = row.port.unwrap_or_default();
    Some(EditDestinationDraft {
        dest,
        title: row.name.clone(),
        name: row.name,
        current_port: port.clone(),
        current_full: None,
        port,
        channel: row.channel.unwrap_or(0).saturating_add(1),
        latency_text: ms_text(row.return_latency_ms),
        ports,
    })
}

/// Commits the editor (Return or Done): first the name, port and channel
/// (one undo step "Edit Destination", none when unchanged), then the
/// return latency (one undo step "Set Return Latency", none when
/// unchanged), each against the destination as it is now. A refusal of the
/// values, in the order name, port and channel, latency, sends nothing; the
/// core's refusal is `Err` with its words, and a refused edit skips the
/// latency (`M/SynthSheets.swift:324-352`).
pub fn commit_edit(doc: &mut DocumentModel, d: &EditDestinationDraft) -> Result<(), String> {
    let name = d.name.trim();
    if name.is_empty() || !fits_core(name) {
        return Err(NAME_NEEDED.into());
    }
    if d.port.is_empty() || !(1..=16).contains(&d.channel) {
        return Err(PORT_AND_CHANNEL.into());
    }
    let Some(ms) = parse_ms(&d.latency_text) else {
        return Err(LATENCY_RANGE.into());
    };
    let channel = d.channel - 1;
    let row = external_destinations(doc)
        .into_iter()
        .find(|r| r.id == d.dest);
    let session = doc.session().clone();
    let unchanged = row.as_ref().is_some_and(|r| {
        r.name == name && r.port.as_deref() == Some(d.port.as_str()) && r.channel == Some(channel)
    });
    if !unchanged {
        doc.apply_result(session.edit_midi_destination(
            d.dest,
            name.to_owned(),
            d.port.clone(),
            channel,
        ))
        .map_err(|e| error_message(&e))?;
    }
    if row.map(|r| r.return_latency_ms) != Some(ms) {
        doc.apply_result(session.set_return_latency(d.dest, ms))
            .map_err(|e| error_message(&e))?;
    }
    Ok(())
}

/// What a finished Measure says, for the sheet's message line. On success
/// the editor open on `dest` shows what was measured; an editor on another
/// destination is left alone (`M/SynthSheets.swift:177-190`).
pub fn measured(
    d: Option<&mut EditDestinationDraft>,
    dest: u64,
    r: &Result<MeasureRow, VizError>,
) -> String {
    match r {
        Ok(row) => {
            if let Some(d) = d
                && d.dest == dest
            {
                d.latency_text = ms_text(row.return_latency_ms);
            }
            measured_message(row)
        }
        Err(e) => error_message(e),
    }
}
