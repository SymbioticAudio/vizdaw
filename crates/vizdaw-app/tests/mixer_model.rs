//! The mixer model: Swift `MixerModelTests` (the parts this slice ports),
//! `StoreMixerTests` and the mixer-on-demand tests.

mod support;

use std::sync::Arc;
use std::time::{Duration, Instant};

use support::{FakeSession, dest_row, mixer_fake, strip_row};
use vizdaw_app::DocumentModel;
use vizdaw_app::mixer::{MIXER_UNAVAILABLE, MixerModel, MixerPlacement};
use vizdaw_app::store::DocumentStore;
use vizdaw_ffi::VizError;
use vizdaw_ffi::automation::AutomationModeRow;
use vizdaw_ffi::events::AutomationTargetRow as T;
use vizdaw_ffi::mixer::{StripKindRow, SwatchRow, VcaRow};

fn make_with(f: FakeSession) -> (Arc<FakeSession>, DocumentModel) {
    let f = Arc::new(f);
    let mut d = DocumentModel::new(f.clone()).unwrap();
    assert!(d.ensure_mixer());
    (f, d)
}

fn make() -> (Arc<FakeSession>, DocumentModel) {
    make_with(mixer_fake())
}

fn mx<R>(d: &mut DocumentModel, f: impl FnOnce(&mut MixerModel, &mut DocumentModel) -> R) -> R {
    d.with_mixer(f).expect("a mixer")
}

fn names(d: &DocumentModel) -> Vec<String> {
    d.mixer()
        .unwrap()
        .strips()
        .map(|s| s.name.clone())
        .collect()
}

fn model_err(m: &str) -> VizError {
    VizError::Model { message: m.into() }
}

fn busy() -> VizError {
    VizError::Busy {
        message: "editor opening".into(),
    }
}

#[test]
fn master_is_separate_and_outputs_are_named() {
    let f = mixer_fake();
    f.set_destinations(vec![dest_row(7, "Piano")]);
    f.edit_mixer(|m| m.strips[0].output = Some(2));
    let (_f, d) = make_with(f);
    let m = d.mixer().unwrap();
    assert_eq!(names(&d), ["Synth", "Bus 1"]);
    assert_eq!(m.master().unwrap().name, "Master");
    let strips: Vec<_> = m.strips().collect();
    assert_eq!(m.output_name(strips[0]), "Bus 1");
    assert_eq!(m.output_name(strips[1]), "Master");
    assert!(
        m.targets(strips[1]).is_empty(),
        "a bus does not send to itself"
    );
    assert_eq!(m.targets(strips[0]).len(), 1);
    assert_eq!(m.destinations()[0].name, "Piano");
}

#[test]
fn columns_put_midi_strips_before_the_first_bus_and_vcas_last() {
    let f = mixer_fake();
    f.edit_mixer(|m| {
        m.strips = vec![
            strip_row(5, "Audio 1", StripKindRow::AudioPath { path: 1 }),
            strip_row(2, "Bus 1", StripKindRow::Bus),
            strip_row(6, "Audio 2", StripKindRow::AudioPath { path: 2 }),
            strip_row(0, "Master", StripKindRow::Master),
        ];
        m.vcas = vec![VcaRow {
            id: 1,
            name: "VCA 1".into(),
            colour: SwatchRow::Blue,
            members: vec![5],
            gain_db: 0.0,
            mute: false,
            solo: false,
            automation: AutomationModeRow::Read,
            co_producer: false,
        }];
    });
    let mut ext = dest_row(7, "Ext Keys");
    ext.external = true;
    f.set_destinations(vec![dest_row(4, "Built-in Synth"), ext]);
    let (f, mut d) = make_with(f);
    let ids: Vec<String> = d
        .mixer()
        .unwrap()
        .columns()
        .iter()
        .map(|c| c.id())
        .collect();
    assert_eq!(ids, ["s5", "d7", "s2", "s6", "v1"]);
    // No bus: the MIDI strips go at the end, before the VCAs.
    f.edit_mixer(|m| m.strips.retain(|s| s.kind != StripKindRow::Bus));
    mx(&mut d, |m, d| m.set_output(d, 5, None));
    let ids: Vec<String> = d
        .mixer()
        .unwrap()
        .columns()
        .iter()
        .map(|c| c.id())
        .collect();
    assert_eq!(ids, ["s5", "s6", "d7", "v1"]);
}

#[test]
fn the_mixer_is_refetched_only_when_the_document_changes() {
    let (f, mut d) = make();
    let before = f.mixer_reads();
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    assert_eq!(f.mixer_reads(), before);
    d.rename_track(30, "Kit");
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    assert_eq!(f.mixer_reads(), before + 1);
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    assert_eq!(f.mixer_reads(), before + 1);
}

#[test]
fn buses_get_free_names_and_edits_reach_the_session() {
    let (f, mut d) = make();
    let now = Instant::now();
    mx(&mut d, |m, d| {
        m.add_bus(d);
        m.toggle_mute(d, 1, now);
        m.set_output(d, 1, Some(2));
        m.set_colour(d, 1, Some(SwatchRow::Teal));
        m.set_colour(d, 1, Some(SwatchRow::Teal));
    });
    assert!(
        f.gestures()
            .iter()
            .all(|g| g.0 == T::StripMute { strip: 1 }),
        "mute is a gesture"
    );
    assert_eq!(
        f.calls(),
        [
            "add_bus(Bus 2)",
            "set_output(1,Some(2))",
            "set_strip_colour(1,Some(Teal))"
        ],
        "a colour the strip has sends nothing"
    );
    assert_eq!(
        names(&d),
        ["Synth", "Bus 1", "Bus 2"],
        "the mixer is read again"
    );
    assert!(d.alert.is_none());
}

#[test]
fn new_bus_uses_the_add_bus_name() {
    // Only buses count: a track strip named "Bus 1" does not.
    let other = mixer_fake();
    other.edit_mixer(|m| {
        m.strips = vec![
            strip_row(1, "Bus 1", StripKindRow::BuiltinSynth),
            strip_row(0, "Master", StripKindRow::Master),
        ];
        m.buses = vec![];
    });
    let (o, mut n) = make_with(other);
    mx(&mut n, |m, d| m.add_bus(d));
    assert_eq!(o.calls(), ["add_bus(Bus 1)"]);

    let (f, mut d) = make();
    mx(&mut d, |m, d| m.new_bus(d, 1));
    assert_eq!(f.calls(), ["new_bus_from(1,Bus 2)"]);
    assert!(d.alert.is_none());
}

#[test]
fn a_refused_new_bus_alerts_once() {
    let (f, mut d) = make();
    f.set_call_error("new_bus_from", Some(model_err("Master has no sends.")));
    let before = f.mixer_reads();
    mx(&mut d, |m, d| m.new_bus(d, 0));
    let alert = d.alert.clone().unwrap();
    assert_eq!(alert.title, "New Bus Failed");
    assert_eq!(alert.message, "Master has no sends.");
    mx(&mut d, |m, d| m.new_bus(d, 0));
    assert_eq!(
        d.alert.as_ref().unwrap().id,
        alert.id,
        "the same alert is not raised twice"
    );
    assert!(f.mixer_reads() > before, "the mixer is refetched");
    assert!(f.calls().is_empty());
}

