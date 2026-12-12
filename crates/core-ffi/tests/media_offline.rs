//! A project made on another system may name media that Windows reads as
//! a device ("Audio/NUL.wav"). Opening it must leave that media offline,
//! and must never make a file for it (Task 4 of the Windows plan).

use core_engine::fixtures::Builder;
use vizdaw_ffi::Session;

#[test]
fn a_project_that_refers_to_nul_wav_opens_with_that_media_offline() {
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("P.vizdaw");
    let mut b = Builder::new();
    b.media("Audio/NUL.wav", 1_000, 2).unwrap();
    core_model::file::save(&b.finish(), &pkg).unwrap();
    let s = Session::open(pkg.display().to_string()).unwrap();
    let rows = s.media().unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].offline.is_some(), "{:?}", rows[0]);
    s.close().unwrap();
    let mut all = Vec::new();
    let mut todo = vec![pkg];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                todo.push(p.clone());
            }
            all.push(p.file_name().unwrap().to_string_lossy().into_owned());
        }
    }
    assert!(
        !all.iter().any(|n| n.starts_with("NUL-")),
        "no file was made for it: {all:?}"
    );
}
