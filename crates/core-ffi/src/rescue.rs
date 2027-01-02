//! Recordings of untitled projects that were not closed (slice 10r Task
//! 1): at launch, the takes a crashed VizDAW left in its untitled songs'
//! packages ("Untitled Song <n>" in the music folder's `VizDAW`,
//! [`crate::media::scratch_parent`]) are moved into a folder of their own
//! under the support folder. Nothing is replaced, nothing goes to the
//! Trash, and an original goes only once its copy is whole and on disk. A
//! package left with nothing but VizDAW's own files then goes.
//!
//! Two VizDAWs may start at once. Renaming the package's owner file
//! ([`crate::media::OWNER_PREFIX`]) to this process's name is the claim:
//! the dead VizDAW's name is gone after the first rename, so only one can
//! win. A VizDAW that dies after its claim leaves a dead pid's owner file
//! again, for the next launch.

use crate::durable::{make_dir, place_by_copy, refuse_taken, sync_dir};
use crate::error::VizError;
use crate::media::{
    AUTOSAVE_DIR, CLOSED, OWNER_PREFIX, new_owner, only_vizdaws, remove_package, this_machine,
};
use crate::record::TAKE_DIRS;
use core_media::MediaError;
use core_media::caf::CafReader;
use core_model::ModelError;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The folder under the support folder.
pub const RECOVERED_DIR: &str = "Recovered Recordings";

/// How many numbered names are tried for a folder.
const MAX_NAMES: u32 = 100_000;

/// What a launch moved to safety ([`recover_untitled_recordings`]).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RescuedRecordingsRow {
    /// What to tell the user: what was moved and where, and what was not.
    pub line: String,
    /// The new folder of the first package, when something was moved.
    pub folder: Option<String>,
    /// Never-saved songs that had an autosave, each now a song at this
    /// path with its recordings in it.
    #[uniffi(default)]
    pub songs: Vec<String>,
}

/// For the app to call once at launch, off the UI thread:
/// [`rescue_untitled`] from [`crate::media::scratch_parent`] into
/// [`RECOVERED_DIR`] of the support folder. `None`: nothing to tell.
#[uniffi::export]
pub fn recover_untitled_recordings() -> Result<Option<RescuedRecordingsRow>, VizError> {
    crate::guard::ffi_guard(|| {
        Ok(rescue_untitled(
            &crate::media::scratch_parent(),
            &crate::recovery::support_dir().join(RECOVERED_DIR),
        ))
    })
}

/// Moves the recordings of every lost package in `parent`
/// ([`lost_packages`], [`recordings`]) into a new folder of `into` each:
/// "Untitled", "Untitled 2", …. A package with an autosave becomes a song
/// instead ([`recover_song`]) and keeps its recordings. The rest of a package stays as it is, and
/// a package left with only VizDAW's own files goes
/// ([`crate::media::remove_package`]). What cannot be moved stays where the
/// line says.
pub fn rescue_untitled(parent: &Path, into: &Path) -> Option<RescuedRecordingsRow> {
    let (mut moved, mut left) = (Vec::new(), Vec::new());
    let (mut projects, mut first) = (0, None);
    let (mut songs, mut lost_songs) = (Vec::new(), Vec::new());
    for package in lost_packages(parent) {
        match recover_song(&package) {
            Ok(Lost::Song(path)) => {
                songs.push(path.to_string_lossy().into_owned());
                continue;
            }
            Ok(Lost::Taken) => continue,
            Ok(Lost::NoSong) => {}
            Err(e) => {
                lost_songs.push(told(&package, &e));
                continue;
            }
        }
        let found = recordings(&package);
        let empty = found.names.is_empty();
        // Nothing to move, and something that is not VizDAW's (a file the
        // system would not read is one): no reason to take it.
        if empty && !only_vizdaws(&package) {
            left.extend(
                found
                    .unread
                    .iter()
                    .map(|(p, why)| told(&package.join(p), why)),
            );
            continue;
        }
        let (mine, target) = match claim(&package) {
            // Another VizDAW took it, and tells.
            Ok(None) => continue,
            Ok(Some(mine)) if empty => (Some(mine), None),
            Ok(Some(mine)) => (Some(mine), Some(new_folder(into))),
            Err(e) => (None, Some(Err(e))),
        };
        match target {
            None => {}
            Some(Err(e)) => left.extend(found.names.iter().map(|n| told(&package.join(n), &e))),
            Some(Ok(folder)) => {
                let before = moved.len();
                for name in &found.names {
                    let from = package.join(name);
                    let new = free_name(&folder, name.file_name().unwrap_or_default());
                    match place(&from, &folder.join(&new), |a, b| fs::rename(a, b)) {
                        Ok(()) => moved.push(format!("{}/{new}", file_name(&folder))),
                        Err(e) => left.push(told(&from, &e)),
                    }
                }
                if moved.len() > before {
                    projects += 1;
                    first.get_or_insert_with(|| folder.to_string_lossy().into_owned());
                } else {
                    // Only when empty.
                    let _ = fs::remove_dir(&folder);
                }
            }
        }
        left.extend(
            found
                .unread
                .iter()
                .map(|(p, why)| told(&package.join(p), why)),
        );
        if let Some(mine) = mine {
            remove_package(&package, &mine, &|_| false);
        }
    }
    let lines = [
        songs_line(&songs, &lost_songs),
        line(&moved, projects, into, &left),
    ];
    let line = lines.into_iter().flatten().collect::<Vec<_>>().join(" ");
    (!line.is_empty()).then_some(RescuedRecordingsRow {
        line,
        folder: first,
        songs,
    })
}

