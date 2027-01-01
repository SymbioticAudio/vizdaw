//! Presets in a song (own presets Task 5): saving and loading the sound of
//! a running plug-in, the name a slot shows, and every sentence the user
//! may read. Each test has its own support folder and its own Trash.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use core_model::ids::PluginInstanceId;
use core_model::mixer::{ParamId, PluginRef};
use test_plugins::{Vst3Edit, Vst3Mode, Vst3Probe};
use vizdaw_ffi::automation::{AutomationModeRow, GesturePhaseRow};
use vizdaw_ffi::host::{force_offline, reset_host};
use vizdaw_ffi::presets::{FileMark, PresetFile, PresetName, PresetStore, encode};
use vizdaw_ffi::recovery::{set_before_sync_hook, set_support_dir};
use vizdaw_ffi::snapshot::DocSnapshot;
use vizdaw_ffi::{
    AutomationTargetRow, CurrentPreset, ParamValue, PluginFormatTag, PluginPresetsRow,
    PluginRefRow, PresetFrom, PresetWork, Session, SlotStatus, VizError,
};

static SERIAL: Mutex<()> = Mutex::new(());

struct World {
    support: tempfile::TempDir,
    trash: tempfile::TempDir,
    songs: tempfile::TempDir,
    _one: MutexGuard<'static, ()>,
}

fn world() -> World {
    let one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    force_offline();
    reset_host();
    set_before_sync_hook(None);
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    vizdaw_ffi::catalog::add_test_vst3_bundle(&test_plugins::vst3_bundle()).unwrap();
    probe().set_mode(Vst3Mode::Normal);
    let support = tempfile::tempdir().unwrap();
    set_support_dir(support.path().to_string_lossy().into_owned()).unwrap();
    World {
        support,
        trash: tempfile::tempdir().unwrap(),
        songs: tempfile::tempdir().unwrap(),
        _one: one,
    }
}

fn probe() -> Vst3Probe {
    Vst3Probe::open(&test_plugins::vst3_bundle())
}

/// A plug-in to test with: a parameter of it, and values to give it.
#[derive(Debug, Clone, Copy)]
struct Unit {
    format: PluginFormatTag,
    id: &'static str,
    name: &'static str,
    param: u64,
    bass: f64,
    lead: f64,
}

const COMPRESSOR: Unit = Unit {
    format: PluginFormatTag::Builtin,
    id: "compressor",
    name: "Compressor",
    param: 1,
    bass: -33.0,
    lead: -9.0,
};
const CLAP: Unit = Unit {
    format: PluginFormatTag::Clap,
    id: "vizdaw.test.gain",
    name: "Test Gain",
    param: 0,
    bass: 0.5,
    lead: 1.5,
};
const VST3: Unit = Unit {
    format: PluginFormatTag::Vst3,
    id: test_plugins::VST3_GAIN_ID,
    name: "Test Gain",
    param: test_plugins::VST3_PARAM_GAIN as u64,
    bass: -24.0,
    lead: -6.0,
};
const UNITS: [Unit; 3] = [COMPRESSOR, CLAP, VST3];

impl Unit {
    fn row(self) -> PluginRefRow {
        PluginRefRow {
            format: self.format,
            id: self.id.into(),
            name: self.name.into(),
            vendor: "VizDAW".into(),
            version: "1.0.0".into(),
        }
    }

    fn plugin(self) -> PluginRef {
        PluginRef {
            format: self.format.into(),
            id: self.id.into(),
            name: self.name.into(),
            vendor: "VizDAW".into(),
            version: "1.0.0".into(),
        }
    }
}

/// A song with one plug-in that runs.
struct Song {
    s: Arc<Session>,
    slot: u64,
    strip: u64,
    unit: Unit,
    path: String,
}

fn idle_until(s: &Session, what: &str, mut done: impl FnMut(&Session) -> bool) {
    let start = Instant::now();
    while !done(s) {
        assert!(start.elapsed() < Duration::from_secs(10), "never: {what}");
        s.idle().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn until_live(s: &Session, slot: u64) {
    idle_until(s, "the plug-in runs", |s| {
        let slots = s.plugin_slots().unwrap();
        slots
            .iter()
            .any(|x| x.id == slot && x.status == SlotStatus::Live)
    });
}

impl World {
    /// The demo with `unit` on its synth, saved and opened again (no undo
    /// steps).
    fn song(&self, unit: Unit) -> Song {
        let n = std::fs::read_dir(self.songs.path()).unwrap().count();
        let path = self.songs.path().join(format!("{n}.vizdaw"));
        let path = path.to_string_lossy().into_owned();
        {
            let s = Session::new_demo().unwrap();
            let strip = s.mixer().unwrap().strips[0].id;
            s.add_insert(strip, None, unit.row()).unwrap();
            s.save_as(path.clone()).unwrap();
        }
        self.open(unit, path)
    }

    fn open(&self, unit: Unit, path: String) -> Song {
        let s = Session::open(path.clone()).unwrap();
        s.debug_set_trash_dir(Some(self.trash.path().to_string_lossy().into_owned()));
        let strip = s.mixer().unwrap().strips[0].id;
        let slots = s.plugin_slots().unwrap();
        let slot = slots.iter().find(|x| x.plugin.id == unit.id).unwrap().id;
        until_live(&s, slot);
        // A plug-in takes a value while it plays.
        let songs = s.snapshot().unwrap().sequences;
        s.play(songs.iter().find(|q| q.name == "Song").unwrap().id)
            .unwrap();
        idle_until(&s, "it plays", |s| {
            let t = s.transport().unwrap();
            t.playing && t.report.is_empty()
        });
        until_live(&s, slot);
        Song {
            s,
            slot,
            strip,
            unit,
            path,
        }
    }

    fn folder(&self) -> PathBuf {
        self.support.path().join("Presets")
    }

    fn store(&self) -> PresetStore {
        PresetStore::new(self.folder(), Some(self.trash.path().to_path_buf()))
    }

    /// Writes a preset file that no plug-in made.
    fn write(&self, unit: Unit, name: &str, state: &[u8]) -> FileMark {
        let file = PresetFile {
            name: PresetName::new(name).unwrap(),
            plugin: unit.plugin(),
            state: state.into(),
            params: BTreeMap::new(),
        };
        self.store().save(&file, None).unwrap()
    }

    /// The only preset file there is.
    fn only_file(&self) -> PathBuf {
        let mut found = Vec::new();
        let mut dirs = vec![self.folder()];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                match e.path() {
                    p if p.is_dir() => dirs.push(p),
                    p if p.extension().is_some_and(|x| x == "vizpreset") => found.push(p),
                    _ => {}
                }
            }
        }
        assert_eq!(found.len(), 1, "{found:?}");
        found.remove(0)
    }
}

/// The files on another thread, as in the app.
fn finish(s: &Session, work: Result<PresetWork, VizError>) -> Result<DocSnapshot, VizError> {
    let work = work?;
    let done = std::thread::spawn(move || work.run()).join().unwrap();
    s.preset_finish(done)
}

fn said(r: Result<DocSnapshot, VizError>) -> String {
    match r {
        Ok(_) => panic!("it was not refused"),
        Err(e) => e.to_string(),
    }
}

#[track_caller]
fn refused(r: Result<DocSnapshot, VizError>, text: &str) {
    let e = said(r);
    assert!(e.ends_with(text), "{e}\nis not\n{text}");
}

fn yours(name: &str) -> Option<CurrentPreset> {
    Some(CurrentPreset {
        from: PresetFrom::Yours,
        name: name.into(),
    })
}

fn factory(name: &str) -> Option<CurrentPreset> {
    Some(CurrentPreset {
        from: PresetFrom::Factory,
        name: name.into(),
    })
}

impl Song {
    fn value(&self) -> f64 {
        self.s
            .debug_plugin_param(self.slot, self.unit.param)
            .unwrap()
    }

