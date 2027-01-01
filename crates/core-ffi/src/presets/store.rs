//! The folder of preset files.
//!
//! `<Presets>/<format>/<plug-in's name> <16 digits>/<name>.vizpreset`. A
//! preset's name is in its file; what the file is called never decides
//! whether a name is taken. A new file is written under a dot-name, synced,
//! and renamed to a free name, and an old one goes to the Trash: no preset
//! is written over. Where a disk has no rename that refuses a taken name
//! (some network disks), the name is looked at just before: a file that
//! another program puts there in that moment would be lost.
//!
//! Changes hold a lock per plug-in, so two running copies cannot both give
//! one name. Reading takes none. Everything here reads or writes files and
//! belongs off the main thread.

use super::file::{
    FileError, FileMark, PresetFile, PresetHeader, encode, read, read_header, read_header_counted,
};
use super::lock::Lock;
use super::names::{PresetName, file_stem, folder_digits, folder_name};
use crate::durable::{DiskFault, make_dir, refuse, rename_new, sync_dir};
use crate::retention;
use core_model::mixer::{PluginFormat, PluginRef};
use std::fs;
use std::io::{self, ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const ENDING: &str = "vizpreset";
/// A list stops after this many files.
const MAX_LISTED: usize = 2000;
/// A list stops once it has read this many bytes of headers.
const MAX_LISTED_BYTES: u64 = 64 * 1024 * 1024;
/// What a leftover is called whose own name cannot be read.
const RECOVERED: &str = "Recovered preset";
/// How many numbers are tried after a file name.
const MAX_NUMBER: u32 = 10_000;
/// How often a file that vanishes under us is looked for again.
const MAX_VANISHED: u32 = 10;
/// How long another running copy may keep the lock: it may be writing 64
/// MiB to a slow disk.
const LOCK_WAIT: Duration = Duration::from_secs(10);
/// How long another program (a virus scanner) may hold a new file.
const HELD_WAIT: Duration = Duration::from_secs(1);
/// A `.part` this old is a crash's: a younger one may still be on its way
/// from another computer.
const LEFTOVER_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// The user's presets on disk.
#[derive(Debug, Clone)]
pub struct PresetStore {
    root: PathBuf,
    trash: Option<PathBuf>,
    /// How long it waits for the lock.
    wait: Duration,
}

/// A plug-in's presets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetList {
    /// By name, capitals ignored. Two may have one name (a copy made in the
    /// file manager).
    pub presets: Vec<PresetHeader>,
    /// How many files are no preset of this plug-in that can be read. A
    /// folder that cannot be read counts as one.
    pub unreadable: u32,
    /// There are files that were not looked at.
    pub more: bool,
}

/// Why the store did not do it. Except for [`StoreError::InTrash`], every
/// preset is as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// A preset has this name; its mark is what a replacement needs.
    Taken(FileMark),
    /// The preset is not the one that was seen.
    Changed,
    /// There is no preset with this name.
    Gone,
    /// More than one preset has this name, so the name does not say which.
    Several,
    /// The old file could not go to the Trash.
    Trash(String),
    /// The old file is in the Trash, and the new one could not be placed.
    InTrash(String),
    /// Another running copy is changing the presets, for longer than this
    /// one waits.
    Busy,
    /// A file or folder could not be read or written.
    File(FileError),
}

impl From<FileError> for StoreError {
    fn from(e: FileError) -> StoreError {
        StoreError::File(e)
    }
}

impl From<io::Error> for StoreError {
    fn from(e: io::Error) -> StoreError {
        match e.kind() {
            // Only the lock's.
            ErrorKind::WouldBlock => StoreError::Busy,
            _ => StoreError::File(FileError::Io(e.to_string())),
        }
    }
}

/// A preset and where it is.
struct Found {
    path: PathBuf,
    header: PresetHeader,
}

#[derive(Default)]
struct Scan {
    /// In list order.
    found: Vec<Found>,
    /// Files and folders that gave no preset, and why.
    unreadable: Vec<(PathBuf, FileError)>,
    more: bool,
}

