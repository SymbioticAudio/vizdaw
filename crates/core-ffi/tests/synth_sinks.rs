//! The Built-in Synth off macOS (plan H5, Task 3): `SynthSinks` makes a
//! SoundFont player when the font is there and says Ruling 4's sentence
//! when it isn't, and a bounce plays it.
//!
//! Each test runs again alone in a child of this test binary (the font is
//! loaded once per process, preflight F11). The child never reaches the
//! machine's audio session (preflight F6): its PipeWire and runtime folder
//! are an empty temp folder, and it only opens, bounces and waits.
#![cfg(not(target_os = "macos"))]

mod common;

use core_engine::backend::{MidiPortInfo, StereoBuf};
use core_engine::engine::SinkFactory;
use core_engine::render::Sink;
use core_engine::schedule::{TargetIdx, TargetKind};
use core_model::ids::PluginInstanceId;
use std::path::{Path, PathBuf};
use std::time::Instant;
use vizdaw_ffi::synth_sinks::SynthSinks;
use vizdaw_ffi::{
    BitDepthRow, BounceRangeRow, BounceRequestRow, BounceSourceRow, ContainerRow, JobRow,
    JobStateRow, Session,
};

/// Set in the child: the font it was given, or empty for none.
const CHILD: &str = "VIZDAW_TEST_SYNTH_CHILD";
/// The Mac's bounce of the demo song peaks here (its system synth, measured
/// 2026-12-03 for plan H5 Task 3); Linux's must be within 3 dB.
const MAC_DEMO_PEAK_DBFS: f64 = -11.97;
/// Ruling 4's sentence.
const NO_FONT: &str =
    "The Built-in Synth's sounds are not in this build. Run scripts/fetch-soundfont.sh.";

/// What a child runs with.
enum Font {
    /// The tiny test font, written to a temp file.
    Tiny,
    /// The real font from `VIZDAW_SOUNDFONT`.
    Real(PathBuf),
    /// None: `VIZDAW_SOUNDFONT` removed.
    Missing,
    /// A file that isn't a font (the tiny font cut short).
    Broken,
}

