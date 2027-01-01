//! Co-Producer's own preview branches (gap slice spec §12 C1, Task 17):
//! the commands that are not pure model edits, and the layout's marks and
//! record modes. Each describes its outcome without running it, and
//! always asks. Offline, with the test plug-ins in the catalog.

mod common;
#[path = "common/in_place.rs"]
mod in_place;

use core_model::command::{Command, MixerCmd};
use core_model::ids::{EventId, LaneId};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vizdaw_ffi::co_producer::{CoProducerApproval, PlannedRow, PreviewRow};
use vizdaw_ffi::co_producer_fixture::{self, Fixture, GAIN, flag, int, text};
use vizdaw_ffi::control::ControlArg;
use vizdaw_ffi::{
    BitDepthRow, JobRow, JobStateRow, MidiImportRequestRow, ProjectFormatRow, Session, VizError,
};

static SERIAL: Mutex<()> = Mutex::new(());

/// One test at a time; offline; the test plug-ins in the catalog.
fn serial() -> MutexGuard<'static, ()> {
    let g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    vizdaw_ffi::host::force_offline();
    vizdaw_ffi::host::set_offline_rate(48_000.0);
    vizdaw_ffi::catalog::add_test_bundle(&test_plugins::bundle()).unwrap();
    g
}

fn fixture() -> (Arc<Session>, Fixture) {
    co_producer_fixture::build().expect("the fixture song")
}

fn planned(id: &str, args: Vec<ControlArg>) -> Vec<PlannedRow> {
    vec![PlannedRow {
        id: id.into(),
        args,
    }]
}

fn preview(s: &Session, plan: Vec<PlannedRow>) -> PreviewRow {
    s.co_producer_preview(plan).expect("the preview")
}

fn plugins_off(plugin: &str) -> Vec<PlannedRow> {
    planned(
        "plugins.set_enabled",
        vec![text("plugin", plugin), flag("on", false)],
    )
}

fn locator_set(index: u64, tick: u64) -> Vec<PlannedRow> {
    planned("locator.set", vec![int("index", index), int("tick", tick)])
}

fn punch(start: u64, end: u64) -> Vec<PlannedRow> {
    planned(
        "transport.set_punch",
        vec![int("start", start), int("end", end)],
    )
}

fn normalize(events: &[u64], peak_db: &str) -> Vec<PlannedRow> {
    let list: Vec<String> = events.iter().map(u64::to_string).collect();
    planned(
        "region.normalize",
        vec![text("peak_db", peak_db), text("events", &list.join(","))],
    )
}

fn convert(media: u64) -> Vec<PlannedRow> {
    planned("media.convert", vec![int("media", media)])
}

/// An absolute path on every platform (`/tmp/...` is not absolute on Windows).
fn abs(name: &str) -> String {
    std::env::temp_dir()
        .join(name)
        .to_string_lossy()
        .into_owned()
}

fn relink(media: u64, path: &str) -> Vec<PlannedRow> {
    planned(
        "media.relink",
        vec![int("media", media), text("path", path)],
    )
}

/// Every file under `dir`, by path, with its bytes.
fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                todo.push(p);
            } else {
                out.insert(p.clone(), std::fs::read(&p).unwrap());
            }
        }
    }
    out
}

/// The song's media folder.
fn media_dir(s: &Session, fx: &Fixture) -> PathBuf {
    PathBuf::from(s.media_file(fx.own_media).unwrap())
        .parent()
        .unwrap()
        .to_path_buf()
}

/// What the sheet says, item by item.
fn words(p: &PreviewRow) -> Vec<(String, String)> {
    p.items
        .iter()
        .map(|i| (i.thing.clone(), i.change.clone()))
        .collect()
}

fn pair(thing: &str, change: &str) -> (String, String) {
    (thing.into(), change.into())
}

