//! Reading a folder of stems and grouping its files (stems import, Task 1).

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use core_io::IoError;
use core_io::stems::{
    FoundFiles, NO_STEMS, Role, StemsFolder, TOO_MANY, group, list, read, role_of,
};

/// A temp folder named `Test Song Folder` holding empty files at these
/// relative names (parents are made as needed).
fn make(files: &[&str]) -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Test Song Folder");
    std::fs::create_dir_all(&root).unwrap();
    for f in files {
        let p = root.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"").unwrap();
    }
    (tmp, root)
}

fn go() -> AtomicBool {
    AtomicBool::new(false)
}

fn names(f: &StemsFolder) -> Vec<&str> {
    f.groups.iter().map(|g| g.name.as_str()).collect()
}

fn file_name(p: &Option<PathBuf>) -> Option<String> {
    p.as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
}

/// Group files that are only named (nothing on disk): `.wav` names go to
/// `audio`, the rest to `midi`.
fn grouped(names: &[&str]) -> StemsFolder {
    let mut files = FoundFiles::default();
    for n in names {
        let p = Path::new("/nowhere").join(n);
        if n.ends_with(".wav") {
            files.audio.push(p);
        } else {
            files.midi.push(p);
        }
    }
    group("Test Song Folder", files)
}

#[test]
fn bracketed_names_pair_and_sort() {
    let mut files = Vec::new();
    for i in ["FX", "Bass", "Vocals", "Backing Vocals", "Drums"] {
        files.push(format!("Test Song ({i}).wav"));
        files.push(format!("Test Song ({i}).mid"));
    }
    let refs: Vec<&str> = files.iter().map(String::as_str).collect();
    let (_t, root) = make(&refs);
    let f = read(&root, &go()).unwrap();
    assert_eq!(f.song, "Test Song");
    assert_eq!(
        names(&f),
        ["Vocals", "Backing Vocals", "Drums", "Bass", "FX"]
    );
    assert!(
        f.groups
            .iter()
            .all(|g| g.audio.is_some() && g.midi.is_some())
    );
    assert_eq!(
        file_name(&f.groups[0].audio).as_deref(),
        Some("Test Song (Vocals).wav")
    );
    assert_eq!(
        file_name(&f.groups[0].midi).as_deref(),
        Some("Test Song (Vocals).mid")
    );
    assert!(f.skipped.is_empty());
}

#[test]
fn numbered_names_put_the_full_mix_last() {
    let (_t, root) = make(&[
        "0 Test Song.wav",
        "1 Vocals.wav",
        "2 Drums.wav",
        "MIDI/2 Drums.mid",
    ]);
    let f = read(&root, &go()).unwrap();
    assert_eq!(f.song, "Test Song");
    assert_eq!(names(&f), ["Vocals", "Drums", "Full Mix"]);
    assert_eq!(f.groups[2].role, Role::FullMix);
    assert!(f.groups[0].midi.is_none() && f.groups[1].midi.is_some());
    assert!(f.groups[2].midi.is_none() && f.groups[2].audio.is_some());
}

#[test]
fn the_zero_file_label_may_not_be_a_generic_name() {
    let (_t, root) = make(&["0 Full Mix.wav", "1 Vocals.wav"]);
    let f = read(&root, &go()).unwrap();
    assert_eq!(f.song, "Test Song Folder");
    assert_eq!(names(&f), ["Vocals", "Full Mix"]);
}

#[test]
fn the_songs_own_name_is_the_full_mix() {
    let (_t, root) = make(&["Test Song.wav", "Test Song (Bass).wav"]);
    let f = read(&root, &go()).unwrap();
    assert_eq!(f.song, "Test Song");
    assert_eq!(names(&f), ["Bass", "Full Mix"]);
    assert_eq!(f.groups[1].role, Role::FullMix);
    assert_eq!(
        file_name(&f.groups[1].audio).as_deref(),
        Some("Test Song.wav")
    );
    // An instrument equal to the song is the full mix too.
    let (_t, root) = make(&["Test Song (Test Song).wav", "Test Song (Bass).wav"]);
    let f = read(&root, &go()).unwrap();
    assert_eq!(names(&f), ["Bass", "Full Mix"]);
}

