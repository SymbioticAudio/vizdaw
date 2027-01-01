//! `region.open_external` and `region.reload_external`, the menu items,
//! the keys and the editor preference (slice 10g Task 4): Swift
//! `T/ExternalCommandsTests.swift`, ported by name with every assertion,
//! on `FakeOpener` and a temp folder; plus the application check, the
//! live opener's one argument (Review Focus 4), the stub choice and the
//! live tools every store-made document gets.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use core_control::bindings::{Chord, KeyPlace};
use core_control::registry::ArgValue;
use core_control::{ControlError, ErrorCode};
use vizdaw_app::commands::Ran;
use vizdaw_app::editing_prefs::{EditingPrefs, stub_requested};
use vizdaw_app::external::ExternalTools;
use vizdaw_app::external::live::{LiveOpener, direct_command, open_command};
use vizdaw_app::external::model::{IMPORTING_MESSAGE, NO_EDIT_MESSAGE, OPEN_FAILED_TITLE};
use vizdaw_app::external::opener::{ExternalOpener, FakeOpener};
use vizdaw_app::external::watcher::{FakeClock, FakeProbe, FileStamp};
use vizdaw_app::key_prefs::KeyBindings;
use vizdaw_app::region_commands::{
    self, ExternalEditorChoice, KeyAfter, NO_EDITOR, OPEN_EXTERNAL, RELOAD_EXTERNAL, REMOVE_FADES,
    RegionPrefs, editor_app,
};
use vizdaw_app::store::Opened;
use vizdaw_app::testing::{FakeSession, editor_fake};
use vizdaw_app::{DocumentModel, DocumentStore, Prefs};
use vizdaw_ffi::selection::SelectionRow;
use vizdaw_ffi::{JobKindRow, VizError};

const PATH: &str = "/tmp/p.vizdaw/Media/Edits/Kick edit 1.wav";
const EXTERNAL: [&str; 2] = [OPEN_EXTERNAL, RELOAD_EXTERNAL];

type Args = Vec<(String, ArgValue)>;

struct Rig {
    f: Arc<FakeSession>,
    m: DocumentModel,
    opener: Rc<FakeOpener>,
    probe: Rc<FakeProbe>,
}

/// Swift `demo()`: one document with fake tools; jobs stay running.
fn demo() -> Rig {
    let f = Arc::new(editor_fake());
    let mut m = DocumentModel::new(f.clone()).unwrap();
    let opener = Rc::new(FakeOpener::default());
    let probe = Rc::new(FakeProbe::default());
    m.set_external_tools(ExternalTools {
        opener: opener.clone(),
        probe: probe.clone(),
        clock: Rc::new(FakeClock::new()),
    });
    let r = Rig {
        f,
        m,
        opener,
        probe,
    };
    r.stamp(1000);
    r
}

impl Rig {
    /// The copy's stamp: `size` bytes, at one fixed time.
    fn stamp(&self, size: u64) {
        let modified = UNIX_EPOCH + Duration::from_secs(1_000);
        self.probe
            .set(Path::new(PATH), FileStamp { size, modified });
    }

    /// Swift `host.externalEditor = c`: stamped as the window does.
    fn editor(&mut self, c: ExternalEditorChoice) {
        self.m.set_region_prefs(RegionPrefs {
            editor: c,
            ..RegionPrefs::default()
        });
    }

    fn select(&mut self, events: &[u64]) {
        self.m.set_selection(SelectionRow {
            time_range: None,
            lanes: vec![],
            events: events.to_vec(),
        });
    }

    fn run(&mut self, id: &str, args: &[(String, ArgValue)]) -> Result<Ran, ControlError> {
        region_commands::run(id, args, &mut self.m)
    }

    /// The `open_external` calls the session took (Swift
    /// `externalOpened`).
    fn opened(&self) -> Vec<String> {
        self.f
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("open_external("))
            .collect()
    }

    fn job_kinds(&self) -> Vec<JobKindRow> {
        self.m.jobs().iter().map(|j| j.kind).collect()
    }
}