#[test]
fn branches_describe_and_always_ask() {
    let _g = serial();
    let (s, fx) = fixture();
    let before = s.debug_document_json();
    let media = media_dir(&s, &fx);
    let on_disk = files(&media);
    let elsewhere = std::env::temp_dir().join("elsewhere.caf");
    let plans = [
        plugins_off(GAIN),
        locator_set(3, 61_440),
        punch(61_440, 122_880),
        normalize(&[fx.own_region], "-1"),
        planned("transport.set_overdub", vec![flag("on", true)]),
        planned("locator.clear", vec![int("index", 3)]),
        convert(fx.own_media),
        relink(fx.own_media, elsewhere.to_str().unwrap()),
        planned("file.project_settings", vec![text("rate", "44100")]),
        planned(
            "surface.add",
            vec![
                text("type", "mcu"),
                text("input", "Port A"),
                text("output", "Port B"),
            ],
        ),
        planned("surface.unlearn", vec![text("command", "transport.play")]),
    ];
    for plan in plans {
        let p = preview(&s, plan.clone());
        assert!(
            p.needs_yes && !p.items.is_empty() && p.items.iter().all(|i| i.composers_work),
            "{plan:?}: {p:?}"
        );
        assert_eq!(s.debug_document_json(), before, "a branch runs nothing");
        assert_eq!(files(&media), on_disk, "a branch writes no file");
    }
}

#[test]
fn branches_say_what_the_apply_will_do() {
    let _g = serial();
    let (s, fx) = fixture();
    let cases = [
        (
            plugins_off(GAIN),
            vec![pair(
                "Plug-in \"Test Gain\"",
                "turned off in every open song",
            )],
        ),
        (
            planned(
                "plugins.set_enabled",
                vec![text("plugin", GAIN), flag("on", true)],
            ),
            vec![pair(
                "Plug-in \"Test Gain\"",
                "turned on in every open song",
            )],
        ),
        (
            planned("transport.set_overdub", vec![flag("on", true)]),
            vec![pair("The song", "overdub on")],
        ),
        (
            planned("transport.set_overdub", vec![flag("on", false)]),
            vec![pair("The song", "overdub off")],
        ),
        (
            punch(61_440, 122_880),
            vec![pair("The song", "punch range set to 2.1.0 to 3.1.0")],
        ),
        (
            locator_set(3, 61_440),
            vec![pair("The song", "locator 3 set to 2.1.0")],
        ),
        (
            planned("locator.clear", vec![int("index", 3)]),
            vec![pair("The song", "locator 3 cleared")],
        ),
        (
            normalize(&[fx.own_region], "-1"),
            vec![pair("Region \"loop\"", "normalized to \u{2212}1.0 dB")],
        ),
        (
            convert(fx.own_media),
            vec![pair(
                "Media \"loop\"",
                "converted to the project's format (new files beside the originals)",
            )],
        ),
        (
            relink(fx.own_media, &abs("take two.wav")),
            vec![pair("Media \"loop\"", "relinked to take two.wav")],
        ),
        (
            planned("file.project_settings", vec![text("rate", "44100")]),
            vec![pair(
                "The song",
                "project format 48 kHz 24-bit → 44.1 kHz 24-bit",
            )],
        ),
        (
            planned(
                "surface.add",
                vec![
                    text("type", "mcu"),
                    text("input", "Port A"),
                    text("output", "Port B"),
                ],
            ),
            vec![pair("Surface \"Port A\"", "added")],
        ),
        (
            planned("surface.unlearn", vec![text("command", "transport.play")]),
            vec![pair("Surface \"MIDI learn\"", "control \"Play\" unlearned")],
        ),
        (
            planned(
                "surface.unlearn",
                vec![text("target", &format!("fader:{}", fx.own_bus))],
            ),
            vec![pair(
                "Surface \"MIDI learn\"",
                &format!(
                    "control \"{} fader\" unlearned",
                    s.mixer()
                        .unwrap()
                        .strips
                        .iter()
                        .find(|st| st.id == fx.own_bus)
                        .unwrap()
                        .name
                ),
            )],
        ),
    ];
    for (plan, want) in cases {
        assert_eq!(words(&preview(&s, plan.clone())), want, "{plan:?}");
    }
}

#[test]
fn a_surface_removal_names_the_surface() {
    let _g = serial();
    let (s, _fx) = fixture();
    vizdaw_ffi::surfaces::debug_reset();
    vizdaw_ffi::surfaces::debug_add_ports(vec!["Port C".into(), "Port D".into()]);
    let id = vizdaw_ffi::surfaces::surface_add(
        vizdaw_ffi::surfaces::SurfaceKindRow::Mcu,
        "Port C".into(),
        "Port D".into(),
        None,
    )
    .unwrap();
    let p = preview(
        &s,
        planned("surface.remove", vec![int("surface", u64::from(id))]),
    );
    assert_eq!(words(&p), vec![pair("Surface \"Port C\"", "removed")]);
    assert!(p.needs_yes);
    assert_eq!(vizdaw_ffi::surfaces::surface_list().len(), 1, "nothing ran");
    vizdaw_ffi::surfaces::debug_reset();
}

