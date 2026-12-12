#[test]
fn the_scan_helper_has_the_platforms_suffix() {
    let p = vizdaw_app::session::scan_helper_path().unwrap();
    let want = format!("vizdaw-scan{}", std::env::consts::EXE_SUFFIX);
    assert_eq!(p.file_name().unwrap(), want.as_str());
}
