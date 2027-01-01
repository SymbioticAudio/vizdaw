//! Quitting waits for a preset that is being saved, renamed or deleted,
//! once: the files are written off the UI thread, and between the Trash and
//! the new file of a replace there is none of the two.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use core_control::registry::ArgValue;
use gpui::TestAppContext;
use vizdaw_app::DocumentStore;
use vizdaw_app::testing::FakeCore;
use vizdaw_ffi::{PluginFormatTag, PluginRefRow, Session, VizError};

#[gpui::test]
fn quitting_waits_for_a_preset_once(cx: &mut TestAppContext) {
    let support = tempfile::tempdir().unwrap();
    vizdaw_ffi::recovery::set_support_dir(support.path().display().to_string()).unwrap();
    let s = Session::new_empty().unwrap();
    s.debug_set_trash_dir(Some(support.path().join("Trash").display().to_string()));
    let master = s.mixer().unwrap().strips.last().unwrap().id;
    s.add_insert(
        master,
        None,
        PluginRefRow {
            format: PluginFormatTag::Builtin,
            id: "compressor".into(),
            name: "Compressor".into(),
            vendor: "VizDAW".into(),
            version: "1".into(),
        },
    )
    .unwrap();
    let slot = s.mixer().unwrap().strips.last().unwrap().inserts[0].id;
    let args = [
        ("slot".to_owned(), ArgValue::Int(slot as i64)),
        ("preset".to_owned(), ArgValue::Text("Bass".into())),
    ];
    let work = s.preset_command("mixer.delete_preset", &args).unwrap();

    cx.update(|cx| {
        vizdaw_gpui::install(DocumentStore::with_core(Arc::new(FakeCore::new())), cx);
        vizdaw_gpui::on_quit(cx);
    });
    let (go, told) = std::sync::mpsc::channel::<()>();
    let done = Arc::new(AtomicBool::new(false));
    let worker = std::thread::spawn({
        let done = done.clone();
        move || {
            told.recv().unwrap();
            std::thread::sleep(Duration::from_millis(300));
            done.store(true, Ordering::SeqCst);
            work.run()
        }
    });
    go.send(()).unwrap();
    cx.update(vizdaw_gpui::quit_now);
    assert!(!done.load(Ordering::SeqCst), "the wait is at the very end");
    // What the platform does as the app goes.
    cx.quit();
    assert!(done.load(Ordering::SeqCst), "it waited");
    assert!(vizdaw_ffi::wait_for_preset_writes(Duration::ZERO));
    let e: VizError = s.preset_finish(worker.join().unwrap()).unwrap_err();
    assert!(e.to_string().contains("has no preset"), "{e}");
}