#[test]
fn midi_without_audio_keeps_its_group() {
    let (_t, root) = make(&["Test Song (Bass).wav", "Test Song (Keys).mid"]);
    let f = read(&root, &go()).unwrap();
    assert_eq!(names(&f), ["Bass", "Keys"]);
    assert!(f.groups[1].audio.is_none() && f.groups[1].midi.is_some());
    assert!(f.groups[0].audio.is_some() && f.groups[0].midi.is_none());
}

#[test]
fn repeats_keep_every_file() {
    let (_t, root) = make(&["Test Song (Synth).wav", "Other Song (Synth).wav"]);
    let f = read(&root, &go()).unwrap();
    assert_eq!(names(&f), ["Synth", "Synth 2"]);
    assert!(f.groups.iter().all(|g| g.audio.is_some()));
    assert_ne!(f.groups[0].audio, f.groups[1].audio);
}

#[test]
fn repeats_pair_in_order() {
    let (_t, root) = make(&[
        "Test Song (Synth).wav",
        "Other Song (Synth).wav",
        "Test Song (Synth).mid",
        "Other Song (Synth).mid",
        "Third (synth_).wav",
    ]);
    let f = read(&root, &go()).unwrap();
    assert_eq!(names(&f), ["Synth", "Synth 2", "Synth 3"]);
    let pairs: Vec<(Option<String>, Option<String>)> = f
        .groups
        .iter()
        .map(|g| (file_name(&g.audio), file_name(&g.midi)))
        .collect();
    assert_eq!(pairs[0].0.as_deref(), Some("Other Song (Synth).wav"));
    assert_eq!(pairs[0].1.as_deref(), Some("Other Song (Synth).mid"));
    assert_eq!(pairs[1].0.as_deref(), Some("Test Song (Synth).wav"));
    assert_eq!(pairs[1].1.as_deref(), Some("Test Song (Synth).mid"));
    assert_eq!(pairs[2].0.as_deref(), Some("Third (synth_).wav"));
    assert!(pairs[2].1.is_none());
}

#[test]
fn pairing_ignores_case_separators_and_spaces() {
    let (_t, root) = make(&[
        "Test Song (Lead_Guitar).wav",
        "Test Song (lead  guitar).mid",
    ]);
    let f = read(&root, &go()).unwrap();
    assert_eq!(f.groups.len(), 1);
    assert!(f.groups[0].audio.is_some() && f.groups[0].midi.is_some());
}

#[test]
fn names_stay_unique_ignoring_case() {
    let f = grouped(&[
        "Test Song (Synth 2).wav",
        "Test Song (Synth).wav",
        "A (SYNTH).wav",
    ]);
    let mut lower: Vec<String> = f.groups.iter().map(|g| g.name.to_lowercase()).collect();
    assert_eq!(lower.len(), 3);
    lower.sort();
    lower.dedup();
    assert_eq!(lower.len(), 3);
}

#[test]
fn skipped_things_are_named() {
    let (_t, root) = make(&[
        "Test Song (Bass).wav",
        ".hidden.wav",
        "mix.ogg",
        "output/Bass.mid",
        "output/deep/Other.mid",
        "Old.vizdaw/a.mid",
        "Old.vizdaw/b.mid",
        "sub/Bass.wav",
        "sub/Keys.mid",
        "notes.txt",
    ]);
    let f = read(&root, &go()).unwrap();
    for want in [
        ".hidden.wav",
        "mix.ogg",
        "output",
        "Old.vizdaw",
        "sub/Bass.wav",
    ] {
        assert_eq!(
            f.skipped.iter().filter(|s| *s == want).count(),
            1,
            "{want} in {:?}",
            f.skipped
        );
    }
    // A skipped folder is one line; its files are not listed.
    assert!(f.skipped.iter().all(|s| !s.starts_with("output/")));
    assert!(f.skipped.iter().all(|s| !s.starts_with("Old.vizdaw/")));
    // Other files are ignored without a mention.
    assert!(!f.skipped.iter().any(|s| s.contains("notes.txt")));
    // The MIDI file in a plain subfolder is read; none of the others are.
    assert_eq!(names(&f), ["Bass", "Keys"]);
    assert!(f.groups.iter().all(|g| {
        let p = |p: &Option<PathBuf>| p.as_ref().map(|p| p.to_string_lossy().into_owned());
        let all = format!("{:?}{:?}", p(&g.audio), p(&g.midi));
        !all.contains("output") && !all.contains("Old.vizdaw") && !all.contains(".hidden")
    }));
}