impl PresetStore {
    /// The presets under `root`, the `Presets` folder. Files go to the
    /// folder `trash`, or to the system's Trash.
    pub fn new(root: PathBuf, trash: Option<PathBuf>) -> PresetStore {
        let wait = LOCK_WAIT;
        PresetStore { root, trash, wait }
    }

    /// It waits only `wait` for another running copy, not 10 s.
    pub fn waiting(self, wait: Duration) -> PresetStore {
        PresetStore { wait, ..self }
    }

    /// `plugin`'s presets, by name. Stops at 2,000 files or 64 MiB of
    /// headers. It reads every file's header: call it off the main thread.
    pub fn list(&self, plugin: &PluginRef) -> PresetList {
        let scan = self.scan(plugin, MAX_LISTED, MAX_LISTED_BYTES);
        PresetList {
            presets: scan.found.into_iter().map(|f| f.header).collect(),
            unreadable: u32::try_from(scan.unreadable.len()).unwrap_or(u32::MAX),
            more: scan.more,
        }
    }

    /// The preset `name`, whole. When two have the name, the one with
    /// `mark`, or without a mark the first in list order. A preset that was
    /// changed since `mark` was seen is loaded as it is now, if it is the
    /// only one of its name; else it is `Changed`.
    ///
    /// Call it off the main thread: it reads the files, and when the preset
    /// is not found, or not with `mark`, it waits, up to 10 s, for another
    /// copy that may be replacing it right now.
    pub fn load(
        &self,
        plugin: &PluginRef,
        name: &PresetName,
        mark: Option<FileMark>,
    ) -> Result<(PresetFile, FileMark), StoreError> {
        // From the second look on. `Some(None)`: no lock is to be had.
        let mut lock = None;
        for _ in 0..MAX_VANISHED {
            let found = self.named(plugin, name)?;
            let fits = |f: &Found| mark.is_none_or(|m| f.header.mark == m);
            let wanted = match found.iter().position(fits) {
                Some(at) => found.into_iter().nth(at),
                // Not yet: the one that is there may be another.
                None if lock.is_none() => None,
                None if found.len() > 1 => return Err(StoreError::Changed),
                None => found.into_iter().next(),
            };
            match wanted.map(|f| (read(&f.path, plugin), f.header.mark)) {
                Some((Ok((p, m)), seen)) if m == seen => return Ok((p, m)),
                // Changed since it was listed.
                Some((Ok(_) | Err(FileError::Missing), _)) => {}
                Some((Err(e), _)) => return Err(e.into()),
                None if lock.is_some() => return Err(StoreError::Gone),
                None => {}
            }
            // Between the Trash and the new file of a replace there is none.
            if lock.is_none() {
                lock = match self.lock(plugin) {
                    Err(e) if e.kind() == ErrorKind::WouldBlock => return Err(e.into()),
                    r => Some(r.ok()),
                };
            }
        }
        Err(StoreError::Gone)
    }

    /// The mark of the preset `name`, when it is the only one of its name.
    /// Call it off the main thread.
    pub fn only(&self, plugin: &PluginRef, name: &PresetName) -> Result<FileMark, StoreError> {
        match self.named(plugin, name)?.as_slice() {
            [] => Err(StoreError::Gone),
            [one] => Ok(one.header.mark),
            _ => Err(StoreError::Several),
        }
    }