#[test]
fn renaming_and_errors() {
    let (f, mut d) = make();
    mx(&mut d, |m, d| {
        m.begin_rename(2, MixerPlacement::Window);
        assert_eq!(m.rename_draft, "Bus 1");
        m.rename_draft = "  Verb ".into();
        m.commit_rename(d);
        m.begin_rename(2, MixerPlacement::Window);
        m.commit_rename(d); // unchanged: no command
        m.begin_rename(2, MixerPlacement::Window);
        m.rename_draft = "   ".into();
        m.commit_rename(d); // blank: no command
    });
    assert_eq!(f.calls(), ["rename_strip(2,Verb)"]);
    f.set_call_error("set_output", Some(model_err("routing cycle")));
    mx(&mut d, |m, d| m.set_output(d, 2, Some(1)));
    assert_eq!(d.alert.as_ref().unwrap().title, "Output Failed");
    assert_eq!(d.alert.as_ref().unwrap().message, "routing cycle");
    f.set_call_error("rename_strip", Some(model_err("taken")));
    d.alert = None;
    mx(&mut d, |m, d| {
        m.begin_rename(2, MixerPlacement::View);
        m.rename_draft = "Drums".into();
        m.commit_rename(d);
    });
    assert_eq!(d.alert.as_ref().unwrap().title, "Rename Failed");
}

#[test]
fn a_rename_shows_in_one_placement() {
    let (_f, mut d) = make();
    mx(&mut d, |m, _| m.begin_rename(2, MixerPlacement::View));
    let m = d.mixer().unwrap();
    assert!(m.is_renaming(2, MixerPlacement::View));
    assert!(!m.is_renaming(2, MixerPlacement::Window));
    assert!(!m.is_renaming(1, MixerPlacement::View));
    mx(&mut d, |m, _| m.cancel_rename());
    assert_eq!(d.mixer().unwrap().renaming(), None);
}

#[test]
fn a_busy_session_skips_the_refresh_silently_and_retries() {
    let (f, mut d) = make();
    let rows = names(&d);
    f.edit_mixer(|m| m.strips.insert(2, strip_row(3, "New", StripKindRow::Bus)));
    f.set_call_error("mixer", Some(busy()));
    d.rename_track(30, "Kit");
    mx(&mut d, |m, d| {
        m.refresh_if_needed(d);
        m.poll_levels(d, Instant::now());
    });
    assert!(d.alert.is_none());
    assert_eq!(names(&d), rows, "the previous rows stay");
    f.set_call_error("mixer", None);
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    assert_eq!(
        names(&d),
        [rows[0].as_str(), rows[1].as_str(), "New"],
        "retried on the next tick"
    );
    assert!(d.alert.is_none());
}

#[test]
fn a_busy_refetch_is_owed_even_without_a_version_change() {
    let (f, mut d) = make();
    f.set_call_error("mixer", Some(busy()));
    f.set_call_error("set_output", Some(model_err("no")));
    let version = d.snapshot().version;
    mx(&mut d, |m, d| m.set_output(d, 1, Some(2)));
    assert_eq!(
        d.snapshot().version,
        version,
        "a refused edit moves nothing"
    );
    f.set_call_error("mixer", None);
    f.edit_mixer(|m| m.strips[0].name = "Lead".into());
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    assert_eq!(names(&d)[0], "Lead");
}

#[test]
fn identical_command_alerts_are_not_re_set() {
    let (f, mut d) = make();
    f.set_call_error("set_output", Some(model_err("no")));
    mx(&mut d, |m, d| m.set_output(d, 1, Some(2)));
    let first = d.alert.clone().unwrap();
    mx(&mut d, |m, d| m.set_output(d, 1, None));
    assert_eq!(d.alert.as_ref().unwrap().id, first.id);
}

#[test]
fn a_failing_refetch_is_mixer_unavailable() {
    let (f, mut d) = make();
    f.set_call_error("mixer", Some(model_err("gone")));
    d.rename_track(30, "Kit");
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    assert_eq!(d.alert.as_ref().unwrap().title, MIXER_UNAVAILABLE);
    let reads = f.mixer_reads();
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    assert_eq!(
        f.mixer_reads(),
        reads,
        "asked again only when the document moves"
    );
}

#[test]
fn one_mixer_per_document_gone_with_it() {
    let mut store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(mixer_fake()))),
        Box::new(|| Ok(Arc::new(mixer_fake()))),
        Box::new(|_| Ok(Arc::new(mixer_fake()))),
    );
    let id = store.new_empty().unwrap();
    let a = store.mixer(id).unwrap() as *const MixerModel;
    let b = store.mixer(id).unwrap() as *const MixerModel;
    assert_eq!(a, b, "one mixer");
    let c = store.document(id).unwrap().mixer().unwrap() as *const MixerModel;
    assert_eq!(a, c, "the document holds it");
    store.close(id);
    assert!(store.mixer(id).is_none());
    assert!(store.mixer(vizdaw_app::DocId(99)).is_none());
}

#[test]
fn a_busy_first_ask_is_retried_quietly_until_the_mixer_arrives() {
    let f = Arc::new(mixer_fake());
    let mut d = DocumentModel::new(f.clone()).unwrap();
    assert!(d.mixer().is_none(), "nothing asked for the mixer");
    f.set_call_error("mixer", Some(busy()));
    assert!(!d.ensure_mixer());
    assert!(!d.ensure_mixer());
    assert!(d.alert.is_none(), "Busy is quiet");
    assert_eq!(f.mixer_reads(), 2, "asked again next time");
    f.set_call_error("mixer", None);
    assert!(d.ensure_mixer());
    assert!(d.with_mixer(|m, _| m.fetches()).is_some());
}

#[test]
fn a_failed_mixer_is_asked_for_once_per_version() {
    let f = Arc::new(mixer_fake());
    let mut d = DocumentModel::new(f.clone()).unwrap();
    f.set_call_error("mixer", Some(model_err("broken")));
    assert!(!d.ensure_mixer());
    assert!(d.with_mixer(|_, _| ()).is_none());
    assert_eq!(f.mixer_reads(), 1, "drawing does not retry it");
    assert_eq!(d.alert.as_ref().unwrap().title, MIXER_UNAVAILABLE);
    d.alert = None;
    d.rename_track(30, "Kit");
    assert!(!d.ensure_mixer());
    assert_eq!(f.mixer_reads(), 2, "asked again once the document moved");
    assert!(d.alert.is_none(), "the retry does not alert again");
    f.set_call_error("mixer", None);
    d.rename_track(30, "Kick");
    assert!(d.ensure_mixer());
}

/// Audio 1 (5) plays path 1, which Groove (30) and Chords (31) play
/// through; Chords is armed. Synth (1) has no input track.
fn armed_fake() -> FakeSession {
    use vizdaw_ffi::edit::MonitorModeRow;
    let f = mixer_fake();
    let mut groove = support::lane_row(30, "Groove", false);
    groove.audio_out = Some(1);
    let mut chords = support::lane_row(31, "Chords", false);
    chords.audio_out = Some(1);
    chords.arm = true;
    chords.monitor = MonitorModeRow::Input;
    f.set_lanes(3, vec![groove, chords]);
    f.edit_mixer(|m| {
        m.strips.insert(
            1,
            strip_row(5, "Audio 1", StripKindRow::AudioPath { path: 1 }),
        )
    });
    f
}

#[test]
fn the_input_track_is_the_first_armed_one_through_the_path() {
    let (_f, d) = make_with(armed_fake());
    let m = d.mixer().unwrap();
    let audio = m.strip(5).unwrap();
    assert_eq!(m.input_lane(&d, audio).map(|l| l.id), Some(31));
    assert!(m.can_arm(&d, audio));
    let synth = m.strip(1).unwrap();
    assert!(m.input_lane(&d, synth).is_none());
    assert!(!m.can_arm(&d, synth), "R and I are for audio tracks");
    assert!(!m.can_arm(&d, m.master().unwrap()));
}

#[test]
fn record_arm_toggles_the_input_track_as_one_edit() {
    use vizdaw_ffi::edit::{EditCommand, LaneEdit};
    let (f, mut d) = make_with(armed_fake());
    mx(&mut d, |m, d| m.toggle_arm(d, 5));
    assert_eq!(
        f.edits().last(),
        Some(&EditCommand::Lane {
            edit: LaneEdit::SetFlags {
                seq: 3,
                lane: 31,
                mute: None,
                solo: None,
                arm: Some(false),
            }
        })
    );
    let n = f.edits().len();
    mx(&mut d, |m, d| m.toggle_arm(d, 1));
    assert_eq!(
        f.edits().len(),
        n,
        "a strip with no input track sends nothing"
    );
}