#[test]
fn every_format_import_reads_is_a_stem() {
    let ext = [
        "wav", "wave", "aif", "aiff", "aifc", "caf", "flac", "m4a", "MP3",
    ];
    let files: Vec<String> = ext
        .iter()
        .enumerate()
        .map(|(i, e)| format!("Test Song (T{i}).{e}"))
        .collect();
    let refs: Vec<&str> = files.iter().map(String::as_str).collect();
    let (_t, root) = make(&refs);
    let f = read(&root, &go()).unwrap();
    assert_eq!(f.skipped, [""; 0]);
    assert_eq!(f.groups.len(), ext.len());
    assert!(f.groups.iter().all(|g| g.audio.is_some()));
}

#[test]
fn audio_no_importer_reads_is_named() {
    let (_t, root) = make(&[
        "Test Song (A).aac",
        "Test Song (B).ogg",
        "Test Song (C).opus",
        "Test Song (D).wma",
        "Test Song (Bass).WAV",
        "Test Song (Bass).MiDi",
    ]);
    let f = read(&root, &go()).unwrap();
    assert_eq!(f.skipped.len(), 4);
    assert_eq!(names(&f), ["Bass"]);
    assert!(f.groups[0].audio.is_some() && f.groups[0].midi.is_some());
}

/// A service that gives each stem as WAV and as MP3 makes one track of it.
#[test]
fn a_stem_in_several_formats_is_read_once_from_the_best() {
    let (_t, root) = make(&[
        "Test Song (Bass).mp3",
        "Test Song (Bass).wav",
        "test song (bass).flac",
        "Test Song (Keys).flac",
        "Test Song (Keys).mp3",
        "Test Song (Keys).mid",
        "Test Song (Pad).mp3",
    ]);
    let f = read(&root, &go()).unwrap();
    assert_eq!(names(&f), ["Bass", "Keys", "Pad"]);
    let file = |n: &str| file_name(&f.groups.iter().find(|g| g.name == n).unwrap().audio);
    assert_eq!(file("Bass").as_deref(), Some("Test Song (Bass).wav"));
    assert_eq!(file("Keys").as_deref(), Some("Test Song (Keys).flac"));
    assert_eq!(file("Pad").as_deref(), Some("Test Song (Pad).mp3"));
    let mut skipped = f.skipped.clone();
    skipped.sort();
    assert_eq!(
        skipped,
        [
            "Test Song (Bass).mp3",
            "Test Song (Keys).mp3",
            "test song (bass).flac"
        ]
    );
}

/// The limit counts stems, not the second copies of them.
#[test]
fn second_copies_do_not_count_towards_the_limit() {
    let files: Vec<String> = (0..200)
        .flat_map(|i| ["wav", "mp3"].map(|e| format!("Test Song (T{i}).{e}")))
        .collect();
    let refs: Vec<&str> = files.iter().map(String::as_str).collect();
    let (_t, root) = make(&refs);
    assert_eq!(list(&root, &go()).unwrap().audio.len(), 200);
}

#[test]
fn output_folders_are_skipped_in_any_case() {
    let dirs = ["Output", "OUTPUTS", "out", "Export", "exports", "Rendered"];
    let mut files: Vec<String> = dirs.iter().map(|d| format!("{d}/a.mid")).collect();
    files.push("Test Song (Bass).wav".to_string());
    let refs: Vec<&str> = files.iter().map(String::as_str).collect();
    let (_t, root) = make(&refs);
    let found = list(&root, &go()).unwrap();
    assert!(found.midi.is_empty());
    let mut got = found.skipped.clone();
    got.sort();
    let mut want: Vec<String> = dirs.iter().map(|d| d.to_string()).collect();
    want.sort();
    assert_eq!(got, want);
}

#[test]
fn a_dotted_folder_name_is_a_package_only_when_it_looks_like_an_extension() {
    let (_t, root) = make(&[
        "MIDI v1.2/Test Song (Keys).mid",
        "Take 120.5/Test Song (Drums).mid",
        "Old.vizdaw/a.mid",
        "Mix.v2/a.mid",
        "Notes.a b/a.mid",
    ]);
    let found = list(&root, &go()).unwrap();
    assert_eq!(found.midi.len(), 3, "{found:?}");
    // "Old.vizdaw", "Mix.v2" are packages; "Notes.a b" has a space in its
    // extension, so it is read.
    assert_eq!(found.skipped, ["Mix.v2", "Old.vizdaw"]);
    let f = group("Test Song Folder", found);
    assert_eq!(f.groups.len(), 3);
}