    /// Writes `p` as a new file. With `replace`, the preset of this name
    /// with that mark goes to the Trash first; without, a name that is
    /// taken is refused.
    pub fn save(&self, p: &PresetFile, replace: Option<FileMark>) -> Result<FileMark, StoreError> {
        let bytes = encode(p)?;
        make_dir(&self.format_dir(&p.plugin))?;
        let _lock = self.lock_to_change(&p.plugin)?;
        let found = self.named(&p.plugin, &p.name)?;
        let old = match (replace, found.first()) {
            (Some(mark), _) => Some(pick(found, mark)?),
            (None, Some(f)) => return Err(StoreError::Taken(f.header.mark)),
            (None, None) => None,
        };
        let part = Part::write(self.folder(Some(&p.plugin))?, &bytes)?;
        let mark = read_header(&part.path, &p.plugin)?.mark;
        let Some(old) = old else {
            part.place_synced(p, &Placing::New)?;
            return Ok(mark);
        };
        // Before the old file goes, not after.
        sync_dir(&part.dir)?;
        self.discard(&p.plugin, &old)?;
        let new = part.place(p, &Placing::Replacement).map_err(|e| {
            StoreError::InTrash(match e {
                StoreError::File(FileError::Io(why)) => why,
                e => format!("{e:?}"),
            })
        })?;
        // The new file is whole and in its place: no error could say more.
        let _ = new.parent().map(sync_dir);
        Ok(mark)
    }

    /// Gives the preset `from` with this mark the name `to`: a new file
    /// with the same sound, then the old one goes to the Trash. Returns the
    /// mark of the new one.
    pub fn rename(
        &self,
        plugin: &PluginRef,
        from: &PresetName,
        to: &PresetName,
        mark: FileMark,
    ) -> Result<FileMark, StoreError> {
        let _lock = self.lock_existing(plugin)?;
        let old = pick(self.named(plugin, from)?, mark)?;
        // All of it: a damaged sound must not get a right checksum.
        let (mut preset, read_mark) = match read(&old.path, plugin) {
            Err(FileError::Missing) => return Err(StoreError::Gone),
            r => r?,
        };
        if read_mark != mark {
            return Err(StoreError::Changed);
        }
        if preset.name == *to {
            return Ok(mark);
        }
        let others = self.named(plugin, to)?;
        if let Some(other) = others.iter().find(|f| f.path != old.path) {
            return Err(StoreError::Taken(other.header.mark));
        }
        preset.name = to.clone();
        let part = Part::write(self.folder(Some(plugin))?, &encode(&preset)?)?;
        let new_mark = read_header(&part.path, plugin)?.mark;
        // Where capitals make no new file name, the old file holds it.
        let new = part.place_synced(&preset, &Placing::Renamed(mark))?;
        match self.discard(plugin, &old) {
            // Gone by another hand: the new file has the sound.
            Ok(()) | Err(StoreError::Gone) => Ok(new_mark),
            Err(e) => {
                let _ = fs::remove_file(new);
                Err(e)
            }
        }
    }

    /// Moves the preset `name` with this mark to the Trash.
    pub fn delete(
        &self,
        plugin: &PluginRef,
        name: &PresetName,
        mark: FileMark,
    ) -> Result<(), StoreError> {
        let _lock = self.lock_existing(plugin)?;
        let old = pick(self.named(plugin, name)?, mark)?;
        self.discard(plugin, &old)
    }

    /// `plugin`'s folder, or the one of all presets; made if missing.
    pub fn folder(&self, plugin: Option<&PluginRef>) -> io::Result<PathBuf> {
        let dir = match plugin {
            Some(p) => self.folder_path(p),
            None => self.root.clone(),
        };
        make_dir(&dir)?;
        Ok(dir)
    }

    /// The folder of `plugin`'s presets, which may not be there yet.
    pub(crate) fn folder_path(&self, plugin: &PluginRef) -> PathBuf {
        self.format_dir(plugin).join(folder_name(plugin))
    }

    fn format_dir(&self, plugin: &PluginRef) -> PathBuf {
        self.root.join(match plugin.format {
            PluginFormat::Au => "au",
            PluginFormat::Clap => "clap",
            PluginFormat::Vst3 => "vst3",
            PluginFormat::Builtin => "builtin",
        })
    }

    /// The lock on `plugin`'s presets. It is beside the folder and named by
    /// the digits alone: a plug-in that changed its name has two folders.
    fn lock(&self, plugin: &PluginRef) -> io::Result<Lock> {
        let name = format!(".{}.lock", folder_digits(plugin));
        Lock::take(&self.format_dir(plugin).join(name), self.wait)
    }