#[test]
fn the_monitor_cycles_auto_input_off() {
    use vizdaw_app::mixer::{monitor_help, next_monitor};
    use vizdaw_ffi::edit::{EditCommand, LaneEdit, MonitorModeRow as M};
    assert_eq!(next_monitor(M::Auto), M::Input);
    assert_eq!(next_monitor(M::Input), M::Off);
    assert_eq!(next_monitor(M::Off), M::Auto);
    assert_eq!(monitor_help(M::Off), "Input monitoring: off");
    assert_eq!(monitor_help(M::Input), "Input monitoring: always the input");
    let (f, mut d) = make_with(armed_fake());
    mx(&mut d, |m, d| m.cycle_monitor(d, 5));
    assert_eq!(
        f.edits().last(),
        Some(&EditCommand::Lane {
            edit: LaneEdit::SetMonitor {
                seq: 3,
                lane: 31,
                monitor: M::Off,
            }
        })
    );
    let n = f.edits().len();
    mx(&mut d, |m, d| m.cycle_monitor(d, 0));
    assert_eq!(f.edits().len(), n, "master has no input track");
}

/// A tick moves `shown_version` only when what is shown changes: a load
/// that jitters inside one shown percentage redraws nothing.
#[test]
fn a_load_jitter_inside_one_percent_is_not_a_change() {
    let (f, mut d) = make();
    let read = |load: f32, peak: f32| vizdaw_ffi::mixer::MixerLevels {
        meters: vec![],
        dsp_load: load,
        dsp_peak: peak,
        latency_frames: 0,
        faulted: vec![],
        midi: vec![],
    };
    let t0 = Instant::now();
    let at = |ms: u64| t0 + std::time::Duration::from_millis(ms);
    f.set_levels(read(0.1201, 0.3001));
    mx(&mut d, |m, d| m.tick(d, at(0)));
    let v = mx(&mut d, |m, _| m.shown_version());
    for (i, (load, peak)) in [(0.1203, 0.3004), (0.1198, 0.2996), (0.1249, 0.3049)]
        .into_iter()
        .enumerate()
    {
        f.set_levels(read(load, peak));
        mx(&mut d, |m, d| m.tick(d, at(40 * (i as u64 + 1))));
    }
    assert_eq!(
        mx(&mut d, |m, _| m.shown_version()),
        v,
        "12% · 30% throughout"
    );
    f.set_levels(read(0.131, 0.3001));
    mx(&mut d, |m, d| m.tick(d, at(400)));
    assert_ne!(mx(&mut d, |m, _| m.shown_version()), v, "13% is a change");
}

#[test]
fn the_shown_mixer_that_counts_reaches_the_core() {
    use MixerPlacement::{Pane, Strip, View, Window};
    let (f, mut d) = make();
    assert!(f.surface_mixers().is_empty());
    d.set_mixer_shown(Pane, Some(5));
    assert_eq!(f.surface_mixers(), [Some(5)]);
    d.set_mixer_shown(Window, Some(7));
    assert_eq!(f.surface_mixers(), [Some(5), Some(7)]);
    // The Pane is not the one that counts.
    d.set_mixer_shown(Pane, Some(6));
    assert_eq!(f.surface_mixers(), [Some(5), Some(7)]);
    // The Window shows none: the Pane's counts.
    d.set_mixer_shown(Window, None);
    assert_eq!(f.surface_mixers(), [Some(5), Some(7), Some(6)]);
    d.set_mixer_shown(Pane, None);
    assert_eq!(f.surface_mixers().last(), Some(&None));
    let n = f.surface_mixers().len();
    d.set_mixer_shown(Strip, Some(1));
    d.set_mixer_shown(Pane, None);
    assert_eq!(f.surface_mixers().len(), n);
    // The View outranks the Pane.
    d.set_mixer_shown(Pane, Some(2));
    d.set_mixer_shown(View, Some(3));
    assert_eq!(f.surface_mixers().last(), Some(&Some(3)));
    let n = f.surface_mixers().len();
    d.set_mixer_shown(View, Some(3));
    assert_eq!(f.surface_mixers().len(), n, "the same value twice");
}

#[test]
fn a_first_strip_that_moved_in_place_reaches_the_core_again() {
    let (f, mut d) = make();
    d.set_mixer_shown_at(MixerPlacement::Pane, Some(5), 0);
    d.set_mixer_shown_at(MixerPlacement::Pane, Some(5), 2);
    d.set_mixer_shown_at(MixerPlacement::Pane, Some(5), 2);
    assert_eq!(f.surface_mixers(), [Some(5), Some(5)]);
}

// Channels of hidden tracks (hide and lock, Task 9).

/// The song of [`hiding_fake`]'s tracks: Vox (30) plays Audio 1 (strip 5,
/// path 1), Keys (31) the instrument 8 (strip 6, extra output strip 7),
/// Juno (32) the external destination 9. The Beat sequence (1) has Kick
/// (10), which plays nothing.
fn hiding_fake() -> FakeSession {
    let f = mixer_fake();
    let mut vox = support::lane_row(30, "Vox", false);
    vox.audio_out = Some(1);
    let mut keys = support::lane_row(31, "Keys", false);
    keys.midi_dest = Some(8);
    let mut juno = support::lane_row(32, "Juno", false);
    juno.midi_dest = Some(9);
    f.set_lanes(3, vec![vox, keys, juno]);
    let mut piano = dest_row(8, "Piano");
    piano.plugin = Some(vizdaw_ffi::snapshot::PluginRefRow {
        format: vizdaw_ffi::snapshot::PluginFormatTag::Clap,
        id: "piano".into(),
        name: "Piano".into(),
        vendor: String::new(),
        version: String::new(),
    });
    f.set_destinations(vec![
        piano,
        support::ext_dest(9, "Juno", Default::default()),
        support::ext_dest(10, "Spare", Default::default()),
    ]);
    f.edit_mixer(|m| {
        let audio = |id, path| {
            strip_row(
                id,
                &format!("Audio {path}"),
                StripKindRow::AudioPath { path },
            )
        };
        m.strips = vec![
            audio(5, 1),
            strip_row(6, "Piano", StripKindRow::Instrument { dest: 8 }),
            strip_row(
                7,
                "Piano 2",
                StripKindRow::InstrumentOutput { dest: 8, index: 1 },
            ),
            audio(4, 4),
            strip_row(2, "Bus 1", StripKindRow::Bus),
            strip_row(0, "Master", StripKindRow::Master),
        ];
        m.vcas = vec![support::vca_row(1, "VCA 1", &[5], 0.0)];
    });
    f
}

/// Hides or shows `lanes` of `seq` through the document, and the mixer
/// reads it.
fn hide(d: &mut DocumentModel, seq: u64, lanes: &[u64], hidden: bool) {
    use vizdaw_ffi::edit::{EditCommand, LaneEdit};
    d.edit(EditCommand::Lane {
        edit: LaneEdit::SetHidden {
            seq,
            lanes: lanes.to_vec(),
            hidden,
        },
    });
    mx(d, |m, d| m.refresh_if_needed(d));
}

fn columns(d: &DocumentModel) -> Vec<String> {
    let m = d.mixer().unwrap();
    m.columns().iter().map(|c| c.id()).collect()
}

const ALL: [&str; 8] = ["s5", "s6", "s7", "s4", "d9", "d10", "s2", "v1"];