#[test]
fn branches_refuse_hostile_input() {
    let _g = serial();
    let (s, fx) = fixture();
    let before = s.debug_document_json();
    let cases: Vec<(Vec<PlannedRow>, &str)> = vec![
        (convert(999_999), "`media` names no media item"),
        (
            relink(999_999, &abs("a.wav")),
            "`media` names no media item",
        ),
        (normalize(&[999_999], "-1"), "`events`"),
        (normalize(&[fx.own_region], "-97"), "`peak_db`"),
        (normalize(&[fx.own_region], "loud"), "`peak_db`"),
        (normalize(&[fx.own_region], "1"), "`peak_db`"),
        (
            planned(
                "region.normalize",
                vec![text("peak_db", "-1"), text("events", "1,1")],
            ),
            "`events`",
        ),
        (plugins_off("clap:nobody.has.this"), "`plugin`"),
        (plugins_off("built-in-synth"), "`plugin`"),
        (punch(122_880, 61_440), "`end` must be after `start`"),
        (punch(61_440, 61_440), "`end` must be after `start`"),
        (
            planned("surface.remove", vec![int("surface", 15)]),
            "`surface` names no surface",
        ),
        (
            planned("surface.unlearn", vec![text("command", "no.such")]),
            "`command`",
        ),
        (
            planned("surface.unlearn", vec![text("target", "fader:999999")]),
            "`target`",
        ),
        (
            planned(
                "surface.unlearn",
                vec![text("target", "fader:1"), text("command", "transport.play")],
            ),
            "exactly one of `target` and `command`",
        ),
        (planned("surface.unlearn", vec![]), "exactly one"),
    ];
    // The notes of a MIDI track are not audio regions.
    let note = s
        .lane_events(fx.seq, fx.own_midi)
        .unwrap()
        .events
        .first()
        .unwrap()
        .id;
    let mut cases = cases;
    cases.push((normalize(&[note], "-1"), "is not an audio region"));
    vizdaw_ffi::surfaces::debug_reset();
    for (plan, want) in cases {
        match s.co_producer_preview(plan.clone()) {
            Err(VizError::Model { message }) => {
                assert!(message.contains(want), "{plan:?}: {message}")
            }
            other => panic!("{plan:?}: {other:?}"),
        }
        assert_eq!(s.debug_document_json(), before, "{plan:?} changed the song");
    }
}

/// The binding rule of Tasks 12–16: a partly named form is refused and
/// never falls back to the selection.
#[test]
fn partly_named_branch_forms_are_refused() {
    let _g = serial();
    let (s, fx) = fixture();
    let before = s.debug_document_json();
    for (plan, want) in [
        (
            planned("region.normalize", vec![text("peak_db", "-1")]),
            "name the regions' `events` and the `peak_db`",
        ),
        (
            // The registry's dialog rule refuses it first, naming the level.
            planned(
                "region.normalize",
                vec![text("events", &fx.own_region.to_string())],
            ),
            "pass `peak_db`",
        ),
        (
            planned("media.relink", vec![int("media", fx.own_media)]),
            "pass `path`",
        ),
        (
            planned("media.relink", vec![text("path", &abs("a.wav"))]),
            "name the media item's `media` and the file's `path`",
        ),
        (
            planned("media.convert", vec![]),
            "name the media item's `media`",
        ),
    ] {
        match s.co_producer_preview(plan.clone()) {
            Err(VizError::Model { message }) => {
                assert!(message.contains(want), "{plan:?}: {message}")
            }
            other => panic!("{plan:?}: {other:?}"),
        }
        assert_eq!(s.debug_document_json(), before);
    }
}