    /// [`PresetStore::lock`], and what a crash left is tidied up.
    fn lock_to_change(&self, plugin: &PluginRef) -> io::Result<Lock> {
        let lock = self.lock(plugin)?;
        if lock.is_held() {
            self.tidy(plugin);
        }
        Ok(lock)
    }

    /// Removes old `.part` files. All are written under the lock, which the
    /// caller holds, so none is being written on this computer. Only what is
    /// surely half a file is deleted: any other may be the only copy of a
    /// preset. One that cannot be read now stays, and the rest goes to the
    /// Trash. Errors are no matter: this must not stop a save.
    fn tidy(&self, plugin: &PluginRef) {
        let mut scan = Scan::default();
        for dir in self.folders(plugin, &mut scan) {
            for path in scan.entries(&dir) {
                if !is_leftover(&path) {
                    continue;
                }
                match read(&path, plugin) {
                    Err(FileError::NotAPreset | FileError::Damaged) => {
                        let _ = fs::remove_file(&path);
                    }
                    Err(FileError::Io(_) | FileError::Missing) => {}
                    Ok((p, _)) => self.trash_leftover(&dir, &path, &file_stem(&p.name)),
                    Err(FileError::Newer | FileError::TooLarge | FileError::OtherPlugin) => {
                        self.trash_leftover(&dir, &path, RECOVERED);
                    }
                }
            }
        }
    }