#[test]
fn a_hidden_tracks_channel_hides() {
    let (_f, mut d) = make_with(hiding_fake());
    assert_eq!(columns(&d), ALL);
    hide(&mut d, 3, &[30], true);
    assert_eq!(columns(&d), ["s6", "s7", "s4", "d9", "d10", "s2", "v1"]);
    hide(&mut d, 3, &[30], false);
    assert_eq!(columns(&d), ALL, "it comes back in its place");
}

#[test]
fn a_song_that_opens_with_hidden_tracks_hides_their_channels() {
    let f = hiding_fake();
    let mut vox = support::lane_row(30, "Vox", false);
    vox.audio_out = Some(1);
    vox.hidden = true;
    f.set_lanes(3, vec![vox]);
    let (_f, d) = make_with(f);
    assert!(!columns(&d).contains(&"s5".to_owned()));
}

#[test]
fn a_channel_a_visible_track_uses_stays() {
    let f = hiding_fake();
    let on = |id: u64, name: &str| {
        let mut l = support::lane_row(id, name, false);
        l.audio_out = Some(1);
        l
    };
    f.set_lanes(3, vec![on(30, "Vox"), on(33, "Double")]);
    // One in a sequence that is not shown.
    f.set_lanes(1, vec![on(10, "Kick")]);
    let (_f, mut d) = make_with(f);
    let shown = |d: &DocumentModel| columns(d).contains(&"s5".to_owned());
    hide(&mut d, 3, &[30], true);
    assert!(shown(&d), "Double uses it");
    hide(&mut d, 3, &[33], true);
    assert!(shown(&d), "Kick, in another sequence, uses it");
    hide(&mut d, 1, &[10], true);
    assert!(!shown(&d), "nobody in sight does");
}

#[test]
fn buses_vcas_and_master_never_hide() {
    let (_f, mut d) = make_with(hiding_fake());
    hide(&mut d, 1, &[10], true);
    hide(&mut d, 2, &[20], true);
    hide(&mut d, 3, &[30, 31, 32], true);
    assert_eq!(columns(&d), ["s4", "d10", "s2", "v1"]);
    assert_eq!(d.mixer().unwrap().master().map(|s| s.id), Some(0));
}

#[test]
fn a_channel_no_track_uses_stays() {
    let (_f, mut d) = make_with(hiding_fake());
    hide(&mut d, 3, &[30, 31, 32], true);
    let c = columns(&d);
    assert!(c.contains(&"s4".to_owned()), "an audio path: {c:?}");
    assert!(c.contains(&"d10".to_owned()), "a destination: {c:?}");
}

#[test]
fn an_instruments_extra_outputs_hide_with_it() {
    let (_f, mut d) = make_with(hiding_fake());
    hide(&mut d, 3, &[31], true);
    assert_eq!(columns(&d), ["s5", "s4", "d9", "d10", "s2", "v1"]);
}

#[test]
fn an_external_destinations_strip_hides_with_its_last_visible_track() {
    let f = hiding_fake();
    let on = |id: u64| {
        let mut l = support::lane_row(id, "Juno", false);
        l.midi_dest = Some(9);
        l
    };
    f.set_lanes(3, vec![on(32), on(33)]);
    let (_f, mut d) = make_with(f);
    hide(&mut d, 3, &[32], true);
    assert!(columns(&d).contains(&"d9".to_owned()));
    hide(&mut d, 3, &[33], true);
    assert!(!columns(&d).contains(&"d9".to_owned()));
}

#[test]
fn hiding_deselects_the_channel() {
    let (f, mut d) = make_with(hiding_fake());
    d.set_selected_strips([4, 5].into());
    hide(&mut d, 3, &[30], true);
    assert_eq!(d.selected_strips(), &[4].into());
    assert_eq!(f.surface_selections().last(), Some(&vec![4]), "told");
    // A fader move touches the strip it is on, and no other: whether its
    // group follows is the core's.
    let now = Instant::now();
    f.clear_gestures();
    mx(&mut d, |m, d| {
        m.nudge(d, T::StripFader { strip: 4 }, 0.1, now);
    });
    let moved = f.gestures();
    assert!(!moved.is_empty());
    assert!(moved.iter().all(|g| g.0 == T::StripFader { strip: 4 }));
    // Showing it does not select it again.
    hide(&mut d, 3, &[30], false);
    assert_eq!(d.selected_strips(), &[4].into());
}

#[test]
fn hiding_deselects_the_channel_with_no_mixer_made() {
    let f = Arc::new(hiding_fake());
    let mut d = DocumentModel::new(f.clone()).unwrap();
    d.set_selected_strips([4, 5].into());
    use vizdaw_ffi::edit::{EditCommand, LaneEdit};
    d.edit(EditCommand::Lane {
        edit: LaneEdit::SetHidden {
            seq: 3,
            lanes: vec![30],
            hidden: true,
        },
    });
    assert!(d.mixer().is_none());
    assert_eq!(d.selected_strips(), &[4].into());
}

/// A controller keeps every channel: what it selects stays selected
/// through later edits, but no action on the selection changes it unseen.
#[test]
fn a_hidden_channel_a_controller_selects_is_not_changed_unseen() {
    use vizdaw_app::commands;
    use vizdaw_app::surface_relay::RelayStep;
    const MODE: &str = "automation.mode.write";
    let (f, mut d) = make_with(hiding_fake());
    hide(&mut d, 3, &[30], true);
    d.apply_surface_step(RelayStep::Select(5));
    d.rename_track(31, "Rhodes");
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    assert_eq!(d.selected_strips(), &[5].into(), "the controller's");

    assert!(!commands::enabled(MODE, &d));
    assert!(commands::perform_from_menu(MODE, &mut d).is_err());
    assert!(f.mode_calls().is_empty());
    assert!(d.selected_member_strips().is_empty());
    mx(&mut d, |m, d| {
        assert!(m.selected_members(d).is_empty());
        assert_eq!(m.menu_strips(d, 4), [4]);
    });
    commands::perform_from_menu("ui.view_mix", &mut d).unwrap();
    assert!(vizdaw_app::view::pane_insert_target(&mut d).is_err());

    // With a shown one beside it, only that one changes.
    d.set_selected_strips([4, 5].into());
    commands::perform_from_menu(MODE, &mut d).unwrap();
    assert_eq!(f.mode_calls(), [(vec![4], AutomationModeRow::Write)]);

    // Shown and hidden again: deselected, whoever selected it.
    hide(&mut d, 3, &[30], false);
    hide(&mut d, 3, &[30], true);
    assert_eq!(d.selected_strips(), &[4].into());
}

/// The left pane shows its track's strip, hidden or not: what is in sight
/// can be changed.
#[test]
fn the_left_pane_can_change_the_hidden_channel_it_shows() {
    let (_f, mut d) = make_with(hiding_fake());
    hide(&mut d, 3, &[30], true);
    mx(&mut d, |m, _| m.appeared(MixerPlacement::Strip));
    d.select_track(30, false);
    assert_eq!(d.selected_strips(), &[5].into());
    assert_eq!(d.selected_member_strips(), [5]);
    assert_eq!(mx(&mut d, |m, d| m.menu_strips(d, 5)), [5]);
}

#[test]
fn set_all_strips_leaves_hidden_channels_out() {
    let (f, mut d) = make_with(hiding_fake());
    hide(&mut d, 3, &[30], true);
    mx(&mut d, |m, d| m.set_all_modes(d, AutomationModeRow::Touch));
    let calls = f.mode_calls();
    assert_eq!(calls, [(vec![6, 7, 4, 2, 0], AutomationModeRow::Touch)]);
    assert_eq!(d.status(), Some("1 hidden channel left out"));
    hide(&mut d, 3, &[31], true);
    mx(&mut d, |m, d| m.set_all_modes(d, AutomationModeRow::Read));
    assert_eq!(d.status(), Some("3 hidden channels left out"));
}

