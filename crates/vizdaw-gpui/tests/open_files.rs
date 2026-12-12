//! Files opened at launch, from the file manager and from the Dock (slice
//! 10q Task 9; Swift `application(_:open:)`, `S/VizDAWApp.swift:343-347`,
//! and `takePending() ?? newEmpty()`, `M/DocumentStore.swift:630-647`),
//! over a fake core, and what the bundle and the desktop entry declare.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::TestAppContext;
use vizdaw_app::testing::{FakeCore, demo_fake};
use vizdaw_app::{DocumentStore, Prefs};
use vizdaw_ffi::{RecoveryInfo, VizError};
use vizdaw_gpui::AppState;
use vizdaw_gpui::alerts::{Showing, dialogs, showing};
use vizdaw_gpui::open_files::{OpenRequests, open_files};

/// The app launched over `core` as the platform launches it: outside any
/// update of GPUI's, so what each step notifies runs at once. Whether a
/// document window came.
fn launch(core: &Arc<FakeCore>, demo: bool, files: &[&str], cx: &mut TestAppContext) -> bool {
    let store = DocumentStore::with_core(core.clone());
    let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
    let opened = {
        let cx = &mut *cx.app.borrow_mut();
        let state = vizdaw_gpui::install(store, cx);
        vizdaw_gpui::launch(&state, Prefs::in_memory(), demo, &files, cx, |_| {}).is_some()
    };
    cx.run_until_parked();
    opened
}

fn called(core: &FakeCore, call: &str) -> bool {
    core.calls().iter().any(|c| c.replace('\\', "/") == call)
}

fn documents(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| AppState::global(cx).read(cx).store.document_ids().len())
}

fn document_windows(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| AppState::global(cx).read(cx).document_windows().count())
}

/// The alerts showing, by title.
fn alert_titles(cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| {
        showing(cx)
            .into_iter()
            .filter_map(|(_, s)| match s {
                Showing::Alert(_, a) => Some(a.title),
                _ => None,
            })
            .collect()
    })
}

fn open(cx: &mut TestAppContext, paths: &[&str]) -> usize {
    let paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    let opened = cx.update(|cx| open_files(&paths, cx).len());
    cx.run_until_parked();
    opened
}

#[gpui::test]
fn a_launch_file_opens_instead_of_the_empty_window(cx: &mut TestAppContext) {
    let core = Arc::new(FakeCore::new());
    assert!(launch(&core, false, &["/x/Song.vizdaw"], cx));
    assert!(called(&core, "open(/x/Song.vizdaw)"), "{:?}", core.calls());
    assert!(!called(&core, "new_empty"), "{:?}", core.calls());
    assert_eq!((documents(cx), document_windows(cx)), (1, 1));
    assert_eq!(cx.windows().len(), 1);
}

#[gpui::test]
fn a_failed_launch_file_still_shows_a_window(cx: &mut TestAppContext) {
    let core = Arc::new(FakeCore::new());
    core.fail_next(
        "open",
        VizError::Io {
            message: "the project is damaged".into(),
        },
    );
    assert!(launch(&core, false, &["/x/Song.vizdaw"], cx));
    assert!(called(&core, "new_empty"), "{:?}", core.calls());
    assert_eq!((documents(cx), document_windows(cx)), (1, 1));
    // The alert is on that window, not in a dialog window behind it.
    assert_eq!(alert_titles(cx), vec!["Open Failed"]);
    assert_eq!(cx.update(|cx| dialogs(cx).len()), 0);
    assert_eq!(cx.windows().len(), 1);
}

#[gpui::test]
fn a_launch_dawproject_shows_a_window_while_it_is_read(cx: &mut TestAppContext) {
    let core = Arc::new(FakeCore::new());
    let store = DocumentStore::with_core(core.clone());
    // Before any read runs: the window is already there.
    cx.update(|cx| {
        let state = vizdaw_gpui::install(store, cx);
        let file = PathBuf::from("/x/a.dawproject");
        vizdaw_gpui::launch(&state, Prefs::in_memory(), false, &[file], cx, |_| {})
            .expect("the empty window");
        let s = state.read(cx);
        assert!(s.store.reading(), "the read started");
        assert_eq!(s.document_windows().count(), 1);
    });
    assert!(called(&core, "new_empty"), "{:?}", core.calls());
    cx.run_until_parked();
    assert!(
        called(&core, "dawproject_info(/x/a.dawproject)"),
        "{:?}",
        core.calls()
    );
    // It could not be read here: its alert is on the empty window.
    assert_eq!(alert_titles(cx), vec!["Import Failed"]);
    assert_eq!((documents(cx), cx.windows().len()), (1, 1));
}