    /// Moves `path`, in `dir`, to the Trash as a preset file called `stem`,
    /// which file managers show, and which is listed when it is put back.
    fn trash_leftover(&self, dir: &Path, path: &Path, stem: &str) {
        for number in 1..=MAX_NUMBER {
            let shown = dir.join(numbered(stem, number));
            match rename_patiently(path, &shown) {
                Ok(()) => {
                    if retention::trash(self.trash.as_deref(), &shown).is_err() {
                        // Hidden again: nobody asked for a preset here.
                        let _ = rename_patiently(&shown, path);
                    }
                    return;
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(_) => return,
            }
        }
    }

    /// [`PresetStore::lock_to_change`] for what needs a preset: without the
    /// format's folder there is none.
    fn lock_existing(&self, plugin: &PluginRef) -> Result<Lock, StoreError> {
        self.lock_to_change(plugin).map_err(|e| match e.kind() {
            ErrorKind::NotFound => StoreError::Gone,
            _ => e.into(),
        })
    }

    /// Every folder with `plugin`'s digits. One that cannot be looked into,
    /// such as a link to a disk that is not there, is noted in `scan`.
    fn folders(&self, plugin: &PluginRef, scan: &mut Scan) -> Vec<PathBuf> {
        let digits = folder_digits(plugin);
        let mut folders = scan.entries(&self.format_dir(plugin));
        folders.retain(|dir| {
            let ours = dir.file_name().is_some_and(|n| {
                let n = n.to_string_lossy();
                !n.starts_with('.') && n.ends_with(&digits)
            });
            ours && match fs::metadata(dir) {
                Ok(m) => m.is_dir(),
                Err(e) => {
                    scan.unreadable.push((dir.clone(), named_error(dir, &e)));
                    false
                }
            }
        });
        folders
    }

    /// Reads the headers in every folder with `plugin`'s digits, up to
    /// `files` files and until `bytes` of them are read.
    fn scan(&self, plugin: &PluginRef, files: usize, bytes: u64) -> Scan {
        let mut scan = Scan::default();
        let mut paths = Vec::new();
        for dir in self.folders(plugin, &mut scan) {
            paths.extend(scan.entries(&dir).into_iter().filter(|p| is_preset(p)));
        }
        // The same ones each time, when there are too many.
        paths.sort();
        let mut bytes_read = 0;
        for (i, path) in paths.into_iter().enumerate() {
            if i >= files || bytes_read >= bytes {
                scan.more = true;
                break;
            }
            match read_header_counted(&path, plugin, &mut bytes_read) {
                Ok(header) => scan.found.push(Found { path, header }),
                Err(FileError::Missing) => {}
                Err(e) => scan.unreadable.push((path, e)),
            }
        }
        scan.found
            .sort_by_cached_key(|f| (f.header.name.key(), f.path.clone()));
        scan
    }

    /// All presets with `name`'s key, in list order. When there is none, a
    /// file or folder that the system cannot read now, and that may hold
    /// one, is an error: it is not known then that the name is free.
    fn named(&self, plugin: &PluginRef, name: &PresetName) -> Result<Vec<Found>, StoreError> {
        let mut scan = self.scan(plugin, usize::MAX, u64::MAX);
        let key = name.key();
        scan.found.retain(|f| f.header.name.key() == key);
        if !scan.found.is_empty() {
            return Ok(scan.found);
        }
        let unknown = scan.unreadable.into_iter().find(|(path, e)| {
            matches!(e, FileError::Io(_)) && (!is_preset(path) || is_called(path, name))
        });
        match unknown {
            Some((_, e)) => Err(e.into()),
            None => Ok(Vec::new()),
        }
    }

    /// Moves `old` to the Trash, if it is still the one that was seen.
    fn discard(&self, plugin: &PluginRef, old: &Found) -> Result<(), StoreError> {
        match read_header(&old.path, plugin) {
            Ok(h) if h.mark == old.header.mark => {}
            Ok(_) => return Err(StoreError::Changed),
            Err(FileError::Missing) => return Err(StoreError::Gone),
            Err(e) => return Err(e.into()),
        }
        match retention::trash(self.trash.as_deref(), &old.path) {
            // It went all the same: the caller must not take back the new
            // file, which may be all there is.
            Err(_) if is_missing(&old.path) => Ok(()),
            r => r.map_err(StoreError::Trash),
        }
    }
}

impl Scan {
    /// What is in `dir`; nothing when there is no such folder.
    fn entries(&mut self, dir: &Path) -> Vec<PathBuf> {
        let read = fs::read_dir(dir).and_then(|rd| rd.map(|e| e.map(|e| e.path())).collect());
        read.unwrap_or_else(|e: io::Error| {
            if e.kind() != ErrorKind::NotFound {
                self.unreadable
                    .push((dir.to_path_buf(), named_error(dir, &e)));
            }
            Vec::new()
        })
    }
}

/// `e`, with the folder the user has to mend.
fn named_error(dir: &Path, e: &io::Error) -> FileError {
    FileError::Io(format!("{}: {e}", dir.display()))
}

/// The file name for `stem`: the first is without a number.
fn numbered(stem: &str, number: u32) -> String {
    match number {
        1 => format!("{stem}.{ENDING}"),
        n => format!("{stem} {n}.{ENDING}"),
    }
}

/// The one of `found` that `mark` names.
fn pick(found: Vec<Found>, mark: FileMark) -> Result<Found, StoreError> {
    if found.is_empty() {
        return Err(StoreError::Gone);
    }
    let mut found = found.into_iter();
    found
        .find(|f| f.header.mark == mark)
        .ok_or(StoreError::Changed)
}

/// Whether `path` is called like a preset file. A dot-name is one that is
/// being written, or another system's.
fn is_preset(path: &Path) -> bool {
    let dotted = path
        .file_name()
        .is_none_or(|n| n.to_string_lossy().starts_with('.'));
    !dotted
        && path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ENDING))
}

/// Whether `path` has a file name that `name` could have been given.
fn is_called(path: &Path, name: &PresetName) -> bool {
    let called = path.file_stem().unwrap_or_default().to_string_lossy();
    let called = called.to_lowercase();
    let Some(rest) = called.strip_prefix(&file_stem(name).to_lowercase()) else {
        return false;
    };
    rest.is_empty()
        || rest
            .strip_prefix(' ')
            .is_some_and(|n| n.parse::<u32>().is_ok())
}

/// Whether `path` is a [`Part`] that a crash left: `.`, 16 hexadecimal
/// digits and `.part`, a regular file, and old.
fn is_leftover(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix('.')?.strip_suffix(".part"))
        .is_some_and(|n| n.len() == 16 && n.bytes().all(|b| b.is_ascii_hexdigit()))
        && fs::symlink_metadata(path)
            .ok()
            .filter(fs::Metadata::is_file)
            .and_then(|m| m.modified().ok()?.elapsed().ok())
            .is_some_and(|age| age > LEFTOVER_AGE)
}