/// What [`recover_song`] found in a lost package.
enum Lost {
    /// No autosave: only its recordings can be rescued.
    NoSong,
    /// Another VizDAW took it, and tells.
    Taken,
    /// It is a song now, here.
    Song(PathBuf),
}

/// The name a recovered song gets, with a number when it is taken.
const RECOVERED_SONG: &str = "Recovered Song";
const SONG_EXT: &str = "vizdaw";

/// Makes the lost package `package` a song when it has an autosave
/// (owner, 2026-12-23): the newest one that reads becomes its
/// `project.json`, and the folder takes a song's name beside it, with its
/// recordings, media and plug-in states. An error leaves what is there.
///
/// The owner file goes last. A VizDAW that dies before the rename leaves
/// a lost package again; one that dies after it leaves a song with a dead
/// owner file, which the next launch only takes the file from: the song
/// itself is never written twice, as the user may have worked on it.
fn recover_song(package: &Path) -> Result<Lost, ModelError> {
    if package.extension().is_some_and(|x| x == SONG_EXT) {
        let Some(mine) = claim(package)? else {
            return Ok(Lost::Taken);
        };
        fs::remove_file(package.join(mine))?;
        return Ok(Lost::Song(package.to_path_buf()));
    }
    if fs::symlink_metadata(package.join(AUTOSAVE_DIR)).is_err() {
        return Ok(Lost::NoSong);
    }
    // Nothing is read or written through a link.
    for dir in [AUTOSAVE_DIR, core_model::state::STATE_DIR, "Media"] {
        core_model::file::refuse_linked_folders(package, Path::new(dir))?;
    }
    let mut why = None;
    let mut doc = None;
    for a in core_model::file::list_autosaves(package)? {
        match core_model::file::load_autosave(package, &a) {
            Ok(d) => {
                doc = Some(d);
                break;
            }
            Err(e) => why = why.or(Some(e)),
        }
    }
    let Some(doc) = doc else {
        return why.map_or(Ok(Lost::NoSong), Err);
    };
    let Some(mine) = claim(package)? else {
        return Ok(Lost::Taken);
    };
    core_model::file::save(&doc, package)?;
    let parent = package.parent().unwrap_or(Path::new(""));
    for n in 1..=MAX_NAMES {
        let song = parent.join(if n == 1 {
            format!("{RECOVERED_SONG}.{SONG_EXT}")
        } else {
            format!("{RECOVERED_SONG} {n}.{SONG_EXT}")
        });
        match refuse_taken(&song) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            r => r?,
        }
        fs::rename(package, &song)?;
        // It is a song now, whatever fails here: the next launch tidies.
        let _ = fs::remove_file(song.join(mine));
        let _ = sync_dir(parent);
        return Ok(Lost::Song(song));
    }
    Err(io::Error::other("no free song name").into())
}

