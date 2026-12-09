//! The plug-in trace writer (plan b018 Task 1): a started trace keeps the
//! last run's file, writes its header, and writes one line per call. Its
//! own process, so starting the trace touches no other test.

use core_model::mixer::ParamId;

#[test]
fn a_started_trace_writes_its_header_and_lines_and_keeps_the_last_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Logs/VizDAW/plugin-trace.log");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "old run\n").unwrap();
    core_host::trace::start(&path, "VizDAW test").unwrap();
    assert!(core_host::trace::enabled());
    core_host::plugin_trace!(
        "host",
        "slot={} write cause={} params={}",
        7,
        "restart-resend",
        core_host::trace::values(&[(ParamId(3), 0.25)])
    );
    let old = std::fs::read_to_string(path.with_file_name("plugin-trace.1.log")).unwrap();
    assert_eq!(old, "old run\n");
    let text = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "# VizDAW plug-in trace");
    assert_eq!(lines[1], "# VizDAW test");
    assert!(lines[3].starts_with("# not traced:"));
    let last = lines.last().unwrap();
    assert!(
        last.ends_with(" host slot=7 write cause=restart-resend params=[3=0.25]"),
        "{last}"
    );
    assert!(
        last.trim_start()
            .split(' ')
            .next()
            .unwrap()
            .parse::<f64>()
            .is_ok()
    );
}

#[test]
fn the_default_path_is_the_platforms_log_folder() {
    let home = std::path::Path::new("/h");
    #[cfg(target_os = "macos")]
    assert_eq!(
        core_host::trace::default_path(home, None),
        std::path::Path::new("/h/Library/Logs/VizDAW/plugin-trace.log")
    );
    #[cfg(windows)]
    assert_eq!(
        core_host::trace::default_path(home, Some(std::path::Path::new("/x"))),
        core_fsafe::local_app_data()
            .expect("the local app-data folder")
            .join(r"VizDAW\Logs\plugin-trace.log")
    );
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        assert_eq!(
            core_host::trace::default_path(home, None),
            std::path::Path::new("/h/.local/state/VizDAW/plugin-trace.log")
        );
        assert_eq!(
            core_host::trace::default_path(home, Some(std::path::Path::new("/x"))),
            std::path::Path::new("/x/VizDAW/plugin-trace.log")
        );
    }
}
