//! Media in a session (sub-project 5 spec §4.3, §5.1; plan 5a Rulings 14,
//! 19, 22): where the files live, which are offline and why, the rows the
//! app shows, and copying files into a package on save.

use crate::durable::{check_dir, link_or_copy, make_dir, sync_dir, sync_file, sync_outer_dir};
use crate::error::VizError;
use core_media::caf::{CafReader, hash_file};
use core_media::import::{CafImporter, MediaImporter};
use core_media::stream::MediaFile;
use core_model::document::{Document, MediaOrigin};
use core_model::event::EventBody;
use core_model::ids::MediaId;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Why a media item cannot play.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum OfflineReasonRow {
    /// The file is not there.
    Missing,
    /// The file is not a readable VizDAW CAF.
    Unreadable,
    /// The file is in another rate or depth than the project.
    Format,
    /// The file's length differs from the item's.
    Length,
    /// The file no longer holds the audio the project recorded for the
    /// item: its content hash differs (spec §4.3; plan 5b Ruling 2).
    Changed,
}

/// Where a media item came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MediaOriginRow {
    /// Imported from a file.
    Imported,
    /// Recorded.
    Recorded,
    /// A bounce.
    Bounced,
    /// Returned by the external editor.
    ExternalEdit,
    /// Recorded by a looper.
    Looped,
}

/// One media-pool item.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MediaRow {
    /// Media ID.
    pub id: u64,
    /// Display name.
    pub name: String,
    /// Package-relative path.
    pub path: String,
    /// Channels.
    pub channels: u16,
    /// Length in frames.
    pub frames: u64,
    /// Sample rate.
    pub sample_rate: u32,
    /// Origin.
    pub origin: MediaOriginRow,
    /// The imported file's name.
    pub original_name: Option<String>,
    /// Why it is offline (`None`: online).
    pub offline: Option<OfflineReasonRow>,
    /// Regions using it (any take), and loops.
    pub uses: u32,
    /// How much of its audio regions play, 0–100 (plan 5b Ruling 13).
    #[uniffi(default = 0.0)]
    pub used_percent: f32,
    /// The largest absolute sample, from its overview (`None` until the
    /// overview is built; plan 5d-1 Ruling 21).
    #[uniffi(default)]
    pub peak: Option<f32>,
}

/// One region using a media item (the pool's "select regions" and the
/// delete confirmation; plan 5b Ruling 13).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MediaUseRow {
    /// Sequence.
    pub seq: u64,
    /// Lane.
    pub lane: u64,
    /// The region.
    pub event: u64,
    /// Its start tick.
    pub tick: i64,
    /// The sequence's name.
    pub sequence: String,
    /// The lane's name.
    pub lane_name: String,
}

/// The regions using `media`, in sequence, lane and time order.
pub fn users(doc: &Document, media: MediaId) -> Vec<MediaUseRow> {
    let mut out: Vec<MediaUseRow> = doc
        .all_events()
        .filter(|(_, e)| matches!(e.body, EventBody::AudioRegion { media: m, .. } if m == media))
        .map(|(loc, e)| {
            let seq = doc.sequence(loc.seq).ok();
            MediaUseRow {
                seq: loc.seq.0,
                lane: loc.lane.0,
                event: e.id.0,
                tick: e.tick.0,
                sequence: seq.map(|s| s.name.clone()).unwrap_or_default(),
                lane_name: doc
                    .lane(loc.seq, loc.lane)
                    .map(|l| l.name.clone())
                    .unwrap_or_default(),
            }
        })
        .collect();
    out.sort_by_key(|u| (u.seq, u.lane, u.tick, u.event));
    out
}

/// The share of `len` frames the spans cover, 0–100.
fn used_percent(spans: Option<&Vec<(u64, u64)>>, len: u64) -> f32 {
    let Some(spans) = spans else { return 0.0 };
    if len == 0 {
        return 0.0;
    }
    let mut v = spans.clone();
    v.sort_unstable();
    let (mut total, mut end) = (0u64, 0u64);
    for (a, b) in v {
        let (a, b) = (a.min(len), b.min(len));
        if b <= end {
            continue;
        }
        total += b - a.max(end);
        end = b;
    }
    (total as f64 / len as f64 * 100.0) as f32
}

/// The folder of the music folder ([`music_dir`]) that holds untitled
/// songs' packages, when nothing overrides it ([`scratch_parent`]).
pub const MUSIC_SUBDIR: &str = "VizDAW";

/// An untitled song's package is "Untitled Song <n>" ([`new_package`]).
pub const UNTITLED_SONG: &str = "Untitled Song";

/// The hidden file in an untitled song's package that names the VizDAW
/// whose session made it: `.vizdaw-owner-<pid>-<start>@<place>`
/// ([`own_id`]). The launch rescue takes only packages with one whose
/// VizDAW is gone from this place ([`crate::rescue::rescue_untitled`]); a
/// folder without one is the user's.
pub const OWNER_PREFIX: &str = ".vizdaw-owner-";

/// The file that says a session is done with this package: what it left was
/// discarded, or is in the project it was saved as.
pub const CLOSED: &str = "closed";

/// A package's folder of autosaves ([`core_model::file::autosave`]).
pub(crate) const AUTOSAVE_DIR: &str = "Autosave";

/// Marks the untitled package `package` as [`CLOSED`]: the next launch
/// does not bring back what its session left
/// ([`crate::rescue::rescue_untitled`]).
pub(crate) fn mark_closed(package: &Path) {
    let mark = package.join(CLOSED);
    if let Err(e) = std::fs::File::create(&mark) {
        core_fsafe::app_log!("{}: not written ({e})", mark.display());
    }
}