#[gpui::test]
fn a_launch_project_that_asks_first_asks_on_the_empty_window(cx: &mut TestAppContext) {
    let core = Arc::new(FakeCore::new());
    // The fake is asked with the path as Windows spells it.
    core.set_recovery(
        if cfg!(windows) {
            "\\x\\Song.vizdaw"
        } else {
            "/x/Song.vizdaw"
        },
        RecoveryInfo {
            crashed: true,
            loading: vec![],
            autosave: None,
        },
    );
    assert!(launch(&core, false, &["/x/Song.vizdaw"], cx));
    assert!(called(&core, "new_empty"), "{:?}", core.calls());
    assert!(!called(&core, "open(/x/Song.vizdaw)"), "not before it asks");
    assert_eq!((documents(cx), cx.windows().len()), (1, 1));
    let asked = cx.update(|cx| {
        showing(cx)
            .iter()
            .filter(|(_, s)| matches!(s, Showing::Question(_)))
            .count()
    });
    assert_eq!(asked, 1);
}

#[gpui::test]
fn the_demo_opens_before_the_launch_files(cx: &mut TestAppContext) {
    let core = Arc::new(FakeCore::new());
    assert!(launch(
        &core,
        true,
        &["/x/A.vizdaw", "/x/B.vizdaw/project.json"],
        cx
    ));
    let made: Vec<String> = core
        .calls()
        .into_iter()
        .map(|c| c.replace('\\', "/"))
        .filter(|c| c.starts_with("new_") || c.starts_with("open("))
        .collect();
    assert_eq!(made, ["new_demo", "open(/x/A.vizdaw)", "open(/x/B.vizdaw)"]);
    assert_eq!((documents(cx), document_windows(cx)), (3, 3));
}

#[gpui::test]
fn opening_files_keeps_the_open_projects(cx: &mut TestAppContext) {
    let core = Arc::new(FakeCore::new());
    let demo = Arc::new(demo_fake());
    demo.set_dirty(true);
    core.hand_out("new_demo", demo.clone());
    assert!(launch(&core, true, &[], cx));
    assert_eq!(documents(cx), 1);
    assert_eq!(open(cx, &["/x/Song.vizdaw"]), 1);
    assert_eq!((documents(cx), document_windows(cx)), (2, 2));
    // The same project again (a folder's URL ends with a slash) is the
    // one already open.
    assert_eq!(open(cx, &["/x/Song.vizdaw/", "/x/Song.vizdaw"]), 2);
    assert_eq!((documents(cx), document_windows(cx)), (2, 2));
    // One that fails takes nothing with it.
    core.fail_next(
        "open",
        VizError::Io {
            message: "the project is damaged".into(),
        },
    );
    assert_eq!(open(cx, &["/x/Bad.vizdaw"]), 0);
    assert_eq!((documents(cx), document_windows(cx)), (2, 2));
    let touched: Vec<String> = demo
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("close") || c.starts_with("save"))
        .collect();
    assert_eq!(touched, Vec::<String>::new());
    let dirty = cx.update(|cx| {
        let s = AppState::global(cx).read(cx);
        s.store
            .document_ids()
            .into_iter()
            .map(|d| s.is_dirty(d))
            .collect::<Vec<_>>()
    });
    assert_eq!(dirty, [true, false]);
    let opens = core
        .calls()
        .iter()
        .filter(|c| c.replace('\\', "/") == "open(/x/Song.vizdaw)")
        .count();
    assert_eq!(opens, 1);
}

#[gpui::test]
fn a_file_vizdaw_cannot_open_says_why(cx: &mut TestAppContext) {
    let core = Arc::new(FakeCore::new());
    assert!(launch(&core, false, &[], cx));
    assert_eq!(open(cx, &["/x/notes.txt"]), 0);
    assert_eq!(alert_titles(cx), vec!["Open Failed"]);
    assert_eq!(documents(cx), 1);
    assert!(
        !core.calls().iter().any(|c| c.starts_with("open")),
        "{:?}",
        core.calls()
    );
}

#[gpui::test]
fn requests_wait_for_the_launch_then_open_as_they_arrive(cx: &mut TestAppContext) {
    let (urls, mut requests) = OpenRequests::channel();
    let send = |u: &[&str]| {
        urls.unbounded_send(u.iter().map(|u| u.to_string()).collect())
            .unwrap()
    };
    assert_eq!(requests.waiting(), Vec::<PathBuf>::new());
    send(&["file:///x/My%20Song.vizdaw/", "https://example.org/a.mid"]);
    send(&["file:///x/a.mid"]);
    assert_eq!(
        requests.waiting(),
        [Path::new("/x/My Song.vizdaw"), Path::new("/x/a.mid")]
    );
    assert_eq!(requests.waiting(), Vec::<PathBuf>::new());

    let core = Arc::new(FakeCore::new());
    assert!(launch(&core, false, &[], cx));
    // One more arrives between the two.
    send(&["file:///x/A.vizdaw/"]);
    cx.update(|cx| requests.follow(cx));
    cx.run_until_parked();
    assert_eq!((documents(cx), document_windows(cx)), (2, 2));
    send(&["file:///x/B.vizdaw/", "https://example.org/C.vizdaw"]);
    cx.run_until_parked();
    assert_eq!((documents(cx), document_windows(cx)), (3, 3));
    assert!(called(&core, "open(/x/A.vizdaw)"), "{:?}", core.calls());
    assert!(called(&core, "open(/x/B.vizdaw)"), "{:?}", core.calls());
}

