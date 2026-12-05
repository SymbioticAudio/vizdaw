//! VizDAW › About VizDAW: the app menu's item, the alert's title and text,
//! and the `--version` line.

use std::sync::LazyLock;

use crate::licences::{AGPL_LINE, PRODUCT_LINE};

/// The app menu's item.
pub const MENU_ITEM: &str = "About VizDAW";

/// The alert's title and the `--version` line: the name and the release.
pub fn title() -> String {
    format!("VizDAW {}", env!("CARGO_PKG_VERSION"))
}

/// The alert's text: the product's licence line, a space, and the bundled
/// plug-in's AGPL line.
pub static TEXT: LazyLock<String> = LazyLock::new(|| format!("{PRODUCT_LINE} {AGPL_LINE}"));

/// What `--version` prints when `args` (without the program name) ask for
/// it. The caller prints it and exits before any window or audio starts.
pub fn version_line<I, S>(args: I) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    args.into_iter()
        .any(|a| a.as_ref() == "--version")
        .then(title)
}
