//! The app's log. One test, in its own process: the log is the process's.

use core_fsafe::app_log as log_line;
use core_fsafe::app_log::{self, FILE_NAME, KEPT, MOST};

#[test]
fn a_run_writes_its_log_and_keeps_the_ones_before() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("Logs");
    let read = |name: &str| std::fs::read_to_string(logs.join(name)).unwrap();

    // Before a start: to stderr only, and nothing to save.
    log_line!("early");
    assert!(app_log::collect().is_err());

    app_log::start(&logs, "VizDAW one").unwrap();
    log_line!("opened {}", "Song");
    // The same again is not written.
    log_line!("opened {}", "Song");
    app_log::finish();
    let one = read(FILE_NAME);
    assert!(one.starts_with("# VizDAW one\n# started "), "{one}");
    assert!(!one.contains("early") && !one.contains("did not quit"));
    assert_eq!(one.matches(" opened Song\n").count(), 1);
    assert!(one.ends_with(" quit\n"));

    #[cfg(target_os = "macos")]
    assert!(one.contains(", macOS "), "{one}");

    // The next run says nothing of one that quit, and moves its file.
    app_log::start(&logs, "VizDAW two").unwrap();
    assert_eq!(read("vizdaw.1.log"), one);
    assert!(!read(FILE_NAME).contains("did not quit"));

    // A panic is logged with its place; this run never quits.
    app_log::log_panics();
    let thread = std::thread::Builder::new().name("worker".into());
    let died = thread.spawn(|| panic!("it broke")).unwrap().join();
    assert!(died.is_err());
    let two = read(FILE_NAME);
    assert!(two.contains("panic on worker: ") && two.contains("it broke"));
    assert!(two.contains("tests/app_log.rs") || two.contains(r"tests\app_log.rs"));

    app_log::start(&logs, "VizDAW three").unwrap();
    assert!(read(FILE_NAME).contains("# the run before this one did not quit"));

    // A full file takes no more lines, but still a panic, the
    // plug-ins about to load and the quit.
    let long = "x".repeat(1000);
    for n in 0..=MOST / 1000 {
        log_line!("{n} {long}");
    }
    log_line!("too late");
    app_log::write_always(format_args!("loading plug-ins: Last One"));
    assert!(std::thread::spawn(|| panic!("after full")).join().is_err());
    let three = read(FILE_NAME);
    assert!((three.len() as u64) < MOST + 64 * 1024);
    assert_eq!(three.matches("the log is full").count(), 1);
    assert!(!three.contains("too late") && three.contains("after full"));
    assert!(three.contains(" loading plug-ins: Last One\n"));

    // Only so many runs stay; a copy holds them all, oldest first.
    for n in 4..10 {
        app_log::start(&logs, &format!("VizDAW run {n}")).unwrap();
    }
    assert_eq!(std::fs::read_dir(&logs).unwrap().count(), KEPT + 1);
    let all = app_log::collect().unwrap();
    let at = |n: usize| all.find(&format!("# VizDAW run {n}"));
    assert_eq!(at(5), None);
    assert!(at(6) == Some(0) && at(6) < at(7) && at(7) < at(8) && at(8) < at(9));
}