/// [`rename_new`], tried again for a second while Windows says that another
/// program holds the file.
fn rename_patiently(from: &Path, to: &Path) -> io::Result<()> {
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    let start = Instant::now();
    loop {
        match rename_new(from, to) {
            Err(e)
                if cfg!(windows)
                    && matches!(
                        e.raw_os_error(),
                        Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)
                    )
                    && start.elapsed() < HELD_WAIT =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            r => return r,
        }
    }
}

fn is_missing(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound)
}

/// What a new file is for: which file in its way is a reason to stop.
enum Placing {
    /// A new preset: one with its name, or one that cannot be read.
    New,
    /// A preset with this mark under a new name: as for a new one, but the
    /// old file may have the name (in other capitals).
    Renamed(FileMark),
    /// The old file is in the Trash already: none, the next number is free.
    Replacement,
}

/// A whole, synced preset under a dot-name no other copy uses. The name
/// goes when this is dropped.
struct Part {
    dir: PathBuf,
    path: PathBuf,
}

impl Drop for Part {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

impl Part {
    fn write(dir: PathBuf, bytes: &[u8]) -> io::Result<Part> {
        let mut random = [0; 8];
        core_fsafe::random_bytes(&mut random)?;
        let path = dir.join(format!(".{:016x}.part", u64::from_le_bytes(random)));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        // From here on the file is ours to remove.
        let part = Part { dir, path };
        file.write_all(bytes)?;
        refuse(DiskFault::FileSync)?;
        file.sync_all()?;
        Ok(part)
    }

    /// Renames it to the first free file name for `p`, never over anything.
    fn place(&self, p: &PresetFile, placing: &Placing) -> Result<PathBuf, StoreError> {
        let stem = file_stem(&p.name);
        let key = p.name.key();
        let mut vanished = 0;
        let mut number = 1;
        while number <= MAX_NUMBER {
            let to = self.dir.join(numbered(&stem, number));
            match rename_patiently(&self.path, &to) {
                Ok(()) => return Ok(to),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
            let own = match placing {
                Placing::New => None,
                Placing::Renamed(mark) => Some(*mark),
                Placing::Replacement => {
                    number += 1;
                    continue;
                }
            };
            match read_header(&to, &p.plugin) {
                Ok(h) if h.name.key() == key && Some(h.mark) != own => {
                    return Err(StoreError::Taken(h.mark));
                }
                // Free again: the same name once more.
                Err(FileError::Missing) if vanished < MAX_VANISHED => vanished += 1,
                Err(FileError::Missing) => {
                    return Err(
                        io::Error::other("another program keeps changing the folder").into(),
                    );
                }
                Err(e @ FileError::Io(_)) => return Err(e.into()),
                _ => number += 1,
            }
        }
        Err(io::Error::other("no free file name").into())
    }

    /// [`Part::place`], with the new name on disk; on an error there is no
    /// new file.
    fn place_synced(&self, p: &PresetFile, placing: &Placing) -> Result<PathBuf, StoreError> {
        let new = self.place(p, placing)?;
        if let Err(e) = sync_dir(&self.dir) {
            let _ = fs::remove_file(&new);
            return Err(e.into());
        }
        Ok(new)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    /// As a virus scanner holds a file that was just written.
    #[test]
    fn a_file_that_is_held_for_a_moment_is_renamed() {
        const READ_AND_WRITE: u32 = 1 | 2;
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("a"), dir.path().join("b"));
        fs::write(&from, b"a").unwrap();
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(READ_AND_WRITE)
            .open(&from)
            .unwrap();
        assert!(rename_new(&from, &to).is_err());
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(200));
                drop(held);
            });
            rename_patiently(&from, &to).unwrap();
        });
        assert_eq!(fs::read(&to).unwrap(), b"a");
    }
}
