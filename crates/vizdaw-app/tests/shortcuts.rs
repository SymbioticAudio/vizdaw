//! The Keyboard Shortcuts window's model (Help slice Task 10): every
//! command, grouped by its menu as Settings › Keys groups them, with its
//! key now (or none), filtered by title, id, menu or key, each linked to
//! its manual section.

use core_control::bindings::{Chord, Keymap};
use core_control::registry::COMMANDS;
use vizdaw_app::shortcuts::{NO_KEY, ShortcutGroup, ShortcutRow, groups};

/// The default keys, as a keymap of the registry gives them.
fn default_keys(id: &str) -> Option<String> {
    let keymap = Keymap::new(COMMANDS);
    keymap.chords(id).first().map(Chord::text)
}

fn rows(groups: &[ShortcutGroup]) -> Vec<&ShortcutRow> {
    groups.iter().flat_map(|g| &g.rows).collect()
}

fn row<'a>(groups: &'a [ShortcutGroup], id: &str) -> &'a ShortcutRow {
    rows(groups)
        .into_iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("no row for {id}"))
}

#[test]
fn every_command_is_listed_by_menu() {
    let g = groups(COMMANDS, default_keys, "");
    assert_eq!(rows(&g).len(), COMMANDS.len());
    // The menus in the order they first appear in the registry.
    let mut first: Vec<&str> = vec![];
    for c in COMMANDS {
        if !first.contains(&c.menu) {
            first.push(c.menu);
        }
    }
    let menus: Vec<&str> = g.iter().map(|g| g.menu).collect();
    assert_eq!(menus, first);
    assert_eq!(menus[..4], ["File", "Media", "Edit", "Window"]);
    // Each row is in its own command's group, in registry order.
    for group in &g {
        for r in &group.rows {
            let spec = core_control::registry::find(r.id).unwrap();
            assert_eq!(spec.menu, group.menu);
            assert_eq!(spec.title, r.title);
        }
    }
    let ids: Vec<&str> = rows(&g).iter().map(|r| r.id).collect();
    let mut by_menu: Vec<&str> = vec![];
    for m in &first {
        by_menu.extend(COMMANDS.iter().filter(|c| c.menu == *m).map(|c| c.id));
    }
    assert_eq!(ids, by_menu);
    assert_eq!(
        row(&g, "transport.play_stop").keys.as_deref(),
        Some("Space")
    );
}

#[test]
fn an_unbound_command_shows_a_dash() {
    let keys = |id: &str| {
        if id == "window.mixer" {
            None
        } else {
            default_keys(id)
        }
    };
    let g = groups(COMMANDS, keys, "");
    assert_eq!(row(&g, "window.mixer").keys, None);
    assert_eq!(NO_KEY, "\u{2014}");
}

#[test]
fn filter_matches_title_id_and_key() {
    let g = groups(COMMANDS, default_keys, "\u{2325}\u{2318}M");
    let ids: Vec<&str> = rows(&g).iter().map(|r| r.id).collect();
    assert_eq!(ids, ["window.mixer"]);
    assert_eq!(g.len(), 1);
    assert_eq!(g[0].menu, "Window");

    let g = groups(COMMANDS, default_keys, "split");
    let found = rows(&g);
    assert!(!found.is_empty());
    for r in found {
        assert!(
            r.title.to_lowercase().contains("split") || r.id.contains("split"),
            "{} {}",
            r.id,
            r.title
        );
    }
    // Case does not matter; a menu's name finds its commands.
    let upper = groups(COMMANDS, default_keys, "SPLIT");
    assert_eq!(rows(&upper).len(), rows(&g).len());
    let window = groups(COMMANDS, default_keys, "window");
    assert!(rows(&window).iter().any(|r| r.id == "window.mixer"));

    assert!(groups(COMMANDS, default_keys, "zzz").is_empty());
}

#[test]
fn rows_link_to_their_manual_section() {
    let g = groups(COMMANDS, default_keys, "");
    assert_eq!(
        row(&g, "window.mixer").manual,
        Some(("mixer", "where-the-mixer-is"))
    );
    // Every row with a link names a page and section the manual has.
    for r in rows(&g) {
        if let Some((page, anchor)) = r.manual {
            let p = core_control::manual::page(page).expect("the page");
            assert!(
                anchor.is_empty() || p.sections.iter().any(|s| s.anchor == anchor),
                "{} → {page}#{anchor}",
                r.id
            );
        }
    }
}