#[test]
fn midi_is_read_to_a_depth_of_eight() {
    let ok = "a/b/c/d/e/f/g/h/Test Song (Bass).mid";
    let too_deep = "a/b/c/d/e/f/g/h/i/Test Song (Keys).mid";
    let (_t, root) = make(&[ok, too_deep]);
    let found = list(&root, &go()).unwrap();
    assert_eq!(found.midi.len(), 1);
    assert!(found.midi[0].ends_with("Test Song (Bass).mid"));
    assert_eq!(found.skipped, ["a/b/c/d/e/f/g/h/i"]);
}

#[cfg(unix)]
#[test]
fn links_are_not_followed() {
    use std::os::unix::fs::symlink;
    let (_t, root) = make(&["Test Song (Bass).wav"]);
    let outside = root.parent().unwrap().join("Outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("Hidden Stem.mid"), b"").unwrap();
    std::fs::write(outside.join("Hidden Stem.wav"), b"").unwrap();
    symlink(root.parent().unwrap(), root.join("up")).unwrap();
    symlink(&outside, root.join("elsewhere")).unwrap();
    symlink(outside.join("Hidden Stem.wav"), root.join("Linked.wav")).unwrap();
    symlink(outside.join("Hidden Stem.mid"), root.join("Linked.mid")).unwrap();
    symlink(root.join("nothing-here"), root.join("Broken.mid")).unwrap();
    let f = read(&root, &go()).unwrap();
    let mut s = f.skipped.clone();
    s.sort();
    assert_eq!(
        s,
        ["Broken.mid", "Linked.mid", "Linked.wav", "elsewhere", "up"]
    );
    assert_eq!(names(&f), ["Bass"]);
    assert!(f.groups[0].midi.is_none());
}

#[cfg(unix)]
#[test]
fn a_fifo_is_not_a_regular_file() {
    let (_t, root) = make(&["Test Song (Bass).wav"]);
    let fifo = root.join("Test Song (Keys).mid");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !made {
        return;
    }
    let found = list(&root, &go()).unwrap();
    assert!(found.midi.is_empty());
}

#[cfg(unix)]
#[test]
fn a_name_that_is_not_utf8_does_not_panic() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let (_t, root) = make(&["Test Song (Bass).wav"]);
    let odd = OsString::from_vec(b"Test Song (Gu\xff\xfeitar).wav".to_vec());
    // Some file systems refuse such names; then there is nothing to test.
    if std::fs::write(root.join(&odd), b"").is_err() {
        return;
    }
    let f = read(&root, &go()).unwrap();
    assert_eq!(f.groups.len(), 2);
    assert!(f.groups.iter().all(|g| !g.name.is_empty()));
}

#[test]
fn a_huge_folder_is_refused() {
    let files: Vec<String> = (0..257).map(|i| format!("Test Song (T{i}).wav")).collect();
    let refs: Vec<&str> = files.iter().map(String::as_str).collect();
    let (_t, root) = make(&refs);
    assert_eq!(
        read(&root, &go()),
        Err(IoError::Refused(TOO_MANY.to_string()))
    );
    // 256 are fine.
    let (_t, root) = make(&refs[..256]);
    assert_eq!(read(&root, &go()).unwrap().groups.len(), 256);
}

#[test]
fn too_many_midi_files_are_refused_at_any_depth() {
    let files: Vec<String> = (0..257).map(|i| format!("m/{}/T{i}.mid", i % 3)).collect();
    let refs: Vec<&str> = files.iter().map(String::as_str).collect();
    let (_t, root) = make(&refs);
    assert_eq!(
        list(&root, &go()),
        Err(IoError::Refused(TOO_MANY.to_string()))
    );
}

#[test]
fn ten_thousand_entries_are_the_most() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Test Song Folder");
    std::fs::create_dir_all(&root).unwrap();
    for i in 0..10_001 {
        std::fs::write(root.join(format!("n{i}.txt")), b"").unwrap();
    }
    assert_eq!(
        list(&root, &go()),
        Err(IoError::Refused(TOO_MANY.to_string()))
    );
}

