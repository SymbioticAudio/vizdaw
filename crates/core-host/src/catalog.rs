//! The plugin catalog (spec §8, §9): what scans found, the blocklist, the
//! scan cache and the enabled/disabled preference, stored in
//! `plugins.json`. It is plain data: the scanner fills it, the Plugin
//! Manager (3c) reads [`Catalog::rows`] and changes it with
//! [`Catalog::set_enabled`] and [`Catalog::clear_blocklist`], and
//! [`Catalog::apply`] tells a [`crate::PluginHost`] where plugins live and
//! which are unavailable.

use crate::builtin::looper::{LOOPER_OFFERED, looper_ref};
use crate::bundled::{MULTIQ_CLAP_BUNDLE, MULTIQ_CLAP_ID};
use crate::host::PluginHost;
use crate::info::{PluginInfo, PluginKind};
use core_model::mixer::{PluginFormat, PluginRef};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// File format version of `plugins.json`.
pub const CATALOG_VERSION: u32 = 1;

/// The modification time of no build: an entry that has it is scanned again
/// at the next [`Catalog::mark_found`].
const RESCAN: u64 = u64::MAX;

/// Where plugins come from: a CLAP or VST3 bundle or an AU component, with what
/// identifies the build that was scanned (the cache key, spec §8).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// Format.
    pub format: PluginFormat,
    /// Bundle path (CLAP, VST3), or `au:<type/subtype/manufacturer>` (AU).
    pub path: PathBuf,
    /// Bundle (or component) version.
    pub version: String,
    /// Modification time of the bundle's newest file, in seconds since the
    /// epoch (0 for AU).
    pub mtime: u64,
}

impl Source {
    /// The source of a CLAP bundle at `path`: its `CFBundleShortVersionString`
    /// (macOS) and the newest modification time of its files.
    pub fn clap_bundle(path: &Path) -> Source {
        Source {
            format: PluginFormat::Clap,
            path: path.to_path_buf(),
            version: bundle_version(path),
            mtime: newest_mtime(path, 4),
        }
    }

    /// The source of a VST3 bundle at `path`: its `CFBundleShortVersionString`
    /// (macOS), else the `Version` of its `moduleinfo.json`, and the newest
    /// modification time of its files.
    pub fn vst3_bundle(path: &Path) -> Source {
        Source {
            format: PluginFormat::Vst3,
            path: path.to_path_buf(),
            version: crate::vst3::bundle_version(path),
            mtime: newest_mtime(path, 4),
        }
    }

    /// True when this is the same build of the same place as `other`.
    pub fn same_place(&self, other: &Source) -> bool {
        self.format == other.format && self.path == other.path
    }
}

/// Reads `CFBundleShortVersionString` from `Contents/Info.plist`, or "".
fn bundle_version(path: &Path) -> String {
    let Ok(text) = std::fs::read_to_string(path.join("Contents").join("Info.plist")) else {
        return String::new();
    };
    let key = "<key>CFBundleShortVersionString</key>";
    text.split_once(key)
        .and_then(|(_, rest)| rest.split_once("<string>"))
        .and_then(|(_, rest)| rest.split_once("</string>"))
        .map(|(v, _)| v.trim().to_string())
        .unwrap_or_default()
}

fn mtime_of(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

/// The newest modification time of `path` and anything under it, `depth`
/// levels down.
fn newest_mtime(path: &Path, depth: u32) -> u64 {
    let mut m = mtime_of(path);
    if depth > 0 {
        if let Ok(rd) = std::fs::read_dir(path) {
            for e in rd.flatten() {
                m = m.max(newest_mtime(&e.path(), depth - 1));
            }
        }
    }
    m
}

/// What scanning a plugin gave.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanStatus {
    /// Loaded, activated and processed a block.
    Ok,
    /// Crashed, hung or failed; never loaded again until cleared.
    Blocklisted {
        /// `crashed (signal 11)`, `timed out`, `failed: <message>`.
        reason: String,
    },
    /// Could not be checked outside the app (AU v3); checked on first use.
    NotValidated,
}

/// One plugin (or, with an empty id, a whole source that failed to list).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogEntry {
    /// Where it came from.
    pub source: Source,
    /// Format, id, name, vendor, version (id empty for a failed source).
    pub plugin: PluginRef,
    /// Instrument or effect, when known.
    pub kind: Option<PluginKind>,
    /// Ports and parameters, when it scanned OK.
    pub info: Option<PluginInfo>,
    /// Scan result.
    pub status: ScanStatus,
}