/// What is told of the songs; `None` when there are none.
fn songs_line(songs: &[String], left: &[String]) -> Option<String> {
    let count = |n: usize| {
        if n == 1 {
            "1 song that was never saved".to_owned()
        } else {
            format!("{n} songs that were never saved")
        }
    };
    let mut parts = Vec::new();
    if !songs.is_empty() {
        let names: Vec<String> = songs.iter().map(|s| format!("“{s}”")).collect();
        parts.push(format!(
            "{} {} recovered: {}.",
            count(songs.len()),
            if songs.len() == 1 { "was" } else { "were" },
            names.join(", ")
        ));
    }
    if !left.is_empty() {
        parts.push(format!(
            "{} could not be recovered and {} still in place: {}.",
            count(left.len()),
            if left.len() == 1 { "is" } else { "are" },
            left.join(", ")
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// What [`rescue_untitled`] tells; `None` when there is nothing.
fn line(moved: &[String], projects: usize, into: &Path, left: &[String]) -> Option<String> {
    let mut parts = Vec::new();
    if !moved.is_empty() {
        parts.push(format!(
            "{} from {} not closed {} moved to “{}”: {}.",
            count(moved.len()),
            if projects == 1 {
                "an untitled project that was"
            } else {
                "untitled projects that were"
            },
            if moved.len() == 1 { "was" } else { "were" },
            into.display(),
            moved.join(", ")
        ));
    }
    if !left.is_empty() {
        parts.push(format!(
            "{} could not be moved and {} still in place: {}.",
            count(left.len()),
            if left.len() == 1 { "is" } else { "are" },
            left.join(", ")
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

fn count(n: usize) -> String {
    if n == 1 {
        "1 recording".into()
    } else {
        format!("{n} recordings")
    }
}

fn told(path: &Path, why: &dyn std::fmt::Display) -> String {
    format!("{} ({why})", path.display())
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The packages of untitled projects that were not closed: real folders of
/// this user in `parent` that hold an owner file ([`owners`]), each of a
/// VizDAW that is not this one and is gone, and which no session marked
/// [`CLOSED`]. A folder with no owner file is the user's.
fn lost_packages(parent: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        // Never through a link.
        .filter(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && ours_at(p, &m)))
        .filter(|p| {
            let owners = owners(p);
            !owners.is_empty() && owners.iter().all(|(_, pid)| gone(*pid))
        })
        .filter(|p| !p.join(CLOSED).exists())
        .collect();
    out.sort();
    out
}

/// The owner file's VizDAW is not this one and is not running.
fn gone(pid: Option<u32>) -> bool {
    pid.is_some_and(|p| p != std::process::id() && !core_media::record::process_exists(p))
}

/// The owner files directly in `package` (regular files, not links), by
/// name, each with the pid its name gives: `None` when it gives none, or
/// when it names another place than [`this_machine`] (final review C1).
/// There a pid means nothing here, so such a package is never lost: not
/// claimed, rescued or removed, and not told.
fn owners(package: &Path) -> Vec<(OsString, Option<u32>)> {
    let Ok(rd) = fs::read_dir(package) else {
        return Vec::new();
    };
    let mut out: Vec<(OsString, Option<u32>)> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let name = e.file_name();
            let (id, place) = match name.to_str()?.strip_prefix(OWNER_PREFIX)?.split_once('@') {
                Some((id, place)) => (id, Some(place)),
                None => ("", None),
            };
            let pid = (place == Some(this_machine()))
                .then(|| id.split('-').next()?.parse::<u32>().ok())
                .flatten();
            Some((name, pid))
        })
        .collect();
    out.sort();
    out
}

/// This user owns it.
#[cfg(unix)]
fn ours(m: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: `geteuid` takes no arguments and cannot fail.
    m.uid() == unsafe { libc::geteuid() }
}

#[cfg(unix)]
fn ours_at(_path: &Path, m: &fs::Metadata) -> bool {
    ours(m)
}

/// This user owns it (or its token's default owner does, as for an
/// elevated process). Unreadable: not ours, so it is never rescued.
#[cfg(windows)]
fn ours_at(path: &Path, _m: &fs::Metadata) -> bool {
    core_fsafe::owned_by_current_user(path).unwrap_or(false)
}

/// No owner check on this system: nothing counts as ours.
#[cfg(not(any(unix, windows)))]
fn ours_at(_path: &Path, _m: &fs::Metadata) -> bool {
    false
}

/// What a package's [`TAKE_DIRS`] hold.
#[derive(Default)]
struct Found {
    /// The recordings, package-relative: a folder's that show first.
    names: Vec<PathBuf>,
    /// Package-relative paths the system refused to read, with why: they
    /// may be recordings, so they are told.
    unread: Vec<(PathBuf, String)>,
}

/// The recordings in `package`: every regular file directly in one of
/// [`TAKE_DIRS`], dot-named too, that reads as a VizDAW recording with
/// frames. The mark stays in a finished file, so finished takes count.
fn recordings(package: &Path) -> Found {
    let mut out = Found::default();
    for dir in TAKE_DIRS {
        look_in(package, Path::new(dir), &mut out);
    }
    out.unread.sort();
    out
}

/// [`recordings`] of one folder.
fn look_in(package: &Path, recorded: &Path, out: &mut Found) {
    let mut names = Vec::new();
    let rd = match fs::read_dir(package.join(recorded)) {
        Ok(rd) => rd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return,
        Err(e) => {
            out.unread.push((recorded.into(), e.to_string()));
            return;
        }
    };
    for e in rd {
        let e = match e {
            Ok(e) => e,
            Err(e) => {
                out.unread.push((recorded.into(), e.to_string()));
                continue;
            }
        };
        let name = e.file_name();
        if !fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_file()) {
            continue;
        }
        match CafReader::open(&e.path()) {
            Ok(r) if r.info().recording && r.info().frames > 0 => names.push(name),
            Err(MediaError::Io(why)) => out.unread.push((recorded.join(name), why)),
            _ => {}
        }
    }
    names.sort_by_key(|n: &OsString| (n.to_string_lossy().starts_with('.'), n.clone()));
    out.names.extend(names.iter().map(|n| recorded.join(n)));
}

/// Takes `package` for this process: its owner file renamed to this
/// process's, a new one ([`new_owner`]), which it returns. `None` when it
/// is gone: another VizDAW took it.
fn claim(package: &Path) -> io::Result<Option<String>> {
    let mine = new_owner();
    Ok(claim_as(package, &mine)?.then_some(mine))
}

/// [`claim`] for the owner file `mine`: a rename from the name of a
/// VizDAW that is gone. Once one claim renamed it, every other finds it
/// gone, or finds only the winner's, which is not a dead VizDAW's.
fn claim_as(package: &Path, mine: &str) -> io::Result<bool> {
    let Some((dead, _)) = owners(package).into_iter().find(|(_, pid)| gone(*pid)) else {
        return Ok(false);
    };
    #[cfg(unix)]
    {
        match fs::rename(package.join(dead), package.join(mine)) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }
    // Windows: `fs::rename` renames by a shared handle, so racing
    // VizDAWs could each rename the same owner file and all "win".
    #[cfg(windows)]
    {
        core_fsafe::claim_rename(&package.join(dead), &package.join(mine))
    }
}

/// A new folder in `into`: "Untitled", "Untitled 2", …. `create_dir` is
/// exclusive, so nothing in it can be replaced. Its entry, and those of the
/// folders made on the way, are on disk when this returns.
fn new_folder(into: &Path) -> io::Result<PathBuf> {
    make_dir(into)?;
    for n in 1..=MAX_NAMES {
        let folder = into.join(if n == 1 {
            "Untitled".into()
        } else {
            format!("Untitled {n}")
        });
        match fs::create_dir(&folder) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
            Ok(()) => {}
        }
        if let Err(e) = sync_dir(into) {
            let _ = fs::remove_dir(&folder);
            return Err(e);
        }
        return Ok(folder);
    }
    Err(io::Error::other("no free folder name"))
}

/// `name` as a free name in `folder`: a dot-named take would be hidden
/// there, so its leading dots go as [`crate::record::file_safe`] takes them
/// from a track's name.
fn free_name(folder: &Path, name: &OsStr) -> String {
    let mut name = name.to_string_lossy().into_owned();
    if name.starts_with('.') {
        name = match name.strip_suffix(".caf") {
            Some(stem) => format!("{}.caf", crate::record::file_safe(stem)),
            None => crate::record::file_safe(&name),
        };
    }
    let (stem, ext) = match name.strip_suffix(".caf") {
        Some(stem) => (stem, ".caf"),
        None => (name.as_str(), ""),
    };
    let mut n = 1u32;
    loop {
        let free = if n == 1 {
            name.clone()
        } else {
            format!("{stem} {n}{ext}")
        };
        if n == u32::MAX || fs::symlink_metadata(folder.join(&free)).is_err() {
            return free;
        }
        n += 1;
    }
}

/// Moves `from` to `to`, which must be free: by `rename` (the file
/// system's), or by copy across disks and when the file has other names:
/// a saved project's media may share its data (preflight F6).
fn place(
    from: &Path,
    to: &Path,
    rename: impl Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    if linked_at(from, &fs::symlink_metadata(from)?) {
        return place_by_copy(from, to);
    }
    refuse_taken(to)?;
    match rename(from, to) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => place_by_copy(from, to),
        r => r,
    }
}

/// The file has more names than this one.
#[cfg(unix)]
fn linked(m: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    m.nlink() > 1
}

#[cfg(unix)]
fn linked_at(_path: &Path, m: &fs::Metadata) -> bool {
    linked(m)
}

/// The file has more names than this one (a link in the last place is
/// not followed, as `symlink_metadata` on Unix). When that cannot be read
/// it counts as linked: the file is copied, never renamed away from its
/// other names.
#[cfg(windows)]
fn linked_at(path: &Path, _m: &fs::Metadata) -> bool {
    !core_fsafe::open_regular(path)
        .and_then(|f| core_fsafe::link_count(&f))
        .is_ok_and(|n| n <= 1)
}

/// No link count on this system: every file is copied.
#[cfg(not(any(unix, windows)))]
fn linked_at(_path: &Path, _m: &fs::Metadata) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    /// A pid that has exited.
    fn dead_pid() -> u32 {
        let mut c = crate::test_support::quick_exit().spawn().unwrap();
        c.wait().unwrap();
        c.id()
    }

    /// Two VizDAWs (here threads, each with an owner name of its own)
    /// claim one lost package at once: exactly one wins, and the owner
    /// file left is the winner's.
    #[test]
    fn only_one_vizdaw_takes_a_lost_package() {
        let dir = tempfile::tempdir().unwrap();
        let package = dir.path().join("Untitled Song 1");
        assert_eq!(claim(&package).unwrap(), None, "gone");
        fs::create_dir(&package).unwrap();
        assert_eq!(claim(&package).unwrap(), None, "no owner file: the user's");
        let dead = dead_pid();
        let pid = std::process::id();
        for round in 0..20 {
            fs::write(
                package.join(format!("{OWNER_PREFIX}{dead}-{round:x}@{}", this_machine())),
                b"",
            )
            .unwrap();
            let won: Vec<String> = std::thread::scope(|s| {
                let claims: Vec<_> = (0..8)
                    .map(|t| {
                        let package = &package;
                        s.spawn(move || {
                            let mine =
                                format!("{OWNER_PREFIX}{pid}-{round:x}{t}@{}", this_machine());
                            claim_as(package, &mine).unwrap().then_some(mine)
                        })
                    })
                    .collect();
                claims
                    .into_iter()
                    .filter_map(|c| c.join().unwrap())
                    .collect()
            });
            assert_eq!(won.len(), 1, "{won:?}");
            assert_eq!(names(&package), won);
            fs::remove_file(package.join(&won[0])).unwrap();
        }
        // This process's own claim; then its owner file is a live one.
        fs::write(
            package.join(format!("{OWNER_PREFIX}{dead}-1@{}", this_machine())),
            b"",
        )
        .unwrap();
        let mine = claim(&package).unwrap().unwrap();
        assert!(mine.starts_with(&format!("{OWNER_PREFIX}{}-", crate::media::own_id())));
        assert_eq!(names(&package), [mine]);
        assert_eq!(claim(&package).unwrap(), None);
    }

    #[test]
    fn a_copy_is_whole_or_not_there() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("x.caf");
        let into = dir.path().join("into");
        let bytes: Vec<u8> = (0..300_000u32).map(|n| n as u8).collect();
        let write = || {
            fs::write(&from, &bytes).unwrap();
            let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
            let f = fs::OpenOptions::new().write(true).open(&from).unwrap();
            f.set_modified(t).unwrap();
            t
        };
        let t = write();
        // No folder: an error, the source kept, nothing made.
        assert!(place_by_copy(&from, &into.join("x.caf")).is_err());
        assert_eq!(fs::read(&from).unwrap(), bytes);
        assert_eq!(names(dir.path()), ["x.caf"]);

        fs::create_dir(&into).unwrap();
        place_by_copy(&from, &into.join("x.caf")).unwrap();
        assert_eq!(fs::read(into.join("x.caf")).unwrap(), bytes);
        let m = fs::metadata(into.join("x.caf")).unwrap();
        assert_eq!(m.modified().unwrap(), t);
        assert!(!from.exists());
        assert_eq!(names(&into), ["x.caf"], "no partial");

        // A taken name, or another's partial: nothing is replaced.
        write();
        fs::write(into.join("x.caf"), b"first").unwrap();
        assert!(place_by_copy(&from, &into.join("x.caf")).is_err());
        fs::write(into.join(".y.caf.partial"), b"theirs").unwrap();
        assert!(place_by_copy(&from, &into.join("y.caf")).is_err());
        assert_eq!(fs::read(into.join("x.caf")).unwrap(), b"first");
        assert_eq!(fs::read(into.join(".y.caf.partial")).unwrap(), b"theirs");
        assert_eq!(names(&into), [".y.caf.partial", "x.caf"]);
        assert_eq!(fs::read(&from).unwrap(), bytes);

        // The longest name the file system takes. (Windows: with the
        // temporary folder's path it is over MAX_PATH, and long paths are
        // not covered yet.)
        #[cfg(unix)]
        {
            let long = format!("{}.caf", "x".repeat(251));
            place_by_copy(&from, &into.join(&long)).unwrap();
            assert_eq!(fs::read(into.join(&long)).unwrap(), bytes);
        }
    }

    /// Preflight F5: a source that cannot be removed is kept alone, or
    /// every launch would add a copy.
    #[cfg(unix)]
    #[test]
    fn a_copy_goes_when_its_source_cannot() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (recorded, into) = (dir.path().join("Recorded"), dir.path().join("into"));
        fs::create_dir(&recorded).unwrap();
        fs::create_dir(&into).unwrap();
        let from = recorded.join("x.caf");
        fs::write(&from, b"take").unwrap();
        let mode = |m| fs::set_permissions(&recorded, fs::Permissions::from_mode(m)).unwrap();
        mode(0o555);
        let bound = fs::File::create(recorded.join("probe")).is_err();
        let r = bound.then(|| place_by_copy(&from, &into.join("x.caf")));
        mode(0o755);
        let Some(r) = r else { return }; // root
        assert_eq!(r.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(&from).unwrap(), b"take");
        assert_eq!(names(&into), Vec::<String>::new());
    }

    /// Between disks a rename is refused and the copy takes over; another
    /// refusal moves nothing; a taken name is never replaced.
    #[test]
    fn a_rename_across_disks_becomes_a_copy() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("x.caf"), dir.path().join("y.caf"));
        fs::write(&from, b"take").unwrap();
        let refuse = |kind: io::ErrorKind| move |_: &Path, _: &Path| Err(kind.into());
        assert!(place(&from, &to, refuse(io::ErrorKind::PermissionDenied)).is_err());
        assert_eq!(names(dir.path()), ["x.caf"]);
        place(&from, &to, refuse(io::ErrorKind::CrossesDevices)).unwrap();
        assert_eq!(names(dir.path()), ["y.caf"]);
        assert_eq!(fs::read(&to).unwrap(), b"take");
        fs::write(&from, b"other").unwrap();
        assert!(place(&from, &to, |a, b| fs::rename(a, b)).is_err());
        assert_eq!(fs::read(&to).unwrap(), b"take");
        assert_eq!(fs::read(&from).unwrap(), b"other");
    }

    /// On Windows a file's other names are counted and this user's folder
    /// is its own (core-fsafe's link count and owner check).
    #[cfg(windows)]
    #[test]
    fn windows_counts_names_and_owners() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.caf");
        fs::write(&a, b"take").unwrap();
        let m = fs::symlink_metadata(&a).unwrap();
        assert!(!linked_at(&a, &m));
        fs::hard_link(&a, dir.path().join("b.caf")).unwrap();
        assert!(linked_at(&a, &m));
        assert!(
            linked_at(&dir.path().join("gone.caf"), &m),
            "unreadable counts as linked"
        );
        let d = fs::symlink_metadata(dir.path()).unwrap();
        assert!(ours_at(dir.path(), &d));
        assert!(
            !ours_at(&dir.path().join("gone"), &d),
            "unreadable is not ours"
        );
    }

    /// Another user's folder may be in the scratch folder (one the user
    /// shares, or `VIZDAW_SCRATCH_DIR` in a shared place).
    #[cfg(unix)]
    #[test]
    fn only_this_users_folders_count() {
        let dir = tempfile::tempdir().unwrap();
        let mine = fs::metadata(dir.path()).unwrap();
        assert!(ours(&mine));
        // SAFETY: `geteuid` takes no arguments and cannot fail.
        if unsafe { libc::geteuid() } != 0 {
            assert!(!ours(&fs::metadata("/").unwrap()));
        }
    }
}
