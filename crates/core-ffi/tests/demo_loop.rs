//! The app's demo with audio has its loop's file: the song opens with
//! nothing missing, plays it, and takes it along or away.

use std::path::PathBuf;

use vizdaw_ffi::Session;
use vizdaw_ffi::demo_loop;

fn made_file(s: &Session) -> PathBuf {
    PathBuf::from(s.media_file(s.media().unwrap()[0].id).unwrap())
}

#[test]
fn the_demo_song_opens_with_its_loop_online() {
    let s = Session::new_demo_audio_song().unwrap();
    let media = s.media().unwrap();
    assert_eq!(media.len(), 1);
    assert_eq!(media[0].path, "Media/loop.caf");
    assert_eq!(media[0].offline, None, "nothing to relink");
    let file = made_file(&s);
    let caf = core_media::caf::CafReader::open(&file).unwrap();
    let info = caf.info();
    assert_eq!(info.sample_rate, media[0].sample_rate);
    assert_eq!(info.channels, media[0].channels);
    assert_eq!(info.frames, media[0].frames);
    // Making it is no change of the user's.
    let snap = s.snapshot().unwrap();
    assert!(!snap.dirty && snap.undo_label.is_none());
    // Closed without saving: the package goes, with the loop in it.
    let package = file.ancestors().nth(2).unwrap().to_path_buf();
    assert!(package.is_dir());
    s.close().unwrap();
    assert!(!package.exists());
}

#[test]
fn a_saved_demo_song_takes_its_loop_along() {
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("Demo.vizdaw");
    let s = Session::new_demo_audio_song().unwrap();
    s.save_as(to.display().to_string()).unwrap();
    assert!(to.join("Media/loop.caf").is_file());
    assert_eq!(s.media().unwrap()[0].offline, None);
    s.close().unwrap();
}

#[test]
fn the_loop_is_heard_and_never_clips() {
    let x = demo_loop::samples();
    assert_eq!(x.len(), demo_loop::FRAMES * 2);
    let peak = x.iter().fold(0.0f32, |p, s| p.max(s.abs()));
    assert!((0.3..0.95).contains(&peak), "{peak}");
    assert!(
        x.iter().rev().take(200).all(|s| s.abs() < 0.001),
        "its end is silent"
    );
    assert_eq!(x, demo_loop::samples(), "the same every time");
}

#[test]
fn a_file_already_there_is_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("loop.caf");
    std::fs::write(&file, b"mine").unwrap();
    assert!(demo_loop::write(&file).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), b"mine");
}
