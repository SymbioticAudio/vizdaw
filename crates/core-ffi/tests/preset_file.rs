//! The preset file and its name (own presets Task 1). Every file is in a
//! temporary folder.

use core_model::mixer::{ParamId, PluginFormat, PluginRef};
use core_model::state::MAX_STATE_BYTES;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use vizdaw_ffi::presets::{
    FileError, FileMark, NameError, PresetFile, PresetName, encode, file_stem, folder_name, read,
    read_header,
};

thread_local! {
    /// The largest single request this thread made since it was reset.
    static LARGEST: Cell<usize> = const { Cell::new(0) };
}

fn note(size: usize) {
    let _ = LARGEST.try_with(|l| l.set(l.get().max(size)));
}

/// The system's allocator, noting the largest request of each thread.
struct Noting;

// SAFETY: every call goes to `System` unchanged; `note` never allocates.
unsafe impl GlobalAlloc for Noting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        note(l.size());
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        note(l.size());
        // SAFETY: as above.
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        note(size);
        // SAFETY: as above.
        unsafe { System.realloc(p, l, size) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // SAFETY: as above.
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static ALLOC: Noting = Noting;

/// More than anything a small file needs, far less than what one claims.
const SMALL: usize = 64 * 1024;

fn name(text: &str) -> PresetName {
    PresetName::new(text).unwrap()
}

fn plugin(format: PluginFormat, id: &str) -> PluginRef {
    PluginRef {
        format,
        id: id.into(),
        name: "Test Gain".into(),
        vendor: "Tests".into(),
        version: "1.0".into(),
    }
}

fn clap() -> PluginRef {
    plugin(PluginFormat::Clap, "test.gain")
}

fn preset(plugin: PluginRef) -> PresetFile {
    PresetFile {
        name: name("Bass"),
        plugin,
        state: vec![0, 255, 7].into(),
        params: BTreeMap::from([(ParamId(3), 0.25)]),
    }
}

/// A file laid out as the format says, with a right checksum.
fn raw(header: &str, state: &[u8]) -> Vec<u8> {
    let mut b = b"VIZPRST1".to_vec();
    b.extend((header.len() as u32).to_le_bytes());
    b.extend(header.as_bytes());
    b.extend(state);
    let sum = blake3::hash(&b);
    b.extend(sum.as_bytes());
    b
}

fn header(version: u32, params: &str, state_len: u64) -> String {
    format!(
        r#"{{"version":{version},"name":"Bass","plugin":{{"format":"clap","id":"test.gain","name":"Test Gain","vendor":"Tests","version":"1.0"}},"params":{params},"state_len":{state_len}}}"#
    )
}

struct Dir(tempfile::TempDir);

impl Dir {
    fn new() -> Dir {
        Dir(tempfile::tempdir().unwrap())
    }
    fn path(&self) -> PathBuf {
        self.0.path().join("p.vizpreset")
    }
    fn file(&self, bytes: &[u8]) -> PathBuf {
        fs::write(self.path(), bytes).unwrap();
        self.path()
    }
}

/// Both readers' errors, after checking that neither made a large request.
fn refused(path: &Path) -> (FileError, FileError) {
    let slot = clap();
    LARGEST.with(|l| l.set(0));
    let whole = read(path, &slot);
    let head = read_header(path, &slot);
    let largest = LARGEST.with(Cell::get);
    assert!(largest < SMALL, "a request of {largest} bytes");
    (whole.unwrap_err(), head.unwrap_err())
}

fn both(e: FileError) -> (FileError, FileError) {
    (e.clone(), e)
}

#[test]
fn names() {
    assert_eq!(name("  Bass  ").as_str(), "Bass");
    assert_eq!(PresetName::new(""), Err(NameError::Empty));
    assert_eq!(PresetName::new("  "), Err(NameError::Empty));
    assert_eq!(name(&"é".repeat(100)).as_str().chars().count(), 100);
    assert_eq!(PresetName::new(&"é".repeat(101)), Err(NameError::TooLong));
    for bad in [
        "a\u{7}b",
        "a\nb",
        "a\u{202E}b",
        "a\u{200B}b",
        "\u{200B}",
        // They show as nothing, or as a blank.
        "\u{3164}",
        "\u{2800}",
        "Ba\u{AD}ss",
        "Ba\u{180E}ss",
        "Ba\u{2063}ss",
        "Ba\u{206F}ss",
        "Bass\u{E0041}",
        "Bass\u{E007F}",
        "\u{115F}",
        "\u{1160}",
        "\u{FFA0}",
        "Ba\u{034F}ss",
    ] {
        assert_eq!(
            PresetName::new(bad),
            Err(NameError::BadCharacter),
            "{bad:?}"
        );
    }
    assert_eq!(name("Bass").key(), name("BASS").key());
    assert_eq!(name("Ärger").key(), name("ärger").key());
    assert_ne!(name("Bass").key(), name("Bas").key());
}

#[test]
fn file_stems_are_the_same_everywhere() {
    let stem = |t: &str| file_stem(&name(t));
    for t in [
        "A/B", "A:B", "A\\B", "A?B", "A*B", "A\"B", "A<B", "A>B", "A|B",
    ] {
        assert_eq!(stem(t), "A-B", "{t}");
    }
    assert_eq!(stem("Warm Pad é"), "Warm Pad é");
    assert_eq!(stem(".x"), "-x");
    assert_eq!(stem("NUL"), "NUL-");
    assert_eq!(stem("Kick."), "Kick-");
    assert_eq!(stem(&"🎹".repeat(100)), "🎹".repeat(50));
    // 200 falls inside a character, and a cut that ends in a space.
    assert_eq!(
        stem(&format!("a{}", "🎹".repeat(99))),
        format!("a{}", "🎹".repeat(49))
    );
    let spaced = format!("{}abc {}", "🎹".repeat(49), "z".repeat(40));
    assert_eq!(stem(&spaced), format!("{}abc-", "🎹".repeat(49)));
}

#[test]
fn folder_name_uses_the_id() {
    let a = folder_name(&plugin(PluginFormat::Clap, "one"));
    let b = folder_name(&plugin(PluginFormat::Clap, "two"));
    assert_ne!(a, b);
    let digits = blake3::hash(b"one").to_hex()[..16].to_string();
    assert_eq!(a, format!("Test Gain {digits}"));

    // A plug-in's own name is foreign text.
    let named = |n: &str| {
        folder_name(&PluginRef {
            name: n.into(),
            ..plugin(PluginFormat::Clap, "one")
        })
    };
    assert_eq!(named("../a\n\u{202E}b"), format!("-.-a--b {digits}"));
    assert_eq!(named(" "), format!("Plug-in {digits}"));
    assert!(named(&"x".repeat(5000)).len() < 255);
}

#[test]
fn round_trip() {
    let dir = Dir::new();
    for format in [
        PluginFormat::Au,
        PluginFormat::Clap,
        PluginFormat::Vst3,
        PluginFormat::Builtin,
    ] {
        let p = preset(plugin(format, "some/id"));
        let bytes = encode(&p).unwrap();
        let path = dir.file(&bytes);
        let (back, mark) = read(&path, &p.plugin).unwrap();
        assert_eq!(back, p);
        let head = read_header(&path, &p.plugin).unwrap();
        assert_eq!(
            (head.name, head.plugin, head.mark),
            (p.name.clone(), p.plugin.clone(), mark)
        );
    }
}

#[test]
fn the_layout_is_the_documented_one() {
    let bytes = encode(&preset(clap())).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&bytes),
        String::from_utf8_lossy(&raw(&header(1, r#"{"3":0.25}"#, 3), &[0, 255, 7]))
    );
}

#[test]
fn the_mark_follows_the_contents() {
    let dir = Dir::new();
    let mark = |p: &PresetFile| -> FileMark {
        read_header(&dir.file(&encode(p).unwrap()), &p.plugin)
            .unwrap()
            .mark
    };
    let a = preset(clap());
    let mut b = a.clone();
    b.params.insert(ParamId(3), 0.5);
    assert_eq!(mark(&a), mark(&a));
    assert_ne!(mark(&a), mark(&b));
}

#[test]
fn a_damaged_file_is_refused() {
    let dir = Dir::new();
    let good = encode(&preset(clap())).unwrap();
    assert!(read(&dir.file(&good), &clap()).is_ok());

    for len in 0..good.len() {
        let (whole, head) = refused(&dir.file(&good[..len]));
        let expected = if len < 8 {
            FileError::NotAPreset
        } else {
            FileError::Damaged
        };
        assert_eq!((whole, head), both(expected), "cut at {len}");
    }
    let mut longer = good.clone();
    longer.push(0);
    assert_eq!(refused(&dir.file(&longer)), both(FileError::Damaged));

    for at in 0..good.len() {
        for flip in [1, 0x80, 0xFF] {
            let mut bad = good.clone();
            bad[at] ^= flip;
            let path = dir.file(&bad);
            assert!(read(&path, &clap()).is_err(), "byte {at} ^ {flip}");
            // It does not check the checksum, but it must not panic.
            let _ = read_header(&path, &clap());
        }
    }

    // Lengths the file only claims.
    for len in [u32::MAX, 1024 * 1024] {
        let mut bad = good.clone();
        bad[8..12].copy_from_slice(&len.to_le_bytes());
        assert_eq!(refused(&dir.file(&bad)), both(FileError::Damaged));
    }
    for len in [MAX_STATE_BYTES, MAX_STATE_BYTES + 1, u64::MAX] {
        let bad = raw(&header(1, "{}", len), &[1, 2, 3]);
        assert_eq!(refused(&dir.file(&bad)), both(FileError::Damaged));
    }

    // Lengths the file really has, over the limits.
    let state = raw(&header(1, "{}", MAX_STATE_BYTES + 1), &[]);
    let path = dir.file(&state);
    let f = fs::OpenOptions::new().write(true).open(&path).unwrap();
    f.set_len(state.len() as u64 + MAX_STATE_BYTES + 1).unwrap();
    drop(f);
    assert_eq!(refused(&path), both(FileError::TooLarge));
    let long = header(1, "{}", 0) + &" ".repeat(1024 * 1024);
    assert_eq!(
        refused(&dir.file(&raw(&long, &[]))),
        both(FileError::TooLarge)
    );

    // A header that is not one, and a name nobody could have given.
    let empty_name = header(1, "{}", 0).replace("Bass", " ");
    let deep = "[".repeat(50_000);
    for text in ["", "{}", "[]", "\u{0}", empty_name.as_str(), deep.as_str()] {
        assert_eq!(
            refused(&dir.file(&raw(text, &[]))),
            both(FileError::Damaged)
        );
    }
    let other = dir.file(b"RIFF\0\0\0\0WAVEfmt ");
    assert_eq!(refused(&other), both(FileError::NotAPreset));
}

#[test]
fn too_much_is_not_written() {
    let mut p = preset(clap());
    p.state = vec![0; MAX_STATE_BYTES as usize + 1].into();
    assert_eq!(encode(&p), Err(FileError::TooLarge));
    let mut p = preset(clap());
    p.params = (0..200_000).map(|i| (ParamId(i), 0.5)).collect();
    assert_eq!(encode(&p), Err(FileError::TooLarge));
}

/// The plug-in's name, maker and version are kept for each file of a list.
#[test]
fn long_plugin_texts_are_refused_both_ways() {
    let dir = Dir::new();
    let set: [fn(&mut PluginRef, String); 3] =
        [|p, t| p.name = t, |p, t| p.vendor = t, |p, t| p.version = t];
    for (set, field) in set.into_iter().zip(["Test Gain", "Tests", "1.0"]) {
        let mut p = preset(clap());
        set(&mut p.plugin, "x".repeat(1024));
        let path = dir.file(&encode(&p).unwrap());
        assert_eq!(read(&path, &clap()).unwrap().0, p);
        set(&mut p.plugin, "x".repeat(1025));
        assert_eq!(encode(&p), Err(FileError::Damaged), "{field}");

        let quoted = |t: &str| format!("\"{t}\"");
        let long = header(1, "{}", 0).replace(&quoted(field), &quoted(&"x".repeat(1025)));
        let path = dir.file(&raw(&long, &[]));
        assert_eq!(refused(&path), both(FileError::Damaged), "{field}");
    }
}

#[test]
fn a_file_that_is_not_there_is_missing() {
    let dir = Dir::new();
    assert_eq!(refused(&dir.path()), both(FileError::Missing));
    let in_no_folder = dir.0.path().join("none").join("p.vizpreset");
    assert_eq!(refused(&in_no_folder), both(FileError::Missing));
}

/// The store lists, replaces and deletes a preset whose state is damaged.
#[test]
fn a_damaged_state_shows_only_when_all_is_read() {
    let dir = Dir::new();
    let mut bytes = encode(&preset(clap())).unwrap();
    let mark = read(&dir.file(&bytes), &clap()).unwrap().1;
    let in_state = bytes.len() - 33;
    bytes[in_state] ^= 1;
    let path = dir.file(&bytes);
    assert_eq!(read(&path, &clap()).unwrap_err(), FileError::Damaged);
    assert_eq!(read_header(&path, &clap()).unwrap().mark, mark);
}

#[test]
fn a_newer_version_is_newer() {
    let dir = Dir::new();
    let same_fields = raw(&header(2, "{}", 0), &[]);
    assert_eq!(refused(&dir.file(&same_fields)), both(FileError::Newer));
    // Fields this version does not know.
    let others = raw(r#"{"version":3,"plugin":{"format":"new"},"x":[1]}"#, &[9]);
    assert_eq!(refused(&dir.file(&others)), both(FileError::Newer));
    let zero = raw(&header(0, "{}", 0), &[]);
    assert_eq!(refused(&dir.file(&zero)), both(FileError::Damaged));
}

#[test]
fn another_plugin_or_format_is_other_plugin() {
    let dir = Dir::new();
    let path = dir.file(&encode(&preset(clap())).unwrap());
    for slot in [
        plugin(PluginFormat::Clap, "test.other"),
        plugin(PluginFormat::Vst3, "test.gain"),
    ] {
        assert_eq!(read(&path, &slot).unwrap_err(), FileError::OtherPlugin);
        assert_eq!(
            read_header(&path, &slot).unwrap_err(),
            FileError::OtherPlugin
        );
    }
    // Its name, maker and version may change.
    let renamed = PluginRef {
        name: "Gain 2".into(),
        vendor: "Others".into(),
        version: "2.0".into(),
        ..clap()
    };
    assert!(read(&path, &renamed).is_ok());
    assert!(read_header(&path, &renamed).is_ok());
}

#[test]
fn values_that_are_not_finite_are_damaged() {
    for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut p = preset(clap());
        p.params.insert(ParamId(4), v);
        assert_eq!(encode(&p), Err(FileError::Damaged), "{v}");
    }
    let dir = Dir::new();
    for v in ["1e999", "-1e999", "null", "NaN", "\"1\""] {
        let bad = raw(&header(1, &format!(r#"{{"4":{v}}}"#), 0), &[]);
        assert_eq!(refused(&dir.file(&bad)), both(FileError::Damaged), "{v}");
    }
}

#[test]
fn a_link_a_folder_and_a_pipe_are_not_opened() {
    let dir = Dir::new();
    let target = dir.file(&encode(&preset(clap())).unwrap());
    assert!(read(&target, &clap()).is_ok());
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut others = vec![dir.0.path().join("folder")];
    fs::create_dir(&others[0]).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let link = dir.0.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let pipe = dir.0.path().join("pipe");
        let c = std::ffi::CString::new(pipe.as_os_str().as_bytes()).unwrap();
        // SAFETY: `c` is a NUL-terminated path that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        others.extend([link, pipe]);
    }
    for path in others {
        let (whole, head) = refused(&path);
        assert!(matches!(whole, FileError::Io(_)), "{path:?}: {whole:?}");
        assert!(matches!(head, FileError::Io(_)), "{path:?}: {head:?}");
    }
}
