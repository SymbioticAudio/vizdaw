//! Saving and exclusive renames where Windows differs from Unix (Windows
//! step 1, Review Focus 1). These run on every platform: on the Mac and
//! Linux they pin today's behaviour.

use std::fs;
use std::io::{ErrorKind, Read};
use vizdaw_ffi::Session;

/// A save while the old `project.json` is open for reading (std's default
/// sharing) replaces it. Should Windows refuse the replace, the save says
/// so, the old file is whole and the new text is kept beside it.
#[test]
fn save_over_a_file_open_for_reading() {
    vizdaw_ffi::host::force_offline();
    let dir = tempfile::tempdir().unwrap();
    let pkg = dir.path().join("open.vizdaw");
    let s = Session::new_empty().unwrap();
    s.save_as(pkg.to_string_lossy().into_owned()).unwrap();
    let project = pkg.join("project.json");
    let old = fs::read(&project).unwrap();
    let mut reader = fs::File::open(&project).unwrap();

    s.add_bus("Held Open".into()).unwrap();
    let saved = s.save();

    let mut held = Vec::new();
    reader.read_to_end(&mut held).unwrap();
    assert_eq!(held, old, "the reader still reads the file it opened");
    match saved {
        Ok(()) => {
            let now = fs::read_to_string(&project).unwrap();
            assert!(now.contains("Held Open"), "the new content: {now}");
        }
        Err(e) => {
            if !cfg!(windows) {
                panic!("only Windows may refuse the replace: {e:?}");
            }
            assert_eq!(fs::read(&project).unwrap(), old, "the old file is whole");
            let kept = fs::read_to_string(pkg.join("project.json.tmp")).unwrap();
            assert!(kept.contains("Held Open"), "the new content is kept");
        }
    }
    drop(reader);
    s.close().unwrap();
}

/// `rename_new` refuses a name that is taken and leaves both files.
#[test]
fn rename_new_never_replaces() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    fs::write(&a, b"a").unwrap();
    fs::write(&b, b"b").unwrap();
    let e = vizdaw_ffi::durable::rename_new(&a, &b).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&b).unwrap(), b"b");
    assert_eq!(fs::read(&a).unwrap(), b"a");
}
