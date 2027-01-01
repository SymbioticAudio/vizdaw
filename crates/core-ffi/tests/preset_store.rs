//! The preset store (own presets Task 2). Every folder is temporary, the
//! Trash too.

use core_model::mixer::{ParamId, PluginFormat, PluginRef};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Barrier, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, SystemTime};
use vizdaw_ffi::durable::{DiskFault, set_disk_faults};
use vizdaw_ffi::presets::{
    FileError, FileMark, PresetFile, PresetName, PresetStore, StoreError, encode, folder_name,
};

/// The faults are the whole process's: a test that sets them runs alone.
static FAULTS: RwLock<()> = RwLock::new(());

fn no_faults() -> RwLockReadGuard<'static, ()> {
    FAULTS.read().unwrap_or_else(|e| e.into_inner())
}

/// Until it is dropped, the test that has it may set faults.
struct Alone(#[allow(dead_code)] RwLockWriteGuard<'static, ()>);

impl Alone {
    fn new() -> Alone {
        Alone(FAULTS.write().unwrap_or_else(|e| e.into_inner()))
    }
    /// What `f` gives while `fault` is on.
    fn with<T>(&self, fault: DiskFault, f: impl FnOnce() -> T) -> T {
        set_disk_faults(&[fault]);
        let r = f();
        set_disk_faults(&[]);
        r
    }
}

impl Drop for Alone {
    fn drop(&mut self) {
        set_disk_faults(&[]);
    }
}

fn name(text: &str) -> PresetName {
    PresetName::new(text).unwrap()
}

fn plugin() -> PluginRef {
    PluginRef {
        format: PluginFormat::Clap,
        id: "test.gain".into(),
        name: "Test Gain".into(),
        vendor: "Tests".into(),
        version: "1.0".into(),
    }
}

/// `n` makes the sound.
fn preset(called: &str, n: u8) -> PresetFile {
    PresetFile {
        name: name(called),
        plugin: plugin(),
        state: vec![n; 40].into(),
        params: BTreeMap::from([(ParamId(3), f64::from(n))]),
    }
}

struct Disk {
    dir: tempfile::TempDir,
    store: PresetStore,
}

impl Disk {
    fn new() -> Disk {
        let dir = tempfile::tempdir().unwrap();
        let store = PresetStore::new(dir.path().join("Presets"), Some(dir.path().join("Trash")));
        Disk { dir, store }
    }
    /// The same folder with a Trash that cannot be used.
    fn no_trash(&self) -> PresetStore {
        let file = self.dir.path().join("no folder");
        fs::write(&file, b"").unwrap();
        PresetStore::new(self.dir.path().join("Presets"), Some(file))
    }
    fn folder(&self) -> PathBuf {
        self.dir
            .path()
            .join("Presets/clap")
            .join(folder_name(&plugin()))
    }
    fn trash(&self) -> PathBuf {
        self.dir.path().join("Trash")
    }
    /// Puts a file in the plug-in's folder, as a file manager does.
    fn put(&self, called: &str, bytes: &[u8]) -> PathBuf {
        fs::create_dir_all(self.folder()).unwrap();
        let path = self.folder().join(called);
        fs::write(&path, bytes).unwrap();
        path
    }
    fn save(&self, called: &str, n: u8) -> FileMark {
        self.store.save(&preset(called, n), None).unwrap()
    }
    /// The names listed.
    fn names(&self) -> Vec<String> {
        let list = self.store.list(&plugin());
        assert!(!list.more);
        list.presets
            .iter()
            .map(|p| p.name.as_str().to_owned())
            .collect()
    }
    fn sound(&self, called: &str) -> u8 {
        let (p, _) = self.store.load(&plugin(), &name(called), None).unwrap();
        assert_eq!(p, preset(p.name.as_str(), p.state[0]));
        p.state[0]
    }
}

/// Every file in `dir`, dot-names too, with its bytes.
fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let Ok(rd) = fs::read_dir(dir) else {
        return BTreeMap::new();
    };
    rd.map(|e| {
        let e = e.unwrap();
        let bytes = fs::read(e.path()).unwrap_or_default();
        (e.file_name().into_string().unwrap(), bytes)
    })
    .collect()
}

fn bytes(called: &str, n: u8) -> Vec<u8> {
    encode(&preset(called, n)).unwrap()
}

fn holds(list: &[(&str, Vec<u8>)]) -> BTreeMap<String, Vec<u8>> {
    list.iter()
        .map(|(n, b)| ((*n).to_owned(), b.clone()))
        .collect()
}

fn is_io<T: std::fmt::Debug>(r: Result<T, StoreError>) {
    assert!(
        matches!(r, Err(StoreError::File(FileError::Io(_)))),
        "{r:?}"
    );
}

#[test]
fn a_taken_name_is_never_replaced_without_its_mark() {
    let _g = no_faults();
    let d = Disk::new();
    let mark = d.save("Bass", 1);
    for again in ["Bass", "BASS"] {
        let r = d.store.save(&preset(again, 2), None);
        assert_eq!(r, Err(StoreError::Taken(mark)), "{again}");
    }
    let only = holds(&[("Bass.vizpreset", bytes("Bass", 1))]);
    assert_eq!(files(&d.folder()), only);
    assert!(files(&d.trash()).is_empty());
}