#[test]
fn a_drag_ends_where_it_was_when_its_channel_hides() {
    use vizdaw_ffi::automation::GesturePhaseRow as Phase;
    const P: MixerPlacement = MixerPlacement::View;
    let t = T::StripFader { strip: 5 };
    let (f, mut d) = make_with(hiding_fake());
    let now = Instant::now();
    mx(&mut d, |m, d| {
        m.press(d, P, t, 200.0, false, now);
        m.drag(d, P, 0.0, -3.0, false, now);
        m.drag(d, P, 0.0, -23.0, false, now);
    });
    let last = f.gestures().last().unwrap().1;
    assert!(matches!(last, Phase::Value { .. }));
    let n = f.gestures().len();
    hide(&mut d, 3, &[30], true);
    mx(&mut d, |m, d| {
        m.drag(d, P, 0.0, -90.0, false, now + Duration::from_millis(9));
        m.drag(d, P, 0.0, -99.0, false, now + Duration::from_millis(9));
        m.lift(d, P, now + Duration::from_millis(9));
    });
    let after: Vec<Phase> = f.gestures()[n..].iter().map(|g| g.1).collect();
    assert_eq!(after, [Phase::Release], "no value after the hide");
    assert!(!d.mixer().unwrap().holds_touch(t));
}

#[test]
fn a_midi_drag_ends_where_it_was_when_its_channel_hides() {
    use vizdaw_app::mixer::MidiControl;
    const P: MixerPlacement = MixerPlacement::View;
    let (f, mut d) = make_with(hiding_fake());
    let now = Instant::now();
    mx(&mut d, |m, d| {
        m.midi_press(d, P, 9, MidiControl::Volume, 127.0, now);
        m.midi_drag(d, P, 0.0, -2.0, false, now);
        m.midi_drag(d, P, 0.0, -12.0, false, now);
    });
    let at = d.mixer().unwrap().midi_mix(9).unwrap().volume;
    assert_eq!(at, Some(110));
    hide(&mut d, 3, &[32], true);
    mx(&mut d, |m, d| {
        m.midi_drag(d, P, 0.0, 50.0, false, now);
        m.midi_lift(d, P, now);
    });
    let sent: Vec<_> = f
        .midi_mixes()
        .iter()
        .map(|(id, m)| (*id, m.volume))
        .collect();
    assert_eq!(sent, [(9, at)], "one step, where the drag was");
}

/// A name being typed is not given to a channel nobody sees, and a
/// browser opened on it puts no plug-in there.
#[test]
fn a_name_and_a_browser_open_on_a_channel_that_hides_end() {
    use vizdaw_app::mixer::BrowserTarget;
    use vizdaw_app::plugins::AppPlugins;
    let (f, mut d) = make_with(hiding_fake());
    mx(&mut d, |m, _| {
        m.begin_rename(5, MixerPlacement::View);
        m.rename_draft = "Lead".into();
        m.open_browser(
            BrowserTarget::Insert { strip: 5 },
            MixerPlacement::View,
            &AppPlugins::default(),
        );
    });
    hide(&mut d, 3, &[30], true);
    assert_eq!(d.status(), Some("Not changed: its track is hidden."));
    mx(&mut d, |m, d| {
        assert_eq!(m.renaming(), None);
        m.commit_rename(d);
        assert_eq!(m.browser_target(), None);
    });
    assert!(!f.calls().iter().any(|c| c.starts_with("rename_strip")));
}

/// A busy core cannot say what is hidden: the mixer keeps what it knew
/// and asks again.
#[test]
fn a_busy_core_does_not_bring_hidden_channels_back() {
    let (f, mut d) = make_with(hiding_fake());
    hide(&mut d, 3, &[30], true);
    f.set_call_error("track_plays", Some(busy()));
    d.rename_track(31, "Rhodes");
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    assert!(!columns(&d).contains(&"s5".to_owned()));
    assert!(d.mixer().unwrap().needs_refresh(&d));
    f.set_call_error("track_plays", None);
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    assert!(!d.mixer().unwrap().needs_refresh(&d));
    assert!(!columns(&d).contains(&"s5".to_owned()));
}

/// A mixer made while the core is busy asks again too.
#[test]
fn a_mixer_made_on_a_busy_core_hides_the_channels_later() {
    let f = hiding_fake();
    let mut vox = support::lane_row(30, "Vox", false);
    vox.audio_out = Some(1);
    vox.hidden = true;
    f.set_lanes(3, vec![vox]);
    f.set_call_error("track_plays", Some(busy()));
    let (f, mut d) = make_with(f);
    assert!(d.mixer().unwrap().needs_refresh(&d));
    f.set_call_error("track_plays", None);
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    assert!(!columns(&d).contains(&"s5".to_owned()));
}

/// A visible track's notes, drum rows and patterns can play a channel
/// that is not the track's own: the core says so.
#[test]
fn a_channel_a_visible_tracks_content_plays_stays() {
    let f = hiding_fake();
    f.set_plays(30, &[8, 9]);
    let (_f, mut d) = make_with(f);
    hide(&mut d, 3, &[31, 32], true);
    assert_eq!(columns(&d), ALL, "Vox plays both");
    hide(&mut d, 3, &[30], true);
    assert_eq!(columns(&d), ["s4", "d10", "s2", "v1"]);
}

/// The other half: a channel hidden tracks reach only through their
/// content hides with them.
#[test]
fn a_channel_only_hidden_content_plays_hides() {
    let f = hiding_fake();
    f.set_plays(30, &[10]);
    f.set_plays(32, &[8]);
    let (_f, mut d) = make_with(f);
    hide(&mut d, 3, &[30], true);
    assert_eq!(columns(&d), ["s6", "s7", "s4", "d9", "s2", "v1"]);
    hide(&mut d, 3, &[31], true);
    assert!(columns(&d).contains(&"s6".to_owned()), "Juno plays it");
    hide(&mut d, 3, &[32], true);
    assert_eq!(columns(&d), ["s4", "s2", "v1"]);
}

/// With nothing hidden the mixer reads no more than it did: the shown
/// sequence's tracks, once for each edit, whatever is selected.
#[test]
fn nothing_hidden_costs_no_read() {
    let (f, mut d) = make_with(hiding_fake());
    d.set_selected_strips([4, 5].into());
    let before = f.lanes_reads();
    for name in ["A", "B", "C"] {
        d.rename_track(31, name);
        mx(&mut d, |m, d| m.refresh_if_needed(d));
    }
    assert_eq!(f.lanes_reads() - before, 3);
    assert_eq!(f.plays_reads(), 0);
}

/// With a track hidden, what plays where is read once for each change of
/// the tracks: not again for a mixer edit, a selection or a drag's steps.
#[test]
fn what_plays_where_is_read_once_for_each_change_of_the_tracks() {
    let (f, mut d) = make_with(hiding_fake());
    d.set_selected_strips([4].into());
    let lanes = f.lanes_reads();
    hide(&mut d, 3, &[30], true);
    assert_eq!(f.plays_reads(), 1);
    f.hold_revs(true);
    for i in 0..5 {
        // Any edit that touches no track.
        d.rename_track(31, &format!("Step {i}"));
        mx(&mut d, |m, d| m.refresh_if_needed(d));
        d.set_selected_strips([4, 6].into());
        d.set_selected_strips([4].into());
    }
    assert_eq!(f.plays_reads(), 1);
    f.hold_revs(false);
    d.rename_track(31, "Rhodes");
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    assert_eq!(f.plays_reads(), 2);
    assert_eq!(
        f.lanes_reads() - lanes,
        7,
        "the shown tracks, for each edit"
    );
}

