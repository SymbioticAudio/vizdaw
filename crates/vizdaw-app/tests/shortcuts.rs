//! The Keyboard Shortcuts window's model (Help slice Task 10): every
//! command, grouped by its menu as Settings › Keys groups them, with its
//! key now (or none), filtered by title, id, menu or key, each linked to
//! its manual section.

use core_control::bindings::{Chord, Keymap};
use core_control::registry::{COMMANDS, CommandSpec, InSong};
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
    let g = groups(COMMANDS, default_keys, "", InSong::ALL);
    // All but hiding and locking tracks, until the app offers them.
    let shown = |c: &&CommandSpec| !core_control::track_flags::is_hidden(c.id);
    assert_eq!(rows(&g).len(), COMMANDS.iter().filter(shown).count());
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
        let menu = COMMANDS.iter().filter(shown).filter(|c| c.menu == *m);
        by_menu.extend(menu.map(|c| c.id));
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
    let g = groups(COMMANDS, keys, "", InSong::ALL);
    assert_eq!(row(&g, "window.mixer").keys, None);
    assert_eq!(NO_KEY, "\u{2014}");
}

#[test]
fn filter_matches_title_id_and_key() {
    let g = groups(COMMANDS, default_keys, "\u{2325}\u{2318}M", InSong::ALL);
    let ids: Vec<&str> = rows(&g).iter().map(|r| r.id).collect();
    assert_eq!(ids, ["window.mixer"]);
    assert_eq!(g.len(), 1);
    assert_eq!(g[0].menu, "Window");

    let g = groups(COMMANDS, default_keys, "split", InSong::ALL);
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
    let upper = groups(COMMANDS, default_keys, "SPLIT", InSong::ALL);
    assert_eq!(rows(&upper).len(), rows(&g).len());
    let window = groups(COMMANDS, default_keys, "window", InSong::ALL);
    assert!(rows(&window).iter().any(|r| r.id == "window.mixer"));

    assert!(groups(COMMANDS, default_keys, "zzz", InSong::ALL).is_empty());
}

#[test]
fn rows_link_to_their_manual_section() {
    let g = groups(COMMANDS, default_keys, "", InSong::ALL);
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

fn sample(menu: &'static str, title: &'static str, keys: Option<&str>) -> ShortcutGroup {
    ShortcutGroup {
        menu,
        rows: vec![ShortcutRow {
            id: "x.y",
            title,
            keys: keys.map(str::to_owned),
            manual: None,
        }],
    }
}

#[test]
fn cheat_sheet_lists_every_group_and_escapes() {
    use vizdaw_app::shortcuts::cheat_sheet_html;
    let g = vec![
        sample("Transport", "Play", Some("Space")),
        sample("Edit", "Cut", None),
        sample("A<b>", "<&>", Some("\u{2318}\"K\"")),
    ];
    let html = cheat_sheet_html(&g, "27.2.0");
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.contains("<meta charset=\"utf-8\">"));
    assert!(html.contains("<title>VizDAW Keyboard Shortcuts</title>"));
    assert!(html.contains("<h2>Transport</h2>"));
    assert!(html.contains("<td>Play</td><td>Space</td>"));
    assert!(html.contains(&format!("<td>Cut</td><td>{NO_KEY}</td>")));
    assert!(html.contains("@media print"));
    assert!(html.contains("window.onload=()=>window.print()"));
    assert!(html.contains("&lt;&amp;&gt;"));
    assert!(html.contains("<h2>A&lt;b&gt;</h2>"));
    assert!(html.contains("&quot;K&quot;"));
    assert!(!html.contains("<&>"));
    assert!(html.contains("27.2.0"));
}

#[test]
fn cheat_sheet_path_never_overwrites() {
    use std::io::Write;
    use vizdaw_app::shortcuts::cheat_sheet_path;
    let dir = tempfile::tempdir().unwrap();
    let a = cheat_sheet_path(dir.path());
    let b = cheat_sheet_path(dir.path());
    assert_ne!(a, b);
    assert_eq!(a.parent().unwrap(), dir.path());
    let name = a.file_name().unwrap().to_str().unwrap();
    assert!(name.starts_with("vizdaw-shortcuts-") && name.ends_with(".html"));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&a)
        .unwrap();
    f.write_all(b"x").unwrap();
    // The path is taken now: a third call still finds a free one.
    assert!(!cheat_sheet_path(dir.path()).exists());
    assert_ne!(cheat_sheet_path(dir.path()), a);
}

/// The pattern commands show beside a pattern while the app does not offer
/// patterns.
#[test]
fn the_pattern_commands_show_beside_a_pattern() {
    let shown = |pattern| {
        let in_song = InSong { pattern };
        let g = groups(COMMANDS, default_keys, "", in_song);
        let patterns = g.iter().find(|g| g.menu == "Pattern");
        patterns.map_or(0, |g| g.rows.len())
    };
    let all = core_control::pattern::IDS.len();
    assert_eq!(shown(true), all);
    let hidden = if core_control::pattern::OFFERED {
        all
    } else {
        0
    };
    assert_eq!(shown(false), hidden);
}

/// The looper's commands are in the list.
#[test]
fn the_loopers_commands_show() {
    let g = groups(COMMANDS, default_keys, "", InSong::ALL);
    let looper = g.iter().find(|g| g.menu == "Looper").unwrap();
    assert_eq!(looper.rows.len(), core_control::looper::IDS.len());
}

/// Hiding and locking tracks show once the app offers them.
#[test]
fn hiding_and_locking_show_when_offered() {
    use core_control::track_flags::{IDS, OFFERED};
    let g = groups(COMMANDS, default_keys, "", InSong::ALL);
    let rows = || g.iter().flat_map(|g| &g.rows);
    for id in IDS {
        assert_eq!(rows().any(|r| r.id == *id), OFFERED, "{id}");
    }
}