// ---------------------------------------------------------------------
// What the system is told

fn repo_file(path: &str) -> String {
    let full = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path);
    std::fs::read_to_string(&full).unwrap_or_else(|e| panic!("{}: {e}", full.display()))
}

#[test]
fn the_bundle_declares_the_documents() {
    let script = repo_file("scripts/make-gpui-app.sh");
    for key in [
        "CFBundleDocumentTypes",
        "UTExportedTypeDeclarations",
        "UTImportedTypeDeclarations",
    ] {
        assert!(script.contains(&format!("<key>{key}</key>")), "{key}");
    }
    for id in [
        "org.vizdaw.project",
        "public.midi-audio",
        "org.vizdaw.midi-clip",
        "org.vizdaw.dawproject",
        "org.vizdaw.aaf",
    ] {
        let item = format!("<key>LSItemContentTypes</key><array><string>{id}</string></array>");
        assert!(script.contains(&item), "{id}");
    }
    for title in [
        "VizDAW Project",
        "MIDI File",
        "MIDI Clip File",
        "DAWproject",
        "AAF",
    ] {
        let name = format!("<key>CFBundleTypeName</key><string>{title}</string>");
        assert!(script.contains(&name), "{title}");
    }
}

#[test]
fn the_desktop_entry_names_what_arguments_open() {
    let entry = repo_file("packaging/linux/org.vizdaw.VizDAW.desktop");
    let xml = repo_file("packaging/linux/org.vizdaw.VizDAW.xml");
    let value = |key: &str| {
        entry
            .lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or_else(|| panic!("no {key}"))
    };
    assert_eq!(entry.lines().next(), Some("[Desktop Entry]"));
    assert_eq!(value("Type"), "Application");
    assert_eq!(value("Name"), "VizDAW");
    assert_eq!(value("Exec"), "vizdaw-gpui %F");
    assert_eq!(value("Terminal"), "false");
    assert_eq!(value("Categories"), "AudioVideo;Audio;Music;");
    // The menu's icon and the panel's: the window's WM_CLASS (X11) or app id
    // (Wayland) is APP_ID, which StartupWMClass must name.
    assert_eq!(value("Icon"), vizdaw_gpui::APP_ID);
    assert_eq!(value("StartupWMClass"), vizdaw_gpui::APP_ID);
    assert_eq!(value("Comment"), "Record, edit and mix MIDI and audio");
    let types: Vec<&str> = value("MimeType")
        .strip_suffix(';')
        .expect("a list ends with ;")
        .split(';')
        .collect();
    assert_eq!(types.len(), 4);
    // Between `open` and the next quote, each time it occurs.
    let quoted = |open: &str| -> Vec<&str> {
        xml.split(open)
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .collect()
    };
    let defined = quoted("<mime-type type=\"");
    for t in types {
        assert!(t == "audio/midi" || defined.contains(&t), "{t}");
    }
    let globs = quoted("<glob pattern=\"");
    assert_eq!(globs, ["*.midi2", "*.dawproject", "*.aaf"]);
    for glob in globs {
        let file = glob.replace('*', "a");
        let opened =
            vizdaw_app::open_files::argument_file(std::ffi::OsStr::new(&file), Path::new("/x"));
        assert_eq!(opened, Some(Path::new("/x").join(&file)), "{glob}");
    }
}

/// Every window the app opens carries APP_ID (H6 Task 4, F8): each
/// `WindowOptions {` in `src` goes to `open_app_window`, which puts the id in
/// the options (Wayland reads it) and sets it on the open window (X11's
/// WM_CLASS). No file opens a window with GPUI's `open_window` directly.
#[test]
fn every_window_has_the_app_id() {
    fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                rust_files(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    let helper = src.join("app_window.rs");
    let mut sites = 0;
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        let name = f.strip_prefix(&src).unwrap().display().to_string();
        if *f == helper {
            continue;
        }
        let options = text.matches("WindowOptions {").count();
        let opened = text.matches("open_app_window(").count();
        assert_eq!(
            options, opened,
            "{name}: {options} WindowOptions, {opened} open_app_window"
        );
        assert!(
            !text.contains(".open_window("),
            "{name} opens a window without open_app_window"
        );
        sites += options;
    }
    assert!(sites >= 11, "only {sites} windows found");
    let helper = std::fs::read_to_string(&helper).expect("src/app_window.rs");
    assert!(helper.contains("options.app_id = Some(APP_ID.into());"));
    assert!(helper.contains("window.set_app_id(APP_ID)"));
    assert_eq!(vizdaw_gpui::APP_ID, "org.vizdaw.VizDAW");
}
