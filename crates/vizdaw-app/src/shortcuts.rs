//! The Keyboard Shortcuts window's model (Help slice, spec ruling 1):
//! every command, grouped by its `CommandSpec.menu` in the order the menus
//! first appear (as Settings › Keys groups them), with the key it has now
//! or none, and the manual section that tells of it. A filter keeps the
//! rows whose title, id, menu or key text has it, case ignored.

use core_control::manual;
use core_control::registry::CommandSpec;

/// What a command with no key shows.
pub const NO_KEY: &str = "\u{2014}";

/// One command's line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutRow {
    /// The command's id.
    pub id: &'static str,
    /// Its title.
    pub title: &'static str,
    /// Its key now, as menus show it; `None`: no key.
    pub keys: Option<String>,
    /// The manual section about it: page slug and anchor.
    pub manual: Option<(&'static str, &'static str)>,
}

/// One menu's commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutGroup {
    /// The menu (or, for a command with no menu item, its Keys group).
    pub menu: &'static str,
    /// Its commands, in the table's order.
    pub rows: Vec<ShortcutRow>,
}

/// The commands of `table` by menu, each with its key from `keys_of`,
/// those `filter` matches (all when it is blank); no empty group. The
/// looper's show only `beside_looper`, while the app does not offer it.
pub fn groups(
    table: &'static [CommandSpec],
    keys_of: impl Fn(&str) -> Option<String>,
    filter: &str,
    beside_looper: bool,
) -> Vec<ShortcutGroup> {
    let needle = filter.trim().to_lowercase();
    let mut out: Vec<ShortcutGroup> = vec![];
    let shown = |c: &&CommandSpec| {
        !core_control::looper::is_hidden(c.id, beside_looper)
            && !core_control::track_flags::is_hidden(c.id)
    };
    for c in table.iter().filter(shown) {
        let keys = keys_of(c.id);
        let matches = needle.is_empty()
            || [c.title, c.id, c.menu]
                .iter()
                .any(|s| s.to_lowercase().contains(&needle))
            || keys
                .as_deref()
                .is_some_and(|k| k.to_lowercase().contains(&needle));
        let index = match out.iter().position(|g| g.menu == c.menu) {
            Some(i) => i,
            None => {
                out.push(ShortcutGroup {
                    menu: c.menu,
                    rows: vec![],
                });
                out.len() - 1
            }
        };
        if !matches {
            continue;
        }
        let manual = manual::section_for_command(c.id).map(|(p, s)| (p.slug, s.anchor.as_str()));
        out[index].rows.push(ShortcutRow {
            id: c.id,
            title: c.title,
            keys,
            manual,
        });
    }
    out.retain(|g| !g.rows.is_empty());
    out
}

/// `text` with the characters HTML reads as markup escaped.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// The printable cheat sheet: one page of HTML, a table per group (title,
/// key or the dash), that opens the browser's print dialog when loaded
/// (which also saves it as a PDF). Every text is escaped.
pub fn cheat_sheet_html(groups: &[ShortcutGroup], version: &str) -> String {
    let mut out = String::from(
        "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\n\
         <title>VizDAW Keyboard Shortcuts</title>\n<style>\n\
         body{font:13px -apple-system,Segoe UI,sans-serif;margin:24px;color:#111}\n\
         h1{font-size:20px}h2{font-size:15px;margin:18px 0 6px;break-after:avoid}\n\
         table{border-collapse:collapse;width:100%;break-inside:avoid}\n\
         td{padding:3px 8px;border-bottom:1px solid #ccc}\n\
         td:last-child{text-align:right;white-space:nowrap;font-family:ui-monospace,monospace}\n\
         @media print{body{margin:0;color:#000}h2{margin-top:12px}}\n\
         </style></head><body>\n",
    );
    out.push_str(&format!(
        "<h1>VizDAW Keyboard Shortcuts</h1>\n<p>VizDAW {}</p>\n",
        escape(version)
    ));
    for g in groups {
        out.push_str(&format!("<h2>{}</h2>\n<table>\n", escape(g.menu)));
        for r in &g.rows {
            let key = r.keys.as_deref().unwrap_or(NO_KEY);
            out.push_str(&format!(
                "<tr><td>{}</td><td>{}</td></tr>\n",
                escape(r.title),
                escape(key)
            ));
        }
        out.push_str("</table>\n");
    }
    out.push_str("<script>window.onload=()=>window.print()</script>\n</body></html>\n");
    out
}

/// A path in `dir` for a cheat sheet, `vizdaw-shortcuts-<unix millis>-<pid>.html`,
/// that no file has now (a counter is added when two fall in one millisecond).
/// Writing it with `create_new` never overwrites.
pub fn cheat_sheet_path(dir: &std::path::Path) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static SEQ: AtomicU32 = AtomicU32::new(0);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let pid = std::process::id();
    loop {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let name = if n == 0 {
            format!("vizdaw-shortcuts-{millis}-{pid}.html")
        } else {
            format!("vizdaw-shortcuts-{millis}-{pid}-{n}.html")
        };
        let path = dir.join(name);
        if !path.exists() {
            return path;
        }
    }
}