/// Opens the browser for `target`, hides track `lane` and says whether it
/// is still open.
fn browser_stays(target: vizdaw_app::mixer::BrowserTarget, lane: u64) -> bool {
    let (_f, mut d) = make_with(hiding_fake());
    mx(&mut d, |m, _| {
        m.open_browser(target, MixerPlacement::View, &Default::default())
    });
    hide(&mut d, 3, &[lane], true);
    d.mixer().unwrap().browser_target().is_some()
}

#[test]
fn a_browser_closes_when_its_channel_hides() {
    use vizdaw_app::mixer::BrowserTarget as B;
    assert!(!browser_stays(B::Insert { strip: 5 }, 30));
    assert!(!browser_stays(B::Eq { strip: 5 }, 30));
    assert!(!browser_stays(B::Destination(8), 31), "an instrument");
    assert!(!browser_stays(B::Destination(9), 32), "an external one");
    // Another channel's, or a new instrument's, stays.
    assert!(browser_stays(B::Eq { strip: 5 }, 31));
    assert!(browser_stays(B::Destination(8), 30));
    assert!(browser_stays(B::Destination(10), 32), "no track uses it");
    assert!(browser_stays(B::Instrument, 31));
}

/// Two instruments share the built-in synth's strip: the one whose tracks
/// are all hidden is not offered, though the strip stays for the other.
#[test]
fn the_instruments_offered_leave_hidden_ones_out() {
    let f = hiding_fake();
    f.edit_destinations(|d| {
        for id in [20, 21] {
            d.push(vizdaw_ffi::mixer::DestRow {
                builtin_sound: Some(vizdaw_ffi::BuiltinSound::Piano),
                ..dest_row(id, "Built-in Synth")
            });
        }
    });
    f.edit_mixer(|m| {
        m.strips
            .insert(0, strip_row(1, "Synth", StripKindRow::BuiltinSynth));
    });
    let on = |id: u64, dest: u64| {
        let mut l = support::lane_row(id, "Bass", false);
        l.midi_dest = Some(dest);
        l
    };
    f.set_lanes(3, vec![on(40, 20), on(41, 21), on(42, 8), on(43, 9)]);
    let (_f, mut d) = make_with(f);
    let offered = |d: &DocumentModel| -> Vec<u64> {
        let m = d.mixer().unwrap();
        m.offered_destinations().map(|x| x.id).collect()
    };
    assert_eq!(offered(&d), [8, 9, 10, 20, 21]);
    hide(&mut d, 3, &[40, 42, 43], true);
    assert_eq!(offered(&d), [10, 21]);
    assert!(columns(&d).contains(&"s1".to_owned()), "the synth's strip");
    hide(&mut d, 3, &[41], true);
    assert_eq!(offered(&d), [10]);
    assert!(!columns(&d).contains(&"s1".to_owned()));
}

/// The left pane's strip is in sight: Set All Strips sets it too.
#[test]
fn set_all_strips_takes_the_strip_the_left_pane_shows() {
    let (f, mut d) = make_with(hiding_fake());
    hide(&mut d, 3, &[30, 32], true);
    mx(&mut d, |m, _| m.appeared(MixerPlacement::Strip));
    d.select_track(30, false);
    mx(&mut d, |m, d| m.set_all_modes(d, AutomationModeRow::Touch));
    let calls = f.mode_calls();
    assert_eq!(calls, [(vec![5, 6, 7, 4, 2, 0], AutomationModeRow::Touch)]);
}

/// The left pane counts only while it shows: its track's strip is then
/// out of sight again.
#[test]
fn a_closed_left_pane_shows_no_strip() {
    let (f, mut d) = make_with(hiding_fake());
    hide(&mut d, 3, &[30], true);
    mx(&mut d, |m, _| m.appeared(MixerPlacement::Strip));
    d.select_track(30, false);
    assert_eq!(d.selected_member_strips(), [5]);
    mx(&mut d, |m, d| {
        m.disappeared(d, MixerPlacement::Strip, Instant::now())
    });
    assert!(d.selected_member_strips().is_empty());
    mx(&mut d, |m, d| m.set_all_modes(d, AutomationModeRow::Touch));
    let calls = f.mode_calls();
    assert_eq!(calls, [(vec![6, 7, 4, 2, 0], AutomationModeRow::Touch)]);
}

// On the real core.

use vizdaw_app::DocSession;
use vizdaw_ffi::edit::{EditCommand, EventEdit, LaneEdit, SequenceEdit};
use vizdaw_ffi::events::{EventKindRow, EventRow};

const Q: i64 = 15_360;

/// A real session of `seqs` sequences, each with one track of `notes`
/// notes that plays the external destination "Juno".
fn real(seqs: usize, notes: usize) -> (Arc<vizdaw_ffi::Session>, DocumentModel, u64) {
    use core_model::command::{Command, LaneCmd, RoutingCmd, SequenceCmd, apply};
    use core_model::document::{DestKind, Document};
    use core_model::event::{EventBody, EventSpec};
    use core_model::time::Tick;
    let mut doc = Document::new();
    let mut run = |c: Command| {
        doc = apply(&doc, &c).unwrap().doc;
        doc.clone()
    };
    let with_dest = run(Command::Routing(RoutingCmd::AddDestination {
        name: "Juno".into(),
        kind: DestKind::MidiEndpoint {
            endpoint_ref: "Juno Port".into(),
            group: 0,
            channel: 0,
        },
        default_patch: None,
    }));
    let dest = *with_dest.instruments().keys().next().unwrap();
    for i in 0..seqs {
        let name = format!("S{i}");
        let now = run(Command::Sequence(SequenceCmd::New { name }));
        let s = now.sequences().values().next_back().unwrap();
        let (seq, lane) = (s.id, s.lanes[0].id);
        run(Command::Lane(LaneCmd::SetDest {
            seq,
            lane,
            dest: Some(dest),
        }));
        let note = |n: usize| {
            let body = EventBody::note(60, 0x8000, Tick(Q / 8));
            EventSpec::new(Tick(n as i64 * Q / 4), body)
        };
        run(Command::Event(core_model::command::EventCmd::Insert {
            seq,
            lane,
            events: (0..notes).map(note).collect(),
        }));
    }
    let session = vizdaw_ffi::Session::from_document(doc).unwrap();
    let mut d = DocumentModel::new(session.clone() as Arc<dyn DocSession>).unwrap();
    assert!(d.ensure_mixer());
    (session, d, dest.0)
}

/// The sequences' only tracks, as `(sequence, track)`.
fn tracks(d: &DocumentModel) -> Vec<(u64, u64)> {
    let revs = &d.snapshot().lane_revs;
    revs.iter().map(|r| (r.seq, r.lane)).collect()
}

/// Undo and Redo wait for an external strip being dragged, however they
/// are asked for: else what its synth last heard would be nowhere in the
/// song.
#[test]
fn undo_and_redo_wait_for_an_external_strip_being_dragged() {
    use vizdaw_app::commands;
    use vizdaw_app::mixer::MidiControl;
    const P: MixerPlacement = MixerPlacement::View;
    let (session, mut d, dest) = real(1, 1);
    let (seq, lane) = tracks(&d)[0];
    d.select(Some(seq));
    d.rename_track(lane, "Lead");
    let hidden = LaneEdit::SetHidden {
        seq,
        lanes: vec![lane],
        hidden: true,
    };
    assert!(d.edit(EditCommand::Lane { edit: hidden }));
    d.undo();
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    let now = Instant::now();
    let press = |d: &mut DocumentModel| {
        mx(d, |m, d| {
            m.midi_press(d, P, dest, MidiControl::Volume, 127.0, now)
        });
    };
    press(&mut d);
    assert!(commands::enabled("edit.undo", &d), "pressed, not moved");
    mx(&mut d, |m, d| {
        m.midi_drag(d, P, 0.0, 2.0, false, now);
        m.midi_drag(d, P, 0.0, 20.0, false, now);
        assert!(m.is_midi_dragging(P));
    });
    let version = d.snapshot().version;
    for id in ["edit.undo", "edit.redo"] {
        assert!(!commands::enabled(id, &d), "{id}");
        for e in [
            commands::run(id, &[], &mut d).unwrap_err(),
            commands::perform_from_menu(id, &mut d).unwrap_err(),
        ] {
            assert_eq!(e.message, "Finish the drag first.", "{id}");
        }
    }
    d.undo();
    d.redo();
    assert_eq!(d.status(), Some("Finish the drag first."));
    assert_eq!(d.snapshot().version, version, "nothing stepped");
    assert_eq!(columns(&d), [format!("d{dest}")]);
    // Released: one step, which Undo takes back.
    mx(&mut d, |m, d| m.midi_lift(d, P, now));
    assert_eq!(d.snapshot().undo_label.as_deref(), Some("Set MIDI Mix"));
    assert!(commands::enabled("edit.undo", &d));
    d.undo();
    assert_eq!(song_mix(&session, dest), Default::default());
    session.close().unwrap();
}