#[test]
fn an_empty_folder_is_refused() {
    let (_t, root) = make(&[]);
    assert_eq!(
        read(&root, &go()),
        Err(IoError::Refused(NO_STEMS.to_string()))
    );
    // A folder of things that are all skipped has no stems either.
    let (_t, root) = make(&["a.ogg", "notes.txt", "sub/Bass.wav"]);
    assert_eq!(
        read(&root, &go()),
        Err(IoError::Refused(NO_STEMS.to_string()))
    );
}

#[test]
fn a_missing_folder_is_an_error_not_a_panic() {
    let (_t, root) = make(&[]);
    assert!(matches!(
        read(&root.join("nope"), &go()),
        Err(IoError::Io(_))
    ));
}

#[test]
fn a_cancelled_read_stops() {
    let (_t, root) = make(&["Test Song (Bass).wav"]);
    let stop = AtomicBool::new(true);
    assert_eq!(read(&root, &stop), Err(IoError::Cancelled));
    assert_eq!(list(&root, &stop), Err(IoError::Cancelled));
}

#[test]
fn paths_are_sorted_ignoring_case() {
    let (_t, root) = make(&["b.wav", "A.wav", "C.wav", "z/b.mid", "z/A.mid", "a2.mid"]);
    let found = list(&root, &go()).unwrap();
    let n = |v: &[PathBuf]| -> Vec<String> {
        v.iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    };
    assert_eq!(n(&found.audio), ["A.wav", "b.wav", "C.wav"]);
    assert_eq!(n(&found.midi), ["A.mid", "a2.mid", "b.mid"]);
}

#[test]
fn odd_names_become_usable_names() {
    // (file name, the group's name)
    let table = [
        ("Test Song ().wav", "Test Song ()"),
        ("3 .wav", "3"),
        ("3.wav", "3"),
        ("\u{200B}.wav", "Track"),
        (" .wav", "Track"),
        ("(\u{200B}).wav", "( )"),
        ("Test Song (\u{200B}Bass\u{FEFF}).wav", "Bass"),
        ("Test Song (a\tb).wav", "a b"),
        ("7 -_ Pad\u{0}Two.wav", "Pad Two"),
        ("Test Song (  ).wav", "Test Song (  )"),
        ("\u{200B}\u{200B}.wav", "Track"),
        ("(Bass).wav", "Bass"),
    ];
    for (file, want) in table {
        let f = grouped(&[file]);
        assert_eq!(f.groups.len(), 1, "{file}");
        assert_eq!(f.groups[0].name, want, "{file}");
    }
}

#[test]
fn an_empty_song_name_falls_back_to_the_folder() {
    // A real bracketed name whose song part cleans to nothing.
    let f = grouped(&["\u{200B}(Bass).wav", "\u{200B}(Drums).wav"]);
    assert_eq!(f.song, "Test Song Folder");
    assert_eq!(names(&f), ["Drums", "Bass"]);
}

#[test]
fn a_full_mix_name_may_end_in_a_bracket() {
    for stems in [
        &[
            "Test Song (Remastered).wav",
            "Test Song (Remastered) (Bass).wav",
            "Test Song (Remastered) (Drums).wav",
        ][..],
        // A single stem makes the votes tie; the mix is still found.
        &[
            "Test Song (Remastered).wav",
            "Test Song (Remastered) (Bass).wav",
        ][..],
    ] {
        let f = grouped(stems);
        assert_eq!(f.song, "Test Song (Remastered)", "{stems:?}");
        let last = f.groups.last().unwrap();
        assert_eq!(last.role, Role::FullMix, "{stems:?}");
        assert_eq!(last.name, "Full Mix");
        assert_eq!(f.groups.len(), stems.len());
        assert!(
            last.audio
                .as_ref()
                .unwrap()
                .ends_with("Test Song (Remastered).wav")
        );
    }
}

#[test]
fn midi_pairs_with_the_same_song_first() {
    let f = grouped(&["A (Synth).wav", "B (Synth).wav", "B (Synth).mid"]);
    assert_eq!(names(&f), ["Synth", "Synth 2"]);
    assert_eq!(
        file_name(&f.groups[0].audio).as_deref(),
        Some("A (Synth).wav")
    );
    assert!(f.groups[0].midi.is_none());
    assert_eq!(
        file_name(&f.groups[1].audio).as_deref(),
        Some("B (Synth).wav")
    );
    assert_eq!(
        file_name(&f.groups[1].midi).as_deref(),
        Some("B (Synth).mid")
    );
    // What is left over still pairs in order.
    let f = grouped(&["A (Synth).wav", "B (Synth).wav", "C (Synth).mid"]);
    assert_eq!(
        file_name(&f.groups[0].midi).as_deref(),
        Some("C (Synth).mid")
    );
    assert!(f.groups[1].midi.is_none());
    assert_eq!(f.groups.len(), 2);
}