/// Runs `test` again alone in a child with `font`, away from the audio
/// session; answers whether the caller is that child (and so runs the body).
fn in_child(test: &str, font: Font) -> bool {
    if std::env::var_os(CHILD).is_some() {
        assert!(std::env::var_os("VIZDAW_AUDIO").is_none(), "VIZDAW_AUDIO");
        return true;
    }
    let tmp = tempfile::tempdir().unwrap();
    // An empty folder: no daemon listens there.
    let runtime = tmp.path().join("run");
    std::fs::create_dir(&runtime).unwrap();
    let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
    cmd.args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env_remove("VIZDAW_AUDIO")
        .env("XDG_RUNTIME_DIR", &runtime)
        .env("PIPEWIRE_RUNTIME_DIR", &runtime)
        .env("PIPEWIRE_REMOTE", runtime.join("pipewire-0"))
        .env("PULSE_SERVER", runtime.join("pulse-native"));
    match font {
        Font::Tiny => {
            let p = tmp.path().join("tiny.sf2");
            std::fs::write(&p, core_synth::testing::tiny_font()).unwrap();
            cmd.env(core_synth::FONT_ENV, &p).env(CHILD, &p);
        }
        Font::Real(p) => {
            cmd.env(core_synth::FONT_ENV, &p).env(CHILD, &p);
        }
        Font::Missing => {
            cmd.env_remove(core_synth::FONT_ENV).env(CHILD, "");
        }
        Font::Broken => {
            let p = tmp.path().join("broken.sf2");
            std::fs::write(&p, &core_synth::testing::tiny_font()[..100]).unwrap();
            cmd.env(core_synth::FONT_ENV, &p).env(CHILD, &p);
        }
    }
    let out = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    print!("{stdout}");
    eprint!("{}", String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{test} failed in its child");
    assert!(
        stdout.contains("test result: ok. 1 passed"),
        "the child did not run {test} exactly once"
    );
    false
}

/// The real font from `VIZDAW_SOUNDFONT`, or `None` (skip) unless
/// `VIZDAW_REQUIRE_SOUNDFONT=1`.
fn real_font() -> Option<PathBuf> {
    let p = std::env::var_os(core_synth::FONT_ENV).filter(|p| !p.is_empty());
    if p.is_none() {
        assert!(
            std::env::var("VIZDAW_REQUIRE_SOUNDFONT").as_deref() != Ok("1"),
            "VIZDAW_REQUIRE_SOUNDFONT=1, but {} names no font",
            core_synth::FONT_ENV
        );
        eprintln!("skipped: {} isn't set", core_synth::FONT_ENV);
    }
    p.map(PathBuf::from)
}

fn make(kind: &TargetKind) -> Result<Sink, String> {
    SynthSinks
        .make(TargetIdx(0), kind, 48_000.0, 512)
        .map_err(|e| e.to_string())
}

#[test]
fn the_sinks_make_a_soundfont_player() {
    if !in_child("the_sinks_make_a_soundfont_player", Font::Tiny) {
        return;
    }
    let Ok(Sink::Instrument(mut synth)) = make(&TargetKind::BuiltinSynth) else {
        panic!("no instrument");
    };
    synth.midi(0, &[0x90, 60, 100]);
    let mut out = StereoBuf::new(512);
    synth.render(512, &mut out);
    assert!(out.left.iter().any(|v| v.abs() > 1e-3), "silent");

    // No MIDI ports, and nothing but the Built-in Synth.
    let ports: Vec<MidiPortInfo> = SynthSinks.ports();
    assert!(ports.is_empty());
    assert!(make(&TargetKind::MidiVirtualSource).is_err());
    assert!(make(&TargetKind::PluginInstrument(PluginInstanceId(1))).is_err());
}

#[test]
fn without_a_font_the_sinks_say_so() {
    if !in_child("without_a_font_the_sinks_say_so", Font::Missing) {
        return;
    }
    assert!(std::env::var_os(core_synth::FONT_ENV).is_none());
    assert_eq!(
        make(&TargetKind::BuiltinSynth).err().as_deref(),
        Some(NO_FONT)
    );
    // A font appearing now isn't read: the failure is kept for the
    // process (preflight F11; review Minor 4).
    let dir = tempfile::tempdir().unwrap();
    let tiny = dir.path().join("tiny.sf2");
    std::fs::write(&tiny, core_synth::testing::tiny_font()).unwrap();
    // SAFETY: this child runs one test on one thread, and nothing else
    // reads the environment meanwhile.
    unsafe { std::env::set_var(core_synth::FONT_ENV, &tiny) };
    assert_eq!(
        make(&TargetKind::BuiltinSynth).err().as_deref(),
        Some(NO_FONT)
    );
}

/// Bounces the demo song's Song (12 bars) to a 24-bit WAV, without the
/// offline backend: the finished job, and the WAV's samples, left and
/// right interleaved.
fn bounce_demo() -> (JobRow, Vec<f32>) {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("Demo.vizdaw");
    let doc = core_engine::fixtures::demo_document().unwrap();
    let song = doc
        .sequences()
        .values()
        .find(|s| s.name == "Song")
        .unwrap()
        .id;
    core_model::file::save(&doc, &pkg).unwrap();
    let s = Session::open(pkg.display().to_string()).unwrap();
    let dest = dir.path().join("demo.wav");
    let id = s
        .bounce(BounceRequestRow {
            seq: song.0,
            source: BounceSourceRow::Mix,
            range: BounceRangeRow::Ticks {
                start: 0,
                end: 12 * core_engine::fixtures::BAR,
            },
            container: ContainerRow::Wav,
            depth: BitDepthRow::Int24,
            rate: 48_000,
            dither: false,
            path: Some(dest.display().to_string()),
            add_to_project: false,
            replace: false,
            loudness: None,
        })
        .unwrap();
    let j = wait_job(&s, id);
    assert_eq!(j.state, JobStateRow::Done, "{j:?}");
    let samples = wav24(&dest);
    (j, samples)
}

fn wait_job(s: &Session, id: u64) -> JobRow {
    let until = Instant::now() + common::wait_limit();
    loop {
        s.idle().unwrap();
        let j = s.job(id).unwrap();
        if j.state != JobStateRow::Running {
            return j;
        }
        assert!(Instant::now() < until, "job {id} still running");
        std::thread::yield_now();
    }
}

/// A 24-bit WAV's samples as floats.
fn wav24(p: &Path) -> Vec<f32> {
    let b = std::fs::read(p).unwrap();
    let mut at = 12;
    while at + 8 <= b.len() {
        let n = u32::from_le_bytes(b[at + 4..at + 8].try_into().unwrap()) as usize;
        if &b[at..at + 4] == b"data" {
            return b[at + 8..at + 8 + n]
                .chunks(3)
                .map(|c| (i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8) as f32 / 8_388_608.0)
                .collect();
        }
        at += 8 + n + (n & 1);
    }
    panic!("no data chunk in {}", p.display());
}

fn peak_dbfs(x: &[f32]) -> f64 {
    20.0 * f64::from(x.iter().fold(0f32, |m, v| m.max(v.abs()))).log10()
}

#[test]
fn a_bounce_plays_the_builtin_synth() {
    if !in_child("a_bounce_plays_the_builtin_synth", Font::Tiny) {
        return;
    }
    let (j, samples) = bounce_demo();
    let peak = peak_dbfs(&samples);
    assert!(peak > -60.0, "the bounce is silent ({peak:.1} dBFS)");
    assert!(j.problems.is_empty(), "{:?}", j.problems);
}

/// A bounce without the Built-in Synth's sounds is silent, and its job
/// says why in a problem line holding `why` (review Minor 1).
fn a_silent_bounce_says(why: &str) {
    let (j, samples) = bounce_demo();
    assert!(samples.iter().all(|v| *v == 0.0), "not silent");
    assert!(
        j.problems.iter().any(|p| p.contains(why)),
        "no word of {why:?} in {:?}",
        j.problems
    );
}

#[test]
fn a_bounce_without_a_font_says_why() {
    if !in_child("a_bounce_without_a_font_says_why", Font::Missing) {
        return;
    }
    a_silent_bounce_says(NO_FONT);
}

#[test]
fn a_bounce_with_a_broken_font_says_why() {
    if !in_child("a_bounce_with_a_broken_font_says_why", Font::Broken) {
        return;
    }
    a_silent_bounce_says("broken.sf2 can't be played");
}

#[test]
fn the_demo_bounce_peaks_near_the_macs() {
    let Some(font) = (match std::env::var_os(CHILD) {
        Some(_) => Some(PathBuf::new()),
        None => real_font(),
    }) else {
        return;
    };
    if !in_child("the_demo_bounce_peaks_near_the_macs", Font::Real(font)) {
        return;
    }
    let peak = peak_dbfs(&bounce_demo().1);
    println!("the demo song's bounce peaks at {peak:.2} dBFS");
    assert!(
        (peak - MAC_DEMO_PEAK_DBFS).abs() <= 3.0,
        "{peak:.2} dBFS, the Mac's {MAC_DEMO_PEAK_DBFS} dBFS"
    );
}