/// The volume and pan the song has for `dest`.
fn song_mix(s: &vizdaw_ffi::Session, dest: u64) -> vizdaw_ffi::mixer::MidiMixRow {
    let held = s.destinations().unwrap();
    held.into_iter().find(|x| x.id == dest).unwrap().midi_mix
}

/// Hidden from elsewhere in mid-drag, a strip with no volume in the song
/// yet: what its synth last heard goes into the song, as one step.
#[test]
fn a_drag_on_a_strip_hidden_from_elsewhere_goes_into_the_song() {
    use vizdaw_app::mixer::MidiControl;
    const P: MixerPlacement = MixerPlacement::View;
    let (session, mut d, dest) = real(1, 1);
    let (seq, lane) = tracks(&d)[0];
    let now = Instant::now();
    mx(&mut d, |m, d| {
        m.midi_press(d, P, dest, MidiControl::Volume, 127.0, now);
        m.midi_drag(d, P, 0.0, 2.0, false, now);
        m.midi_drag(d, P, 0.0, 20.0, false, now);
    });
    let heard = d.mixer().unwrap().midi_mix(dest).unwrap();
    assert!(heard.volume.is_some());
    assert_eq!(song_mix(&session, dest).volume, None);
    let hidden = LaneEdit::SetHidden {
        seq,
        lanes: vec![lane],
        hidden: true,
    };
    assert!(d.edit(EditCommand::Lane { edit: hidden }));
    mx(&mut d, |m, d| {
        m.refresh_if_needed(d);
        // As the window's next draw does.
        m.cancel_drags(d, P, now);
    });
    assert!(columns(&d).is_empty());
    assert_eq!(song_mix(&session, dest), heard);
    assert_eq!(d.snapshot().undo_label.as_deref(), Some("Set MIDI Mix"));
    session.close().unwrap();
}

/// A fader being dragged holds an undo step open, so the core refuses the
/// Redo: no track hides under it that way.
#[test]
fn a_redo_waits_for_a_fader_being_dragged() {
    const P: MixerPlacement = MixerPlacement::View;
    let (session, mut d, _) = real(1, 1);
    let (seq, lane) = tracks(&d)[0];
    d.select(Some(seq));
    d.rename_track(lane, "Lead");
    d.undo();
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    let master = d.mixer().unwrap().master().unwrap().id;
    let fader = T::StripFader { strip: master };
    let now = Instant::now();
    mx(&mut d, |m, d| {
        m.press(d, P, fader, 200.0, false, now);
        m.drag(d, P, 0.0, 3.0, false, now);
        m.drag(d, P, 0.0, 30.0, false, now);
    });
    d.redo();
    assert_ne!(session.lanes(seq).unwrap()[0].name, "Lead", "not redone");
    mx(&mut d, |m, d| m.lift(d, P, now));
    session.close().unwrap();
}

/// A visible track's note sent to an instrument keeps it, on the core.
#[test]
fn a_note_sent_elsewhere_keeps_that_channel() {
    let (session, mut d, dest) = real(2, 1);
    let [(a, keys), (b, juno)] = tracks(&d)[..] else {
        panic!("two tracks");
    };
    let own = LaneEdit::SetDest {
        seq: a,
        lane: keys,
        dest: None,
    };
    assert!(d.edit(EditCommand::Lane { edit: own }));
    let hidden = LaneEdit::SetHidden {
        seq: b,
        lanes: vec![juno],
        hidden: true,
    };
    assert!(d.edit(EditCommand::Lane { edit: hidden }));
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    assert!(columns(&d).is_empty());
    let note = session.lane_events(a, keys).unwrap().events[0].id;
    let to = EventEdit::SetDest {
        events: vec![note],
        dest: Some(dest),
    };
    assert!(d.edit(EditCommand::Event { edit: to }));
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    assert_eq!(columns(&d), [format!("d{dest}")]);
    session.close().unwrap();
}

/// Verse's track Bass plays Juno, and Main's visible track holds only a
/// reference to Verse, `deep` references down: hiding Bass keeps its
/// strip, while the reference is there.
fn a_reference_keeps_the_channel(deep: usize) {
    use vizdaw_ffi::edit::ReferenceEdit;
    let (session, mut d, dest) = real(deep + 1, 1);
    let all = tracks(&d);
    let juno = [format!("d{dest}")];
    // Every sequence but the first plays only the one before it.
    for pair in all.windows(2) {
        let [(verse, _), (seq, lane)] = pair else {
            panic!("a pair");
        };
        let own = LaneEdit::SetDest {
            seq: *seq,
            lane: *lane,
            dest: None,
        };
        assert!(d.edit(EditCommand::Lane { edit: own }));
        let edit = ReferenceEdit::Insert {
            seq: *seq,
            lane: *lane,
            tick: 4 * Q,
            target: *verse,
            length: None,
            loop_count: 1,
            transpose: 0,
        };
        assert!(d.edit(EditCommand::Reference { edit }));
    }
    // All but the last sequence's tracks hide.
    for (seq, lane) in &all[..deep] {
        let edit = LaneEdit::SetHidden {
            seq: *seq,
            lanes: vec![*lane],
            hidden: true,
        };
        assert!(d.edit(EditCommand::Lane { edit }));
    }
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    assert_eq!(columns(&d), juno, "heard, so in sight");
    let (main, song) = all[deep];
    let events = session.lane_events(main, song).unwrap().events;
    let kind = |e: &&EventRow| e.kind == EventKindRow::Reference;
    let id = events.iter().find(kind).unwrap().id;
    let edit = EventEdit::Delete { events: vec![id] };
    assert!(d.edit(EditCommand::Event { edit }));
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    assert!(columns(&d).is_empty(), "{:?}", columns(&d));
    d.undo();
    mx(&mut d, |m, d| m.refresh_if_needed(d));
    assert_eq!(columns(&d), juno, "back with Undo");
    session.close().unwrap();
}

#[test]
fn a_reference_keeps_the_channels_it_plays() {
    a_reference_keeps_the_channel(1);
}

#[test]
fn a_reference_in_a_reference_keeps_the_channels_it_plays() {
    a_reference_keeps_the_channel(2);
}