fn wait(s: &Session, id: u64) -> JobRow {
    let until = Instant::now() + common::wait_limit();
    loop {
        let j = s.job(id).unwrap();
        if j.state != JobStateRow::Running {
            return j;
        }
        assert!(Instant::now() < until, "the job still runs");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A float CAF of `frames` stereo frames at `rate`.
fn caf(path: &Path, rate: u32, frames: usize) {
    use core_media::caf::{CafWriter, WriteMode};
    let mut w = CafWriter::create(
        path,
        rate,
        2,
        core_model::format::BitDepth::Float32,
        WriteMode::Normal,
    )
    .unwrap();
    w.write(&vec![0.25f32; frames * 2]).unwrap();
    w.finish().unwrap();
}

/// A saved 48 kHz song whose one imported item's file was replaced by a
/// 44.1 kHz one, opened again: the session, its package and the item.
fn song_to_convert(dir: &Path) -> (Arc<Session>, PathBuf, u64) {
    let src = dir.join("one.caf");
    caf(&src, 48_000, 48_000);
    let s = Session::new_demo().unwrap();
    let id = s
        .import_audio(vec![src.display().to_string()], None)
        .unwrap();
    assert_eq!(wait(&s, id).state, JobStateRow::Done);
    let pkg = dir.join("Old.vizdaw");
    s.save_as(pkg.display().to_string()).unwrap();
    s.close().unwrap();
    std::fs::remove_file(pkg.join("Media/one.caf")).unwrap();
    caf(&pkg.join("Media/one.caf"), 44_100, 48_000);
    let s = Session::open(pkg.display().to_string()).unwrap();
    let one = s
        .media()
        .unwrap()
        .into_iter()
        .find(|m| m.name == "one")
        .unwrap()
        .id;
    (s, pkg, one)
}

/// `media.convert`'s real run of one named item writes only new files:
/// every file there before keeps its bytes, and none goes.
#[test]
fn converting_overwrites_nothing() {
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, pkg, one) = song_to_convert(dir.path());
    let before = files(&pkg.join("Media"));
    let p = preview(&s, convert(one));
    assert!(p.needs_yes);
    assert_eq!(
        files(&pkg.join("Media")),
        before,
        "the preview wrote nothing"
    );
    let id = s.convert_media_item(one).unwrap();
    let j = wait(&s, id);
    assert_eq!(j.state, JobStateRow::Done, "{j:?}");
    let after = files(&pkg.join("Media"));
    for (path, bytes) in &before {
        assert_eq!(
            after.get(path),
            Some(bytes),
            "{} was replaced",
            path.display()
        );
    }
    assert!(after.len() > before.len(), "a new file beside the original");
    let item = s
        .media()
        .unwrap()
        .into_iter()
        .find(|m| m.id == one)
        .unwrap();
    assert_eq!((item.offline, item.sample_rate), (None, 48_000));
    assert_ne!(item.path, "Media/one.caf");
    // An item already in the project format has nothing to convert.
    match s.convert_media_item(one) {
        Err(VizError::Model { message }) => assert!(message.contains("already"), "{message}"),
        other => panic!("{other:?}"),
    }
    match s.convert_media_item(999_999) {
        Err(VizError::Model { .. }) => {}
        other => panic!("{other:?}"),
    }
    s.close().unwrap();
}

/// `media.relink`'s real run imports the chosen file as a new one: the
/// source and every file of the song keep their bytes.
#[test]
fn relinking_overwrites_nothing() {
    let _g = serial();
    let dir = tempfile::tempdir().unwrap();
    let (s, pkg, one) = song_to_convert(dir.path());
    let src = dir.path().join("other.caf");
    caf(&src, 44_100, 48_000);
    let source = std::fs::read(&src).unwrap();
    let before = files(&pkg.join("Media"));
    let id = s.relink_media(one, src.display().to_string()).unwrap();
    let j = wait(&s, id);
    assert_eq!(j.state, JobStateRow::Done, "{j:?}");
    assert_eq!(
        std::fs::read(&src).unwrap(),
        source,
        "the source is untouched"
    );
    let after = files(&pkg.join("Media"));
    for (path, bytes) in &before {
        assert_eq!(
            after.get(path),
            Some(bytes),
            "{} was replaced",
            path.display()
        );
    }
    s.close().unwrap();
}

/// Review fix round 1: the punch range and locators are said in the meter
/// of the sequence the window's transport counts in, not the lowest-id
/// one; with none shown, the lowest-id one.
#[test]
fn marks_are_said_in_the_shown_sequences_meter() {
    let _g = serial();
    let (s, _fx) = fixture();
    let mut ids: Vec<u64> = s
        .snapshot()
        .unwrap()
        .sequences
        .iter()
        .map(|q| q.id)
        .collect();
    ids.sort_unstable();
    let lowest = ids[0];
    // A later sequence that takes 3/4 from its start (one whose later
    // meter entries allow it).
    let shown = ids[1..]
        .iter()
        .copied()
        .find(|seq| {
            s.run_chore(
                "transport.set_meter".into(),
                vec![int("seq", *seq), int("index", 0), text("meter", "3/4")],
            )
            .is_ok()
        })
        .expect("a sequence in 3/4");
    let said = |shown: Option<u64>, plan: Vec<PlannedRow>| {
        words(&s.co_producer_preview_shown(plan, shown).unwrap())
    };
    // A bar of 4/4 is a bar and a beat of 3/4.
    assert_eq!(
        said(Some(shown), locator_set(3, 61_440)),
        vec![pair("The song", "locator 3 set to 2.2.0")]
    );
    assert_eq!(
        said(Some(shown), punch(61_440, 122_880)),
        vec![pair("The song", "punch range set to 2.2.0 to 3.3.0")]
    );
    assert_eq!(
        said(Some(lowest), locator_set(3, 61_440)),
        vec![pair("The song", "locator 3 set to 2.1.0")]
    );
    for none in [None, Some(999_999)] {
        assert_eq!(
            said(none, locator_set(3, 61_440)),
            vec![pair("The song", "locator 3 set to 2.1.0")],
            "{none:?}"
        );
    }
}

const STAMP: &str = "2026-12-15 12-00";

/// Gap slice spec §12 C2, review fix round 1: work the apply starts that
/// lands after Co-Producer left (a job, Normalize's measure) still lands
/// in its open request, so its step is "Co-Producer: …".
#[test]
fn work_that_lands_after_leaving_is_co_producers_step() {
    let _g = serial();
    // The convert job.
    let dir = tempfile::tempdir().unwrap();
    let (s, _pkg, one) = song_to_convert(dir.path());
    s.co_producer_begin("convert the loop".into()).unwrap();
    s.co_producer_enter(STAMP.into()).unwrap();
    let id = s.convert_media_item(one).unwrap();
    s.co_producer_leave();
    assert_eq!(wait(&s, id).state, JobStateRow::Done);
    let label = s.co_producer_end().unwrap().expect("a step");
    assert!(label.starts_with("Co-Producer: "), "{label}");
    assert_eq!(
        s.snapshot().unwrap().undo_label.as_deref(),
        Some(label.as_str())
    );
    // The project format job.
    s.co_producer_begin("change the rate".into()).unwrap();
    s.co_producer_enter(STAMP.into()).unwrap();
    let id = s
        .set_project_format(vizdaw_ffi::ProjectFormatRow {
            sample_rate: 44_100,
            depth: vizdaw_ffi::BitDepthRow::Int24,
        })
        .unwrap();
    s.co_producer_leave();
    assert_eq!(wait(&s, id).state, JobStateRow::Done);
    let label = s.co_producer_end().unwrap().expect("a step");
    assert!(label.starts_with("Co-Producer: "), "{label}");
    s.close().unwrap();

    // Normalize, queued while acting, measured after leaving: a region of
    // a quarter-level file.
    let src = dir.path().join("quarter.caf");
    caf(&src, 48_000, 48_000);
    let s = Session::new_demo().unwrap();
    let seq = s.snapshot().unwrap().sequences[0].id;
    let id = s
        .import_audio(
            vec![src.display().to_string()],
            Some(vizdaw_ffi::ImportTargetRow {
                seq,
                lane: None,
                tick: 0,
            }),
        )
        .unwrap();
    assert_eq!(wait(&s, id).state, JobStateRow::Done);
    s.save_as(dir.path().join("N.vizdaw").display().to_string())
        .unwrap();
    let lane = s.lanes(seq).unwrap().last().unwrap().id;
    let region = s.lane_events(seq, lane).unwrap().events[0].id;
    let normalize = |co_producer: bool, peak: f32| {
        let until = Instant::now() + common::wait_limit();
        loop {
            match s.normalize_regions_joined(vec![region], peak, co_producer) {
                Ok(_) => break,
                Err(VizError::Busy { .. }) if Instant::now() < until => {
                    let _ = s.idle();
                    std::thread::sleep(Duration::from_millis(5));
                }
                other => panic!("{other:?}"),
            }
        }
    };
    s.co_producer_begin("louder".into()).unwrap();
    s.co_producer_enter(STAMP.into()).unwrap();
    assert!(s.co_producer_acting());
    s.co_producer_leave();
    assert!(!s.co_producer_acting());
    normalize(true, -1.0);
    let label = s.co_producer_end().unwrap().expect("a step");
    assert!(label.starts_with("Co-Producer: "), "{label}");
    assert_eq!(
        s.snapshot().unwrap().undo_label.as_deref(),
        Some(label.as_str())
    );
    // Not queued by Co-Producer: the composer's own step.
    s.co_producer_begin("quieter".into()).unwrap();
    normalize(false, -3.0);
    assert_eq!(s.co_producer_end().unwrap(), None);
    assert_eq!(
        s.snapshot().unwrap().undo_label.as_deref(),
        Some("Normalize")
    );
}

// Bounce in Place.

/// One test at a time with the ones above, and set up as a bounce's are.
fn bounce_serial() -> (MutexGuard<'static, ()>, MutexGuard<'static, ()>) {
    (serial(), in_place::serial())
}

fn bounce_track(seq: u64, lane: LaneId) -> Vec<PlannedRow> {
    planned(
        "track.bounce_in_place",
        vec![int("seq", seq), int("lane", lane.0)],
    )
}

fn bounce_regions(seq: u64, regions: &[EventId]) -> Vec<PlannedRow> {
    let ids: Vec<String> = regions.iter().map(|r| r.0.to_string()).collect();
    planned(
        "region.bounce_in_place",
        vec![int("seq", seq), text("events", &ids.join(","))],
    )
}

#[track_caller]
fn refused(s: &Session, plan: Vec<PlannedRow>, why: &str) {
    match s.co_producer_preview(plan) {
        Err(VizError::Model { message } | VizError::Busy { message }) => assert_eq!(message, why),
        other => panic!("{other:?}"),
    }
}

const PAD_BOUNCED: &str = "bounced to a new track \"Pad (bounced)\", then muted";

#[test]
fn a_bounce_previews_its_track() {
    let _g = bounce_serial();
    let (d, pad, vox) = in_place::two();
    let (s, seq) = (&d.x.s, d.x.seq.0);
    let before = s.debug_document_json();
    let p = preview(s, bounce_track(seq, pad));
    assert_eq!(words(&p), [pair("Track Pad", PAD_BOUNCED)]);
    assert!(p.needs_yes);
    let both = planned(
        "track.bounce_in_place",
        vec![
            int("seq", seq),
            text("lanes", &format!("{},{}", vox.0, pad.0)),
        ],
    );
    assert_eq!(
        words(&preview(s, both)),
        [
            pair("Track Pad", PAD_BOUNCED),
            pair(
                "Track Vox",
                "bounced to a new track \"Vox (bounced)\", then muted"
            ),
        ]
    );
    // The second would find the first one running.
    let two = [bounce_track(seq, pad), bounce_track(seq, vox)].concat();
    refused(
        s,
        two,
        "One bounce at a time: name several tracks in its `lanes`, or several regions in its \
         `events`.",
    );
    assert_eq!(s.debug_document_json(), before);
    in_place::done(d.x);
}

fn delete_track(seq: u64, lane: LaneId) -> Vec<PlannedRow> {
    planned("track.delete", vec![int("seq", seq), int("lane", lane.0)])
}

/// The source must be there until the bounce has landed.
#[test]
fn a_bounce_is_the_last_of_its_plan() {
    let _g = bounce_serial();
    let (d, pad, vox) = in_place::two();
    let (s, seq) = (&d.x.s, d.x.seq.0);
    let why = "Put the bounce last. Delete or change the track in a new request, once the new \
               track is there.";
    let lost = [bounce_track(seq, pad), delete_track(seq, pad)].concat();
    refused(s, lost.clone(), why);
    // It would hear the gain from before.
    let normalize = normalize(&[1], "-1");
    refused(
        s,
        [normalize, bounce_track(seq, pad)].concat(),
        "Normalize goes on after its request. Bounce in a new request, once it is done.",
    );
    // Nor does it run without a preview, or with one of something else.
    s.co_producer_begin("bounce the pad".into()).unwrap();
    let fine = [delete_track(seq, vox), bounce_track(seq, pad)].concat();
    let token = preview(s, fine.clone()).token;
    s.co_producer_enter(STAMP.into()).unwrap();
    let take = |token: &str, plan: &[PlannedRow]| {
        s.co_producer_take(token.into(), plan.to_vec(), CoProducerApproval::Sheet)
    };
    for token in ["", &token] {
        let e = take(token, &lost).unwrap_err();
        assert_eq!(
            e,
            VizError::Model {
                message: why.into()
            }
        );
    }
    s.co_producer_leave();
    // Deleting another track first is fine.
    let p = preview(s, fine.clone());
    let rows = words(&p);
    assert!(rows[0].0.starts_with("Track 2, Vox"), "{rows:?}");
    assert_eq!(rows.last(), Some(&pair("Track Pad", PAD_BOUNCED)));
    s.co_producer_enter(STAMP.into()).unwrap();
    take(&p.token, &fine).unwrap();
    s.co_producer_leave();
    in_place::done(d.x);
}

/// A preview is refused when the bounce could not start.
#[test]
fn a_bounce_previews_only_when_it_can_start() {
    let _g = bounce_serial();
    let (d, pad, _) = in_place::two();
    let (s, seq) = (&d.x.s, d.x.seq.0);
    s.debug_hold_jobs(true).unwrap();
    let job = s
        .set_project_format(ProjectFormatRow {
            sample_rate: 44_100,
            depth: BitDepthRow::Int24,
        })
        .unwrap();
    let start = d.start(&[pad]).unwrap_err();
    let e = s.co_producer_preview(bounce_track(seq, pad)).unwrap_err();
    assert_eq!(e, start);
    let message = "Wait for the media job to finish.".into();
    assert_eq!(e, VizError::Busy { message });
    s.cancel_job(job).unwrap();
    s.debug_hold_jobs(false).unwrap();
    assert_eq!(d.wait(job).state, JobStateRow::Cancelled);
    // A MIDI import puts notes on a track.
    s.debug_hold_jobs(true).unwrap();
    let job = s
        .import_midi(MidiImportRequestRow {
            path: abs("one.mid"),
            new_project: false,
            seq,
            lane: Some(pad.0),
            tick: 0,
            channel_map: Vec::new(),
            split_channels: None,
            mpe: false,
            use_tempo: false,
        })
        .unwrap();
    let start = d.start(&[pad]).unwrap_err();
    let e = s.co_producer_preview(bounce_track(seq, pad)).unwrap_err();
    assert_eq!(e, start);
    let message = "Wait for the MIDI import to finish.".into();
    assert_eq!(e, VizError::Busy { message });
    s.cancel_job(job).unwrap();
    s.debug_hold_jobs(false).unwrap();
    d.wait(job);
    preview(s, bounce_track(seq, pad));
    in_place::done(d.x);
}

#[test]
fn a_bounce_previews_its_regions() {
    let _g = bounce_serial();
    let mut song = in_place::Song::new();
    let pad = song.pad;
    let regions = [song.region(pad, 0, 1), song.region(pad, 4, 1)];
    let x = song.open();
    let said = |regions: &[EventId]| words(&preview(&x.s, bounce_regions(x.seq.0, regions)));
    let n = |n: &str| [pair("Track Pad", &format!("{n} {PAD_BOUNCED}"))];
    assert_eq!(said(&regions), n("2 regions"));
    assert_eq!(said(&regions[..1]), n("1 region"));
    in_place::done(x);
}

#[test]
fn a_bounce_of_several_outputs_previews_how_many() {
    let _g = bounce_serial();
    let mut song = in_place::Song::played();
    song.run(Command::Mixer(MixerCmd::AddInstrumentOutput {
        dest: song.synth,
        index: 1,
        name: "Synth 2".into(),
    }));
    let pad = song.pad;
    let x = song.open();
    assert_eq!(
        words(&preview(&x.s, bounce_track(x.seq.0, pad))),
        [pair(
            "Track Pad",
            "bounced to a new track for each of its 2 channels that sounds, then muted"
        )]
    );
    in_place::done(x);
}

#[test]
fn a_bounce_of_an_external_instrument_is_refused() {
    let _g = bounce_serial();
    let mut song = in_place::Song::played();
    let hardware = song.b.dest("Hardware", "port:1", 0).unwrap();
    let ext = song.b.lane(song.seq, "Strings", Some(hardware)).unwrap();
    song.notes(ext, vec![in_place::note(0, 1)]);
    let x = song.open();
    refused(
        &x.s,
        bounce_track(x.seq.0, ext),
        "Strings plays an external instrument. Use Track Synth… to record it.",
    );
    in_place::done(x);
}

#[test]
fn a_bounce_without_a_plug_in_needs_its_own_yes() {
    let _g = bounce_serial();
    let mut song = in_place::Song::played();
    let (pad, strip) = (song.pad, song.strip);
    song.b
        .insert(strip, in_place::plugin("no.such.reverb", "Reverb X"))
        .unwrap();
    let x = song.open();
    x.loaded();
    let mut plan = bounce_track(x.seq.0, pad);
    refused(
        &x.s,
        plan.clone(),
        "Reverb X is missing. Bounce Pad without it? Give `without_missing` to say yes.",
    );
    plan[0].args.push(flag("without_missing", true));
    assert_eq!(
        words(&preview(&x.s, plan)),
        [
            pair("Track Pad", PAD_BOUNCED),
            pair(
                "Bounce in Place",
                "Reverb X is missing. Bounce Pad without it?"
            ),
        ]
    );
    in_place::done(x);
}

/// The names and mutes of the song's tracks.
fn tracks(s: &Session, seq: u64) -> Vec<(String, bool)> {
    let lanes = s.lanes(seq).unwrap();
    lanes.into_iter().map(|l| (l.name, l.mute)).collect()
}

fn undo_label(s: &Session) -> Option<String> {
    s.snapshot().unwrap().undo_label
}

/// Starts a bounce of "Pad" as Co-Producer, after an edit of its own.
fn co_producer_bounces(d: &in_place::Disk, pad: LaneId, vox: LaneId) -> u64 {
    let s = &d.x.s;
    s.co_producer_begin("bounce the pad".into()).unwrap();
    s.co_producer_enter(STAMP.into()).unwrap();
    s.edit(
        vizdaw_ffi::EditCommand::Lane {
            edit: vizdaw_ffi::LaneEdit::Rename {
                seq: d.x.seq.0,
                lane: vox.0,
                name: "Voice".into(),
            },
        },
        None,
    )
    .unwrap();
    s.debug_hold_jobs(true).unwrap();
    let job = d.start(&[pad]).unwrap();
    s.co_producer_leave();
    job
}

/// All that a request did is one step, the bounce too.
#[test]
fn a_bounce_lands_in_its_request() {
    let _g = bounce_serial();
    let (d, pad, vox) = in_place::two();
    let (s, seq) = (&d.x.s, d.x.seq.0);
    let before = tracks(s, seq);
    let job = co_producer_bounces(&d, pad, vox);
    s.debug_hold_jobs(false).unwrap();
    assert_eq!(d.wait(job).state, JobStateRow::Done);
    let said = s.bounce_in_place_report(job).unwrap().sentences;
    assert!(said[0].starts_with("Bounced Pad to “"), "{said:?}");
    let label = s.co_producer_end().unwrap().expect("a step");
    assert!(label.starts_with("Co-Producer: "), "{label}");
    assert_eq!(undo_label(s), Some(label));
    assert_eq!(tracks(s, seq).len(), 3);
    s.undo().unwrap();
    assert_eq!(tracks(s, seq), before);
    in_place::done(d.x);
}

/// A render can outlast its request. It then lands as a step of its own, and
/// Undo takes back that and nothing else.
#[test]
fn a_bounce_that_lands_after_its_request_is_its_own_step() {
    let _g = bounce_serial();
    let (d, pad, vox) = in_place::two();
    let (s, seq) = (&d.x.s, d.x.seq.0);
    let job = co_producer_bounces(&d, pad, vox);
    let label = s.co_producer_end().unwrap().expect("a step");
    let renamed = tracks(s, seq);
    // The composer goes on.
    s.debug_hold_jobs(false).unwrap();
    assert_eq!(d.wait(job).state, JobStateRow::Done);
    assert_eq!(undo_label(s).as_deref(), Some("Bounce in Place"));
    let names: Vec<_> = tracks(s, seq).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names.len(), 3);
    assert_eq!(names[1], "Pad (bounced)", "the composer's own");
    let said = s.bounce_in_place_report(job).unwrap().sentences;
    assert_eq!(
        said,
        ["Bounced Pad to “Pad (bounced)”. Pad is muted. Undo brings it back."]
    );
    s.undo().unwrap();
    assert_eq!(tracks(s, seq), renamed);
    assert_eq!(undo_label(s), Some(label));
    in_place::done(d.x);
}

#[test]
fn a_bounce_that_another_sequence_does_not_follow_is_told() {
    let _g = bounce_serial();
    let song = in_place::Song::played().used_with_a_fader();
    let pad = song.pad;
    let x = song.open();
    assert_eq!(
        words(&preview(&x.s, bounce_track(x.seq.0, pad))),
        [
            pair("Track Pad", PAD_BOUNCED),
            pair("Bounce in Place", in_place::OWN_FADER),
        ]
    );
    in_place::done(x);
}