/// Takes the mark of [`mark_closed`] away: a new recording goes into
/// `package`, and a crash must not hide it.
pub(crate) fn unmark_closed(package: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(package.join(CLOSED)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The scratch folder's test override ([`set_scratch_dir`]).
static SCRATCH: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// The folder that holds untitled songs' packages, "Untitled Song <n>"
/// each (owner 2026-12-04): `<music>/VizDAW` ([`music_dir`]), on a disk
/// and not in a memory `/tmp`, so a long take neither fills the RAM nor
/// goes in a power cut. Overridden by, in order: the test override; in
/// test builds (`test-hooks`) a per-process temporary folder, so tests
/// never touch the real music folder; `$VIZDAW_SCRATCH_DIR` when absolute
/// (`vizctl launch`, the end-to-end tests). Packages that earlier builds
/// left in `$TMPDIR/VizDAW-untitled` are not looked for: 27.1 is the
/// first release.
pub fn scratch_parent() -> PathBuf {
    if let Some(p) = crate::guard::lock(&SCRATCH).clone() {
        return p;
    }
    #[cfg(feature = "test-hooks")]
    {
        std::env::temp_dir().join(format!("vizdaw-test-scratch-{}", std::process::id()))
    }
    #[cfg(not(feature = "test-hooks"))]
    {
        std::env::var_os("VIZDAW_SCRATCH_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| default_music_dir().join(MUSIC_SUBDIR))
    }
}

/// Makes `dir` the scratch folder, `None`: back to the default (test
/// hook; process-wide, so a test that sets it runs alone in its binary).
#[cfg(feature = "test-hooks")]
pub fn set_scratch_dir(dir: Option<PathBuf>) {
    *crate::guard::lock(&SCRATCH) = dir;
}

/// The user's music folder under `home`: on Linux the desktop's
/// (`XDG_MUSIC_DIR` in `user_dirs`, the text of `user-dirs.dirs`, quoted,
/// `$HOME/…` or absolute), else `home/Music`; on macOS `home/Music`.
pub fn music_dir(home: &Path, user_dirs: Option<&str>, linux: bool) -> PathBuf {
    let xdg = || {
        let value = user_dirs?
            .lines()
            .filter_map(|l| l.trim().strip_prefix("XDG_MUSIC_DIR="))
            .next_back()?
            .strip_prefix('"')?
            .strip_suffix('"')?;
        match value.strip_prefix("$HOME/") {
            Some(rel) => {
                let rel = rel.trim_end_matches('/');
                (!rel.is_empty()).then(|| home.join(rel))
            }
            None => Some(PathBuf::from(value)).filter(|p| p.is_absolute()),
        }
    };
    linux
        .then(xdg)
        .flatten()
        .unwrap_or_else(|| home.join("Music"))
}

/// [`music_dir`] of this user: `$HOME`, and on Linux
/// `$XDG_CONFIG_HOME/user-dirs.dirs` (else `~/.config/user-dirs.dirs`).
/// On Windows the music folder (`FOLDERID_Music`, or `VIZDAW_MUSIC`),
/// looked up once per process; when it cannot be found this panics with
/// a message naming it (never a fallback to `HOME` or the current
/// folder).
///
/// Tests must not call it unless they have set `HOME` (Unix) or
/// `VIZDAW_MUSIC` (Windows) first: it reads the real music folder.
pub fn default_music_dir() -> PathBuf {
    #[cfg(windows)]
    {
        static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        DIR.get_or_init(|| {
            crate::recovery::known_folder("the music folder", core_fsafe::music_folder())
        })
        .clone()
    }
    #[cfg(not(windows))]
    {
        unix_music_dir()
    }
}

/// [`default_music_dir`] on macOS and Linux.
#[cfg(not(windows))]
fn unix_music_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let linux = cfg!(target_os = "linux");
    let user_dirs = linux
        .then(|| {
            let config = std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(".config"));
            std::fs::read_to_string(config.join("user-dirs.dirs")).ok()
        })
        .flatten();
    music_dir(&home, user_dirs.as_deref(), linux)
}

/// This VizDAW: `<pid>-<start>`. `<start>` is the clock at the first use
/// (hex, nanoseconds): pids are reused, and a VizDAW that gets a dead one's
/// must not take its packages for its own (slice 10r preflight F1).
pub(crate) fn own_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        let start = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        format!("{}-{start:x}", std::process::id())
    })
}

/// A new owner file name of this VizDAW:
/// `.vizdaw-owner-<pid>-<start>-<n>@<place>` ([`own_id`], [`this_machine`]:
/// a pid means something only there). `<n>` counts this process's owner
/// files, so no two packages (or claims) of one VizDAW have the same one:
/// a folder made again at a deleted one's path is told apart on every file
/// system, also where the inode comes back (final re-review).
pub(crate) fn new_owner() -> String {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{OWNER_PREFIX}{}-{n}@{}", own_id(), this_machine())
}