#[test]
fn a_number_prefix_with_a_bracket_is_numbered() {
    let f = grouped(&["0 Test Song (Live).wav", "1 Drums (Overheads).wav"]);
    assert_eq!(f.song, "Test Song (Live)");
    assert_eq!(names(&f), ["Drums (Overheads)", "Full Mix"]);
    assert_eq!(f.groups[0].role, Role::Drums);
    assert_eq!(f.groups[1].role, Role::FullMix);
    // The wav and its MIDI file are one instrument, so still numbered.
    let f = grouped(&["1 Drums (Overheads).wav", "1 Drums (Overheads).mid"]);
    assert_eq!(names(&f), ["Drums (Overheads)"]);
    assert!(f.groups[0].audio.is_some() && f.groups[0].midi.is_some());
}

#[test]
fn a_song_title_that_starts_with_a_number_still_brackets() {
    let f = grouped(&[
        "99 Days (Bass).wav",
        "99 Days (Drums).wav",
        "99 Days (Bass).mid",
    ]);
    assert_eq!(f.song, "99 Days");
    assert_eq!(names(&f), ["Drums", "Bass"]);
    assert!(f.groups[1].audio.is_some() && f.groups[1].midi.is_some());
}

#[test]
fn the_commonest_song_wins_and_a_tie_goes_to_the_first() {
    let f = grouped(&[
        "Other (Bass).wav",
        "Test Song (Drums).wav",
        "test song (Keys).wav",
    ]);
    assert_eq!(f.song, "Test Song");
    let f = grouped(&["Alpha (Bass).wav", "Beta (Drums).wav"]);
    assert_eq!(f.song, "Alpha");
}

#[test]
fn skipped_names_pass_through_group() {
    let files = FoundFiles {
        audio: vec![PathBuf::from("/nowhere/Bass.wav")],
        midi: Vec::new(),
        skipped: vec!["x.mp3".to_string(), "output".to_string()],
    };
    let f = group("Test Song Folder", files);
    assert_eq!(f.skipped, ["x.mp3", "output"]);
}

#[test]
fn a_pure_group_with_no_files_has_no_groups() {
    let f = group("Test Song Folder", FoundFiles::default());
    assert!(f.groups.is_empty());
    assert_eq!(f.song, "Test Song Folder");
}

#[test]
fn roles() {
    assert_eq!(role_of("Bass Drum"), Role::Drums);
    assert_eq!(role_of("Synth Bass"), Role::Bass);
    assert_eq!(role_of("Monkeys"), Role::Other);
    for (name, role) in [
        ("Backing Vocals", Role::BackingVocals),
        ("Background", Role::BackingVocals),
        ("Harmony 2", Role::BackingVocals),
        ("Choir", Role::BackingVocals),
        ("Lead Vocal", Role::Vocals),
        ("Vox", Role::Vocals),
        ("Voice", Role::Vocals),
        ("Percussion", Role::Percussion),
        ("Kick", Role::Drums),
        ("Snare", Role::Drums),
        ("Cymbals", Role::Drums),
        ("Hats", Role::Drums),
        ("Bass", Role::Bass),
        ("Gtr 2", Role::Guitar),
        ("Acoustic Guitar", Role::Guitar),
        ("Piano", Role::Keyboards),
        ("Organ", Role::Keyboards),
        ("Keys", Role::Keyboards),
        ("Pad", Role::Synths),
        ("Arp", Role::Synths),
        ("Synth Lead", Role::Synths),
        ("Strings", Role::Strings),
        ("Cello", Role::Strings),
        ("Trumpet", Role::Brass),
        ("Sax", Role::Brass),
        ("FX", Role::Fx),
        ("sfx", Role::Fx),
        ("Effects", Role::Fx),
        ("", Role::Other),
        ("Whatever", Role::Other),
    ] {
        assert_eq!(role_of(name), role, "{name}");
    }
    assert!(Role::Vocals < Role::BackingVocals);
    assert!(Role::Fx < Role::FullMix);
}
