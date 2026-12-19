//! The plug-in browser (Swift `PluginBrowserModel`,
//! `M/PluginBrowser.swift:8-54`; its view `S/PluginBrowserView.swift`): the
//! usable plug-ins of one kind, in a folder per format (owner 2026-12-02:
//! one plug-in is often installed as several), grouped by vendor in it and
//! filtered by a search. The mixer makes one per presentation from
//! [`AppPlugins::browser`](crate::plugins::AppPlugins::browser), so the
//! rows stay as they were while it shows (a scan that ends meanwhile is
//! seen at the next opening).

use std::cmp::Ordering;

use vizdaw_ffi::snapshot::{PluginFormatTag, PluginRefRow};
use vizdaw_ffi::{CatalogRowFfi, PluginKindTag};

use crate::plugins::{PICKER_FORMATS, format_folder, format_label};

/// The empty list with no search (`S/PluginBrowserView.swift:20`).
pub const NO_PLUGINS: &str = "No plugins found. Scan in Window > Plugin Manager.";
/// The empty list with a search (`S/PluginBrowserView.swift:20`).
pub const NO_MATCH: &str = "No match.";
/// The search field's placeholder (`S/PluginBrowserView.swift:16`).
pub const SEARCH: &str = "Search";
/// The group of plug-ins with no vendor, listed last.
pub const OTHER_VENDOR: &str = "Other";

/// One format's folder: its makers and their plug-ins.
#[derive(Debug, Clone, PartialEq)]
pub struct FormatFolder {
    pub format: PluginFormatTag,
    /// Its plug-ins show.
    pub open: bool,
    pub makers: Vec<(String, Vec<CatalogRowFfi>)>,
}

impl FormatFolder {
    /// "Built-in", "AU Plug-ins", "CLAP Plug-ins" or "VST3 Plug-ins".
    pub fn title(&self) -> &'static str {
        format_folder(self.format)
    }
}

/// One presentation's list: its kind and the rows it was opened with.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginBrowserModel {
    pub kind: PluginKindTag,
    rows: Vec<CatalogRowFfi>,
}

impl PluginBrowserModel {
    pub fn new(kind: PluginKindTag, rows: Vec<CatalogRowFfi>) -> Self {
        PluginBrowserModel { kind, rows }
    }

    /// The rows it was opened with.
    pub fn rows(&self) -> &[CatalogRowFfi] {
        &self.rows
    }

    /// The folders the popover shows for `search`, in [`PICKER_FORMATS`]
    /// order (Built-in first)
    /// (none for a format with no match): the `closed` ones are shut, but
    /// a search shows every match.
    pub fn folders(&self, search: &str, closed: &[PluginFormatTag]) -> Vec<FormatFolder> {
        let searching = !search.trim().is_empty();
        Self::by_format(&self.rows, search)
            .map(|(format, makers)| FormatFolder {
                format,
                open: searching || !closed.contains(&format),
                makers,
            })
            .collect()
    }

    /// The plug-in Return picks: the one in sight, when there is one.
    pub fn only_match(&self, search: &str, closed: &[PluginFormatTag]) -> Option<PluginRefRow> {
        let mut rows = self
            .folders(search, closed)
            .into_iter()
            .filter(|f| f.open)
            .flat_map(|f| f.makers)
            .flat_map(|(_, rows)| rows);
        let first = rows.next()?;
        rows.next().is_none().then_some(first.plugin)
    }

    /// `rows` of each format that has a match, its [`Self::group`].
    pub fn by_format(
        rows: &[CatalogRowFfi],
        search: &str,
    ) -> impl Iterator<Item = (PluginFormatTag, Vec<(String, Vec<CatalogRowFfi>)>)> {
        PICKER_FORMATS.into_iter().filter_map(move |format| {
            let of: Vec<CatalogRowFfi> = rows
                .iter()
                .filter(|r| r.plugin.format == format)
                .cloned()
                .collect();
            let makers = Self::group(&of, search);
            (!makers.is_empty()).then_some((format, makers))
        })
    }

    /// The line an empty list shows: "No match." with a search, else
    /// "No plugins found. …".
    pub fn empty_text(&self, search: &str) -> &'static str {
        if search.trim().is_empty() {
            NO_PLUGINS
        } else {
            NO_MATCH
        }
    }

    /// A row's format caption: "AU", "CLAP" or "VST3" (Swift showed a
    /// VST3 as "CLAP", `S/PluginBrowserView.swift:34`).
    pub fn format(row: &CatalogRowFfi) -> &'static str {
        format_label(row.plugin.format)
    }

    /// `rows` grouped by vendor: vendors by name in any case, "Other" (no
    /// vendor) last; plug-ins by name in any case. A search, trimmed,
    /// matches the name, the vendor or the id in any case
    /// (`M/PluginBrowser.swift:32-53`).
    pub fn group(rows: &[CatalogRowFfi], search: &str) -> Vec<(String, Vec<CatalogRowFfi>)> {
        let q = search.trim().to_lowercase();
        let matches = |r: &&CatalogRowFfi| {
            let p = &r.plugin;
            q.is_empty()
                || p.name.to_lowercase().contains(&q)
                || p.vendor.to_lowercase().contains(&q)
                || p.id.to_lowercase().contains(&q)
        };
        let mut groups: Vec<(String, Vec<CatalogRowFfi>)> = vec![];
        for r in rows.iter().filter(matches) {
            match groups.iter_mut().find(|(v, _)| *v == r.plugin.vendor) {
                Some((_, list)) => list.push(r.clone()),
                None => groups.push((r.plugin.vendor.clone(), vec![r.clone()])),
            }
        }
        groups.sort_by(|(a, _), (b, _)| match (a.is_empty(), b.is_empty()) {
            (false, true) => Ordering::Less,
            (true, false) => Ordering::Greater,
            _ => any_case(a, b),
        });
        for (vendor, list) in &mut groups {
            list.sort_by(|a, b| any_case(&a.plugin.name, &b.plugin.name));
            if vendor.is_empty() {
                *vendor = OTHER_VENDOR.into();
            }
        }
        groups
    }
}

/// By name in any case, then as written (so the order is stable).
fn any_case(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}