/// A plugin's status as the Plugin Manager shows it (spec §9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginStatus {
    /// Usable.
    Ok,
    /// Turned off by the user.
    Disabled,
    /// Crashed, hung or failed during a scan.
    Blocklisted(String),
    /// Not checked yet (AU v3).
    NotValidated,
    /// Its bundle or component is gone.
    Missing,
}

/// One row of the Plugin Manager.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogRow {
    /// The plugin (id empty for a source that failed as a whole).
    pub plugin: PluginRef,
    /// Instrument or effect, when known.
    pub kind: Option<PluginKind>,
    /// Status.
    pub status: PluginStatus,
    /// The user's preference: false when turned off in the Plugin Manager,
    /// whatever the status says (a blocklisted plugin can be off too).
    pub enabled: bool,
    /// Its format is switched off ([`Catalog::set_formats_off`]): no picker
    /// offers it and it is not scanned. A song that uses it loads it.
    pub format_off: bool,
    /// Where it lives.
    pub source: Source,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Repr {
    version: u32,
    entries: Vec<CatalogEntry>,
    disabled: Vec<(PluginFormat, String)>,
}

/// The plugins one host was marked unavailable by
/// [`Catalog::apply_to`]: each host keeps its own, so a catalog applied to
/// several hosts (one per open document) clears exactly what it set on
/// each.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostMarks(BTreeSet<(PluginFormat, String)>);

/// The catalog.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Catalog {
    entries: Vec<CatalogEntry>,
    disabled: BTreeSet<(PluginFormat, String)>,
    /// Old entries of the places that wait for a scan
    /// ([`Catalog::mark_found`], [`Catalog::clear_blocklist`]). Nothing
    /// uses them, but they are saved, and they come back when their format
    /// is switched off before the scan gets to them.
    waiting: Vec<CatalogEntry>,
    /// Sources found missing by the last [`Catalog::mark_found`].
    missing: BTreeSet<Source>,
    /// Plugins the last [`Catalog::apply`] marked unavailable on the host.
    marked: HostMarks,
    /// The app's bundled plug-in folder, whose copy of an ID wins (plan
    /// 6g Ruling 4); not saved.
    preferred_dir: Option<PathBuf>,
    /// The formats the user does not use: an app preference the app keeps
    /// elsewhere, so not saved.
    formats_off: BTreeSet<PluginFormat>,
}

impl Catalog {
    /// An empty catalog.
    pub fn new() -> Catalog {
        Catalog::default()
    }