#[test]
fn replace_puts_the_old_file_in_the_trash() {
    let _g = no_faults();
    let d = Disk::new();
    let old = d.save("Bass", 1);
    let new = d.store.save(&preset("Bass", 2), Some(old)).unwrap();
    assert_ne!(old, new);
    assert_eq!(d.store.load(&plugin(), &name("bass"), None).unwrap().1, new);
    assert_eq!(
        files(&d.trash()),
        holds(&[("Bass.vizpreset", bytes("Bass", 1))])
    );
    assert_eq!(
        files(&d.folder()),
        holds(&[("Bass.vizpreset", bytes("Bass", 2))])
    );
}

#[test]
fn an_old_mark_is_changed_and_nothing_moves() {
    let _g = no_faults();
    let d = Disk::new();
    let old = d.save("Bass", 1);
    d.store.save(&preset("Bass", 2), Some(old)).unwrap();
    let (folder, trash) = (files(&d.folder()), files(&d.trash()));
    let (p, bass) = (plugin(), name("Bass"));
    let changed = Err(StoreError::Changed);
    assert_eq!(d.store.save(&preset("Bass", 3), Some(old)), changed);
    assert_eq!(d.store.rename(&p, &bass, &name("Lead"), old), changed);
    let r = d.store.delete(&p, &bass, old);
    assert_eq!(r, Err(StoreError::Changed));
    assert_eq!(files(&d.folder()), folder);
    assert_eq!(files(&d.trash()), trash);
}

#[test]
fn what_is_not_there_is_gone() {
    let _g = no_faults();
    let d = Disk::new();
    let mark = Disk::new().save("Bass", 1);
    let (p, bass, gone) = (plugin(), name("Bass"), StoreError::Gone);
    // Without any folder, then with one.
    for _ in 0..2 {
        assert_eq!(d.store.load(&p, &bass, None).unwrap_err(), gone);
        let r = d.store.rename(&p, &bass, &name("Lead"), mark);
        assert_eq!(r, Err(gone.clone()));
        assert_eq!(d.store.delete(&p, &bass, mark), Err(gone.clone()));
        let r = d.store.save(&preset("Bass", 1), Some(mark));
        assert_eq!(r, Err(gone.clone()));
        assert!(d.names().is_empty());
        d.store.folder(Some(&p)).unwrap();
    }
}

#[test]
fn two_stores_save_one_name_together() {
    let _g = no_faults();
    let d = Disk::new();
    let start = Barrier::new(2);
    for round in 0..200 {
        // One spelling, and two that are two files on some disks.
        let called = [format!("Bass {round}"), format!("BASS {round}")];
        let second = &called[round % 2];
        let run = |called: &str, n: u8| {
            let store = d.store.clone();
            start.wait();
            store.save(&preset(called, n), None)
        };
        let (a, b) = std::thread::scope(|s| {
            let a = s.spawn(|| run(&called[0], 1));
            let b = s.spawn(|| run(second, 2));
            (a.join().unwrap(), b.join().unwrap())
        });
        let (mark, n) = match (a, b) {
            (Ok(m), Err(StoreError::Taken(t))) if m == t => (m, 1),
            (Err(StoreError::Taken(t)), Ok(m)) if m == t => (m, 2),
            other => panic!("round {round}: {other:?}"),
        };
        let (kept, kept_mark) = d.store.load(&plugin(), &name(second), None).unwrap();
        assert_eq!((kept.state[0], kept_mark), (n, mark));
    }
    assert_eq!(files(&d.folder()).len(), 200);
}

/// Both at once, on a folder of their own each round: `first` and `second`
/// get the one preset's mark. One is done, the other is told, and no sound
/// is lost.
fn race(
    first: impl Fn(&PresetStore, FileMark) -> Result<(), StoreError> + Sync,
    second: impl Fn(&PresetStore, FileMark) -> Result<(), StoreError> + Sync,
    new_sounds: [Option<u8>; 2],
) {
    let start = Barrier::new(2);
    for round in 0..100 {
        let d = Disk::new();
        let mark = d.save("Bass", 1);
        let (a, b) = std::thread::scope(|s| {
            let a = s.spawn(|| {
                start.wait();
                first(&d.store, mark)
            });
            let b = s.spawn(|| {
                start.wait();
                second(&d.store, mark)
            });
            (a.join().unwrap(), b.join().unwrap())
        });
        let won = match (&a, &b) {
            (Ok(()), Err(StoreError::Changed | StoreError::Gone)) => 0,
            (Err(StoreError::Changed | StoreError::Gone), Ok(())) => 1,
            other => panic!("round {round}: {other:?}"),
        };
        let kept = files(&d.folder());
        assert!(kept.len() <= 1, "round {round}: {:?}", kept.keys());
        let trash = files(&d.trash());
        assert_eq!(trash, holds(&[("Bass.vizpreset", bytes("Bass", 1))]));
        if let Some(n) = new_sounds[won] {
            let list = d.store.list(&plugin()).presets;
            assert_eq!(d.sound(list[0].name.as_str()), n, "round {round}");
        }
    }
}

