//! A song with four tracks for the lock and hide tests: Vox, Bass and Keys
//! record fake input 1, each through a channel of its own; Notes records
//! MIDI from "Pad" onto the built-in synth.
#![allow(dead_code)]

use core_engine::fixtures::Builder;
use core_engine::offline::FakeInput;
use core_model::command::{Command, LaneCmd, RoutingCmd, SequenceCmd};
use core_model::ids::{AnyId, LaneId, SeqId};
use core_model::lane::{InputChannels, LaneInput, MonitorMode};
use core_model::sequence::SeqLength;
use core_model::time::Tick;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vizdaw_ffi::automation::{
    AutomationModeRow as Mode, GesturePhaseRow as Phase, reset_automation_settings,
    set_automation_suspended,
};
use vizdaw_ffi::host::{force_offline, reset_host, set_fake_input};
use vizdaw_ffi::record::{set_free_bytes, set_hold_finish};
use vizdaw_ffi::{
    AutomationTargetRow as Target, DocSnapshot, EditCommand, EventKindRow, EventRow, LaneEdit,
    LaneRow, RecordSpecRow, Session, VizError,
};

pub const Q: i64 = 15_360;

static SERIAL: Mutex<()> = Mutex::new(());

pub fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    set_fake_input(Some(FakeInput::Signals));
    set_hold_finish(false);
    set_free_bytes(None);
    reset_host();
    reset_automation_settings();
    set_automation_suspended(false);
    g
}

pub struct Song {
    pub s: Arc<Session>,
    pub seq: u64,
    pub vox: u64,
    pub bass: u64,
    pub keys: u64,
    pub notes: u64,
    /// The channels' strips.
    pub bass_strip: u64,
    pub keys_strip: u64,
    pub pkg: PathBuf,
    pub dir: tempfile::TempDir,
}

/// The song, saved, `bars` bars long.
pub fn song(bars: i64) -> Song {
    let mut b = Builder::new();
    let synth = b.dest("Synth", "builtin:synth", 0).unwrap();
    let (seq, vox) = b.sequence("S", "Vox", None).unwrap();
    let bass = b.lane(seq, "Bass", None).unwrap();
    let keys = b.lane(seq, "Keys", None).unwrap();
    let notes = b.lane(seq, "Notes", Some(synth)).unwrap();
    for (lane, name) in [(vox, "Vox Out"), (bass, "Bass Out"), (keys, "Keys Out")] {
        let r = b
            .run(Command::Routing(RoutingCmd::AddOutput {
                name: name.into(),
                reference: "audio:1-2".into(),
            }))
            .unwrap();
        let out = r.created.iter().find_map(|id| match id {
            AnyId::Output(o) => Some(*o),
            _ => None,
        });
        assert!(out.is_some());
        for c in [
            LaneCmd::SetOutput {
                seq,
                lane,
                output: out,
            },
            LaneCmd::SetInput {
                seq,
                lane,
                input: Some(LaneInput::Audio {
                    channels: InputChannels::Mono(0),
                    return_of: None,
                }),
            },
            LaneCmd::SetMonitor {
                seq,
                lane,
                monitor: MonitorMode::Off,
            },
        ] {
            b.run(Command::Lane(c)).unwrap();
        }
    }
    b.run(Command::Lane(LaneCmd::SetInput {
        seq,
        lane: notes,
        input: Some(LaneInput::Midi {
            port: Some("Pad".into()),
            channel: None,
        }),
    }))
    .unwrap();
    b.run(Command::Sequence(SequenceCmd::SetLength {
        seq,
        length: SeqLength::Locked(Tick(bars * 4 * Q)),
    }))
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let s = Session::from_document(b.finish()).unwrap();
    s.debug_set_trash_dir(Some(dir.path().join("Trash").display().to_string()));
    let pkg = dir.path().join("Song.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    let strip = |name: &str| {
        let m = s.mixer().unwrap();
        m.strips.iter().find(|x| x.name == name).unwrap().id
    };
    let (SeqId(seq), LaneId(vox), LaneId(bass)) = (seq, vox, bass);
    Song {
        bass_strip: strip("Bass Out"),
        keys_strip: strip("Keys Out"),
        s,
        seq,
        vox,
        bass,
        keys: keys.0,
        notes: notes.0,
        pkg,
        dir,
    }
}

pub fn locked(d: &Song, lanes: &[u64], locked: bool) -> EditCommand {
    EditCommand::Lane {
        edit: LaneEdit::SetLocked {
            seq: d.seq,
            lanes: lanes.to_vec(),
            locked,
        },
    }
}

pub fn hidden(d: &Song, lanes: &[u64], hidden: bool) -> EditCommand {
    EditCommand::Lane {
        edit: LaneEdit::SetHidden {
            seq: d.seq,
            lanes: lanes.to_vec(),
            hidden,
        },
    }
}