/// Where this VizDAW's pids mean something (final review C1): the music
/// folder may be shared or synced between machines, and a sandbox may have
/// a pid namespace of its own. On Linux `<machine>.<namespace>`: the
/// machine is `/etc/machine-id` (else the host name), the namespace the
/// inode of `/proc/self/ns/pid`. On macOS the host's UUID
/// (`gethostuuid`, which does not change with the network as the host name
/// does), else the host name. Letters, digits and `-` only, `.` between.
pub fn this_machine() -> &'static str {
    static HERE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HERE.get_or_init(|| {
        let token = |s: &str| -> String {
            s.trim()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect()
        };
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::MetadataExt;
            let host = std::fs::read_to_string("/etc/machine-id")
                .ok()
                .map(|id| token(&id))
                .filter(|id| !id.is_empty())
                .unwrap_or_else(|| token(&host_name()));
            let ns = std::fs::metadata("/proc/self/ns/pid").map_or(0, |m| m.ino());
            format!("{host}.{ns}")
        }
        #[cfg(target_os = "macos")]
        {
            let mut id = [0u8; 16];
            let wait = libc::timespec {
                tv_sec: 1,
                tv_nsec: 0,
            };
            // SAFETY: `id` is the 16 bytes `gethostuuid` writes; `wait` is
            // a valid timespec.
            if unsafe { libc::gethostuuid(id.as_mut_ptr(), &wait) } == 0 {
                id.iter().map(|b| format!("{b:02x}")).collect()
            } else {
                token(&host_name())
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            token(&host_name())
        }
    })
}

/// The host name, or "host" when there is none.
fn host_name() -> String {
    #[cfg(unix)]
    {
        let mut buf = [0u8; 256];
        // SAFETY: `buf` is writable for its whole length.
        if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0 {
            let name = buf.split(|b| *b == 0).next().unwrap_or_default();
            let name = String::from_utf8_lossy(name).into_owned();
            if !name.is_empty() {
                return name;
            }
        }
    }
    "host".into()
}

/// How many numbers [`new_package`] tries.
const MAX_SONGS: u32 = 100_000;

/// Makes a new untitled song's package in `parent` (made too when
/// missing): "Untitled Song <n>", the lowest `n` with no entry of that
/// name. `create_dir` is exclusive, so an existing folder is never used or
/// replaced. The [`OWNER_PREFIX`] file is in it, and on disk, before it is
/// returned: a take recorded there is the launch rescue's after a crash.
/// With its owner file's name ([`new_owner`]). The error names the folder
/// that could not be made.
pub(crate) fn new_package(parent: &Path) -> Result<(PathBuf, String), (PathBuf, std::io::Error)> {
    make_dir(parent).map_err(|e| (parent.to_path_buf(), e))?;
    for n in 1..=MAX_SONGS {
        let package = parent.join(format!("{UNTITLED_SONG} {n}"));
        match std::fs::create_dir(&package) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err((package, e)),
            Ok(()) => {}
        }
        let owner = new_owner();
        let owned = std::fs::File::create_new(package.join(&owner))
            .and_then(|f| f.sync_all())
            .and_then(|()| sync_dir(&package))
            .and_then(|()| sync_dir(parent));
        if let Err(e) = owned {
            // Without its owner file nothing would ever rescue its takes.
            let _ = std::fs::remove_dir_all(&package);
            return Err((package, e));
        }
        return Ok((package, owner));
    }
    Err((
        parent.to_path_buf(),
        std::io::Error::other("no free “Untitled Song” number"),
    ))
}

/// Which folder a path is (final review C2): on unix its device and inode,
/// elsewhere its creation time. A folder the user deleted and a new one
/// of the same name made since are not the same.
type FolderId = (u64, u128);

/// [`FolderId`] of the folder at `path` (not through a link).
fn folder_id(path: &Path) -> Option<FolderId> {
    let m = std::fs::symlink_metadata(path)
        .ok()
        .filter(|m| m.is_dir())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some((m.dev(), u128::from(m.ino())))
    }
    #[cfg(not(unix))]
    {
        let made = m
            .created()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        Some((0, made.as_nanos()))
    }
}