    #[track_caller]
    fn plays(&self, v: f64) {
        let now = self.value();
        assert!((now - v).abs() < 1e-3, "{:?}: {now}, not {v}", self.unit);
    }

    /// [`Song::plays`], once the values on their way are there.
    #[track_caller]
    fn comes_to_play(&self, v: f64) {
        let start = Instant::now();
        while (self.value() - v).abs() > 1e-3 && start.elapsed() < Duration::from_secs(5) {
            self.settle();
        }
        self.plays(v);
    }

    /// The user moves the control: one step.
    fn turn(&self, v: f64) {
        self.s.set_param(self.slot, self.unit.param, v).unwrap();
        let id = self.unit.param;
        self.s
            .commit_params(self.slot, vec![ParamValue { id, value: v }])
            .unwrap();
        idle_until(&self.s, "the plug-in has the value", |_| {
            (self.value() - v).abs() < 1e-3
        });
    }

    fn save(&self, name: &str) -> Result<DocSnapshot, VizError> {
        self.save_over(name, None)
    }

    fn save_over(&self, name: &str, mark: Option<String>) -> Result<DocSnapshot, VizError> {
        finish(&self.s, self.s.preset_save(self.slot, name.into(), mark))
    }

    fn load(&self, name: &str) -> Result<DocSnapshot, VizError> {
        self.load_from(name, Some(PresetFrom::Yours))
    }

    fn load_from(&self, name: &str, from: Option<PresetFrom>) -> Result<DocSnapshot, VizError> {
        let work = self.s.preset_load(self.slot, name.into(), from, None);
        finish(&self.s, work)
    }

    fn list(&self) -> PluginPresetsRow {
        finish(&self.s, self.s.preset_list(self.slot)).unwrap();
        self.row()
    }

    fn row(&self) -> PluginPresetsRow {
        self.s.plugin_presets(self.slot).unwrap()
    }

    fn shown(&self) -> Option<CurrentPreset> {
        self.row().current
    }

    fn mark(&self, name: &str) -> String {
        let yours = self.list().yours;
        yours.into_iter().find(|p| p.name == name).unwrap().mark
    }

    fn undo_label(&self) -> Option<String> {
        self.s.snapshot().unwrap().undo_label
    }

