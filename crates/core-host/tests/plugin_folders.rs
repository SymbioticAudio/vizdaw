//! The standard plug-in folders on Windows (the plug-in formats' specs):
//! `CLAP_PATH`, then `%COMMONPROGRAMFILES%\CLAP` and the user's
//! `%LOCALAPPDATA%\Programs\Common\CLAP`; `%COMMONPROGRAMFILES%\VST3`.
//! In its own test binary: it sets `CLAP_PATH`.

#[cfg(windows)]
#[test]
fn windows_folders_follow_the_specs() {
    use core_host::default_plugin_folders;
    use core_model::mixer::PluginFormat;
    use std::path::PathBuf;

    // SAFETY: the only test in this binary; no other thread reads the
    // environment meanwhile.
    unsafe { std::env::set_var("CLAP_PATH", r"C:\a;C:\b") };
    let common = core_fsafe::program_files_common().unwrap();
    let local = core_fsafe::local_app_data().unwrap();
    assert_eq!(
        default_plugin_folders(PluginFormat::Clap),
        vec![
            PathBuf::from(r"C:\a"),
            PathBuf::from(r"C:\b"),
            common.join("CLAP"),
            local.join(r"Programs\Common\CLAP"),
        ]
    );
    assert_eq!(
        default_plugin_folders(PluginFormat::Vst3),
        vec![common.join("VST3")]
    );
    assert!(default_plugin_folders(PluginFormat::Au).is_empty());
}