/// A new folder may get a deleted one's device and inode back (ext4 does):
/// the test hook [`set_inode_reused`] makes every folder look so.
static INODE_REUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn inode_reused() -> bool {
    INODE_REUSED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Makes every existing folder match any stored [`FolderId`], as a file
/// system that gives a deleted folder's inode to the next one would (test
/// hook; process-wide).
#[cfg(feature = "test-hooks")]
pub fn set_inode_reused(on: bool) {
    INODE_REUSED.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// A package an untitled session made ([`make_scratch_root`]).
struct Made {
    path: PathBuf,
    /// Its owner file's name, this package's alone ([`new_owner`]).
    owner: String,
    /// What the folder was when made. Kept as a second check: the owner
    /// file tells a re-made folder apart already, but not one put back
    /// from the Trash with its files, which is the user's now.
    id: FolderId,
}

/// The packages untitled sessions made.
static PACKAGES: std::sync::Mutex<BTreeMap<u64, Made>> = std::sync::Mutex::new(BTreeMap::new());

/// The package of `session` in `packages` while its path is still the
/// folder that was made: the same [`FolderId`], and its one owner file the
/// one made with it ([`owns`]). Otherwise the entry goes (the user deleted
/// the folder, and its name may be another song's now), and `None`.
fn current(packages: &mut BTreeMap<u64, Made>, session: u64) -> Option<Made> {
    let m = packages.get(&session)?;
    if folder_id(&m.path).is_some_and(|now| now == m.id || inode_reused())
        && owns(&m.path, &m.owner)
    {
        return Some(Made {
            path: m.path.clone(),
            owner: m.owner.clone(),
            id: m.id,
        });
    }
    packages.remove(&session);
    None
}

/// Where an untitled session keeps its media (Ruling 14): its package once
/// [`make_scratch_root`] made it. Until then a path that no file system
/// call takes (it holds a NUL): nothing is in it, and nothing can be
/// written there by mistake. A path and not an `Option`: some forty
/// readers (media checks, overviews, exports, free space) join media paths
/// to the root and already treat a missing file as missing; a write that
/// skipped [`make_scratch_root`] fails here instead of making a folder
/// with no owner file, which no rescue would ever find.
pub fn scratch_root(session: u64) -> PathBuf {
    made_scratch_root(session)
        .unwrap_or_else(|| scratch_parent().join(format!("\0no package yet {session}")))
}

/// The package of untitled session `session`, when it has one and it is
/// still the folder it made.
pub fn made_scratch_root(session: u64) -> Option<PathBuf> {
    current(&mut crate::guard::lock(&PACKAGES), session).map(|m| m.path)
}

/// The package of untitled session `session`, made in [`scratch_parent`]
/// ([`new_package`]) the first time something is written for it, not
/// when the song opens, and again when the one it made is gone (a new
/// folder, never the one now at that path). `Io` naming the folder when
/// it cannot be made.
pub fn make_scratch_root(session: u64) -> Result<PathBuf, VizError> {
    let mut packages = crate::guard::lock(&PACKAGES);
    if let Some(m) = current(&mut packages, session) {
        return Ok(m.path);
    }
    let failed = |path: &Path, e: std::io::Error| VizError::Io {
        message: format!("{} could not be made ({e}).", path.display()),
    };
    let (package, owner) = new_package(&scratch_parent()).map_err(|(path, e)| failed(&path, e))?;
    let id =
        folder_id(&package).ok_or_else(|| failed(&package, std::io::ErrorKind::NotFound.into()))?;
    packages.insert(
        session,
        Made {
            path: package.clone(),
            owner,
            id,
        },
    );
    Ok(package)
}

/// Forgets the package of session `session` (the session is gone).
pub(crate) fn forget_scratch(session: u64) {
    crate::guard::lock(&PACKAGES).remove(&session);
}

/// The package of session `session`, forgotten: the session is done with
/// it (a Save As, a close). Its number may go to another song after this,
/// so a later write of the session makes a package of its own (Task 11
/// review C1), with its owner file's name, for the cleanup. `None` too
/// when its path is no longer the folder it made (final review C2): what
/// is there now is left as it is, with a line on stderr.
pub(crate) fn take_scratch_root(session: u64) -> Option<(PathBuf, String)> {
    let mut packages = crate::guard::lock(&PACKAGES);
    let path = packages.get(&session)?.path.clone();
    let made = current(&mut packages, session);
    packages.remove(&session);
    if made.is_none() && std::fs::symlink_metadata(&path).is_ok() {
        core_fsafe::app_log!(
            "{} was left as it is: it is not this song's untitled folder",
            path.display()
        );
    }
    made.map(|m| (m.path, m.owner))
}

/// `package`'s one owner file is `owner`: what cleans it up may touch it.
/// Not when it holds another, or none, or more.
pub(crate) fn owns(package: &Path, owner: &str) -> bool {
    let Ok(rd) = std::fs::read_dir(package) else {
        return false;
    };
    let owners: Vec<String> = rd
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(OWNER_PREFIX))
        .collect();
    owners == [owner]
}

/// Removes the untitled song's package `package`, whose one owner file is
/// `owner` ([`owns`]), when it holds nothing
/// but VizDAW's own files ([`vizdaw_own`]) and those `also` takes (a
/// package-relative path with `/`, such as media the saved project now
/// has): its marks, its document files, caches and empty `Media` folders.
/// Anything else, a link or what cannot be read keeps it, untouched. True
/// when it is gone.
pub(crate) fn remove_package(package: &Path, owner: &str, also: &dyn Fn(&str) -> bool) -> bool {
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    if !owns(package, owner) || !own_tree(package, "", also, &mut files, &mut dirs) {
        return false;
    }
    for f in &files {
        if let Err(e) = std::fs::remove_file(package.join(f))
            && e.kind() != std::io::ErrorKind::NotFound
        {
            core_fsafe::app_log!("{}: not removed ({e})", package.join(f).display());
        }
    }
    // The deepest first; one that is not empty (a file came meanwhile)
    // stays, and the package with it.
    dirs.sort_by_key(|d: &String| std::cmp::Reverse(d.matches('/').count()));
    for d in &dirs {
        let _ = std::fs::remove_dir(package.join(d));
    }
    std::fs::remove_dir(package).is_ok()
}

/// Removes the autosaves in the untitled song's package `package`: the
/// song was saved elsewhere or closed, so the next launch must not
/// recover it ([`crate::rescue::rescue_untitled`]).
pub(crate) fn forget_autosaves(package: &Path) {
    // Never through a link.
    if core_model::file::refuse_linked_folders(package, Path::new(AUTOSAVE_DIR)).is_err() {
        return;
    }
    for a in core_model::file::list_autosaves(package).unwrap_or_default() {
        if let Err(e) = std::fs::remove_file(&a) {
            core_fsafe::app_log!("{}: not removed ({e})", a.display());
        }
    }
}

/// `package` holds nothing but VizDAW's own files: [`remove_package`]
/// would remove it.
pub(crate) fn only_vizdaws(package: &Path) -> bool {
    own_tree(package, "", &|_| false, &mut Vec::new(), &mut Vec::new())
}

/// Lists `package/rel`'s files and folders into `files` and `dirs`; false
/// at the first entry that is not VizDAW's ([`remove_package`]).
fn own_tree(
    package: &Path,
    rel: &str,
    also: &dyn Fn(&str) -> bool,
    files: &mut Vec<String>,
    dirs: &mut Vec<String>,
) -> bool {
    let Ok(rd) = std::fs::read_dir(package.join(rel)) else {
        return false;
    };
    for e in rd {
        let Ok(e) = e else { return false };
        let Some(name) = e.file_name().to_str().map(str::to_owned) else {
            return false;
        };
        let path = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        let Ok(m) = std::fs::symlink_metadata(e.path()) else {
            return false;
        };
        if m.is_dir() && vizdaw_own(&path, true) {
            if !own_tree(package, &path, also, files, dirs) {
                return false;
            }
            dirs.push(path);
        } else if m.is_file() && (vizdaw_own(&path, false) || also(&path)) {
            files.push(path);
        } else {
            return false;
        }
    }
    true
}

/// `rel` (package-relative, with `/`) is one of VizDAW's own entries of an
/// untitled song's package: the [`OWNER_PREFIX`] file, the [`CLOSED`] mark,
/// the document files, the DAWproject snapshots and plug-in states, the
/// overview cache, the partial imports, and `Media`'s folders.
fn vizdaw_own(rel: &str, dir: bool) -> bool {
    let under = |top: &str| {
        rel.strip_prefix(top)
            .is_some_and(|r| r.is_empty() || r.starts_with('/'))
    };
    let data = [
        core_io::dawproject::record::SNAPSHOT_DIR,
        core_model::state::STATE_DIR,
    ];
    if dir {
        return rel == AUTOSAVE_DIR
            || under(core_media::import::MEDIA_DIR)
            || data.iter().any(|d| under(d));
    }
    if !rel.contains('/') {
        return rel == CLOSED
            || rel.starts_with(OWNER_PREFIX)
            || rel == core_model::file::PROJECT_FILE
            || rel == crate::session::UI_FILE
            || rel == crate::record::KEEP_FILE;
    }
    // An autosave, or one a crash cut off while it was written.
    if let Some(name) = rel.strip_prefix(AUTOSAVE_DIR) {
        return name.starts_with("/project-")
            && (name.ends_with(".json") || name.ends_with(".json.tmp"));
    }
    [core_media::overview::DIR, core_media::import::INCOMING_DIR]
        .iter()
        .chain(&data)
        .any(|d| rel.strip_prefix(d).is_some_and(|r| r.starts_with('/')))
}

/// How often [`only_loops`] looked at every event (test hook).
#[cfg(feature = "test-hooks")]
pub static SCANS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The recorded loops of `doc` that no region uses. A looper plays a file at
/// any rate and depth, so these stay as they were recorded whatever the
/// project's format is.
pub fn only_loops(doc: &Document) -> BTreeSet<MediaId> {
    let mut out: BTreeSet<MediaId> = doc
        .media()
        .values()
        .filter(|m| m.origin == MediaOrigin::Looped)
        .map(|m| m.id)
        .collect();
    if !out.is_empty() {
        #[cfg(feature = "test-hooks")]
        SCANS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        for (_, e) in doc.all_events() {
            if let EventBody::AudioRegion { media, .. } = e.body {
                out.remove(&media);
            }
        }
    }
    out
}

/// The offline items of `doc` under `root`, with why (Ruling 22; the
/// content hash is not re-checked here, Ruling 4). `loops` is
/// [`only_loops`].
pub fn check(
    doc: &Document,
    root: &Path,
    loops: &BTreeSet<MediaId>,
) -> BTreeMap<MediaId, OfflineReasonRow> {
    let f = doc.settings().format;
    let mut out = BTreeMap::new();
    for m in doc.media().values() {
        let p = root.join(&m.path);
        let reason = if !p.is_file() {
            Some(OfflineReasonRow::Missing)
        } else {
            match CafReader::open(&p) {
                Err(_) => Some(OfflineReasonRow::Unreadable),
                Ok(r) => {
                    let i = r.info();
                    let own = loops.contains(&m.id);
                    // A loop in a region too, and what Bounce in Place makes
                    // in 32-bit float: any depth can be played.
                    let any = matches!(m.origin, MediaOrigin::Looped | MediaOrigin::Bounced);
                    let depth = any || i.depth == f.depth;
                    if !own && (i.sample_rate != f.sample_rate || !depth) {
                        Some(OfflineReasonRow::Format)
                    } else if i.frames != m.length_frames
                        || i.channels != m.channels
                        || (own && i.sample_rate != m.sample_rate)
                    {
                        Some(OfflineReasonRow::Length)
                    } else {
                        None
                    }
                }
            }
        };
        if let Some(r) = reason {
            out.insert(m.id, r);
        }
    }
    out
}

/// The online items as the engine's media table. Not the recorded loops
/// that no region uses (`loops`): the loopers have their audio.
pub fn files(
    doc: &Document,
    root: &Path,
    offline: &BTreeMap<MediaId, OfflineReasonRow>,
    loops: &BTreeSet<MediaId>,
) -> Vec<MediaFile> {
    doc.media()
        .values()
        .filter(|m| !offline.contains_key(&m.id) && !loops.contains(&m.id))
        .map(|m| MediaFile {
            id: m.id,
            path: root.join(&m.path),
        })
        .collect()
}

/// The media pool as rows.
pub fn rows(doc: &Document, offline: &BTreeMap<MediaId, OfflineReasonRow>) -> Vec<MediaRow> {
    let mut uses: BTreeMap<MediaId, u32> = BTreeMap::new();
    let mut spans: BTreeMap<MediaId, Vec<(u64, u64)>> = BTreeMap::new();
    for (_, e) in doc.all_events() {
        if let EventBody::AudioRegion {
            media,
            source_offset,
            length,
            ..
        } = e.body
        {
            *uses.entry(media).or_default() += 1;
            spans
                .entry(media)
                .or_default()
                .push((source_offset, source_offset.saturating_add(length)));
        }
    }
    // A loop plays its whole files.
    for (_, set) in core_model::looper::loop_sets(doc) {
        for id in set.media() {
            *uses.entry(id).or_default() += 1;
            spans.entry(id).or_default().push((0, u64::MAX));
        }
    }
    doc.media()
        .values()
        .map(|m| {
            let (origin, original_name) = match &m.origin {
                MediaOrigin::Imported { original_name } => (
                    MediaOriginRow::Imported,
                    Some(original_name.clone()).filter(|n| !n.is_empty()),
                ),
                MediaOrigin::Recorded { .. } => (MediaOriginRow::Recorded, None),
                MediaOrigin::Looped => (MediaOriginRow::Looped, None),
                MediaOrigin::Bounced => (MediaOriginRow::Bounced, None),
                MediaOrigin::ExternalEdit { .. } => (MediaOriginRow::ExternalEdit, None),
            };
            MediaRow {
                id: m.id.0,
                name: m.name.clone(),
                path: m.path.clone(),
                channels: m.channels,
                frames: m.length_frames,
                sample_rate: m.sample_rate,
                origin,
                original_name,
                offline: offline.get(&m.id).copied(),
                uses: uses.get(&m.id).copied().unwrap_or(0),
                used_percent: used_percent(spans.get(&m.id), m.length_frames),
                peak: None,
            }
        })
        .collect()
}

/// Copies the media files `media` names (package-relative path → content
/// hash when known; the history's `referenced_media_anywhere`, so undo and
/// redo states keep their files, final review I3) from `from` into `to`
/// (Ruling 14) unless `to` already holds the same audio. A same-named file
/// with other audio (Save As replacing an older package, review I1) is
/// replaced atomically: copied to a temp file beside it, then renamed over
/// it. Files of `to` not named are left alone. Missing sources are skipped
/// (they stay offline).
///
/// When this returns, every file it took care of is synced and as long as
/// its source, and so are the folders that name them, up to the one `to`
/// is in: the first Save As removes the originals (slice 10r). One sync a
/// file and one a folder. Not synced is what this user may not open: the
/// folder `to` is in, and a hard link's data.
pub fn copy_media(
    media: &BTreeMap<String, Option<String>>,
    from: &Path,
    to: &Path,
) -> Result<(), VizError> {
    if from == to {
        return Ok(());
    }
    // The folders to sync: up to the package, as an earlier try may have
    // made them, unsynced.
    let mut folders = BTreeSet::from([to.to_path_buf()]);
    for path in media.keys().filter(|p| from.join(p).is_file()) {
        let above = to.join(path);
        let above = above.ancestors().skip(1);
        folders.extend(
            above
                .take_while(|d| d.starts_with(to))
                .map(Path::to_path_buf),
        );
    }
    // What can be known to fail does so before a file is replaced.
    let parent = to.parent().filter(|p| !p.as_os_str().is_empty());
    make_dir(to).map_err(failed("make and sync the folder", to))?;
    // The package's own name, also when an earlier try made it.
    if let Some(p) = parent {
        sync_outer_dir(p).map_err(failed("sync the folder", p))?;
    }
    for f in folders.iter().filter(|f| f.exists()) {
        check_dir(f).map_err(failed("sync the folder", f))?;
    }
    for (path, hash) in media {
        let (src, dst) = (from.join(path), to.join(path));
        if !src.is_file() {
            continue;
        }
        let Some(dir) = dst.parent() else {
            return Err(VizError::Io {
                message: format!("no folder for {}", dst.display()),
            });
        };
        if dst.exists() && same_audio(&src, &dst, hash.as_deref()) {
            // Perhaps from a Save As that failed after this file.
            sync_file(&dst).map_err(failed("sync the file", &dst))?;
            continue;
        }
        make_dir(dir).map_err(failed("make and sync the folder", dir))?;
        let name = dst
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let tmp = dir.join(format!(".{name}.{}{TMP_SUFFIX}", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        if let Err(e) =
            link_or_copy(&src, &tmp).and_then(|()| core_media::import::rename_replace(&tmp, &dst))
        {
            let _ = std::fs::remove_file(&tmp);
            let what = format!("copy {} to", src.display());
            return Err(failed(&what, &dst)(e));
        }
    }
    for f in &folders {
        sync_dir(f).map_err(failed("sync the folder", f))?;
    }
    // The folders above may be as new (made in the save panel), but not all
    // can be opened or synced, and most are old: best effort.
    for above in parent.into_iter().flat_map(|p| p.ancestors().skip(1)) {
        let _ = sync_dir(above);
    }
    Ok(())
}

/// What [`copy_media`] tells: `Could not <what> <path> (<why>).`
fn failed<'a>(what: &'a str, path: &'a Path) -> impl FnOnce(std::io::Error) -> VizError + 'a {
    move |e| VizError::Io {
        message: format!("Could not {what} {} ({e}).", path.display()),
    }
}

/// The end of the temp files `copy_media` writes (`.<name>.<pid>` before
/// it) beside their destination.
const TMP_SUFFIX: &str = ".vizdaw-tmp";

/// Removes leftover `copy_media` temp files (`Media/.*.vizdaw-tmp`) from
/// the package at `root`: a Save As that was interrupted (Task 10 m10).
pub fn sweep_temp(root: &Path) {
    let Ok(dir) = std::fs::read_dir(root.join("Media")) else {
        return;
    };
    for e in dir.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') && name.ends_with(TMP_SUFFIX) && e.path().is_file() {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// True when `dst` holds the audio of `src`: by the item's content hash
/// when known, else by hashing both. An unreadable file never matches.
fn same_audio(src: &Path, dst: &Path, hash: Option<&str>) -> bool {
    let Ok(have) = hash_file(dst) else {
        return false;
    };
    match hash {
        Some(h) => have == h,
        None => hash_file(src).is_ok_and(|want| want == have),
    }
}

/// The platform importer: ExtAudioFile on macOS; elsewhere VizDAW's own reader and converter.
pub fn importer() -> Box<dyn MediaImporter> {
    #[cfg(target_os = "macos")]
    {
        Box::new(platform_macos::media::ExtAudioImporter)
    }
    #[cfg(not(target_os = "macos"))]
    {
        Box::new(core_media::import::FileImporter)
    }
}

/// The CAF importer, for depth-only conversions on any platform.
pub fn caf_importer() -> Box<dyn MediaImporter> {
    Box::new(CafImporter)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names directly in `dir`, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }

    #[test]
    #[cfg_attr(
        windows,
        ignore = "the Linux desktop's XDG music folder, with Unix paths"
    )]
    fn the_music_folder_is_the_desktops_on_linux() {
        let home = Path::new("/home/u");
        let linux = |s: &str| music_dir(home, Some(s), true);
        assert_eq!(linux("XDG_MUSIC_DIR=\"$HOME/Musik\"\n"), home.join("Musik"));
        assert_eq!(
            linux(
                "# xdg-user-dirs\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_MUSIC_DIR=\"$HOME/My Music/\"\n"
            ),
            home.join("My Music")
        );
        assert_eq!(
            linux("XDG_MUSIC_DIR=\"/data/Music\""),
            PathBuf::from("/data/Music")
        );
        for other in [
            "",
            "XDG_DESKTOP_DIR=\"$HOME/Desktop\"\n",
            "XDG_MUSIC_DIR=$HOME/Musik\n",
            "XDG_MUSIC_DIR=\"Musik\"\n",
            "XDG_MUSIC_DIR=\"$HOME\"\n",
            "XDG_MUSIC_DIR=\"$HOME/\"\n",
            "XDG_MUSIC_DIR=\"${HOME}/Musik\"\n",
            "# XDG_MUSIC_DIR=\"$HOME/Musik\"\n",
        ] {
            assert_eq!(linux(other), home.join("Music"), "{other:?}");
        }
        assert_eq!(music_dir(home, None, true), home.join("Music"));
        // macOS has no such file.
        assert_eq!(
            music_dir(home, Some("XDG_MUSIC_DIR=\"$HOME/Musik\""), false),
            home.join("Music")
        );
        assert_eq!(music_dir(home, None, false), home.join("Music"));
    }

    #[test]
    fn untitled_songs_take_the_lowest_free_number_and_never_reuse_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        // Made on the way.
        let parent = dir.path().join("Music/VizDAW");
        let (first, owner) = new_package(&parent).unwrap();
        assert_eq!(first, parent.join("Untitled Song 1"));
        assert_eq!(names(&first), [owner.as_str()]);
        // `.vizdaw-owner-<pid>-<start>-<n>@<place>`.
        let (id, place) = owner
            .strip_prefix(OWNER_PREFIX)
            .unwrap()
            .split_once('@')
            .unwrap();
        let id: Vec<&str> = id.split('-').collect();
        assert_eq!(id.len(), 3);
        assert_eq!(id[0], std::process::id().to_string());
        assert_eq!(format!("{}-{}", id[0], id[1]), own_id());
        assert_eq!(place, this_machine());
        // The user's: an empty folder, a folder with a file, and a file.
        std::fs::create_dir(parent.join("Untitled Song 2")).unwrap();
        std::fs::create_dir(parent.join("Untitled Song 3")).unwrap();
        std::fs::write(parent.join("Untitled Song 3/take.wav"), b"mine").unwrap();
        std::fs::write(parent.join("Untitled Song 4"), b"a file").unwrap();
        let (fifth, other) = new_package(&parent).unwrap();
        assert_eq!(fifth, parent.join("Untitled Song 5"));
        assert_ne!(other, owner, "an owner file of its own");
        assert_eq!(names(&parent.join("Untitled Song 2")), Vec::<String>::new());
        assert_eq!(names(&parent.join("Untitled Song 3")), ["take.wav"]);
        assert_eq!(
            std::fs::read(parent.join("Untitled Song 4")).unwrap(),
            b"a file"
        );
        // A free number below is taken again, with a new owner file.
        std::fs::remove_dir_all(&first).unwrap();
        let (again, owner_again) = new_package(&parent).unwrap();
        assert_eq!(again, first);
        assert_eq!(names(&first), [owner_again.as_str()]);
        assert_ne!(owner_again, owner);
    }

    /// A folder that cannot be made is an error naming it.
    #[cfg(unix)]
    #[test]
    fn a_package_that_cannot_be_made_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("VizDAW");
        std::fs::write(&parent, b"a file").unwrap();
        let (path, _) = new_package(&parent).unwrap_err();
        assert_eq!(path, parent);
        assert_eq!(std::fs::read(&parent).unwrap(), b"a file");
    }

    #[test]
    fn only_a_folder_of_vizdaws_own_files_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("VizDAW");
        let (p, owner) = new_package(&parent).unwrap();
        for d in [
            "Media/Recorded",
            "Media/Edits",
            "Media/.overviews",
            "Media/.incoming",
        ] {
            std::fs::create_dir_all(p.join(d)).unwrap();
        }
        for f in [
            "Media/.overviews/ab.ov",
            "Media/.incoming/x.caf",
            "Interchange/e.json",
            "PluginState/s.bin",
            "project.json",
            CLOSED,
            "Media/take.caf",
        ] {
            std::fs::create_dir_all(p.join(f).parent().unwrap()).unwrap();
            std::fs::write(p.join(f), b"x").unwrap();
        }
        // `Media/take.caf` is not VizDAW's alone: kept, with everything.
        assert!(!remove_package(&p, &owner, &|_| false));
        assert!(p.join("Media/take.caf").is_file());
        assert!(p.join("Media/.overviews/ab.ov").is_file());
        assert!(p.join(CLOSED).is_file());
        // Unless the caller says it is.
        assert!(remove_package(&p, &owner, &|rel| rel == "Media/take.caf"));
        assert!(!p.exists());
        assert_eq!(names(&parent), Vec::<String>::new());

        // A file of the user's, or a folder, keeps the package.
        for extra in ["notes.txt", "Bounces/", "Media/Recorded/x.caf"] {
            let (p, owner) = new_package(&parent).unwrap();
            std::fs::create_dir_all(p.join("Media/Recorded")).unwrap();
            if let Some(d) = extra.strip_suffix('/') {
                std::fs::create_dir(p.join(d)).unwrap();
            } else {
                std::fs::write(p.join(extra), b"mine").unwrap();
            }
            assert!(!remove_package(&p, &owner, &|_| false), "{extra}");
            assert!(std::fs::symlink_metadata(p.join(extra.trim_end_matches('/'))).is_ok());
            assert!(p.join("Media/Recorded").is_dir());
            std::fs::remove_dir_all(&p).unwrap();
        }
    }

    /// Final review C1: the machine (and on Linux the pid namespace) in
    /// every owner file: stable, and a plain token.
    #[test]
    fn this_machine_names_the_host_and_its_pid_namespace() {
        let here = this_machine();
        assert_eq!(here, this_machine());
        assert!(!here.is_empty());
        assert!(
            here.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.'),
            "{here}"
        );
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::MetadataExt;
            let (host, ns) = here.split_once('.').unwrap();
            if let Ok(id) = std::fs::read_to_string("/etc/machine-id") {
                assert_eq!(host, id.trim());
            }
            let ino = std::fs::metadata("/proc/self/ns/pid").unwrap().ino();
            assert_eq!(ns, ino.to_string());
        }
        #[cfg(target_os = "macos")]
        assert_eq!(here.len(), 32, "the host UUID: {here}");
    }

    /// Task 11 review C1: a package is removed only while its one owner
    /// file is the one it was made with.
    #[test]
    fn only_a_package_this_vizdaw_owns_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("VizDAW");
        let (p, mine) = new_package(&parent).unwrap();
        let owner = mine.clone();
        let theirs = format!("{OWNER_PREFIX}1-1");
        // Another's beside ours, another's alone, none.
        std::fs::write(p.join(&theirs), b"").unwrap();
        assert!(!owns(&p, &mine));
        assert!(!remove_package(&p, &owner, &|_| true));
        std::fs::remove_file(p.join(&mine)).unwrap();
        assert!(!remove_package(&p, &owner, &|_| true));
        std::fs::remove_file(p.join(&theirs)).unwrap();
        assert!(!remove_package(&p, &owner, &|_| true));
        assert!(p.is_dir());
        std::fs::write(p.join(&mine), b"").unwrap();
        assert!(owns(&p, &mine));
        // Another package's owner file of this same VizDAW is not this one.
        assert!(!owns(&p, &new_owner()));
        assert!(remove_package(&p, &owner, &|_| true));
        assert!(!p.exists());
    }

    /// A link is never VizDAW's, wherever it points.
    #[cfg(unix)]
    #[test]
    fn a_link_keeps_the_package() {
        let dir = tempfile::tempdir().unwrap();
        let (p, owner) = new_package(&dir.path().join("VizDAW")).unwrap();
        let outside = dir.path().join("outside.json");
        std::fs::write(&outside, b"{}").unwrap();
        std::fs::create_dir(p.join("Interchange")).unwrap();
        std::os::unix::fs::symlink(&outside, p.join("Interchange/e.json")).unwrap();
        assert!(!remove_package(&p, &owner, &|_| true));
        assert!(p.join("Interchange/e.json").is_symlink());
        assert_eq!(std::fs::read(&outside).unwrap(), b"{}");
    }

    /// Windows: Save As replaces a same-named file with other audio through
    /// the write-through move (`core_media::import::rename_replace`) and
    /// leaves no temp file; a source that is gone is skipped (it stays
    /// offline) and the file already there is kept. No test can show the
    /// move survives a power cut: that is a lab check.
    #[cfg(windows)]
    #[test]
    fn a_windows_save_as_replaces_other_audio_through_the_write_through_move() {
        let d = tempfile::tempdir().unwrap();
        let (from, to) = (d.path().join("from"), d.path().join("to"));
        std::fs::create_dir_all(from.join("Media")).unwrap();
        std::fs::create_dir_all(to.join("Media")).unwrap();
        std::fs::write(from.join("Media/a.caf"), b"new audio").unwrap();
        std::fs::write(to.join("Media/a.caf"), b"old audio").unwrap();
        std::fs::write(to.join("Media/gone.caf"), b"kept").unwrap();
        let media = BTreeMap::from([
            ("Media/a.caf".to_string(), None),
            ("Media/gone.caf".to_string(), None),
        ]);
        copy_media(&media, &from, &to).unwrap();
        assert_eq!(std::fs::read(to.join("Media/a.caf")).unwrap(), b"new audio");
        assert_eq!(std::fs::read(to.join("Media/gone.caf")).unwrap(), b"kept");
        assert_eq!(names(&to.join("Media")), ["a.caf", "gone.caf"]);
        assert_eq!(
            std::fs::read(from.join("Media/a.caf")).unwrap(),
            b"new audio"
        );
    }
}