    fn settle(&self) {
        for _ in 0..5 {
            self.s.idle().unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The song but for what a slot's settings are.
    fn insert(&self) -> (bool, Option<u64>) {
        let strips = self.s.mixer().unwrap().strips;
        let mut inserts = strips.into_iter().flat_map(|x| x.inserts);
        let i = inserts.find(|i| i.id == self.slot).unwrap();
        (i.bypass, i.sidechain)
    }

    fn slot_params(&self) -> BTreeMap<ParamId, f64> {
        let doc = core_model::file::from_json(&self.s.debug_document_json()).unwrap();
        let slot = doc.plugin_slot(PluginInstanceId(self.slot)).unwrap();
        slot.params.iter().map(|(p, v)| (*p, *v)).collect()
    }
}

#[test]
fn save_change_load_gives_the_saved_sound() {
    let w = world();
    for unit in UNITS {
        let x = w.song(unit);
        x.turn(unit.bass);
        x.save("Bass").unwrap();
        x.turn(unit.lead);
        let before = x.s.snapshot().unwrap().version;
        let snap = x.load("bass").unwrap();
        assert_eq!(snap.undo_label.as_deref(), Some("Load Preset"));
        assert!(snap.version > before);
        x.plays(unit.bass);
        x.settle();
        x.plays(unit.bass);
        // One step: the next one back is the turn before it.
        let snap = x.s.undo().unwrap();
        assert_eq!(snap.undo_label.as_deref(), Some("Change Plugin Parameter"));
        assert!(x.s.has_unsaved_changes().unwrap());
    }
}

#[test]
fn undo_and_redo() {
    let w = world();
    for unit in UNITS {
        let x = w.song(unit);
        x.turn(unit.bass);
        x.save("Bass").unwrap();
        x.turn(unit.lead);
        x.load("Bass").unwrap();
        for _ in 0..2 {
            x.s.undo().unwrap();
            idle_until(&x.s, "the old sound", |_| {
                (x.value() - unit.lead).abs() < 1e-3
            });
            x.s.redo().unwrap();
            idle_until(&x.s, "the preset", |_| (x.value() - unit.bass).abs() < 1e-3);
        }
    }
}

/// Loading what plays already is no step, but its name shows.
#[test]
fn loading_the_sound_it_has_is_no_step() {
    let w = world();
    for unit in UNITS {
        let x = w.song(unit);
        x.turn(unit.bass);
        x.save("Bass").unwrap();
        x.s.save().unwrap();
        x.load("Bass").unwrap();
        x.load("Bass").unwrap();
        x.s.undo().unwrap();
        x.settle();
        let left = x.undo_label();
        assert!(left.as_deref() != Some("Load Preset"), "{unit:?}");
    }
}

#[test]
fn presets_of_one_plugin_in_two_formats_are_apart() {
    let w = world();
    let clap = w.song(CLAP);
    clap.turn(CLAP.bass);
    clap.save("Bass").unwrap();
    assert_eq!(clap.list().yours.len(), 1);
    let vst3 = w.song(VST3);
    assert!(vst3.list().yours.is_empty());
    vst3.save("Bass").unwrap();
    assert_eq!(vst3.list().yours.len(), 1);
    assert_ne!(clap.mark("Bass"), vst3.mark("Bass"));
}

#[test]
fn another_song_sees_the_preset() {
    let w = world();
    for unit in UNITS {
        let x = w.song(unit);
        x.turn(unit.bass);
        x.save("Bass").unwrap();
        let other = w.song(unit);
        assert!(other.row().yours.is_empty(), "not listed yet");
        assert_eq!(other.list().yours[0].name, "Bass");
        assert_eq!(other.list().yours[0].mark.len(), 64);
        other.load("Bass").unwrap();
        other.plays(unit.bass);
        assert_eq!(other.shown(), yours("Bass"));
    }
}

#[test]
fn a_song_needs_no_preset_file() {
    let w = world();
    for unit in UNITS {
        let x = w.song(unit);
        x.turn(unit.bass);
        x.save("Bass").unwrap();
        x.turn(unit.lead);
        x.load("Bass").unwrap();
        x.s.save().unwrap();
        x.s.close().unwrap();
        let path = x.path.clone();
        drop(x);
        std::fs::remove_dir_all(w.folder()).unwrap();
        let x = w.open(unit, path);
        x.plays(unit.bass);
        assert_eq!(x.shown(), None, "the song does not say which preset");
    }
}

#[test]
fn the_name_shows_until_a_change() {
    let w = world();
    for unit in UNITS {
        let x = w.song(unit);
        assert_eq!(x.shown(), None);
        x.turn(unit.bass);
        x.save("Bass").unwrap();
        assert_eq!(x.shown(), yours("Bass"), "{unit:?}: after a save");
        x.s.save().unwrap();
        assert_eq!(x.shown(), yours("Bass"), "{unit:?}: the song was saved");
        x.settle();
        assert_eq!(x.shown(), yours("Bass"), "{unit:?}: later");
        x.turn(unit.lead);
        assert_eq!(x.shown(), None, "{unit:?}: after an edit");
        x.load("Bass").unwrap();
        assert_eq!(x.shown(), yours("Bass"), "{unit:?}: after a load");
        x.settle();
        assert_eq!(x.shown(), yours("Bass"), "{unit:?}: a while after");
        x.s.undo().unwrap();
        x.settle();
        assert_eq!(x.shown(), None, "{unit:?}: undone");
        x.s.redo().unwrap();
        x.settle();
        assert_eq!(x.shown(), yours("Bass"), "{unit:?}: redone");
        x.s.save().unwrap();
        assert_eq!(x.shown(), yours("Bass"), "{unit:?}: saved again");
        // A drag that has not ended.
        x.s.set_param(x.slot, unit.param, unit.lead).unwrap();
        assert_eq!(x.shown(), None, "{unit:?}: in a drag");
    }
}

/// A preset loaded over another: Undo shows the first again.
#[test]
fn undo_shows_the_preset_before() {
    let w = world();
    for unit in UNITS {
        let x = w.song(unit);
        x.turn(unit.lead);
        x.save("Lead").unwrap();
        x.turn(unit.bass);
        x.save("Bass").unwrap();
        x.load("Lead").unwrap();
        x.s.undo().unwrap();
        x.settle();
        assert_eq!(x.shown(), yours("Bass"), "{unit:?}");
        x.s.redo().unwrap();
        x.settle();
        assert_eq!(x.shown(), yours("Lead"), "{unit:?}");
    }
}

#[test]
fn a_change_of_the_plugins_own_takes_the_name_away() {
    let w = world();
    let x = w.song(CLAP);
    x.turn(CLAP.bass);
    x.save("Bass").unwrap();
    let own = u64::from(test_plugins::PARAM_SELF_PRESET);
    x.s.set_param(x.slot, own, CLAP.lead).unwrap();
    idle_until(&x.s, "the change is a step", |_| {
        x.undo_label().as_deref() == Some(core_host::OWN_CHANGE_LABEL)
    });
    assert_eq!(x.shown(), None);
    x.s.undo().unwrap();
    x.settle();
    assert_eq!(x.shown(), yours("Bass"));
}

/// A change that is no parameter: the plug-in only says that there is one.
#[test]
fn a_change_the_plugin_only_reports_takes_the_name_away() {
    let w = world();
    let x = w.song(VST3);
    x.save("Bass").unwrap();
    x.settle();
    assert_eq!(x.shown(), yours("Bass"));
    probe().edit(Vst3Edit::Dirty(true));
    x.settle();
    assert_eq!(x.shown(), None);
    x.load("Bass").unwrap();
    x.settle();
    assert_eq!(x.shown(), yours("Bass"));
}

/// The user rides the parameter while the song plays: it is automated.
fn ride(x: &Song) {
    x.s.set_automation_mode(vec![x.strip], AutomationModeRow::Touch)
        .unwrap();
    let t = AutomationTargetRow::PluginParam {
        slot: x.slot,
        param: x.unit.param,
    };
    let touch = |phase| {
        x.s.gesture(t, phase).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        x.s.idle().unwrap();
    };
    touch(GesturePhaseRow::Touch { value: Some(0.25) });
    touch(GesturePhaseRow::Value { value: 0.3 });
    touch(GesturePhaseRow::Release);
    x.s.stop().unwrap();
    idle_until(&x.s, "the ride landed", |_| {
        x.undo_label().as_deref() == Some("Write Automation")
    });
    x.settle();
}

#[test]
fn bypass_sidechain_and_automation_are_not_in_a_preset() {
    let w = world();
    for unit in UNITS {
        let x = w.song(unit);
        ride(&x);
        let resting = x.value();
        x.save("Bass").unwrap();
        let file = std::fs::read(w.only_file()).unwrap();
        assert!(!file.is_empty());

        x.s.set_bypass(x.slot, true).unwrap();
        let key = x.s.mixer().unwrap().strips.last().unwrap().id;
        let key = x.s.set_sidechain(x.slot, Some(key)).is_ok().then_some(key);
        let lanes = |x: &Song| {
            let doc = core_model::file::from_json(&x.s.debug_document_json()).unwrap();
            core_model::automation::automated_params(&doc, PluginInstanceId(x.slot))
        };
        let (insert, automated) = (x.insert(), lanes(&x));
        assert_eq!(insert, (true, key));
        assert!(automated.contains(&ParamId(unit.param)), "{unit:?}");
        x.load("Bass").unwrap();
        assert_eq!(x.insert(), insert, "{unit:?}");
        assert_eq!(lanes(&x), automated, "{unit:?}");
        x.settle();
        x.plays(resting);
        std::fs::remove_dir_all(w.folder()).unwrap();
    }
}

#[test]
fn a_factory_name_is_refused_in_any_capitals() {
    let w = world();
    let x = w.song(COMPRESSOR);
    let text = "\"Drum Smash\" is a factory preset. Choose another name.";
    refused(x.save("drum SMASH "), text);
    x.save("Bass").unwrap();
    let mark = x.mark("Bass");
    let work =
        x.s.preset_rename(x.slot, "Bass".into(), "DRUM smash".into(), mark);
    refused(finish(&x.s, work), text);
    assert_eq!(x.list().yours.len(), 1);
    // It is no factory preset of another plug-in.
    w.song(CLAP).save("Drum Smash").unwrap();
}

#[test]
fn factory_wins_without_from() {
    let w = world();
    let x = w.song(COMPRESSOR);
    // A file of that name came from elsewhere.
    x.turn(COMPRESSOR.lead);
    x.save("Mine").unwrap();
    let (mut file, _) = {
        let name = PresetName::new("Mine").unwrap();
        w.store().load(&COMPRESSOR.plugin(), &name, None).unwrap()
    };
    file.name = PresetName::new("Drum Smash").unwrap();
    w.store().save(&file, None).unwrap();

    let snap = x.load_from("drum smash", None).unwrap();
    assert_eq!(snap.undo_label.as_deref(), Some("Load Preset"));
    idle_until(&x.s, "the factory sound", |_| {
        (x.value() + 30.0).abs() < 1e-3
    });
    assert_eq!(x.shown(), factory("Drum Smash"));
    x.load_from("Drum Smash", Some(PresetFrom::Yours)).unwrap();
    x.plays(COMPRESSOR.lead);
    assert_eq!(x.shown(), yours("Drum Smash"));
    x.s.undo().unwrap();
    x.settle();
    assert_eq!(x.shown(), factory("Drum Smash"));
    refused(
        x.load_from("Mine", Some(PresetFrom::Factory)),
        "Compressor has no preset \"Mine\".",
    );
    x.load_from("Mine", None).unwrap();
    assert_eq!(x.shown(), yours("Mine"));
}

/// Values set by hand that are a factory preset's still show its name.
#[test]
fn factory_values_show_the_factory_name() {
    let w = world();
    let x = w.song(COMPRESSOR);
    x.load_from("Gentle Bus", None).unwrap();
    x.s.save().unwrap();
    x.s.close().unwrap();
    let x = w.open(COMPRESSOR, x.path.clone());
    assert_eq!(x.shown(), factory("Gentle Bus"));
    assert!(x.row().factory.contains(&"Gentle Bus".to_owned()));
}

#[test]
fn a_missing_plugin_has_a_reason_and_keeps_its_files() {
    let w = world();
    let gone = Unit {
        id: "vizdaw.test.not-there",
        name: "Gone Away",
        ..CLAP
    };
    let mark = w.write(gone, "Bass", b"settings");
    let s = Session::new_demo().unwrap();
    s.debug_set_trash_dir(Some(w.trash.path().to_string_lossy().into_owned()));
    let strip = s.mixer().unwrap().strips[0].id;
    s.add_insert(strip, None, gone.row()).unwrap();
    let slot = s.plugin_slots().unwrap()[0].id;
    idle_until(&s, "it failed", |s| {
        s.idle().unwrap();
        let slots = s.plugin_slots().unwrap();
        !matches!(slots[0].status, SlotStatus::Loading)
    });
    finish(&s, s.preset_list(slot)).unwrap();
    let row = s.plugin_presets(slot).unwrap();
    assert!(row.offered);
    let why = row.off_reason.unwrap();
    assert!(why.starts_with("Gone Away is not running"), "{why}");
    assert_eq!(row.yours[0].name, "Bass");
    refused(
        finish(&s, s.preset_load(slot, "Bass".into(), None, None)),
        &why,
    );
    refused(finish(&s, s.preset_save(slot, "New".into(), None)), &why);
    // Its files can still be put in order.
    let work = s.preset_rename(slot, "Bass".into(), "Low".into(), mark.to_hex());
    finish(&s, work).unwrap();
    assert_eq!(s.plugin_presets(slot).unwrap().yours[0].name, "Low");
}

/// The host's reason begins with "failed: ", which says it twice.
#[test]
fn a_plugin_that_did_not_load_says_why_once() {
    let w = world();
    let x = w.song(VST3);
    let path = x.path.clone();
    x.s.close().unwrap();
    drop(x);
    probe().set_mode(Vst3Mode::ComponentInitFails);
    let s = Session::open(path).unwrap();
    let slot = s.plugin_slots().unwrap()[0].id;
    idle_until(&s, "it failed", |s| {
        let slots = s.plugin_slots().unwrap();
        !matches!(slots[0].status, SlotStatus::Loading)
    });
    let why = s.plugin_presets(slot).unwrap().off_reason.unwrap();
    assert!(
        why.starts_with("Test Gain is not running: load failed: "),
        "{why}"
    );
}

#[test]
fn a_slot_whose_settings_were_refused_cannot_be_saved() {
    let w = world();
    let x = w.song(VST3);
    x.turn(VST3.bass);
    x.s.save().unwrap();
    let path = x.path.clone();
    x.s.close().unwrap();
    drop(x);
    probe().set_mode(Vst3Mode::ComponentStateRefused);
    let x = w.open(VST3, path);
    x.settle();
    probe().set_mode(Vst3Mode::Normal);
    refused(
        x.save("Bass"),
        "Test Gain did not take the settings this song has for it, so its sound cannot be saved as a preset.",
    );
    assert!(x.list().yours.is_empty());
}

#[test]
fn the_synth_and_the_looper_offer_nothing() {
    let _w = world();
    let s = Session::new_demo().unwrap();
    // The Built-in Synth is no plug-in slot.
    assert_eq!(
        s.plugin_presets(999).unwrap(),
        PluginPresetsRow::default(),
        "no slot"
    );
    assert!(s.preset_list(999).is_err());
    let looper = core_host::builtin::looper::looper_ref();
    let strip = s.mixer().unwrap().strips[0].id;
    let row = PluginRefRow {
        format: looper.format.into(),
        id: looper.id,
        name: looper.name,
        vendor: looper.vendor,
        version: looper.version,
    };
    s.add_insert(strip, None, row).unwrap();
    let slot = s.plugin_slots().unwrap()[0].id;
    let row = s.plugin_presets(slot).unwrap();
    assert!(!row.offered && row.off_reason.is_none(), "{row:?}");
    assert!(s.preset_save(slot, "Bass".into(), None).is_err());
}

#[test]
fn a_large_preset_says_what_undo_lost() {
    let w = world();
    for unit in UNITS {
        let x = w.song(unit);
        let names = ["1", "2", "3", "4", "5"];
        let step = (unit.lead - unit.bass) / 5.0;
        for (i, n) in names.iter().enumerate() {
            x.turn(unit.bass + step * i as f64);
            x.save(n).unwrap();
        }
        for n in &names[..4] {
            let snap = x.load(n).unwrap();
            assert!(snap.edit_notes.is_empty(), "{:?}", snap.edit_notes);
        }
        let steps = |x: &Song| {
            let mut n = 0;
            while x.undo_label().is_some() {
                x.s.undo().unwrap();
                n += 1;
            }
            for _ in 0..n {
                x.s.redo().unwrap();
            }
            x.settle();
            n
        };
        let before = steps(&x);
        let name = PresetName::new("1").unwrap();
        let (file, _) = w.store().load(&unit.plugin(), &name, None).unwrap();
        x.s.debug_blob_budget(file.state.len() as u64 * 5 / 2);
        let snap = x.load("5").unwrap();
        let after = steps(&x);
        let dropped = before + 1 - after;
        assert!(dropped > 1, "{unit:?}: {before} {after}");
        let text = format!("This preset is large: the {dropped} oldest undo steps were dropped.");
        assert_eq!(snap.edit_notes, [text], "{unit:?}");

        // Steps that went before the load are not the preset's.
        x.s.debug_blob_budget(u64::MAX);
        x.load("4").unwrap();
        x.load("3").unwrap();
        x.s.debug_blob_budget(file.state.len() as u64 * 3 / 2);
        x.turn(unit.lead);
        let before = steps(&x);
        let snap = x.load("2").unwrap();
        let dropped = before + 1 - steps(&x);
        let text = match dropped {
            0 => panic!("{unit:?}: nothing dropped"),
            1 => "This preset is large: the oldest undo step was dropped.".to_owned(),
            n => format!("This preset is large: the {n} oldest undo steps were dropped."),
        };
        assert_eq!(snap.edit_notes, [text], "{unit:?}");
    }
}

static SEEN: Mutex<(Option<PathBuf>, Vec<String>)> = Mutex::new((None, Vec::new()));

fn markers(support: &std::path::Path) -> String {
    let files = std::fs::read_dir(support.join("open-projects")).unwrap();
    let texts = files.flatten().map(|e| std::fs::read_to_string(e.path()));
    texts.flatten().collect()
}

fn look() {
    let mut seen = SEEN.lock().unwrap();
    let text = markers(seen.0.as_ref().unwrap());
    seen.1.push(text);
}

#[test]
fn the_crash_marker_names_the_plugin_while_a_preset_loads() {
    let w = world();
    for unit in UNITS {
        let x = w.song(unit);
        x.save("Bass").unwrap();
        x.turn(unit.lead);
        assert!(!markers(w.support.path()).contains(unit.id));
        *SEEN.lock().unwrap() = (Some(w.support.path().to_path_buf()), Vec::new());
        set_before_sync_hook(Some(look));
        x.load("Bass").unwrap();
        set_before_sync_hook(None);
        let seen = std::mem::take(&mut SEEN.lock().unwrap().1);
        assert!(seen[0].contains(unit.id), "{unit:?}: {seen:?}");
        assert!(!markers(w.support.path()).contains(unit.id), "{unit:?}");
        x.s.close().unwrap();
    }
}

#[test]
fn a_refused_preset_changes_nothing() {
    let w = world();
    // Test Gain reads no other state; the VST3 one no gain over 1.
    for (unit, state) in [
        (COMPRESSOR, b"nonsense".to_vec()),
        (CLAP, b"nonsense".to_vec()),
        (VST3, 7.0f64.to_le_bytes().to_vec()),
    ] {
        let x = w.song(unit);
        x.turn(unit.lead);
        let label = x.undo_label();
        w.write(unit, "Bass", &state);
        let text = format!(
            "{} refused the preset \"Bass\". Its sound is as it was.",
            unit.name
        );
        refused(x.load("Bass"), &text);
        assert!(!markers(w.support.path()).contains(unit.id), "{unit:?}");
        x.settle();
        x.plays(unit.lead);
        assert_eq!(x.undo_label(), label);
        assert_eq!(x.shown(), None);
    }
}

#[test]
fn a_plugin_that_takes_nothing_back_is_restarted_with_its_sound() {
    let w = world();
    for unit in [CLAP, VST3] {
        let x = w.song(unit);
        x.turn(unit.lead);
        x.save("Lead").unwrap();
        let label = x.undo_label();
        if unit.id == CLAP.id {
            w.write(unit, "Bass", test_plugins::STATE_JAMS);
        } else {
            w.write(unit, "Bass", b"nonsense");
            probe().set_mode(Vst3Mode::ComponentStateRefused);
        }
        let r = x.load("Bass");
        probe().set_mode(Vst3Mode::Normal);
        let text = format!(
            "{} refused the preset \"Bass\" and was restarted with the sound it had.",
            unit.name
        );
        refused(r, &text);
        until_live(&x.s, x.slot);
        x.settle();
        x.plays(unit.lead);
        assert_eq!(x.undo_label(), label, "no step");
        assert_eq!(x.shown(), yours("Lead"), "{unit:?}");
    }
}

#[test]
fn a_damaged_file_changes_nothing() {
    let w = world();
    for unit in UNITS {
        let x = w.song(unit);
        x.turn(unit.bass);
        x.save("Bass").unwrap();
        x.turn(unit.lead);
        let path = w.only_file();
        let whole = std::fs::read(&path).unwrap();
        // The last byte of the settings, before the 32 of the checksum.
        let mut hurt = whole.clone();
        let at = hurt.len() - 33;
        hurt[at] ^= 0xFF;
        std::fs::write(&path, &hurt).unwrap();
        refused(
            x.load("Bass"),
            "The preset \"Bass\" is damaged. Nothing was changed.",
        );
        x.plays(unit.lead);
        // Not even its beginning can be read.
        std::fs::write(&path, &whole[20..]).unwrap();
        refused(
            x.load("Bass"),
            "The preset \"Bass\" is damaged. Nothing was changed.",
        );
        std::fs::remove_dir_all(w.folder()).unwrap();
    }
}

#[test]
fn a_plugin_that_cannot_give_its_settings() {
    let w = world();
    let bank = Unit {
        id: "vizdaw.test.bank",
        name: "Test Bank",
        ..CLAP
    };
    let x = w.song(bank);
    let text = "Test Bank cannot give its settings, so presets do not work with it.";
    refused(x.save("Bass"), text);
    w.write(bank, "Bass", b"any");
    refused(x.load("Bass"), text);
}

#[test]
fn a_taken_name_needs_the_mark_of_the_old_one() {
    let w = world();
    for unit in UNITS {
        let x = w.song(unit);
        x.turn(unit.bass);
        x.save("Bass").unwrap();
        x.turn(unit.lead);
        let text = format!("You already have a {} preset named \"BASS\".", unit.name);
        refused(x.save("BASS"), &text);
        assert_eq!(x.shown(), None);
        // The list is fresh: the mark to say yes with.
        let mark = x.row().yours[0].mark.clone();
        x.save_over("BASS", Some(mark.clone())).unwrap();
        assert_eq!(x.shown(), yours("BASS"));
        assert_eq!(x.row().yours.len(), 1);
        // The old sound is not "Bass" any more.
        x.s.undo().unwrap();
        x.settle();
        assert_eq!(x.shown(), None, "{unit:?}");
        x.load("Bass").unwrap();
        x.plays(unit.lead);
        // The old mark is no yes to another replacement.
        assert!(said(x.save_over("Bass", Some(mark))).contains("was changed"));
        assert!(
            x.s.preset_save(x.slot, "Bass".into(), Some("no".into()))
                .is_err()
        );
    }
    assert!(std::fs::read_dir(w.trash.path()).unwrap().count() >= 3);
}

#[test]
fn rename_and_delete_follow_in_the_shown_name() {
    let w = world();
    let x = w.song(CLAP);
    x.save("Bass").unwrap();
    x.save("Other").unwrap();
    assert_eq!(x.shown(), yours("Other"));
    let mark = x.mark("Other");
    let to = |to: &str| {
        x.s.preset_rename(x.slot, "Other".into(), to.into(), mark.clone())
    };
    refused(
        finish(&x.s, to("bass")),
        "You already have a Test Gain preset named \"bass\".",
    );
    finish(&x.s, to("Low")).unwrap();
    assert_eq!(x.shown(), yours("Low"));
    assert_eq!(x.row().yours.len(), 2);
    let mark = x.mark("Low");
    let work = x.s.preset_delete(x.slot, "Low".into(), mark);
    finish(&x.s, work).unwrap();
    assert_eq!(x.shown(), None);
    assert_eq!(x.row().yours.len(), 1);
    // A rename left the old file there.
    assert_eq!(std::fs::read_dir(w.trash.path()).unwrap().count(), 2);
    refused(x.load("Low"), "Test Gain has no preset \"Low\".");
}

/// While the files were read the slot changed hands, or went.
#[test]
fn a_slot_that_changed_meanwhile_gets_nothing() {
    let w = world();
    let x = w.song(CLAP);
    x.save("Bass").unwrap();
    let begin = || {
        x.s.preset_load(x.slot, "Bass".into(), None, None)
            .unwrap()
            .run()
    };
    let (first, second) = (begin(), begin());
    x.turn(CLAP.lead);
    // Another song's session, with another plug-in in the slot of that id.
    let other = w.song(COMPRESSOR);
    assert_eq!(other.slot, x.slot);
    let text = "The plug-in the preset \"Bass\" was for is gone. Nothing was changed.";
    refused(other.s.preset_finish(first), text);
    x.s.remove_insert(x.slot).unwrap();
    refused(x.s.preset_finish(second), text);
}

/// The user's own turn lands before the load, and an open edit waits.
#[test]
fn a_load_waits_for_an_open_edit() {
    let w = world();
    let x = w.song(CLAP);
    x.turn(CLAP.bass);
    x.save("Bass").unwrap();
    x.turn(CLAP.lead);
    let work = x.s.preset_load(x.slot, "Bass".into(), None, None).unwrap();
    let done = work.run();
    x.s.begin_edit("Drag".into()).unwrap();
    let r = x.s.preset_finish(done);
    assert!(matches!(r, Err(VizError::Busy { .. })), "{r:?}");
    x.s.abort_edit().unwrap();
    x.plays(CLAP.lead);
    x.load("Bass").unwrap();
    x.plays(CLAP.bass);
}

/// Undo of a Co-Producer request, which is one step, shows the preset of the
/// sound it comes back to: none when that sound had none, whatever the
/// request loaded or saved before its last load.
#[test]
fn undo_of_a_co_producer_request_shows_the_preset_before_it() {
    let w = world();
    for unit in UNITS {
        for case in ["two loads", "knob, save, load", "load", "rename, load"] {
            let x = w.song(unit);
            let name = |n: &str| format!("{n} {case}");
            let (lead, bass) = (name("Lead"), name("Bass"));
            x.turn(unit.bass);
            x.save(&bass).unwrap();
            // Whether the song has a preset before the request.
            let named = matches!(case, "load" | "rename, load");
            let mut before = unit.lead;
            if named {
                // Its value is beside the state: the request stores it in
                // other bytes.
                let from = PresetName::new(&bass).unwrap();
                let (mut file, _) = w.store().load(&unit.plugin(), &from, None).unwrap();
                file.name = PresetName::new(&lead).unwrap();
                file.params = BTreeMap::from([(ParamId(unit.param), unit.lead)]);
                w.store().save(&file, None).unwrap();
                x.load(&lead).unwrap();
                x.comes_to_play(unit.lead);
            } else {
                x.turn(unit.lead);
                if case == "two loads" {
                    x.save(&lead).unwrap();
                }
                before += (unit.bass - unit.lead) / 4.0;
                x.turn(before);
            }
            x.settle();
            let shows = if named { yours(&lead) } else { None };
            assert_eq!(x.shown(), shows, "{unit:?} {case}");
            x.s.co_producer_begin("a bass".into()).unwrap();
            x.s.co_producer_enter("2026-12-31 10-00".into()).unwrap();
            match case {
                "two loads" => {
                    x.load(&lead).unwrap();
                }
                "knob, save, load" => {
                    x.turn(unit.lead);
                    x.save(&lead).unwrap();
                }
                "rename, load" => {
                    let seq = x.s.snapshot().unwrap().sequences[0].id;
                    x.s.rename_sequence(seq, "Renamed".into()).unwrap();
                }
                _ => {}
            }
            x.load(&bass).unwrap();
            x.s.co_producer_leave();
            assert!(x.s.co_producer_end().unwrap().is_some());
            for _ in 0..2 {
                x.s.undo().unwrap();
                x.comes_to_play(before);
                x.settle();
                assert_eq!(x.shown(), shows, "{unit:?} {case}: Undo");
                x.s.redo().unwrap();
                x.comes_to_play(unit.bass);
                x.settle();
                assert_eq!(x.shown(), yours(&bass), "{unit:?} {case}: Redo");
            }
        }
    }
}

/// A lock leaves the mixer free: presets of a plug-in on a locked track's
/// channel load, save, get another name and go, also through Co-Producer, which
/// needs no unlock for them.
#[test]
fn a_locked_track_keeps_no_preset_out() {
    use vizdaw_ffi::co_producer::PlannedRow;
    use vizdaw_ffi::co_producer_fixture::{int, text};
    use vizdaw_ffi::{EditCommand, LaneEdit};
    let w = world();
    for unit in UNITS {
        let x = w.song(unit);
        for q in x.s.snapshot().unwrap().sequences {
            let lanes: Vec<u64> = x.s.lanes(q.id).unwrap().iter().map(|l| l.id).collect();
            if lanes.is_empty() {
                continue;
            }
            let edit = LaneEdit::SetLocked {
                seq: q.id,
                lanes,
                locked: true,
            };
            x.s.edit(EditCommand::Lane { edit }, None).unwrap();
        }
        let name = |n: &str| format!("{n} {:?}", unit.format);
        let (bass, lead) = (name("Bass"), name("Lead"));
        x.turn(unit.bass);
        x.save(&bass).unwrap();
        x.turn(unit.lead);
        x.load(&bass).unwrap();
        x.comes_to_play(unit.bass);
        x.turn(unit.lead);
        let plan = vec![PlannedRow {
            id: "mixer.load_preset".into(),
            args: vec![
                int("slot", x.slot),
                text("preset", &bass),
                text("from", "yours"),
            ],
        }];
        x.s.co_producer_begin("a bass".into()).unwrap();
        let p = x.s.co_producer_preview(plan).unwrap();
        assert!(!p.always_asks, "{unit:?}: {:?}", p.items);
        assert_eq!(p.items.len(), 1, "{unit:?}: {:?}", p.items);
        assert!(!p.items[0].change.contains("lock"), "{:?}", p.items);
        x.s.co_producer_end().unwrap();
        let mark = x.mark(&bass);
        finish(
            &x.s,
            x.s.preset_rename(x.slot, bass.clone(), lead.clone(), mark),
        )
        .unwrap();
        let mark = x.mark(&lead);
        finish(&x.s, x.s.preset_delete(x.slot, lead, mark)).unwrap();
        assert!(x.list().yours.is_empty(), "{unit:?}");
    }
    let x = w.song(COMPRESSOR);
    x.load_from("Vocal", Some(PresetFrom::Factory)).unwrap();
    assert_eq!(x.shown(), factory("Vocal"));
}

/// While Co-Producer has a request open, a load is the composer's own step.
#[test]
fn a_load_during_a_co_producer_request_is_the_composers() {
    let w = world();
    let x = w.song(CLAP);
    x.turn(CLAP.bass);
    x.save("Bass").unwrap();
    x.turn(CLAP.lead);
    x.s.co_producer_begin("a bass".into()).unwrap();
    let snap = x.load("Bass").unwrap();
    assert_eq!(snap.undo_label.as_deref(), Some("Load Preset"));
    x.plays(CLAP.bass);
    assert_eq!(x.s.co_producer_end().unwrap(), None);
    x.s.undo().unwrap();
    idle_until(&x.s, "the old sound", |_| {
        (x.value() - CLAP.lead).abs() < 1e-3
    });
}

/// A step of a plan may make its plug-in change more of its own values.
/// That is the plan's doing, and a factory preset elsewhere still loads.
#[test]
fn a_factory_preset_loads_after_a_plugin_changed_itself_in_the_plan() {
    use vizdaw_ffi::control::{ControlArg, ControlValue};
    let int = |name: &str, value: u64| ControlArg {
        name: name.into(),
        value: ControlValue::Int {
            value: value as i64,
        },
    };
    let text = |name: &str, value: &str| ControlArg {
        name: name.into(),
        value: ControlValue::Text {
            value: value.into(),
        },
    };
    let w = world();
    for playing in [true, false] {
        let x = w.song(CLAP);
        x.s.add_insert(x.strip, None, COMPRESSOR.row()).unwrap();
        let slots = x.s.plugin_slots().unwrap();
        let comp = slots.iter().find(|p| p.plugin.id == "compressor");
        let comp = comp.unwrap().id;
        until_live(&x.s, comp);
        if !playing {
            x.s.stop().unwrap();
        }
        x.settle();
        x.s.co_producer_begin("a bass".into()).unwrap();
        x.s.co_producer_enter("2026-11-17 10-00".into()).unwrap();
        let run = |id: &str, args: Vec<ControlArg>| x.s.run_mixer(id.into(), args);
        run(
            "mixer.set_param",
            vec![int("slot", x.slot), int("param", 0), text("value", "0.7")],
        )
        .unwrap();
        // What the plug-in does of its own because of that step.
        let own = u64::from(test_plugins::PARAM_SELF_PRESET);
        x.s.set_param(x.slot, own, CLAP.lead).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let loaded = run(
            "mixer.load_preset",
            vec![int("slot", comp), text("preset", "Gentle Bus")],
        );
        x.s.co_producer_leave();
        loaded.unwrap_or_else(|e| panic!("playing {playing}: {e}"));
        let now = x.s.plugin_presets(comp).unwrap().current;
        assert_eq!(now, factory("Gentle Bus"), "playing {playing}");
    }
}

/// A save stores what the plug-in holds in the song. That is no change to
/// tell: the notes have the new preset alone.
#[test]
fn the_notes_of_a_co_producer_save_have_the_preset_alone() {
    let w = world();
    let x = w.song(CLAP);
    x.s.co_producer_begin("a bass".into()).unwrap();
    let call = |f: &dyn Fn()| {
        x.s.co_producer_enter("2026-11-17 10-00".into()).unwrap();
        f();
        x.s.co_producer_leave();
    };
    // The first call saves a copy, which stores the settings too.
    call(&|| {});
    x.turn(CLAP.bass);
    let state = || {
        let doc = core_model::file::from_json(&x.s.debug_document_json()).unwrap();
        let slot = core_model::ids::PluginInstanceId(x.slot);
        doc.plugin_slot(slot).unwrap().state
    };
    let before = state();
    call(&|| {
        x.save("Bass").unwrap();
    });
    assert_ne!(state(), before, "the song has the settings");
    x.s.co_producer_end().unwrap();
    let text = x.s.co_producer_notes().unwrap().text;
    assert!(
        text.contains("- Added: Test Gain preset \"Bass\": added\n"),
        "{text}"
    );
    assert!(!text.contains("- Changed"), "{text}");
}

#[test]
fn a_parameter_in_the_song_only_goes_into_the_preset() {
    let w = world();
    for unit in UNITS {
        let x = w.song(unit);
        x.turn(unit.bass);
        assert!(!x.slot_params().is_empty(), "the overlay has it");
        x.save("Bass").unwrap();
        let other = w.song(unit);
        other.load("Bass").unwrap();
        other.plays(unit.bass);
    }
}

#[test]
fn names_that_cannot_be() {
    let w = world();
    let x = w.song(CLAP);
    refused(x.save("  "), "Give the preset a name.");
    refused(
        x.save(&"x".repeat(5000)),
        "The name of a preset has at most 100 characters.",
    );
    assert!(x.list().yours.is_empty());
}

/// `file` as a newer version would write it.
fn newer(mut file: Vec<u8>) -> Vec<u8> {
    let at = file.windows(11).position(|w| w == b"\"version\":1");
    file[at.unwrap() + 10] = b'2';
    let body = file.len() - 32;
    let sum = blake3::hash(&file[..body]);
    file[body..].copy_from_slice(sum.as_bytes());
    file
}

/// A newer VizDAW wrote over it since it was listed.
#[test]
fn a_newer_file_says_so() {
    let w = world();
    for unit in UNITS {
        let x = w.song(unit);
        x.save("Bass").unwrap();
        let path = w.only_file();
        let name = PresetName::new("Bass").unwrap();
        let (file, _) = w.store().load(&unit.plugin(), &name, None).unwrap();
        std::fs::write(&path, newer(encode(&file).unwrap())).unwrap();
        refused(
            x.load("Bass"),
            "The preset \"Bass\" was made by a newer VizDAW. Nothing was changed.",
        );
        std::fs::remove_dir_all(w.folder()).unwrap();
    }
}

/// The user picks a patch in the plug-in's window, and the plug-in only
/// says that something changed.
fn pick(x: &Song, memo: u64) {
    probe().pick_memo(memo);
    probe().edit(Vst3Edit::Dirty(true));
    x.settle();
}

/// The patch the plug-in was given last.
fn patch() -> u64 {
    probe().counters().last_memo
}

#[test]
fn a_change_between_the_parts_of_a_save_takes_the_name_away() {
    let w = world();
    let x = w.song(VST3);
    x.settle();
    let done = x.s.preset_save(x.slot, "Bass".into(), None).unwrap().run();
    pick(&x, 77);
    x.s.preset_finish(done).unwrap();
    x.settle();
    assert_eq!(x.shown(), None, "it plays another patch");
    x.s.save().unwrap();
    x.settle();
    assert_eq!(x.shown(), None, "the song has the other patch");
}

/// Between the parts, the song is saved, and the plug-in gives other bytes
/// though nothing changed.
#[test]
fn the_name_follows_a_song_save_between_the_parts() {
    let w = world();
    let x = w.song(VST3);
    x.settle();
    let done = x.s.preset_save(x.slot, "Bass".into(), None).unwrap().run();
    probe().pick_memo(77);
    x.s.save().unwrap();
    x.s.preset_finish(done).unwrap();
    x.settle();
    assert_eq!(x.shown(), yours("Bass"));
}

#[test]
fn undo_of_another_step_does_not_give_the_old_patch_the_name() {
    let w = world();
    let x = w.song(VST3);
    x.s.save().unwrap();
    x.settle();
    x.s.set_bypass(x.slot, true).unwrap();
    pick(&x, 77);
    let label = x.undo_label();
    x.save("Bass").unwrap();
    assert_eq!(x.undo_label(), label, "no step");
    x.settle();
    x.s.save().unwrap();
    x.settle();
    assert_eq!(x.shown(), yours("Bass"));
    x.s.undo().unwrap();
    x.settle();
    assert_eq!((patch(), x.shown()), (0, None), "the old patch");
    x.s.redo().unwrap();
    x.settle();
    assert_eq!((patch(), x.shown()), (77, yours("Bass")));
}

/// The plug-in plays the preset already, by a patch it only reported, so
/// the load changes nothing in it. The song has another patch: it gets this
/// one, without a step, and the name belongs to this one alone.
#[test]
fn a_load_of_what_plays_names_the_sound_and_not_the_song_before_it() {
    let w = world();
    let x = w.song(VST3);
    pick(&x, 77);
    x.save("Bass").unwrap();
    pick(&x, 5);
    x.s.save().unwrap();
    x.settle();
    x.s.set_bypass(x.slot, true).unwrap();
    pick(&x, 77);
    let label = x.undo_label();
    x.load("Bass").unwrap();
    assert_eq!(x.undo_label(), label, "no step");
    let told = x.s.idle().unwrap().snapshot;
    assert!(told.is_some_and(|s| s.dirty), "the title shows Edited");
    x.settle();
    assert_eq!(x.shown(), yours("Bass"));
    x.s.save().unwrap();
    x.settle();
    assert_eq!(x.shown(), yours("Bass"));
    x.s.undo().unwrap();
    x.settle();
    assert_eq!((patch(), x.shown()), (5, None), "patch 5 is not Bass");
    x.s.redo().unwrap();
    x.settle();
    assert_eq!((patch(), x.shown()), (77, yours("Bass")));
}

#[test]
fn a_save_waits_for_a_control_that_is_held() {
    let w = world();
    for unit in UNITS {
        let x = w.song(unit);
        x.turn(unit.lead);
        x.s.set_param(x.slot, unit.param, unit.bass).unwrap();
        idle_until(&x.s, "it has the value", |_| {
            (x.value() - unit.bass).abs() < 1e-3
        });
        let r = x.save("Bass");
        assert!(matches!(r, Err(VizError::Busy { .. })), "{unit:?}: {r:?}");
        assert!(x.list().yours.is_empty(), "{unit:?}");
        let id = unit.param;
        x.s.commit_params(
            x.slot,
            vec![ParamValue {
                id,
                value: unit.bass,
            }],
        )
        .unwrap();
        x.save("Bass").unwrap();
        x.settle();
        assert_eq!(x.shown(), yours("Bass"), "{unit:?}");
        x.s.undo().unwrap();
        idle_until(&x.s, "the old value", |_| {
            (x.value() - unit.lead).abs() < 1e-3
        });
        x.settle();
        assert_eq!(x.shown(), None, "{unit:?}");
        std::fs::remove_dir_all(w.folder()).unwrap();
    }
}

/// The same for a control in the plug-in's own window; and a load.
#[test]
fn a_control_held_in_the_plugins_window_keeps_a_save_and_a_load_out() {
    let w = world();
    let x = w.song(VST3);
    x.turn(VST3.bass);
    x.save("Bass").unwrap();
    x.turn(VST3.lead);
    let work = x.s.preset_load(x.slot, "Bass".into(), None, None);
    let done = work.unwrap().run();
    let p = test_plugins::VST3_PARAM_GAIN;
    probe().edit(Vst3Edit::Begin(p));
    // -42 dB; this plug-in moves when it is let go.
    probe().edit(Vst3Edit::Perform(p, 0.25));
    x.settle();
    for r in [x.s.preset_finish(done), x.save("Held")] {
        assert!(matches!(r, Err(VizError::Busy { .. })), "{r:?}");
    }
    x.plays(VST3.lead);
    probe().edit(Vst3Edit::End(p));
    // Let go just now: its step comes first.
    x.load("Bass").unwrap();
    x.plays(VST3.bass);
    x.s.undo().unwrap();
    x.settle();
    x.plays(-42.0);
    x.s.undo().unwrap();
    x.settle();
    x.plays(VST3.lead);
}

/// Another open song, or another running copy, changes the preset: the
/// name goes with the next list.
#[test]
fn a_preset_changed_elsewhere_is_no_longer_shown() {
    let w = world();
    for unit in UNITS {
        let x = w.song(unit);
        let file = |name: &str, value| {
            let state = w
                .store()
                .load(&unit.plugin(), &PresetName::new("Bass").unwrap(), None);
            PresetFile {
                name: PresetName::new(name).unwrap(),
                plugin: unit.plugin(),
                state: state.unwrap().0.state,
                params: BTreeMap::from([(ParamId(unit.param), value)]),
            }
        };
        let mark = |name: &str| FileMark::from_hex(&x.mark(name)).unwrap();
        x.turn(unit.bass);
        x.save("Bass").unwrap();
        // Another preset is no matter.
        w.store().save(&file("Other", unit.lead), None).unwrap();
        x.list();
        assert_eq!(x.shown(), yours("Bass"), "{unit:?}");
        // Replaced.
        w.store()
            .save(&file("Bass", unit.lead), Some(mark("Bass")))
            .unwrap();
        assert_eq!(x.shown(), yours("Bass"), "{unit:?}: it has not heard");
        x.list();
        assert_eq!(x.shown(), None, "{unit:?}");
        std::fs::remove_dir_all(w.folder()).unwrap();
    }
}

#[test]
fn a_list_that_lacks_the_preset_takes_the_name_away() {
    let w = world();
    let x = w.song(CLAP);
    let plugin = CLAP.plugin();
    let name = |n: &str| PresetName::new(n).unwrap();
    // Renamed.
    x.save("Bass").unwrap();
    let mark = FileMark::from_hex(&x.mark("Bass")).unwrap();
    w.store()
        .rename(&plugin, &name("Bass"), &name("Low"), mark)
        .unwrap();
    assert_eq!(x.shown(), yours("Bass"), "it has not heard");
    x.list();
    assert_eq!(x.shown(), None);
    // Deleted.
    x.load("Low").unwrap();
    assert_eq!(x.shown(), yours("Low"));
    let mark = FileMark::from_hex(&x.mark("Low")).unwrap();
    w.store().delete(&plugin, &name("Low"), mark).unwrap();
    // A list that is not whole does not say that it is gone.
    let hurt = w.store().folder(Some(&plugin)).unwrap().join("x.vizpreset");
    std::fs::write(&hurt, b"nothing").unwrap();
    assert_eq!(x.list().unreadable, 1);
    assert_eq!(x.shown(), yours("Low"));
    std::fs::remove_file(&hurt).unwrap();
    x.list();
    assert_eq!(x.shown(), None);
}

/// A rename here keeps the name through the next list.
#[test]
fn a_renamed_preset_is_still_shown_after_a_list() {
    let w = world();
    let x = w.song(CLAP);
    x.save("Bass").unwrap();
    let mark = x.mark("Bass");
    let work = x.s.preset_rename(x.slot, "Bass".into(), "Low".into(), mark);
    finish(&x.s, work).unwrap();
    x.list();
    assert_eq!(x.shown(), yours("Low"));
}

#[test]
fn the_newest_list_wins() {
    let w = world();
    let x = w.song(CLAP);
    let old = x.s.preset_list(x.slot).unwrap().run();
    x.save("Bass").unwrap();
    x.s.preset_finish(old).unwrap();
    assert_eq!(x.row().yours.len(), 1);
    assert_eq!(x.shown(), yours("Bass"));
}

/// The automated parameter has one value in the song and another in the
/// preset; what plays while stopped is its lane's, also after Undo.
#[test]
fn an_automated_parameter_takes_the_presets_value_under_its_lane() {
    let w = world();
    for unit in UNITS {
        let x = w.song(unit);
        x.turn(unit.bass);
        x.save("Bass").unwrap();
        x.turn(unit.lead);
        ride(&x);
        let lane = x.value();
        assert!((lane - unit.lead).abs() > 1e-3, "{unit:?}");
        let id = ParamId(unit.param);
        let rests = |v: f64| {
            x.settle();
            let now = x.slot_params()[&id];
            assert!((now - v).abs() < 1e-3, "{unit:?}: rests at {now}, not {v}");
            x.comes_to_play(lane);
        };
        x.load("Bass").unwrap();
        rests(unit.bass);
        assert_eq!(x.shown(), yours("Bass"), "{unit:?}");
        x.s.undo().unwrap();
        rests(unit.lead);
        x.s.redo().unwrap();
        rests(unit.bass);
        std::fs::remove_dir_all(w.folder()).unwrap();
    }
}

/// The song's settings are stored again, in other bytes: the preset's
/// values go from beside the state into it.
#[test]
fn the_name_stays_when_the_settings_are_stored_again() {
    use vizdaw_ffi::catalog::{CatalogConfig, PluginCatalog, PluginKey};
    let w = world();
    let dir = w.songs.path().join("catalog");
    std::fs::create_dir(&dir).unwrap();
    let catalog = PluginCatalog::open(CatalogConfig {
        path: dir.join("plugins.json").to_string_lossy().into_owned(),
        scanner: test_plugins::scanner().to_string_lossy().into_owned(),
        clap_dirs: vec![],
        include_au: false,
        timeout_ms: None,
        include_vst3: false,
        vst3_dirs: vec![],
    })
    .unwrap();
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    vizdaw_ffi::catalog::add_test_vst3_bundle(&test_plugins::vst3_bundle()).unwrap();
    // A song of its own each time: a plug-in that loads again brings an
    // autosave, which stores them too.
    let check = |unit: Unit, what: &str, store: &dyn Fn(&Song)| {
        let x = w.song(unit);
        x.turn(unit.bass);
        x.save("Bass").unwrap();
        let bass = PresetName::new("Bass").unwrap();
        let (mut file, _) = w.store().load(&unit.plugin(), &bass, None).unwrap();
        file.name = PresetName::new("Over").unwrap();
        file.params = BTreeMap::from([(ParamId(unit.param), unit.lead)]);
        w.store().save(&file, None).unwrap();
        x.load("Over").unwrap();
        x.comes_to_play(unit.lead);
        x.settle();
        assert_eq!(x.shown(), yours("Over"), "{unit:?}");
        assert_eq!(x.slot_params().len(), 1, "{unit:?}: beside the state");
        store(&x);
        assert!(
            x.slot_params().is_empty(),
            "{unit:?}: {what} stored nothing"
        );
        until_live(&x.s, x.slot);
        x.settle();
        assert_eq!(x.shown(), yours("Over"), "{unit:?}: {what}");
        std::fs::remove_dir_all(w.folder()).unwrap();
    };
    for unit in UNITS {
        check(unit, "a removal and Undo", &|x| {
            x.s.remove_insert(x.slot).unwrap();
            x.s.undo().unwrap();
        });
        check(unit, "an export", &|x| {
            let songs = x.s.snapshot().unwrap().sequences;
            x.s.export_dawproject_check(vizdaw_ffi::DawprojectExportRequestRow {
                seq: songs.iter().find(|q| q.name == "Song").unwrap().id,
                path: dir.join("x.dawproject").to_string_lossy().into_owned(),
                replace: false,
                region_gain: vizdaw_ffi::dawproject::RegionGainRow::LeaveOut,
                blocks: vizdaw_ffi::blocks::BlockRule::FixedBars { bars: 1 },
            })
            .unwrap();
        });
        if unit.format == PluginFormatTag::Builtin {
            continue;
        }
        check(unit, "off and on", &|x| {
            let key = || PluginKey {
                format: unit.format,
                id: unit.id.into(),
            };
            catalog.set_enabled(key(), false).unwrap();
            x.settle();
            assert!(x.row().off_reason.is_some());
            catalog.set_enabled(key(), true).unwrap();
        });
    }
}

/// A plug-in may run the app's own events inside a call.
#[test]
fn inside_a_plugins_call_all_preset_calls_are_busy() {
    let w = world();
    let x = w.song(CLAP);
    x.save("Bass").unwrap();
    let mark = x.mark("Bass");
    let done = x.s.preset_list(x.slot).unwrap().run();
    let bass = || "Bass".to_owned();
    vizdaw_ffi::plugins::with(0, |_| {
        let s = &x.s;
        let works = [
            s.preset_list(x.slot),
            s.preset_load(x.slot, bass(), None, None),
            s.preset_save(x.slot, bass(), None),
            s.preset_rename(x.slot, bass(), "Low".into(), mark.clone()),
            s.preset_delete(x.slot, bass(), mark.clone()),
        ];
        for (i, r) in works.into_iter().enumerate() {
            assert!(matches!(r, Err(VizError::Busy { .. })), "{i}: {r:?}");
        }
        let r = s.preset_finish(done);
        assert!(matches!(r, Err(VizError::Busy { .. })), "{r:?}");
        assert!(matches!(
            s.plugin_presets(x.slot),
            Err(VizError::Busy { .. })
        ));
    })
    .unwrap();
}

#[test]
fn a_closed_song_takes_no_preset() {
    let w = world();
    let x = w.song(COMPRESSOR);
    x.save("Bass").unwrap();
    x.turn(COMPRESSOR.lead);
    let begin = |name: &str| {
        let work = x.s.preset_load(x.slot, name.into(), None, None);
        work.unwrap().run()
    };
    let loads = [("Bass", begin("Bass")), ("Drum Smash", begin("Drum Smash"))];
    x.s.close().unwrap();
    for (name, done) in loads {
        let text =
            format!("The song the preset \"{name}\" was for is closed. Nothing was changed.");
        refused(x.s.preset_finish(done), &text);
    }
}

#[test]
fn a_preset_that_is_not_there_makes_no_folder() {
    let w = world();
    let x = w.song(CLAP);
    refused(x.load("Bass"), "Test Gain has no preset \"Bass\".");
    let folder = vizdaw_ffi::presets::folder_name(&CLAP.plugin());
    assert!(!w.folder().join("clap").join(folder).exists());
}
