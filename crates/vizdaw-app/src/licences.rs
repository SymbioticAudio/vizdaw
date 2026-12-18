//! VizDAW › Licences… (Swift `LicencesModel`, `M/LicencesModel.swift`): the
//! files in the app's licence folder. VizDAW's own `LICENSE` first, then
//! `THIRD-PARTY.txt`, then every file under `Multi-Q/`, and the text of the
//! selected one.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The window's title (`S/VizDAWApp.swift:262`).
pub const TITLE: &str = "Licences";
/// The VizDAW menu's item (`S/AppCommands.swift:52`).
pub const MENU_ITEM: &str = "Licences…";
/// The file list's label and the text's (`S/LicencesWindow.swift:23,26`).
pub const FILES_LABEL: &str = "Licence files";
pub const TEXT_LABEL: &str = "Licence text";

/// How VizDAW's own licence is described, wherever the product's licence
/// is named.
pub const PRODUCT_LINE: &str =
    "VizDAW is licensed under the GNU GPL, version 3 only (GPL-3.0-only).";
/// The owner's wording for the bundled plug-in's AGPLv3 part.
pub const AGPL_LINE: &str =
    "VizDAW bundles Dusk Audio Multi-Q, which includes parts under the GNU AGPLv3 (JUCE).";
/// The note when the folder is missing, on macOS.
pub const MISSING: &str = "The licence files are not in this build. VizDAW.app carries them in Contents/Resources/Licences.";
/// The note when the folder is missing, elsewhere.
pub const MISSING_LINUX: &str = "The licence files are not in this build. VizDAW carries them in share/vizdaw/Licences beside its bin folder.";
pub const UNREADABLE: &str = "This file could not be read.";

/// The platform whose package layout holds the licence folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LicenceOs {
    Mac,
    Windows,
    Other,
}

impl LicenceOs {
    /// The platform this build runs on.
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Other
        }
    }
}

/// The licence folder of the app whose executable is `exe`:
/// `<exe dir>/../Resources/Licences` on macOS (the bundle's
/// `Contents/Resources`), `<exe dir>/licences` on Windows (beside the exe),
/// `<exe dir>/../share/vizdaw/Licences` elsewhere.
/// The disk is not checked; [`LicencesModel::new`] does.
pub fn bundled_folder(exe: &Path, os: LicenceOs) -> Option<PathBuf> {
    let dir = exe.parent()?;
    let tail: &[&str] = match os {
        LicenceOs::Windows => return Some(dir.join("licences")),
        LicenceOs::Mac => &["Resources", "Licences"],
        LicenceOs::Other => &["share", "vizdaw", "Licences"],
    };
    let mut p = dir.join("..");
    p.extend(tail);
    // Fold the `..` away when the exe's folder has a name to drop.
    Some(normalise(&p))
}

/// `a/b/../c` as `a/c`, textually.
fn normalise(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// One file of the folder; `id` is its path inside the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub path: PathBuf,
}

/// The folder's files and the shown one.
pub struct LicencesModel {
    pub entries: Vec<Entry>,
    /// Set when the folder is missing or holds none of the files.
    pub note: Option<String>,
    /// The shown file (`Entry::id`).
    pub selection: Option<String>,
    cache: HashMap<String, String>,
}

impl LicencesModel {
    /// Scans `folder` (`None` when the app has none); `mac` picks the note
    /// for a missing folder. The first file is selected.
    pub fn new(folder: Option<&Path>, mac: bool) -> Self {
        let entries = folder.map(scan).unwrap_or_default();
        let note = entries
            .is_empty()
            .then(|| if mac { MISSING } else { MISSING_LINUX }.to_owned());
        let selection = entries.first().map(|e| e.id.clone());
        LicencesModel {
            entries,
            note,
            selection,
            cache: HashMap::new(),
        }
    }

    /// The selected file's text; the note when there is none. A file that
    /// cannot be read (or is not UTF-8) gives [`UNREADABLE`], not kept, so
    /// a later fix shows.
    pub fn text(&mut self) -> String {
        let Some(entry) = self
            .selection
            .as_ref()
            .and_then(|s| self.entries.iter().find(|e| &e.id == s))
        else {
            return self.note.clone().unwrap_or_default();
        };
        if let Some(hit) = self.cache.get(&entry.id) {
            return hit.clone();
        }
        let Ok(file) = fs::read_to_string(&entry.path) else {
            return UNREADABLE.to_owned();
        };
        let body = if entry.id == "LICENSE" {
            // The AGPL line only when the plug-in it names is bundled.
            let agpl = self.entries.iter().any(|e| e.id.starts_with("Multi-Q/"));
            let mut s = format!("{PRODUCT_LINE}\n");
            if agpl {
                s.push_str(AGPL_LINE);
                s.push('\n');
            }
            s.push('\n');
            s.push_str(&file);
            s
        } else {
            file
        };
        self.cache.insert(entry.id.clone(), body.clone());
        body
    }
}

fn scan(folder: &Path) -> Vec<Entry> {
    let mut out = Vec::new();
    for (id, title) in [
        ("LICENSE", "VizDAW (GPL-3.0-only)"),
        ("THIRD-PARTY.txt", "Third-party notices"),
    ] {
        let path = folder.join(id);
        if path.is_file() {
            out.push(Entry {
                id: id.to_owned(),
                title: title.to_owned(),
                path,
            });
        }
    }
    let root = folder.join("Multi-Q");
    let mut files = Vec::new();
    walk(&root, "", &mut files);
    files.sort_by(|a, b| natural(&a.0, &b.0));
    for (rel, path) in files {
        out.push(Entry {
            id: format!("Multi-Q/{rel}"),
            title: format!("Multi-Q: {rel}"),
            path,
        });
    }
    out
}

/// Every regular file under `dir` as (path relative to the root, path). A
/// link to a folder is not followed; a link to a file counts.
fn walk(dir: &Path, rel: &str, out: &mut Vec<(String, PathBuf)>) {
    let Ok(read) = fs::read_dir(dir) else { return };
    for entry in read.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        let path = entry.path();
        if kind.is_dir() {
            walk(&path, &rel, out);
        } else if kind.is_file() || (kind.is_symlink() && path.is_file()) {
            out.push((rel, path));
        }
    }
}

/// Case-insensitive order with digit runs compared as numbers.
fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(p), Some(q)) if p.is_ascii_digit() && q.is_ascii_digit() => {
                let (n, m) = (run(&mut x), run(&mut y));
                let (n, m) = (n.trim_start_matches('0'), m.trim_start_matches('0'));
                let o = n.len().cmp(&m.len()).then_with(|| n.cmp(m));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(p), Some(q)) => {
                let o = p.to_lowercase().cmp(q.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

fn run(it: &mut std::iter::Peekable<std::str::Chars>) -> String {
    let mut s = String::new();
    while let Some(&c) = it.peek() {
        if !c.is_ascii_digit() {
            break;
        }
        s.push(c);
        it.next();
    }
    s
}