    /// `~/Library/Application Support/VizDAW/plugins.json` on macOS;
    /// `%LOCALAPPDATA%\VizDAW\plugins.json` on Windows (an error when that
    /// folder cannot be found); `$XDG_DATA_HOME/vizdaw/plugins.json` (or
    /// `~/.local/share/…`) elsewhere.
    pub fn default_path() -> std::io::Result<PathBuf> {
        #[cfg(windows)]
        {
            // Local, not roaming: the catalog lists this machine's
            // plug-in files, and it is the app's catalog too (core-ffi's
            // support folder is local).
            Ok(core_fsafe::local_app_data()?
                .join("VizDAW")
                .join("plugins.json"))
        }
        #[cfg(not(windows))]
        {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default();
            Ok(if cfg!(target_os = "macos") {
                home.join("Library/Application Support/VizDAW/plugins.json")
            } else {
                std::env::var_os("XDG_DATA_HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| home.join(".local/share"))
                    .join("vizdaw/plugins.json")
            })
        }
    }

    /// Reads `path`; a missing file is an empty catalog, an unreadable or
    /// corrupt one is an error (the caller decides whether to start over).
    pub fn load(path: &Path) -> Result<Catalog, String> {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Catalog::new()),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let fail = |e: String| format!("{}: {e}", path.display());
        let corrupt = |e: String| {
            // Keep the unreadable file for inspection. If it cannot be
            // moved, `save` refuses to overwrite it.
            let mut name = path.as_os_str().to_owned();
            name.push(".corrupt");
            match std::fs::rename(path, PathBuf::from(name)) {
                Ok(()) => fail(format!("{e} (moved to .corrupt)")),
                Err(m) => fail(format!("{e} (cannot move it to .corrupt: {m})")),
            }
        };
        let text = match String::from_utf8(bytes) {
            Ok(t) => t,
            Err(e) => return Err(corrupt(e.to_string())),
        };
        let value: serde_json::Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => return Err(corrupt(e.to_string())),
        };
        if let Some(v) = value.get("version").and_then(|v| v.as_u64()) {
            if v > u64::from(CATALOG_VERSION) {
                return Err(fail(format!(
                    "catalog version {v} is newer than this app understands ({CATALOG_VERSION}); left untouched"
                )));
            }
        }
        let r: Repr = match serde_json::from_value(value) {
            Ok(r) => r,
            Err(e) => return Err(corrupt(e.to_string())),
        };
        if r.version != CATALOG_VERSION {
            return Err(corrupt(format!(
                "catalog version {} (expected {CATALOG_VERSION})",
                r.version
            )));
        }
        Ok(Catalog {
            entries: r.entries,
            waiting: Vec::new(),
            disabled: r.disabled.into_iter().collect(),
            missing: BTreeSet::new(),
            marked: HostMarks::default(),
            preferred_dir: None,
            formats_off: BTreeSet::new(),
        })
    }

    /// Writes `path` (creating its folder) through a temporary file, so a
    /// crash never leaves half a catalog. An existing file is overwritten
    /// only when it is a catalog this app can read (version up to
    /// [`CATALOG_VERSION`]): a newer, unreadable or corrupt file (one
    /// [`Catalog::load`] could not move aside) is left alone and `save`
    /// fails, so the user's disabled list and blocklist are never lost.
    /// The old entries of what waits for a scan are written too: after a
    /// quit in mid-scan the next launch finds them changed and scans them,
    /// or keeps them while their format is off.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let r = Repr {
            version: CATALOG_VERSION,
            entries: self.entries.iter().chain(&self.waiting).cloned().collect(),
            disabled: self.disabled.iter().cloned().collect(),
        };
        let refuse = |why: &str| Err(format!("{}: {why}; not overwriting", path.display()));
        match std::fs::read(path) {
            Ok(old) => {
                let value = serde_json::from_slice::<serde_json::Value>(&old).ok();
                let version = value
                    .as_ref()
                    .and_then(|v| v.get("version"))
                    .and_then(|v| v.as_u64());
                if version.is_some_and(|v| v > u64::from(CATALOG_VERSION)) {
                    return refuse("written by a newer version");
                }
                let readable = value
                    .and_then(|v| serde_json::from_value::<Repr>(v).ok())
                    .is_some_and(|old| old.version <= CATALOG_VERSION);
                if !readable {
                    return refuse("the existing file is not a catalog this app can read");
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return refuse(&format!("cannot read the existing file ({e})")),
        }
        let text = serde_json::to_string_pretty(&r).map_err(|e| e.to_string())?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        let write = || -> std::io::Result<()> {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
            std::fs::rename(&tmp, path)
        };
        write().map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            e.to_string()
        })
    }

    /// Every entry.
    pub fn entries(&self) -> &[CatalogEntry] {
        &self.entries
    }

    /// The entry of plugin `id` of `format`.
    pub fn get(&self, format: PluginFormat, id: &str) -> Option<&CatalogEntry> {
        self.entries
            .iter()
            .find(|e| e.plugin.format == format && e.plugin.id == id)
    }

    /// Sets the folder whose entries win when several sources share an ID
    /// (the app's bundled plug-ins, [`crate::bundled::dir`]); `None`: the
    /// first entry wins.
    pub fn set_preferred_dir(&mut self, dir: Option<PathBuf>) {
        self.preferred_dir = dir;
    }

    /// Switches formats off (all others on): their plug-ins are not scanned
    /// and no picker offers them, the app's own apart. Nothing known is
    /// forgotten (what still waits for its scan has its old entries again)
    /// and no host is told, so a song that uses one loads it.
    pub fn set_formats_off(&mut self, formats: impl IntoIterator<Item = PluginFormat>) {
        self.formats_off = formats.into_iter().collect();
        let (wait, back) = std::mem::take(&mut self.waiting)
            .into_iter()
            .partition(|e| self.scans(&e.source));
        self.waiting = wait;
        self.entries.extend::<Vec<_>>(back);
    }

    /// Sets the entries of `source`'s place aside until it is scanned.
    fn set_aside(&mut self, source: &Source) {
        let (old, rest) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| e.source.same_place(source));
        self.entries = rest;
        self.waiting.extend::<Vec<_>>(old);
    }

    /// The formats switched off.
    pub fn formats_off(&self) -> &BTreeSet<PluginFormat> {
        &self.formats_off
    }

    /// Whether `source` may be scanned: its format is on, or it is the
    /// app's own (in the preferred dir, or Multi-Q anywhere).
    pub fn scans(&self, source: &Source) -> bool {
        let own = self
            .preferred_dir
            .as_ref()
            .is_some_and(|d| source.path.starts_with(d));
        let multiq = source.format == PluginFormat::Clap
            && source.path.file_name() == Some(MULTIQ_CLAP_BUNDLE.as_ref());
        own || multiq || !self.formats_off.contains(&source.format)
    }

    /// Entry `e` is hidden: its format is switched off and it is not the
    /// app's own.
    pub fn format_off(&self, e: &CatalogEntry) -> bool {
        let multiq = e.plugin.format == PluginFormat::Clap && e.plugin.id == MULTIQ_CLAP_ID;
        !multiq && !self.scans(&e.source)
    }

    /// The entry of plugin `id` of `format` the host uses: the one whose
    /// source path is under the preferred dir when there is one, else the
    /// first.
    pub fn preferred(&self, format: PluginFormat, id: &str) -> Option<&CatalogEntry> {
        let mut same = self
            .entries
            .iter()
            .filter(|e| e.plugin.format == format && e.plugin.id == id);
        let first = same.clone().next();
        match &self.preferred_dir {
            Some(dir) => same.find(|e| e.source.path.starts_with(dir)).or(first),
            None => first,
        }
    }

    /// Of `found` (every source discovery saw now), the ones that must be
    /// scanned: new, or changed since their scan (another version or
    /// modification time). Entries of changed sources are set aside;
    /// entries whose source was not found are marked missing. A source of a
    /// format that is off waits, its old entries kept for the songs that
    /// use them.
    pub fn mark_found(&mut self, found: &[Source]) -> Vec<Source> {
        let mut todo = Vec::new();
        for s in found {
            let known = self.entries.iter().any(|e| &e.source == s);
            if !known && self.scans(s) {
                self.set_aside(s);
                todo.push(s.clone());
            }
        }
        self.missing = self
            .entries
            .iter()
            .map(|e| e.source.clone())
            .filter(|src| !found.iter().any(|f| f.same_place(src)))
            .collect();
        todo
    }

    /// Records what scanning `source` gave (replacing earlier entries of
    /// that place).
    pub fn record(&mut self, source: &Source, entries: Vec<CatalogEntry>) {
        self.entries.retain(|e| !e.source.same_place(source));
        self.waiting.retain(|e| !e.source.same_place(source));
        self.missing.remove(source);
        self.entries.extend(entries);
    }

    /// Turns a plugin on or off (an app preference, not part of projects).
    pub fn set_enabled(&mut self, format: PluginFormat, id: &str, enabled: bool) {
        let key = (format, id.to_string());
        if enabled {
            self.disabled.remove(&key);
        } else {
            self.disabled.insert(key);
        }
    }

    /// Forgets a blocklist entry; returns its source, to be scanned again
    /// (now, or at the first chance when that scan does not happen).
    pub fn clear_blocklist(&mut self, format: PluginFormat, id: &str) -> Option<Source> {
        let source = self
            .entries
            .iter()
            .find(|e| {
                e.plugin.format == format
                    && e.plugin.id == id
                    && matches!(e.status, ScanStatus::Blocklisted { .. })
            })?
            .source
            .clone();
        self.set_aside(&source);
        for e in &mut self.waiting {
            if e.source.same_place(&source) {
                e.source.mtime = RESCAN;
            }
        }
        Some(source)
    }

    /// A plugin's status.
    pub fn status(&self, format: PluginFormat, id: &str) -> Option<PluginStatus> {
        let e = self.get(format, id)?;
        Some(self.status_of(e))
    }

    /// The status of entry `e` (one of [`Catalog::entries`]): unlike
    /// [`Catalog::status`], which reads the first entry of an ID, this is
    /// the one asked about, such as [`Catalog::preferred`]'s.
    pub fn status_of(&self, e: &CatalogEntry) -> PluginStatus {
        if self.missing.contains(&e.source) {
            return PluginStatus::Missing;
        }
        match &e.status {
            ScanStatus::Blocklisted { reason } => PluginStatus::Blocklisted(reason.clone()),
            _ if self
                .disabled
                .contains(&(e.plugin.format, e.plugin.id.clone())) =>
            {
                PluginStatus::Disabled
            }
            ScanStatus::NotValidated => PluginStatus::NotValidated,
            ScanStatus::Ok => PluginStatus::Ok,
        }
    }

    /// The Plugin Manager's rows, by name.
    pub fn rows(&self) -> Vec<CatalogRow> {
        let mut rows: Vec<CatalogRow> = self
            .entries
            .iter()
            .map(|e| CatalogRow {
                plugin: e.plugin.clone(),
                kind: e.kind,
                status: self.status_of(e),
                enabled: !self
                    .disabled
                    .contains(&(e.plugin.format, e.plugin.id.clone())),
                format_off: self.format_off(e),
                source: e.source.clone(),
            })
            .collect();
        rows.sort_by(|a, b| {
            a.plugin
                .name
                .to_lowercase()
                .cmp(&b.plugin.name.to_lowercase())
                .then_with(|| a.plugin.id.cmp(&b.plugin.id))
        });
        rows
    }

    /// What the plugin browser lists for `kind`: for effects, VizDAW's
    /// built-in effects first (never scanned, never off; path
    /// `builtin:<id>`); then usable plugins (OK or not validated), hidden
    /// when disabled, blocklisted or missing (spec §9), or when their
    /// format is off.
    pub fn browser(&self, kind: PluginKind) -> Vec<CatalogRow> {
        let mut out = if kind == PluginKind::Effect {
            builtin_rows()
        } else {
            Vec::new()
        };
        out.extend(
            self.rows()
                .into_iter()
                .filter(|r| r.kind == Some(kind) && !r.plugin.id.is_empty() && !r.format_off)
                .filter(|r| matches!(r.status, PluginStatus::Ok | PluginStatus::NotValidated)),
        );
        out
    }

    /// Tells `host` where every plugin lives and which ones are
    /// unavailable (their slots load as placeholders with the reason).
    /// Running instances of a plugin the user turned off are captured and
    /// unloaded by [`PluginHost::unload_unavailable`], which the caller
    /// runs since it needs the document's history; blocklisted and missing
    /// ones keep running until they next load. It clears only
    /// reasons it set itself earlier, never a failure of the host's own.
    /// For one host; with several, use [`Catalog::apply_to`].
    pub fn apply(&mut self, host: &mut PluginHost) {
        let mut marks = std::mem::take(&mut self.marked);
        self.apply_to(host, &mut marks);
        self.marked = marks;
    }

    /// [`Catalog::apply`] for one of several hosts: `marks` is what this
    /// catalog told `host` last time (start with `HostMarks::default()`).
    /// When several entries share an ID, only [`Catalog::preferred`]'s
    /// counts: its path is registered and its status decides.
    pub fn apply_to(&self, host: &mut PluginHost, marks: &mut HostMarks) {
        let mut now = BTreeSet::new();
        let mut seen = BTreeSet::new();
        for e in &self.entries {
            if e.plugin.id.is_empty() {
                continue;
            }
            let key = (e.plugin.format, e.plugin.id.clone());
            if !seen.insert(key.clone()) {
                continue;
            }
            // Of several copies of one ID, only the preferred one counts:
            // a shadowed copy is neither loaded nor marks the ID.
            let e = self.preferred(key.0, &key.1).unwrap_or(e);
            if matches!(e.plugin.format, PluginFormat::Clap | PluginFormat::Vst3) {
                host.register_path(e.plugin.format, &e.plugin.id, e.source.path.clone());
            }
            let why = match self.status_of(e) {
                PluginStatus::Ok | PluginStatus::NotValidated => None,
                PluginStatus::Disabled => Some("Disabled in Plugin Manager".to_string()),
                PluginStatus::Blocklisted(r) => Some(format!("Blocklisted: {r}")),
                PluginStatus::Missing => Some("Missing".to_string()),
            };
            // Only the user's preference stops running instances.
            host.set_disabled(key.0, &key.1, self.disabled.contains(&key));
            if let Some(w) = why {
                host.set_unavailable(key.0, &key.1, Some(w));
                now.insert(key);
            }
        }
        for (format, id) in marks.0.difference(&now) {
            host.set_unavailable(*format, id, None);
            host.set_disabled(*format, id, false);
        }
        marks.0 = now;
    }
}

/// The built-in effects as browser rows, in the registry's (name) order,
/// and the looper once it is offered.
pub fn builtin_rows() -> Vec<CatalogRow> {
    core_dsp::registry()
        .iter()
        .filter_map(|d| crate::builtin::builtin_ref(d.id))
        .chain(LOOPER_OFFERED.then(looper_ref))
        .map(|plugin| CatalogRow {
            source: Source {
                format: PluginFormat::Builtin,
                path: PathBuf::from(format!("builtin:{}", plugin.id)),
                version: plugin.version.clone(),
                mtime: 0,
            },
            plugin,
            kind: Some(PluginKind::Effect),
            status: PluginStatus::Ok,
            enabled: true,
            format_off: false,
        })
        .collect()
}