fn replace(n: u8) -> impl Fn(&PresetStore, FileMark) -> Result<(), StoreError> {
    move |store, mark| store.save(&preset("Bass", n), Some(mark)).map(|_| ())
}

#[test]
fn two_replaces_together() {
    let _g = no_faults();
    race(replace(2), replace(3), [Some(2), Some(3)]);
}

#[test]
fn a_replace_and_a_rename_together() {
    let _g = no_faults();
    let rename = |store: &PresetStore, mark| {
        store
            .rename(&plugin(), &name("Bass"), &name("Lead"), mark)
            .map(drop)
    };
    race(replace(2), rename, [Some(2), Some(1)]);
}

#[test]
fn a_replace_and_a_delete_together() {
    let _g = no_faults();
    let delete = |store: &PresetStore, mark| store.delete(&plugin(), &name("Bass"), mark);
    race(replace(2), delete, [Some(2), None]);
}

/// Between the Trash and the new file there is no file.
#[test]
fn a_preset_that_is_being_replaced_is_not_gone() {
    let _g = no_faults();
    let d = Disk::new();
    let mut mark = d.save("Bass", 1);
    std::thread::scope(|s| {
        let replacing = s.spawn(|| {
            for n in 0..150 {
                mark = d.store.save(&preset("Bass", n), Some(mark)).unwrap();
                // A load tries again while the file is away: without a
                // pause a slow disk can show it one gap after the other.
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        while !replacing.is_finished() {
            let r = d.store.load(&plugin(), &name("Bass"), None);
            assert!(r.is_ok(), "{r:?}");
        }
        replacing.join().unwrap();
    });
}

/// The old one is in the Trash by then: the next number is free.
#[test]
fn a_replace_goes_past_a_file_that_cannot_be_read() {
    let _g = no_faults();
    let d = Disk::new();
    d.put("mine.vizpreset", &bytes("Bass", 1));
    fs::create_dir(d.folder().join("Bass.vizpreset")).unwrap();
    let mark = d.store.list(&plugin()).presets[0].mark;
    d.store.save(&preset("Bass", 2), Some(mark)).unwrap();
    assert_eq!(d.sound("Bass"), 2);
    let now = files(&d.folder());
    assert_eq!(now.get("Bass 2.vizpreset"), Some(&bytes("Bass", 2)));
    assert_eq!(now.len(), 2);
    let old = holds(&[("mine.vizpreset", bytes("Bass", 1))]);
    assert_eq!(files(&d.trash()), old);
}

#[test]
fn load_takes_the_one_that_was_clicked() {
    let _g = no_faults();
    let d = Disk::new();
    let (p, bass) = (plugin(), name("Bass"));
    d.put("Bass.vizpreset", &bytes("Bass", 1));
    d.put("other.vizpreset", &bytes("BASS", 2));
    let marks: Vec<_> = d.store.list(&p).presets.iter().map(|h| h.mark).collect();
    let load = |mark| d.store.load(&p, &bass, mark).map(|(p, m)| (p.state[0], m));
    assert_eq!(load(None), Ok((1, marks[0])));
    assert_eq!(load(Some(marks[0])), Ok((1, marks[0])));
    assert_eq!(load(Some(marks[1])), Ok((2, marks[1])));

    // Replaced since: with two of the name nobody knows which is meant.
    let new = d.store.save(&preset("Bass", 3), Some(marks[0])).unwrap();
    assert_eq!(load(Some(marks[0])), Err(StoreError::Changed));
    // With one it is that one.
    d.store.delete(&p, &bass, marks[1]).unwrap();
    assert_eq!(load(Some(marks[0])), Ok((3, new)));
    d.store.delete(&p, &bass, new).unwrap();
    assert_eq!(load(Some(new)), Err(StoreError::Gone));
}

/// While another copy replaces the one that was clicked, only the other
/// one of that name is there.
#[test]
fn load_does_not_take_the_other_one_during_a_replace() {
    let _g = no_faults();
    let d = Disk::new();
    let clicked = d.save("Bass", 1);
    d.put("other.vizpreset", &bytes("Bass", 2));
    let held = hold_lock(&d);
    let (path, away) = (d.folder().join("Bass.vizpreset"), d.dir.path().join("away"));
    fs::rename(&path, &away).unwrap();
    std::thread::scope(|s| {
        let loading = s.spawn(|| d.store.load(&plugin(), &name("Bass"), Some(clicked)));
        std::thread::sleep(Duration::from_millis(200));
        assert!(!loading.is_finished());
        fs::rename(&away, &path).unwrap();
        drop(held);
        let (p, mark) = loading.join().unwrap().unwrap();
        assert_eq!((p.state[0], mark), (1, clicked));
    });
}

/// Makes the file at `path` `hours` old.
fn age(path: &Path, hours: u64) {
    let then = SystemTime::now() - Duration::from_secs(hours * 60 * 60);
    let f = fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_modified(then).unwrap();
}

#[test]
fn old_leftovers_are_tidied_up() {
    const WHOLE: &str = ".0123456789abcdef.part";
    const HALF: &str = ".fedcba9876543210.part";
    const NEWER: &str = ".1111111111111111.part";
    /// Young, or not called as ours are.
    const OTHERS: [&str; 5] = [
        ".00000000000000aa.part",
        ".0123456789abcde.part",
        ".0123456789abcdeg.part",
        "0123456789abcdef.part",
        ".0123456789abcdef.tmp",
    ];
    let g = Alone::new();
    let d = Disk::new();
    let setup = |d: &Disk| {
        age(&d.put(WHOLE, &bytes("Lost", 5)), 25);
        age(&d.put(HALF, &bytes("Lost", 5)[..60]), 25);
        age(&d.put(NEWER, &newer()), 25);
        for (n, other) in OTHERS.iter().enumerate() {
            age(&d.put(other, b"x"), if n == 0 { 23 } else { 25 });
        }
        let folder = d.folder().join(".aaaaaaaaaaaaaaaa.part");
        fs::create_dir_all(folder).unwrap();
    };
    setup(&d);
    let all = files(&d.folder());

    // Without a lock another copy may be at work; reading tidies nothing.
    g.with(DiskFault::Lock, || d.save("Bass", 1));
    assert_eq!(d.sound("Bass"), 1);
    let mut with_bass = all.clone();
    with_bass.insert("Bass.vizpreset".into(), bytes("Bass", 1));
    assert_eq!(files(&d.folder()), with_bass);

    let mark = d.save("Lead", 1);
    let left = |d: &Disk| {
        let now = files(&d.folder());
        for gone in [WHOLE, HALF, NEWER, "Lost.vizpreset"] {
            assert!(!now.contains_key(gone), "{gone}");
        }
        for other in OTHERS.iter().chain(&[".aaaaaaaaaaaaaaaa.part"]) {
            assert!(now.contains_key(*other), "{other}");
        }
    };
    left(&d);
    // Under names that can be seen, and that are listed when put back.
    let recovered = holds(&[
        ("Lost.vizpreset", bytes("Lost", 5)),
        ("Recovered preset.vizpreset", newer()),
    ]);
    assert_eq!(files(&d.trash()), recovered);

    // Rename and delete do it too, whatever comes of them.
    let p = plugin();
    setup(&d);
    d.store
        .rename(&p, &name("Lead"), &name("Pad"), mark)
        .unwrap();
    left(&d);
    setup(&d);
    let r = d.store.delete(&p, &name("None"), mark);
    assert_eq!(r, Err(StoreError::Gone));
    left(&d);

    // A Trash that fails stops nothing, and what is no half one stays as
    // it was: hidden, so its name is not taken.
    setup(&d);
    let mut stays = files(&d.folder());
    stays.remove(HALF);
    d.no_trash().save(&preset("Lost", 1), None).unwrap();
    stays.insert("Lost.vizpreset".into(), bytes("Lost", 1));
    assert_eq!(files(&d.folder()), stays);
    // Next time it goes, past the one that has its name now.
    d.save("Arp", 1);
    assert_eq!(d.sound("Lost"), 1);
    let trash = files(&d.trash());
    assert_eq!(trash.get("Lost 2.vizpreset"), Some(&bytes("Lost", 5)));
}

/// A whole preset of a version that is not known here.
fn newer() -> Vec<u8> {
    let mut b = bytes("Lost", 6);
    let at = b.windows(11).position(|w| w == b"\"version\":1").unwrap();
    b[at + 10] = b'2';
    let body = b.len() - 32;
    let sum = blake3::hash(&b[..body]);
    b[body..].copy_from_slice(sum.as_bytes());
    b
}

/// It may be the only copy of a preset.
#[cfg(unix)]
#[test]
fn a_leftover_that_cannot_be_read_stays() {
    use std::os::unix::fs::PermissionsExt;
    let _g = no_faults();
    let d = Disk::new();
    let part = d.put(".0123456789abcdef.part", &bytes("Lost", 5));
    age(&part, 25);
    fs::set_permissions(&part, fs::Permissions::from_mode(0o000)).unwrap();
    // Root may read everything.
    if fs::read(&part).is_ok() {
        return;
    }
    d.save("Bass", 1);
    fs::set_permissions(&part, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(fs::read(&part).unwrap(), bytes("Lost", 5));
    assert!(files(&d.trash()).is_empty());
}

#[test]
fn two_names_with_one_file_name_both_live() {
    let _g = no_faults();
    let d = Disk::new();
    d.save("A/B", 1);
    d.save("A:B", 2);
    let both = holds(&[
        ("A-B.vizpreset", bytes("A/B", 1)),
        ("A-B 2.vizpreset", bytes("A:B", 2)),
    ]);
    assert_eq!(files(&d.folder()), both);
    assert_eq!((d.sound("A/B"), d.sound("A:B")), (1, 2));
}

/// The file's own name never decides: the free `A-B` is not a free `A:B`.
#[test]
fn a_name_under_another_file_name_is_taken() {
    let _g = no_faults();
    let d = Disk::new();
    let first = d.save("A/B", 1);
    let second = d.save("A:B", 2);
    d.store.delete(&plugin(), &name("A/B"), first).unwrap();
    let r = d.store.save(&preset("A:B", 3), None);
    assert_eq!(r, Err(StoreError::Taken(second)));

    // Renamed in the file manager.
    fs::rename(
        d.folder().join("A-B 2.vizpreset"),
        d.folder().join("x.vizpreset"),
    )
    .unwrap();
    let r = d.store.save(&preset("a:b", 3), None);
    assert_eq!(r, Err(StoreError::Taken(second)));
    assert_eq!(d.names(), ["A:B"]);
}

#[test]
fn a_damaged_file_is_counted_and_kept() {
    let _g = no_faults();
    let d = Disk::new();
    let junk = b"this was a preset once".to_vec();
    d.put("Bass.vizpreset", &junk);
    let list = d.store.list(&plugin());
    assert_eq!((list.presets.len(), list.unreadable), (0, 1));
    assert_eq!(
        d.store.load(&plugin(), &name("Bass"), None).unwrap_err(),
        StoreError::Gone
    );
    d.save("Bass", 1);
    let both = holds(&[
        ("Bass.vizpreset", junk),
        ("Bass 2.vizpreset", bytes("Bass", 1)),
    ]);
    assert_eq!(files(&d.folder()), both);
    assert_eq!(d.sound("Bass"), 1);
}

#[test]
fn a_damaged_sound_is_listed_and_can_go() {
    let _g = no_faults();
    let mut damaged = bytes("Bass", 1);
    let in_state = damaged.len() - 33;
    damaged[in_state] ^= 1;
    let old = holds(&[("Bass.vizpreset", damaged.clone())]);
    let (p, bass) = (plugin(), name("Bass"));
    for replace in [false, true] {
        let d = Disk::new();
        d.put("Bass.vizpreset", &damaged);
        let list = d.store.list(&p);
        assert_eq!((list.presets.len(), list.unreadable), (1, 0));
        let mark = list.presets[0].mark;
        let is_damaged = StoreError::File(FileError::Damaged);
        assert_eq!(d.store.load(&p, &bass, None).unwrap_err(), is_damaged);
        let r = d.store.save(&preset("BASS", 2), None);
        assert_eq!(r, Err(StoreError::Taken(mark)));
        // A new file would give it a right checksum.
        let r = d.store.rename(&p, &bass, &name("Lead"), mark);
        assert_eq!(r, Err(is_damaged));
        assert_eq!(files(&d.folder()), old);

        if replace {
            d.store.save(&preset("Bass", 2), Some(mark)).unwrap();
            assert_eq!(d.sound("Bass"), 2);
        } else {
            d.store.delete(&p, &bass, mark).unwrap();
            assert!(files(&d.folder()).is_empty());
        }
        assert_eq!(files(&d.trash()), old);
    }
}

#[test]
fn a_file_that_cannot_be_read_now_is_no_free_name() {
    let _g = no_faults();
    let d = Disk::new();
    let lead = d.save("Lead", 1);
    // A folder is refused as a disk error is.
    fs::create_dir(d.folder().join("Bass.vizpreset")).unwrap();
    is_io(d.store.save(&preset("bass", 2), None));
    is_io(d.store.load(&plugin(), &name("Bass"), None));
    let r = d
        .store
        .rename(&plugin(), &name("Lead"), &name("Bass"), lead);
    is_io(r);
    // Other names are no matter, nor is one that is found all the same.
    d.save("Pad", 3);
    fs::create_dir(d.folder().join("Lead 2.vizpreset")).unwrap();
    assert_eq!(d.sound("Lead"), 1);
    let list = d.store.list(&plugin());
    assert_eq!((list.presets.len(), list.unreadable), (2, 2));
    assert_eq!(files(&d.folder()).len(), 4);
}

#[test]
fn rename_can_change_only_the_capitals() {
    let _g = no_faults();
    let d = Disk::new();
    let mark = d.save("Bass", 1);
    let p = plugin();
    d.store
        .rename(&p, &name("Bass"), &name("BASS"), mark)
        .unwrap();
    assert_eq!(d.names(), ["BASS"]);
    assert_eq!(d.sound("bass"), 1);
    assert_eq!(files(&d.folder()).len(), 1);
    assert_eq!(files(&d.trash()).len(), 1);
    // The name is still one name, whatever the file is called now.
    let now = d.store.list(&p).presets[0].mark;
    let r = d.store.save(&preset("Bass", 2), None);
    assert_eq!(r, Err(StoreError::Taken(now)));
    // To the name it has: nothing to do.
    let r = d.store.rename(&p, &name("bass"), &name("BASS"), now);
    assert_eq!(r, Ok(now));
    assert_eq!(files(&d.trash()).len(), 1);
}

#[test]
fn rename_to_a_taken_name_is_taken() {
    let _g = no_faults();
    let d = Disk::new();
    let bass = d.save("Bass", 1);
    let lead = d.save("Lead", 2);
    let r = d
        .store
        .rename(&plugin(), &name("Bass"), &name("LEAD"), bass);
    assert_eq!(r, Err(StoreError::Taken(lead)));
    let both = holds(&[
        ("Bass.vizpreset", bytes("Bass", 1)),
        ("Lead.vizpreset", bytes("Lead", 2)),
    ]);
    assert_eq!(files(&d.folder()), both);
    assert!(files(&d.trash()).is_empty());
}

#[test]
fn a_renamed_preset_keeps_its_sound() {
    let _g = no_faults();
    let d = Disk::new();
    let mark = d.save("Bass", 7);
    d.store
        .rename(&plugin(), &name("Bass"), &name("Lead"), mark)
        .unwrap();
    assert_eq!(
        files(&d.folder()),
        holds(&[("Lead.vizpreset", bytes("Lead", 7))])
    );
    assert_eq!(
        files(&d.trash()),
        holds(&[("Bass.vizpreset", bytes("Bass", 7))])
    );
    assert_eq!(d.sound("Lead"), 7);
}

#[test]
fn delete_puts_the_file_in_the_trash() {
    let _g = no_faults();
    let d = Disk::new();
    let mark = d.save("Bass", 1);
    d.save("Lead", 2);
    d.store.delete(&plugin(), &name("BASS"), mark).unwrap();
    assert_eq!(d.names(), ["Lead"]);
    assert_eq!(
        files(&d.trash()),
        holds(&[("Bass.vizpreset", bytes("Bass", 1))])
    );
}

#[test]
fn of_two_files_with_one_name_the_mark_names_one() {
    let _g = no_faults();
    let (p, bass) = (plugin(), name("Bass"));
    let setup = || {
        let d = Disk::new();
        d.put("Bass.vizpreset", &bytes("Bass", 1));
        d.put("other.vizpreset", &bytes("BASS", 2));
        let marks: Vec<_> = d.store.list(&p).presets.iter().map(|h| h.mark).collect();
        assert_eq!(marks.len(), 2);
        assert_eq!(d.store.load(&p, &bass, None).unwrap().1, marks[0]);
        assert_eq!(d.sound("bass"), 1);
        (d, marks[1])
    };
    let kept = ("Bass.vizpreset", bytes("Bass", 1));
    let gone = holds(&[("other.vizpreset", bytes("BASS", 2))]);

    let (d, second) = setup();
    d.store.delete(&p, &bass, second).unwrap();
    assert_eq!(files(&d.folder()), holds(std::slice::from_ref(&kept)));
    assert_eq!(files(&d.trash()), gone);

    let (d, second) = setup();
    let new = d.store.rename(&p, &bass, &name("Lead"), second).unwrap();
    let list = d.store.list(&p);
    let mut lead = list.presets.iter().filter(|h| h.name == name("Lead"));
    assert_eq!(lead.next().unwrap().mark, new);
    let both = holds(&[kept.clone(), ("Lead.vizpreset", bytes("Lead", 2))]);
    assert_eq!(files(&d.folder()), both);
    assert_eq!(files(&d.trash()), gone);

    // The one that was not named stays, and is no reason to fail when the
    // old one is in the Trash already.
    let (d, second) = setup();
    d.store.save(&preset("Bass", 3), Some(second)).unwrap();
    let both = holds(&[kept, ("Bass 2.vizpreset", bytes("Bass", 3))]);
    assert_eq!(files(&d.folder()), both);
    assert_eq!(files(&d.trash()), gone);
}

#[test]
fn when_the_trash_fails_nothing_changes() {
    let _g = no_faults();
    let d = Disk::new();
    let mark = d.save("Bass", 1);
    let before = files(&d.folder());
    let store = d.no_trash();
    let (p, bass) = (plugin(), name("Bass"));
    let results = [
        store.save(&preset("Bass", 2), Some(mark)).map(|_| ()),
        store.rename(&p, &bass, &name("Lead"), mark).map(drop),
        store.rename(&p, &bass, &name("BASS"), mark).map(drop),
        store.delete(&p, &bass, mark),
    ];
    for r in results {
        assert!(matches!(r, Err(StoreError::Trash(_))), "{r:?}");
    }
    assert_eq!(files(&d.folder()), before);
}

#[test]
fn a_full_disk_leaves_the_old_preset() {
    let g = Alone::new();
    let d = Disk::new();
    let mark = d.save("Bass", 1);
    let before = files(&d.folder());
    let (p, bass) = (plugin(), name("Bass"));
    for fault in [DiskFault::FileSync, DiskFault::FolderSync] {
        is_io(g.with(fault, || d.store.save(&preset("Bass", 2), Some(mark))));
        is_io(g.with(fault, || d.store.save(&preset("Lead", 2), None)));
        is_io(g.with(fault, || d.store.rename(&p, &bass, &name("Lead"), mark)));
        assert_eq!(files(&d.folder()), before, "{fault:?}");
        assert!(files(&d.trash()).is_empty(), "{fault:?}");
    }
    // The name is as free as before.
    d.save("Lead", 2);
}

#[test]
fn a_new_file_that_cannot_be_placed_says_the_old_one_is_in_the_trash() {
    let g = Alone::new();
    let d = Disk::new();
    let mark = d.save("Bass", 1);
    let before = files(&d.folder());
    let place = DiskFault::Place;
    is_io(g.with(place, || d.store.save(&preset("Lead", 2), None)));
    let rename = || {
        d.store
            .rename(&plugin(), &name("Bass"), &name("Lead"), mark)
    };
    is_io(g.with(place, rename));
    assert_eq!(files(&d.folder()), before);

    let r = g.with(place, || d.store.save(&preset("Bass", 2), Some(mark)));
    assert!(matches!(r, Err(StoreError::InTrash(_))), "{r:?}");
    assert_eq!(files(&d.trash()), before);
    assert!(files(&d.folder()).is_empty());
    // Once more, now that the name is free.
    d.save("Bass", 2);
}

#[test]
fn a_disk_without_locks_still_saves() {
    let g = Alone::new();
    let d = Disk::new();
    g.with(DiskFault::Lock, || {
        let mark = d.save("Bass", 1);
        let r = d.store.save(&preset("Bass", 2), None);
        assert_eq!(r, Err(StoreError::Taken(mark)));
        d.store
            .rename(&plugin(), &name("Bass"), &name("Lead"), mark)
            .unwrap();
        assert_eq!(d.sound("Lead"), 1);
    });
}

/// The lock files under the format's folder.
fn lock_files(d: &Disk) -> Vec<PathBuf> {
    fs::read_dir(d.dir.path().join("Presets/clap"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "lock"))
        .collect()
}

/// The lock as another running copy has it, until the file is closed.
fn hold_lock(d: &Disk) -> fs::File {
    let mut open = fs::OpenOptions::new();
    open.read(true).write(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut open, 0);
    let held = open.open(&lock_files(d)[0]).unwrap();
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: `held` owns a valid open descriptor for the call.
        assert_eq!(unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX) }, 0);
    }
    held
}

#[test]
fn a_change_waits_for_the_other_copy_and_a_reader_does_not() {
    let _g = no_faults();
    let d = Disk::new();
    d.save("Bass", 1);
    // It is left there, as after a crash, and locks nothing by itself.
    assert_eq!(lock_files(&d).len(), 1);
    d.save("Lead", 1);

    let held = hold_lock(&d);
    std::thread::scope(|s| {
        let saving = s.spawn(|| d.store.save(&preset("Pad", 2), None));
        std::thread::sleep(Duration::from_millis(200));
        assert!(!saving.is_finished());
        assert_eq!(d.names(), ["Bass", "Lead"]);
        assert_eq!(d.sound("Bass"), 1);
        drop(held);
        saving.join().unwrap().unwrap();
    });
    assert_eq!(d.names(), ["Bass", "Lead", "Pad"]);
}

#[test]
fn half_written_files_are_not_listed() {
    let _g = no_faults();
    let d = Disk::new();
    d.put(".0123456789abcdef.part", &bytes("Half", 1)[..20]);
    d.put(".Hidden.vizpreset", &bytes("Hidden", 1));
    d.put("notes.txt", b"mine");
    d.save("Bass", 1);
    let list = d.store.list(&plugin());
    assert_eq!((list.presets.len(), list.unreadable), (1, 0));
    assert_eq!(files(&d.folder()).len(), 4);
}

#[test]
fn the_list_is_by_name_without_capitals() {
    let _g = no_faults();
    let d = Disk::new();
    for called in ["pad", "Bass", "Lead", "arp"] {
        d.save(called, 1);
    }
    assert_eq!(d.names(), ["arp", "Bass", "Lead", "pad"]);
}

#[test]
fn the_list_stops_at_2000_and_says_so() {
    let _g = no_faults();
    let d = Disk::new();
    for n in 0..1999 {
        d.put(&format!("{n:04}.vizpreset"), &bytes(&format!("P{n:04}"), 1));
    }
    d.put("1999.vizpreset", b"junk");
    let list = d.store.list(&plugin());
    assert_eq!(
        (list.presets.len(), list.unreadable, list.more),
        (1999, 1, false)
    );
    d.put("zz.vizpreset", &bytes("Last", 9));
    let list = d.store.list(&plugin());
    assert_eq!(
        (list.presets.len(), list.unreadable, list.more),
        (1999, 1, true)
    );
    // Its name is taken all the same.
    let r = d.store.save(&preset("last", 2), None);
    assert!(matches!(r, Err(StoreError::Taken(_))), "{r:?}");
    assert_eq!(d.sound("Last"), 9);
}

#[test]
fn the_list_stops_after_64_mib_of_headers() {
    let _g = no_faults();
    let d = Disk::new();
    // A header of exactly 1 MiB: spaces after the JSON are allowed.
    let small = bytes("Bass", 1);
    let len = u32::from_le_bytes(small[8..12].try_into().unwrap()) as usize;
    let mut big = small[..8].to_vec();
    big.extend((1024u32 * 1024).to_le_bytes());
    big.extend(&small[12..12 + len]);
    big.resize(12 + 1024 * 1024, b' ');
    big.extend(&small[12 + len..small.len() - 32]);
    let sum = blake3::hash(&big);
    big.extend(sum.as_bytes());
    for n in 0..64 {
        d.put(&format!("{n}.vizpreset"), &big);
    }
    let list = d.store.list(&plugin());
    assert_eq!((list.presets.len(), list.more), (64, false));
    d.put("last.vizpreset", &small);
    let list = d.store.list(&plugin());
    assert_eq!((list.presets.len(), list.more), (64, true));
}

#[test]
fn a_plugin_that_changed_its_name_keeps_its_presets() {
    let _g = no_faults();
    let d = Disk::new();
    let mark = d.save("Bass", 1);
    let new = PluginRef {
        name: "Gain Two".into(),
        version: "2.0".into(),
        ..plugin()
    };
    assert_eq!(d.store.list(&new).presets.len(), 1);
    assert_eq!(d.store.load(&new, &name("Bass"), None).unwrap().1, mark);
    let mut p = preset("BASS", 2);
    p.plugin = new.clone();
    assert_eq!(d.store.save(&p, None), Err(StoreError::Taken(mark)));
    p.name = name("Lead");
    d.store.save(&p, None).unwrap();
    let names = |plugin: &PluginRef| d.store.list(plugin).presets.len();
    assert_eq!((names(&new), names(&plugin())), (2, 2));
    d.store.delete(&new, &name("Bass"), mark).unwrap();
    assert_eq!((names(&new), names(&plugin())), (1, 1));

    // Another plug-in, and this one in another format, have their own.
    for other in [
        PluginRef {
            id: "test.other".into(),
            ..plugin()
        },
        PluginRef {
            format: PluginFormat::Vst3,
            ..plugin()
        },
    ] {
        assert_eq!(names(&other), 0);
    }
}

#[test]
fn the_folders_are_made() {
    let _g = no_faults();
    let d = Disk::new();
    let root = d.dir.path().join("Presets");
    assert_eq!(d.store.folder(None).unwrap(), root);
    assert!(root.is_dir());
    assert_eq!(d.store.folder(Some(&plugin())).unwrap(), d.folder());
    assert!(d.folder().is_dir());
}

/// The error says what the user has to mend.
#[cfg(unix)]
fn names_the_folder<T: std::fmt::Debug>(d: &Disk, r: Result<T, StoreError>) {
    let Err(StoreError::File(FileError::Io(why))) = &r else {
        panic!("{r:?}");
    };
    assert!(why.contains(&*d.folder().to_string_lossy()), "{why}");
}

#[test]
fn a_read_only_folder_is_an_error_not_a_panic() {
    let _g = no_faults();
    // A file where the folder must be: no system can write there.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Presets");
    fs::write(&root, b"").unwrap();
    let store = PresetStore::new(root, None);
    is_io(store.save(&preset("Bass", 1), None));
    assert!(store.folder(None).is_err());
    assert!(store.list(&plugin()).presets.is_empty());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path, m| fs::set_permissions(p, fs::Permissions::from_mode(m)).unwrap();
        let d = Disk::new();
        let mark = d.save("Bass", 1);
        let before = files(&d.folder());
        mode(&d.folder(), 0o555);
        // Root may write everywhere.
        let probe = d.folder().join("probe");
        let root = fs::write(&probe, b"").is_ok();
        if !root {
            is_io(d.store.save(&preset("Lead", 2), None));
            is_io(d.store.save(&preset("Bass", 2), Some(mark)));
            let r = d
                .store
                .rename(&plugin(), &name("Bass"), &name("Lead"), mark);
            is_io(r);
            let r = d.store.delete(&plugin(), &name("Bass"), mark);
            assert!(matches!(r, Err(StoreError::Trash(_))), "{r:?}");
            assert_eq!(files(&d.folder()), before);
            assert_eq!(d.sound("Bass"), 1);
            // One that cannot be read is no empty one.
            mode(&d.folder(), 0o000);
            assert_eq!(d.store.list(&plugin()).unreadable, 1);
            names_the_folder(&d, d.store.load(&plugin(), &name("Bass"), None));
        }
        mode(&d.folder(), 0o755);

        // A link to a disk that is not there now.
        let d = Disk::new();
        fs::create_dir_all(d.folder().parent().unwrap()).unwrap();
        std::os::unix::fs::symlink("nowhere", d.folder()).unwrap();
        assert_eq!(d.store.list(&plugin()).unreadable, 1);
        names_the_folder(&d, d.store.load(&plugin(), &name("Bass"), None));
        names_the_folder(&d, d.store.save(&preset("Bass", 1), None));
    }
}
