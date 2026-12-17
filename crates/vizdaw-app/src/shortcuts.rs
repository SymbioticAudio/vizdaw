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
/// those `filter` matches (all when it is blank); no empty group.
pub fn groups(
    table: &'static [CommandSpec],
    keys_of: impl Fn(&str) -> Option<String>,
    filter: &str,
) -> Vec<ShortcutGroup> {
    let needle = filter.trim().to_lowercase();
    let mut out: Vec<ShortcutGroup> = vec![];
    for c in table {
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