fn app(path: &str) -> Args {
    vec![("app".to_owned(), ArgValue::Text(path.to_owned()))]
}

fn failure(r: Result<Ran, ControlError>) -> ControlError {
    r.expect_err("a failure")
}

fn status(r: Result<Ran, ControlError>) -> Option<String> {
    r.expect("ran").status
}

fn not_an_application(path: &str) -> ControlError {
    ControlError::new(ErrorCode::Failed, format!("{path} is not an application."))
}

/// The script body that exits with status 0.
const EXIT_0: &str = if cfg!(windows) {
    "exit /b 0\r\n"
} else {
    "exit 0\n"
};

/// An editor the checks accept: a `.app` folder on macOS, an executable
/// file elsewhere (Ruling 6).
fn real_editor(dir: &Path) -> PathBuf {
    // Windows: an application is a file ending `.exe`, `.bat` or `.cmd`.
    let p = dir.join(if cfg!(windows) {
        "Editor.cmd"
    } else {
        "Editor.app"
    });
    if cfg!(target_os = "macos") {
        std::fs::create_dir_all(&p).unwrap();
    } else {
        script(&p, EXIT_0);
    }
    p
}

/// An executable shell script at `path` running `body`.
#[cfg(unix)]
fn script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A batch file at `path` running `body` (a `.cmd` file runs as it is).
#[cfg(windows)]
fn script(path: &Path, body: &str) {
    std::fs::write(path, format!("@echo off\r\n{body}")).unwrap();
}