/// One mixer refresh in a song of 33 sequences of 4,000 notes. Run by
/// hand: `--ignored --nocapture`.
#[test]
#[ignore = "prints times"]
fn the_time_of_a_refresh_in_a_big_song() {
    let (session, mut d, _) = real(33, 4_000);
    let (seq, lane) = tracks(&d)[0];
    let time = |d: &mut DocumentModel, what: &str, each: &dyn Fn(&mut DocumentModel, usize)| {
        let mut took: Vec<f64> = (0..21)
            .map(|i| {
                each(d, i);
                let t = Instant::now();
                mx(d, |m, d| m.refresh_if_needed(d));
                t.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        let first = took[0];
        took.sort_by(f64::total_cmp);
        println!("== {what}: median {:.3} ms, first {first:.3} ms", took[10]);
    };
    // Touches no track, as a mixer edit does.
    let mixer_edit = |d: &mut DocumentModel, i: usize| {
        let edit = SequenceEdit::Rename {
            seq,
            name: format!("Name {i}"),
        };
        assert!(d.edit(EditCommand::Sequence { edit }));
    };
    let note_edit = |d: &mut DocumentModel, i: usize| {
        let row = EventRow {
            pitch: 40,
            velocity: 0x8000,
            duration: Q / 8,
            ..EventRow::blank(0, i as i64 * Q, EventKindRow::Note)
        };
        let edit = EventEdit::Insert {
            seq,
            lane,
            events: vec![row],
        };
        assert!(d.edit(EditCommand::Event { edit }));
    };
    time(&mut d, "nothing hidden, mixer edit", &mixer_edit);
    time(&mut d, "nothing hidden, note edit", &note_edit);
    let (hseq, hlane) = tracks(&d)[32];
    let hidden = LaneEdit::SetHidden {
        seq: hseq,
        lanes: vec![hlane],
        hidden: true,
    };
    assert!(d.edit(EditCommand::Lane { edit: hidden }));
    time(&mut d, "one hidden, mixer edit", &mixer_edit);
    time(&mut d, "one hidden, note edit", &note_edit);
    session.close().unwrap();
}

// A channel a hidden and a visible track share (the join).

/// Vox (30) and Double (33) on Audio 1 (strip 5), Keys (31) and Pads (34)
/// on Piano (strip 6), Juno (32) and Bass (35) on the external 9: the
/// first of each pair hidden, with its input or effects its own.
fn shared_fake() -> FakeSession {
    let f = hiding_fake();
    let mut rows = f.lanes_of(3);
    for (at, id) in [(0, 33), (1, 34), (2, 35)] {
        let mut l = rows[at].clone();
        (l.id, l.name) = (id, format!("Seen {id}"));
        rows[at].hidden = true;
        rows.push(l);
    }
    f.set_lanes(3, rows);
    f
}

/// The tracks the edits sent since `from` were on.
fn edited(f: &FakeSession, from: usize) -> Vec<u64> {
    use vizdaw_ffi::edit::{EditCommand, LaneEdit};
    let lane = |e: &EditCommand| match e {
        EditCommand::Lane { edit } => match edit {
            LaneEdit::SetFlags { lane, .. } | LaneEdit::SetMonitor { lane, .. } => *lane,
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    f.edits()[from..].iter().map(lane).collect()
}

/// What each strip control works on in the Mix view: the input of strip 5,
/// the MIDI effects of strip 6, and what R of external strip 9 arms.
fn worked_on(d: &DocumentModel) -> [Option<u64>; 3] {
    const P: MixerPlacement = MixerPlacement::View;
    let m = d.mixer().unwrap();
    let (audio, piano) = (m.strip(5).unwrap(), m.strip(6).unwrap());
    let id = |l: Option<&vizdaw_ffi::snapshot::LaneRow>| l.map(|l| l.id);
    [
        id(m.input_lane(d, audio)),
        id(m.midi_fx_lane(d, piano, P)),
        id(m.midi_lane(d, 9, P)),
    ]
}

#[test]
fn a_shared_channels_controls_work_on_the_visible_track() {
    let (f, mut d) = make_with(shared_fake());
    assert_eq!(worked_on(&d), [Some(33), Some(34), Some(35)]);
    let m = d.mixer().unwrap();
    let fx = m.midi_strip_fx_target(&d, 9, MixerPlacement::View);
    assert_eq!(fx.map(|l| l.id), Ok(35));
    let from = f.edits().len();
    mx(&mut d, |m, d| {
        m.toggle_arm(d, 5);
        m.cycle_monitor(d, 5);
    });
    assert_eq!(edited(&f, from), [33, 33]);

    // A file can say a hidden track is armed: it is still not the one.
    let f = shared_fake();
    let mut rows = f.lanes_of(3);
    rows[..3].iter_mut().for_each(|l| l.arm = true);
    f.set_lanes(3, rows);
    let (f, mut d) = make_with(f);
    assert_eq!(worked_on(&d), [Some(33), Some(34), Some(35)]);
    mx(&mut d, |m, d| m.cycle_monitor(d, 5));
    assert_eq!(edited(&f, 0), [33]);
}

/// The visible track is in another sequence, so the strip stays, and of
/// the shown sequence only a hidden track plays it: nothing changes that
/// one unseen. R does work: it brings the track back.
#[test]
fn a_channel_kept_from_elsewhere_does_not_change_a_hidden_track() {
    let f = shared_fake();
    let rows = f.lanes_of(3);
    f.set_lanes(1, rows[3..].to_vec());
    f.set_lanes(3, rows[..3].to_vec());
    let (f, mut d) = make_with(f);
    assert_eq!(columns(&d), ALL, "every strip stays");
    let [input, fx, arms] = worked_on(&d);
    assert_eq!((input, fx, arms), (None, None, Some(32)));
    // The external strip's effects are left alone too, and both empty
    // sections say why; the left pane is not asked whether it is in sight.
    const P: MixerPlacement = MixerPlacement::View;
    let m = d.mixer().unwrap();
    let id = |l: Result<&vizdaw_ffi::snapshot::LaneRow, &'static str>| l.map(|l| l.id);
    let hidden = Err("Its track in this sequence is hidden.");
    assert_eq!(id(m.midi_strip_fx_target(&d, 9, P)), hidden);
    assert_eq!(id(m.midi_fx_target(&d, m.strip(6).unwrap(), P)), hidden);
    d.select_track(32, false);
    let m = d.mixer().unwrap();
    let pane = MixerPlacement::Strip;
    assert_eq!(id(m.midi_strip_fx_target(&d, 9, pane)), Ok(32));
    let other = m.midi_fx_target(&d, m.strip(6).unwrap(), pane);
    assert_eq!(id(other), Err(vizdaw_app::mixer::NO_TRACK_THROUGH_STRIP));
    let from = f.edits().len();
    mx(&mut d, |m, d| m.cycle_monitor(d, 5));
    assert!(edited(&f, from).is_empty());
    let m = d.mixer().unwrap();
    assert!(m.can_arm(&d, m.strip(5).unwrap()));
    mx(&mut d, |m, d| {
        m.toggle_arm(d, 5);
        m.toggle_midi_arm(d, 32);
    });
    assert_eq!(edited(&f, from), [30, 32]);
    let hidden: Vec<u64> = d.hidden_lanes().map(|l| l.id).collect();
    assert_eq!(hidden, [31], "both are back in sight");
}

/// The left pane on a hidden track (selected in its editor) shows that
/// track's strip: its controls work on it.
#[test]
fn the_left_pane_works_on_the_hidden_track_it_shows() {
    let f = hiding_fake();
    let mut rows = f.lanes_of(3);
    rows.iter_mut().for_each(|l| l.hidden = true);
    f.set_lanes(3, rows);
    let (_f, mut d) = make_with(f);
    let lane = |d: &DocumentModel| {
        let m = d.mixer().unwrap();
        m.input_lane(d, m.strip(5).unwrap()).map(|l| l.id)
    };
    d.select_track(30, false);
    assert_eq!(lane(&d), None, "the pane is closed");
    mx(&mut d, |m, _| m.appeared(MixerPlacement::Strip));
    assert_eq!(lane(&d), Some(30));
    d.select_track(31, false);
    assert_eq!(lane(&d), None, "it shows another");
    let m = d.mixer().unwrap();
    let fx = m.midi_fx_lane(&d, m.strip(6).unwrap(), MixerPlacement::Strip);
    assert_eq!(fx.map(|l| l.id), Some(31));
}