pub fn armed(d: &Song, lane: u64, on: bool) -> EditCommand {
    EditCommand::Lane {
        edit: LaneEdit::SetFlags {
            seq: d.seq,
            lane,
            mute: None,
            solo: None,
            arm: Some(on),
        },
    }
}

pub fn fader(strip: u64) -> Target {
    Target::StripFader { strip }
}

pub fn busy(r: Result<DocSnapshot, VizError>) -> String {
    match r {
        Err(VizError::Busy { message }) => message,
        other => panic!("not Busy: {:?}", other.map(|s| s.undo_label)),
    }
}

pub fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let until = Instant::now() + super::common::wait_limit();
    while !ok() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

impl Song {
    pub fn edit(&self, cmd: EditCommand) -> Result<DocSnapshot, VizError> {
        self.s.edit(cmd, None)
    }

    pub fn arm(&self, lanes: &[u64]) {
        for l in lanes {
            self.edit(armed(self, *l, true)).unwrap();
        }
    }

    pub fn row(&self, lane: u64) -> LaneRow {
        let rows = self.s.lanes(self.seq).unwrap();
        rows.into_iter().find(|l| l.id == lane).unwrap()
    }

    pub fn record(&self, looped: bool) -> Result<(), VizError> {
        self.s.record(
            self.seq,
            RecordSpecRow {
                replace: true,
                punch: None,
                looped,
                count_in_bars: 0,
                pre_roll_bars: 0,
                passes_as_takes: true,
            },
        )
    }

    /// Records until 0.1 s are in.
    pub fn record_some(&self) {
        self.record(false).unwrap();
        self.recorded(4800);
    }

    pub fn recorded(&self, frames: u64) {
        wait_until("a recording", || {
            self.s.record_state().unwrap().frames >= frames
        });
    }

    pub fn tick(&self) -> i64 {
        self.s.transport().unwrap().tick
    }

    pub fn regions(&self, lane: u64) -> usize {
        self.events(lane)
            .iter()
            .filter(|e| e.media.is_some())
            .count()
    }

    pub fn pitches(&self, lane: u64) -> Vec<u8> {
        let e = self.events(lane);
        let notes = e.iter().filter(|e| e.kind == EventKindRow::Note);
        notes.map(|e| e.pitch).collect()
    }

    pub fn events(&self, lane: u64) -> Vec<EventRow> {
        self.s.lane_events(self.seq, lane).unwrap().events
    }

    /// The values written into track "<name>", none without that track.
    pub fn written(&self, name: &str) -> Vec<(i64, f64)> {
        let rows = self.s.lanes(self.seq).unwrap();
        let Some(l) = rows.iter().find(|l| l.name == name) else {
            return Vec::new();
        };
        let e = self.events(l.id);
        e.iter()
            .filter_map(|e| e.automation.map(|a| (e.tick, a.value)))
            .collect()
    }

    pub fn gain(&self, strip: u64) -> f64 {
        let m = self.s.mixer().unwrap();
        m.strips.iter().find(|x| x.id == strip).unwrap().gain_db
    }

    pub fn mode(&self, strips: &[u64], mode: Mode) {
        self.s.set_automation_mode(strips.to_vec(), mode).unwrap();
    }

    /// Lets the 10 ms sampler and the renderer pass; what `idle` told.
    pub fn pace(&self) -> Vec<String> {
        let t0 = self.tick();
        std::thread::sleep(Duration::from_millis(12));
        if self.s.transport().unwrap().playing {
            wait_until("a block", || self.tick() != t0);
        }
        self.s.idle().unwrap().problems
    }

    /// Touches `strip`'s fader, moves it to 0.5, 0.6 and `to`, and lets go.
    pub fn ride(&self, strip: u64, to: f64) -> Vec<String> {
        let t = fader(strip);
        let mut said = self.pace();
        self.s
            .gesture(t, Phase::Touch { value: Some(0.5) })
            .unwrap();
        for value in [0.6, to] {
            said.extend(self.pace());
            self.s.gesture(t, Phase::Value { value }).unwrap();
        }
        said.extend(self.pace());
        self.s.gesture(t, Phase::Release).unwrap();
        said.extend(self.pace());
        said
    }

    pub fn play(&self) {
        self.s.play(self.seq).unwrap();
        wait_until("the roll", || self.tick() > Q / 4);
    }

    /// Stops and lands what was written.
    pub fn stop(&self) -> Vec<String> {
        self.s.stop().unwrap();
        wait_until("the transport to stop", || {
            !self.s.transport().unwrap().playing
        });
        self.s.idle().unwrap().problems
    }

    pub fn play_note(&self, pitch: u8) {
        for m in [vec![0x90, pitch, 100], vec![0x80, pitch, 0]] {
            assert!(self.s.inject_midi("Pad".into(), m).unwrap());
            let t0 = self.tick();
            wait_until("a block", || self.tick() != t0);
        }
    }
}