/// The `../..` path from the working folder to `target` (which must be on
/// the working folder's drive: see [`temp_dir_for_relative`]).
fn relative_to_cwd(target: &Path) -> String {
    use std::path::Component::Normal;
    let cwd = std::env::current_dir().unwrap();
    let up: Vec<&str> = cwd
        .components()
        .filter(|c| matches!(c, Normal(_)))
        .map(|_| "..")
        .collect();
    let rest: Vec<String> = target
        .components()
        .filter_map(|c| match c {
            Normal(n) => Some(n.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    format!("{}/{}", up.join("/"), rest.join("/"))
}

/// A temp folder a relative path can reach from the working folder: on
/// Windows that is on the working folder's own drive (the runner's temp
/// folder can be on another), so it is made inside the working folder.
fn temp_dir_for_relative() -> tempfile::TempDir {
    if cfg!(windows) {
        tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap()
    } else {
        tempfile::tempdir().unwrap()
    }
}

// Ports of `T/ExternalCommandsTests.swift`.

#[test]
fn external_commands_check_their_arguments() {
    let mut r = demo();
    r.editor(ExternalEditorChoice::Stub);
    for events in [vec![], vec![5, 6]] {
        r.select(&events);
        for c in EXTERNAL {
            let e = failure(r.run(c, &[]));
            assert!(
                e.code == ErrorCode::Unavailable && e.message == "Select one audio region first.",
                "{c} {events:?}: {e:?}"
            );
        }
    }
    // A MIDI note: the core's refusal.
    r.select(&[9]);
    r.f.fail_next(
        "open_external",
        VizError::Model {
            message: "Event 9 is not an audio region; select one audio region.".into(),
        },
    );
    let e = failure(r.run(OPEN_EXTERNAL, &[]));
    assert!(
        e.code == ErrorCode::Failed && e.message.contains("not an audio region"),
        "{e:?}"
    );
    r.select(&[5]);
    // No editor, no `app`, no stub: the Settings message, no panel.
    r.editor(ExternalEditorChoice::None);
    let e = failure(r.run(OPEN_EXTERNAL, &[]));
    assert!(
        e.code == ErrorCode::Unavailable && e.message == NO_EDITOR,
        "{e:?}"
    );
    // An `app` that is missing or a plain file: refused before anything
    // is written.
    let dir = temp_dir_for_relative();
    let file = dir.path().join("Plain.app");
    std::fs::write(&file, b"").unwrap();
    r.editor(ExternalEditorChoice::Stub);
    // A folder not ending in .app, and a relative path to a real editor
    // (final review M6, M7).
    let plain = dir.path().join("Editor");
    std::fs::create_dir_all(&plain).unwrap();
    let bundle = real_editor(dir.path());
    let relative = relative_to_cwd(&bundle);
    assert!(Path::new(&relative).exists(), "the relative path names it");
    let missing = if cfg!(windows) {
        dir.path().join("Nope.cmd").display().to_string()
    } else {
        format!(
            "/Applications/Nope-{}.app",
            std::process::id() as u64 * 1_000_003
        )
    };
    for bad in [
        missing,
        file.display().to_string(),
        plain.display().to_string(),
        relative,
    ] {
        let e = failure(r.run(OPEN_EXTERNAL, &app(&bad)));
        assert_eq!(e, not_an_application(&bad), "{bad}");
    }
    // Reload of a region with no edit.
    let e = failure(r.run(RELOAD_EXTERNAL, &[]));
    assert!(
        e.code == ErrorCode::Unavailable && e.message == NO_EDIT_MESSAGE,
        "{e:?}"
    );
    // Only the note reached the core, which refused it (this fake
    // records only the calls it takes).
    assert!(r.opened().is_empty(), "only the note reached the core");
    assert!(r.opener.opened().is_empty() && r.f.applied_external().is_empty());
}

#[test]
fn open_answers_with_the_copys_path() {
    let mut r = demo();
    r.editor(ExternalEditorChoice::Stub);
    r.select(&[5]);
    assert_eq!(
        status(r.run(OPEN_EXTERNAL, &[])),
        Some(format!("editing {PATH}"))
    );
    assert_eq!(r.opened(), vec!["open_external(5)"]);
    assert_eq!(r.opener.opened(), vec![(PathBuf::from(PATH), None)]);
    assert_eq!(r.m.external_watched(), vec![5]);
    // `app` wins over the preference; a real editor passes.
    let dir = tempfile::tempdir().unwrap();
    let editor = real_editor(dir.path());
    r.editor(ExternalEditorChoice::App("/Applications/Other.app".into()));
    assert_eq!(
        status(r.run(OPEN_EXTERNAL, &app(&editor.display().to_string()))),
        Some(format!("editing {PATH}"))
    );
    assert_eq!(r.opener.opened().last().unwrap().1, Some(editor));
}

#[test]
fn reload_with_nothing_changed_answers_unchanged() {
    let mut r = demo();
    r.editor(ExternalEditorChoice::Stub);
    r.select(&[5]);
    r.run(OPEN_EXTERNAL, &[]).unwrap();
    assert_eq!(
        status(r.run(RELOAD_EXTERNAL, &[])),
        Some("unchanged".to_owned())
    );
    assert!(r.f.applied_external().is_empty());
}

#[test]
fn reload_with_a_change_is_a_job() {
    let mut r = demo();
    r.editor(ExternalEditorChoice::Stub);
    r.select(&[5]);
    r.run(OPEN_EXTERNAL, &[]).unwrap();
    r.stamp(2000);
    let ran = r.run(RELOAD_EXTERNAL, &[]).expect("Reload started a job");
    assert_eq!(ran.job, Some(5001));
    assert_eq!(r.f.applied_external(), vec![(5, PATH.to_owned())]);
    assert!(
        r.m.jobs().is_empty(),
        "the channel answers this job: no banner, no second report"
    );
    let e = failure(r.run(RELOAD_EXTERNAL, &[]));
    assert!(
        e.code == ErrorCode::Busy && e.message == IMPORTING_MESSAGE,
        "{e:?}"
    );
}

#[test]
fn the_menu_items_are_enabled_for_one_region() {
    let mut r = demo();
    for c in EXTERNAL {
        r.select(&[]);
        assert!(!region_commands::enabled(c, &r.m));
        r.select(&[5]);
        assert!(region_commands::enabled(c, &r.m));
        r.select(&[5, 6]);
        assert!(!region_commands::enabled(c, &r.m));
        // Never an edit (pre-flight I6).
        r.select(&[5]);
        let e = failure(r.run(c, &[]));
        assert_eq!(e.code, ErrorCode::Unavailable, "{c} ran as an edit");
    }
    assert!(r.f.edits().is_empty() && r.opened().is_empty());
    r.select(&[5, 6]);
    assert!(
        region_commands::enabled(REMOVE_FADES, &r.m),
        "the others take several regions"
    );
}

#[test]
fn a_key_with_no_editor_shows_the_settings_message() {
    let mut r = demo();
    r.select(&[5]);
    r.editor(ExternalEditorChoice::None);
    assert_eq!(
        region_commands::perform_from_key(OPEN_EXTERNAL, &mut r.m),
        KeyAfter::Handled,
        "used up: passed on, it would reach the chooser"
    );
    assert_eq!(r.m.status(), Some(NO_EDITOR));
    assert!(r.opener.opened().is_empty());
    // A surface button runs as its menu item, but never asks either
    // (Ruling 9).
    r.m.set_status(None);
    r.m.set_surface_acting(true);
    let e = region_commands::perform_from_menu(OPEN_EXTERNAL, &mut r.m).unwrap_err();
    assert!(e.dialog.is_none() && e.message == NO_EDITOR, "{e:?}");
    assert_eq!(r.m.status(), Some(NO_EDITOR));
    r.m.set_surface_acting(false);
    r.select(&[]);
    assert_eq!(
        region_commands::perform_from_key(REMOVE_FADES, &mut r.m),
        KeyAfter::Pass,
        "others still pass"
    );
    // The chord a user binds runs the command (fold check I1, owner
    // answer 2026-11-03).
    let mut prefs = Prefs::in_memory();
    let mut keys = KeyBindings::load(&prefs);
    keys.record(OPEN_EXTERNAL, "⌃⌥⌘E", &mut prefs);
    assert_eq!(keys.message(), None);
    let chord = Chord::parse("⌃⌥⌘E").unwrap();
    assert_eq!(
        keys.keymap().lookup(chord, KeyPlace::default(), false),
        Some(OPEN_EXTERNAL)
    );
}

/// Final review M8: the Open key with an editor set opens the copy and
/// is used up.
#[test]
fn the_open_key_with_an_editor_set_opens_the_copy() {
    let mut r = demo();
    r.select(&[5]);
    r.editor(ExternalEditorChoice::Stub);
    let mut prefs = Prefs::in_memory();
    let mut keys = KeyBindings::load(&prefs);
    keys.record(OPEN_EXTERNAL, "⌃⌥⌘E", &mut prefs);
    let chord = Chord::parse("⌃⌥⌘E").unwrap();
    let c = keys
        .keymap()
        .lookup(chord, KeyPlace::default(), false)
        .expect("bound");
    assert_eq!(
        region_commands::perform_from_key(c, &mut r.m),
        KeyAfter::Handled
    );
    assert!(
        r.opener.opened().len() == 1
            && r.opened() == vec!["open_external(5)"]
            && r.m.external_watched() == vec![5]
    );
    assert_eq!(r.m.status(), Some(format!("editing {PATH}").as_str()));
}

/// Final review M9: a key-bound or surface Reload reports as the menu
/// item does: an import shows its banner (so a failure gets its alert),
/// and nothing changed says so in words.
#[test]
fn a_key_or_surface_reload_reports_as_the_menu_does() {
    let mut r = demo();
    r.editor(ExternalEditorChoice::Stub);
    r.select(&[]);
    assert_eq!(
        region_commands::perform_from_key(RELOAD_EXTERNAL, &mut r.m),
        KeyAfter::Pass,
        "no region: passed on, as before"
    );
    r.select(&[5]);
    r.run(OPEN_EXTERNAL, &[]).unwrap();
    assert_eq!(
        region_commands::perform_from_key(RELOAD_EXTERNAL, &mut r.m),
        KeyAfter::Handled
    );
    assert_eq!(r.m.status(), Some("The external edit is unchanged."));
    r.stamp(2000);
    assert_eq!(
        region_commands::perform_from_key(RELOAD_EXTERNAL, &mut r.m),
        KeyAfter::Handled
    );
    assert_eq!(
        r.job_kinds(),
        vec![JobKindRow::ExternalEdit],
        "the import shows its banner"
    );
    assert_eq!(r.f.applied_external(), vec![(5, PATH.to_owned())]);
}

#[test]
fn the_menu_items_report_in_the_window() {
    let mut r = demo();
    r.editor(ExternalEditorChoice::Stub);
    r.select(&[5]);
    let _ = region_commands::perform_from_menu(RELOAD_EXTERNAL, &mut r.m);
    assert_eq!(r.m.status(), Some(NO_EDIT_MESSAGE));
    let _ = region_commands::perform_from_menu(OPEN_EXTERNAL, &mut r.m);
    assert!(
        r.opened() == vec!["open_external(5)"]
            && r.m.external_watched() == vec![5]
            && r.m.alert.is_none()
    );
    let _ = region_commands::perform_from_menu(RELOAD_EXTERNAL, &mut r.m);
    assert_eq!(r.m.status(), Some("The external edit is unchanged."));
    r.stamp(2000);
    let _ = region_commands::perform_from_menu(RELOAD_EXTERNAL, &mut r.m);
    assert_eq!(
        r.job_kinds(),
        vec![JobKindRow::ExternalEdit],
        "the menu's import shows its banner"
    );
    r.f.fail_next(
        "open_external",
        VizError::Io {
            message: "Media/Edits is a file, not a folder; move it away and try again.".into(),
        },
    );
    let _ = region_commands::perform_from_menu(OPEN_EXTERNAL, &mut r.m);
    assert_eq!(
        r.m.alert.as_ref().map(|a| a.title.as_str()),
        Some(OPEN_FAILED_TITLE)
    );
    // No editor: the menu item asks for one (Ruling 9).
    r.m.alert = None;
    r.editor(ExternalEditorChoice::None);
    let e = region_commands::perform_from_menu(OPEN_EXTERNAL, &mut r.m).unwrap_err();
    assert_eq!(e.dialog.as_deref(), Some("Choose External Editor"));
    // A bad chosen editor is the Open alert.
    r.editor(ExternalEditorChoice::App("Editor.app".into()));
    let _ = region_commands::perform_from_menu(OPEN_EXTERNAL, &mut r.m);
    let alert = r.m.alert.clone().expect("the alert");
    assert_eq!(
        (alert.title.as_str(), alert.message.as_str()),
        (OPEN_FAILED_TITLE, "Editor.app is not an application.")
    );
}

#[test]
fn the_editor_preference_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("preferences.json");
    let mut prefs = Prefs::at(&file);
    let mut p = EditingPrefs::load(&prefs);
    assert_eq!(p.external_editor(), None);
    p.set_external_editor(Some("/Applications/Editor.app".into()), &mut prefs)
        .unwrap();
    assert_eq!(
        Prefs::at(&file)
            .raw("externalEditor")
            .and_then(|v| v.as_str()),
        Some("/Applications/Editor.app")
    );
    assert_eq!(
        EditingPrefs::load(&Prefs::at(&file)).external_editor(),
        Some(Path::new("/Applications/Editor.app"))
    );
    p.set_external_editor(None, &mut prefs).unwrap();
    assert_eq!(
        EditingPrefs::load(&Prefs::at(&file)).external_editor(),
        None
    );
}

// New in slice 10g.

/// Review Focus 4: what is not an application is refused before
/// anything is written.
#[test]
fn editor_app_refuses_what_is_not_an_application() {
    use ExternalEditorChoice as C;
    assert_eq!(
        editor_app(None, &C::None),
        Err(ControlError::new(ErrorCode::Unavailable, NO_EDITOR))
    );
    assert_eq!(editor_app(None, &C::Stub), Ok(None));
    let dir = temp_dir_for_relative();
    let good = real_editor(dir.path());
    assert_eq!(
        editor_app(None, &C::App(good.clone())),
        Ok(Some(good.clone()))
    );
    let text = good.display().to_string();
    assert_eq!(editor_app(Some(&text), &C::None), Ok(Some(good.clone())));
    // A relative path, even to a real editor.
    for rel in ["Editor.app".to_owned(), relative_to_cwd(&good)] {
        assert_eq!(
            editor_app(Some(&rel), &C::Stub),
            Err(not_an_application(&rel))
        );
    }
    let missing = dir
        .path()
        .join(if cfg!(windows) {
            "Missing.cmd"
        } else {
            "Missing.app"
        })
        .display()
        .to_string();
    assert_eq!(
        editor_app(Some(&missing), &C::Stub),
        Err(not_an_application(&missing))
    );
    // The preference is checked as `app` is.
    assert_eq!(
        editor_app(None, &C::App(PathBuf::from(&missing))),
        Err(not_an_application(&missing))
    );
    let plain = dir.path().join("Plain.app");
    std::fs::write(&plain, b"").unwrap();
    let folder = dir.path().join("Folder");
    std::fs::create_dir_all(&folder).unwrap();
    // A plain file is no application anywhere; a folder is none either
    // (not ending in .app on macOS; not a file on Linux).
    for bad in [&plain, &folder] {
        let t = bad.display().to_string();
        assert_eq!(editor_app(Some(&t), &C::Stub), Err(not_an_application(&t)));
    }
    #[cfg(target_os = "macos")]
    {
        // A script is no bundle.
        let tool = dir.path().join("tool");
        script(&tool, "exit 0\n");
        let t = tool.display().to_string();
        assert_eq!(editor_app(Some(&t), &C::Stub), Err(not_an_application(&t)));
    }
    #[cfg(windows)]
    {
        // Windows: `.exe`, `.bat` and `.cmd` files are applications, in any
        // case; `.txt` is not, and a folder is none whatever its ending.
        for (name, ok) in [
            ("Tool.exe", true),
            ("Tool.bat", true),
            ("Tool.CMD", true),
            ("Tool.txt", false),
        ] {
            let p = dir.path().join(name);
            std::fs::write(&p, b"").unwrap();
            let t = p.display().to_string();
            let want = if ok {
                Ok(Some(p.clone()))
            } else {
                Err(not_an_application(&t))
            };
            assert_eq!(editor_app(Some(&t), &C::Stub), want, "{name}");
        }
        let bundle = dir.path().join("Bundle.exe");
        std::fs::create_dir_all(&bundle).unwrap();
        let t = bundle.display().to_string();
        assert_eq!(editor_app(Some(&t), &C::Stub), Err(not_an_application(&t)));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        // A `.app` folder is no executable file.
        let bundle = dir.path().join("Bundle.app");
        std::fs::create_dir_all(&bundle).unwrap();
        let t = bundle.display().to_string();
        assert_eq!(editor_app(Some(&t), &C::Stub), Err(not_an_application(&t)));
    }
}

/// Runs `cmd` through `opener` until it starts: a script just written
/// can be busy for an instant while another test's child is forking.
fn launch(opener: &LiveOpener, make: impl Fn() -> std::process::Command, app: &Path, file: &Path) {
    until_not_busy(|| opener.launch(make(), app, file));
}

/// Runs `start` until it is not refused as busy (ETXTBSY: a script just
/// written is held open by another test's child between its fork and its
/// exec). Each refusal yields, then backs off (1 ms doubling to 50 ms),
/// for at most five seconds in all; a script still busy then fails.
fn until_not_busy(mut start: impl FnMut() -> Result<(), VizError>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut wait = Duration::from_millis(1);
    loop {
        match start() {
            Err(VizError::Io { message }) if message.contains("busy") => {
                assert!(Instant::now() < deadline, "the script stayed busy");
                std::thread::yield_now();
                std::thread::sleep(wait);
                wait = (wait * 2).min(Duration::from_millis(50));
            }
            r => return r.unwrap(),
        }
    }
}

/// What the editor script wrote. A batch file ends its lines with CR LF
/// and always ends the last one; the shell script's output has no final
/// line end.
fn read_said(out: &Path) -> String {
    let said = std::fs::read_to_string(out).unwrap();
    if cfg!(windows) {
        said.replace("\r\n", "\n").trim_end_matches('\n').to_owned()
    } else {
        said
    }
}

/// Review Focus 4: the copy is one argument and no shell reads it.
#[test]
fn the_live_opener_passes_one_argument_and_no_shell() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    #[cfg(unix)]
    let editor = dir.path().join("editor");
    #[cfg(unix)]
    script(
        &editor,
        &format!("printf '%s\\n%s' \"$#\" \"$1\" > '{}'\n", out.display()),
    );
    // The batch file says how many arguments it got and the first one,
    // as the shell script does (`%~1` strips the quotes the call added).
    #[cfg(windows)]
    let editor = dir.path().join("editor.cmd");
    #[cfg(windows)]
    script(
        &editor,
        &format!(
            "if \"%~2\"==\"\" (>\"{0}\" echo 1) else (>\"{0}\" echo 2)\r\n>>\"{0}\" echo %~1\r\n",
            out.display()
        ),
    );
    // A name with spaces and shell syntax; Windows file names cannot hold
    // the double quote.
    #[cfg(unix)]
    let copy = dir.path().join("a b; $(touch x) \"q\".wav");
    #[cfg(windows)]
    let copy = dir.path().join("a b, c=d; $(touch x).wav");
    std::fs::write(&copy, b"RIFF").unwrap();
    let opener = LiveOpener::new();
    // The Linux form: the editor runs with the copy as its one argument.
    let cmd = direct_command(&editor, &copy);
    assert_eq!(cmd.get_program(), editor.as_os_str());
    assert_eq!(cmd.get_args().collect::<Vec<_>>(), vec![copy.as_os_str()]);
    launch(
        &opener,
        || {
            let mut c = direct_command(&editor, &copy);
            c.current_dir(dir.path());
            c
        },
        &editor,
        &copy,
    );
    opener.wait();
    let said = read_said(&out);
    assert_eq!(said, format!("1\n{}", copy.display()));
    assert!(!dir.path().join("x").exists(), "no shell ran the name");
    assert!(opener.late_failures().is_empty(), "it exited 0");
    // The macOS form: `open -a <app> <copy>`, each one argument.
    let app = PathBuf::from("/Applications/Editor.app");
    let cmd = open_command(&app, &copy);
    assert_eq!(cmd.get_program(), "/usr/bin/open");
    assert_eq!(
        cmd.get_args().collect::<Vec<_>>(),
        vec!["-a".as_ref(), app.as_os_str(), copy.as_os_str()]
    );
    #[cfg(not(target_os = "macos"))]
    {
        // Off macOS `open` is that form, end to end.
        std::fs::remove_file(&out).unwrap();
        let x_before = Path::new("x").exists();
        until_not_busy(|| opener.open(&copy, Some(&editor)));
        opener.wait();
        assert_eq!(read_said(&out), format!("1\n{}", copy.display()));
        assert_eq!(Path::new("x").exists(), x_before, "no shell ran the name");
    }
    // No application: refused, as the system opener did.
    assert_eq!(
        opener.open(&copy, None),
        Err(VizError::Model {
            message: NO_EDITOR.into()
        })
    );
}

/// A failing launch is a late failure, worded with the editor's and the
/// copy's names, on the document whose opener launched it only
/// (controller decision 3).
#[test]
fn a_late_open_failure_stays_on_its_document() {
    let dir = tempfile::tempdir().unwrap();
    let editor = dir
        .path()
        .join(if cfg!(windows) { "Fails.cmd" } else { "Fails" });
    script(
        &editor,
        if cfg!(windows) {
            "exit /b 3\r\n"
        } else {
            "exit 3\n"
        },
    );
    let copy = dir.path().join("Kick edit 1.wav");
    std::fs::write(&copy, b"RIFF").unwrap();
    let a_opener = Rc::new(LiveOpener::new());
    let b_opener = Rc::new(LiveOpener::new());
    let tools = |o: &Rc<LiveOpener>| ExternalTools {
        opener: o.clone(),
        probe: Rc::new(FakeProbe::default()),
        clock: Rc::new(FakeClock::new()),
    };
    let mut a = DocumentModel::new(Arc::new(editor_fake())).unwrap();
    let mut b = DocumentModel::new(Arc::new(editor_fake())).unwrap();
    a.set_external_tools(tools(&a_opener));
    b.set_external_tools(tools(&b_opener));
    launch(&a_opener, || direct_command(&editor, &copy), &editor, &copy);
    a_opener.wait();
    b.idle();
    assert!(b.alert.is_none(), "B launched nothing");
    a.idle();
    let alert = a.alert.clone().expect("A's late failure");
    assert_eq!(alert.title, OPEN_FAILED_TITLE);
    let editor_name = editor.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(
        alert.message,
        format!("{editor_name} could not open Kick edit 1.wav.")
    );
    a.alert = None;
    a.idle();
    assert!(a.alert.is_none(), "said once");
}

#[test]
fn the_stub_choice_comes_from_the_environment() {
    assert!(stub_requested(Some("stub".as_ref())));
    assert!(!stub_requested(Some("Stub ".as_ref())));
    assert!(!stub_requested(Some("".as_ref())));
    assert!(!stub_requested(None));
    let mut prefs = Prefs::in_memory();
    let mut p = EditingPrefs::load(&prefs);
    assert_eq!(
        p.external_editor_choice_with(true),
        ExternalEditorChoice::Stub
    );
    assert_eq!(
        p.external_editor_choice_with(false),
        ExternalEditorChoice::None
    );
    p.set_external_editor(Some("/Applications/Editor.app".into()), &mut prefs)
        .unwrap();
    assert_eq!(
        p.external_editor_choice_with(true),
        ExternalEditorChoice::Stub
    );
    assert_eq!(
        p.external_editor_choice_with(false),
        ExternalEditorChoice::App("/Applications/Editor.app".into())
    );
}

/// Controller decision 2: every document the store makes gets the live
/// tools (a fake clock never advances, so no import would ever start),
/// each its own opener (decision 3).
#[test]
fn every_store_made_document_gets_its_own_live_tools() {
    let mut store = DocumentStore::new(
        Box::new(|| Ok(Arc::new(editor_fake()))),
        Box::new(|| Ok(Arc::new(editor_fake()))),
        Box::new(|_| Ok(Arc::new(editor_fake()))),
    );
    store.use_live_external_tools(false);
    let empty = store.new_empty().unwrap();
    let demo = store.new_demo().unwrap();
    let Ok(Opened::Doc(opened)) = store.open(Path::new("/tmp/Song.vizdaw")) else {
        panic!("opened");
    };
    let ids = [empty, demo, opened];
    let dir = tempfile::tempdir().unwrap();
    let on_disk = dir.path().join("copy.wav");
    std::fs::write(&on_disk, b"RIFF").unwrap();
    let before = Instant::now();
    for id in ids {
        let d = store.document_mut(id).unwrap();
        let t = d.external_tools().clone();
        assert!(t.probe.stamp(&on_disk).is_some(), "the disk's stamps");
        assert!(t.clock.now() >= before, "the system's clock");
        // The live opener: with no application it refuses, launching
        // nothing.
        assert_eq!(
            d.external_open(5, None),
            Err(VizError::Model {
                message: NO_EDITOR.into()
            })
        );
    }
    let openers: Vec<Rc<dyn ExternalOpener>> = ids
        .iter()
        .map(|id| store.document(*id).unwrap().external_tools().opener.clone())
        .collect();
    for (i, a) in openers.iter().enumerate() {
        for b in &openers[i + 1..] {
            assert!(!Rc::ptr_eq(a, b), "each document has its own opener");
        }
    }
    // `VIZDAW_EXTERNAL_EDITOR=stub`: the stub opener, which needs no
    // application.
    store.use_live_external_tools(true);
    let stubbed = store.new_demo().unwrap();
    let d = store.document_mut(stubbed).unwrap();
    assert_eq!(d.external_open(5, None), Ok(PATH.to_owned()));
    assert_eq!(d.external_watched(), vec![5]);
}
